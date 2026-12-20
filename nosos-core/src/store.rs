// SPDX-License-Identifier: MPL-2.0
//! Saving over the file a document was opened from.
//!
//! The new file is written in full beside the old one and then takes its
//! place, so the old one is whole until the new one is. A file that is
//! read-only, open in another program, or changed since it was read is left
//! alone.
use crate::{write::write_temporary, Result};
use std::{
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::Path,
};

/// The file is not the one that was opened: something else wrote it since.
pub const CHANGED_ERROR: &str = "the file changed on disk since it was opened";
/// The file or its folder may not be written.
pub const READ_ONLY_ERROR: &str = "the file is read-only";
/// Another program holds the file.
pub const IN_USE_ERROR: &str = "the file is open in another program";
/// The file was moved or deleted.
pub const GONE_ERROR: &str = "the file is no longer there";

/// What a file held when it was last read or written, to tell whether
/// something else changed it since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    length: u64,
    hash: u64,
}
impl FileStamp {
    pub fn of(bytes: &[u8]) -> Self {
        // FNV-1a. It tells versions of one file apart; it is no protection
        // against someone who makes two files alike on purpose.
        let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
        Self {
            length: bytes.len() as u64,
            hash,
        }
    }
    /// The stamp as text, for keeping it in a file.
    pub fn to_text(self) -> String {
        format!("{}-{:016x}", self.length, self.hash)
    }
    pub fn from_text(text: &str) -> Option<Self> {
        let (length, hash) = text.trim().split_once('-')?;
        Some(Self {
            length: length.parse().ok()?,
            hash: u64::from_str_radix(hash, 16).ok()?,
        })
    }
}

/// Anything else that stops the file from being read.
pub const UNREADABLE_ERROR: &str = "failed to read the file being replaced";

fn reason(error: &std::io::Error) -> &'static str {
    // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION.
    if cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33)) {
        return IN_USE_ERROR;
    }
    match error.kind() {
        ErrorKind::NotFound => GONE_ERROR,
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => READ_ONLY_ERROR,
        _ => UNREADABLE_ERROR,
    }
}

fn check(path: &Path, expected: &FileStamp) -> Result<()> {
    let now = fs::read(path).map_err(|e| reason(&e))?;
    if FileStamp::of(&now) != *expected {
        return Err(CHANGED_ERROR);
    }
    Ok(())
}

/// Whether the file may be written, without writing it.
pub fn writable(path: &Path) -> Result<()> {
    let meta = fs::metadata(path).map_err(|e| reason(&e))?;
    if !meta.is_file() || meta.permissions().readonly() {
        return Err(READ_ONLY_ERROR);
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map(|_| ())
        .map_err(|e| reason(&e))
}

/// Put `bytes` in the place of the file at `path`, which must still be as
/// `expected`. On any error the file there is the old one, whole. Returns the
/// stamp of the new one.
pub fn replace_file(path: &Path, bytes: &[u8], expected: &FileStamp) -> Result<FileStamp> {
    // Through a link, the file it leads to is replaced and not the link.
    let path = fs::canonicalize(path).map_err(|e| reason(&e))?;
    writable(&path)?;
    check(&path, expected)?;
    let permissions = fs::metadata(&path).map_err(|e| reason(&e))?.permissions();
    let temporary = write_temporary(bytes, &path, Some(permissions))?;
    // Writing a long file takes a moment, in which the old one may change.
    let swapped = check(&path, expected).and_then(|()| swap(&temporary, &path));
    if swapped.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    swapped?;
    #[cfg(unix)]
    if let Some(folder) = path.parent() {
        // The new file is in place. This only makes the change of name last
        // through a power cut, so a file system without it is no failure.
        let _ = fs::File::open(folder).and_then(|folder| folder.sync_all());
    }
    Ok(FileStamp::of(bytes))
}

#[cfg(not(windows))]
fn swap(new: &Path, old: &Path) -> Result<()> {
    fs::rename(new, old).map_err(|_| "failed to commit saved file")
}

/// The system's own replacement keeps who may read the file, when it was made
/// and the marks of other programs on it.
#[cfg(windows)]
fn swap(new: &Path, old: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ReplaceFileW(
            replaced: *const u16,
            replacement: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *mut std::ffi::c_void,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
    }
    let wide = |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain([0]).collect() };
    // Without a backup the old file may be gone when a step fails.
    let mut backup = new.as_os_str().to_owned();
    backup.push(".old");
    let backup = std::path::PathBuf::from(backup);
    let (old_name, new_name, backup_name) = (wide(old), wide(new), wide(&backup));
    // SAFETY: the three names end in a NUL and outlive the call, and the
    // other pointers may be null.
    let done = unsafe {
        ReplaceFileW(
            old_name.as_ptr(),
            new_name.as_ptr(),
            backup_name.as_ptr(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if done != 0 {
        let _ = fs::remove_file(&backup);
        return Ok(());
    }
    let error = std::io::Error::last_os_error();
    if !old.exists() {
        // It stopped between its two steps: put the old file back.
        if backup.exists() {
            let _ = fs::rename(&backup, old);
        }
        return Err("failed to commit saved file");
    }
    if matches!(error.raw_os_error(), Some(32 | 33)) {
        return Err(IN_USE_ERROR);
    }
    // Some network and memory card file systems cannot do it. A rename over
    // the old file is one step everywhere.
    fs::rename(new, old).map_err(|_| "failed to commit saved file")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own, removed with what is in it.
    struct Folder(std::path::PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("nosos-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn names(&self) -> Vec<String> {
            fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_new_file_takes_the_place_of_the_old_one() {
        let folder = Folder::new("replace");
        let path = folder.0.join("تقرير.docx");
        fs::write(&path, "old").unwrap();
        let stamp = replace_file(&path, b"new", &FileStamp::of(b"old")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        // The stamp it gives is good for the next save.
        replace_file(&path, b"newer", &stamp).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"newer");
        assert_eq!(folder.names(), ["تقرير.docx"]);
    }

    #[test]
    fn a_file_that_changed_is_left_alone() {
        let folder = Folder::new("changed");
        let path = folder.0.join("a.docx");
        fs::write(&path, "theirs").unwrap();
        assert_eq!(
            replace_file(&path, b"mine", &FileStamp::of(b"old")),
            Err(CHANGED_ERROR)
        );
        assert_eq!(fs::read(&path).unwrap(), b"theirs");
        assert_eq!(folder.names(), ["a.docx"]);
        fs::remove_file(&path).unwrap();
        assert_eq!(
            replace_file(&path, b"mine", &FileStamp::of(b"old")),
            Err(GONE_ERROR)
        );
        assert!(folder.names().is_empty());
    }

    #[test]
    fn a_read_only_file_is_left_alone() {
        let folder = Folder::new("read-only");
        let path = folder.0.join("a.docx");
        fs::write(&path, "old").unwrap();
        let before = fs::metadata(&path).unwrap().permissions();
        let mut locked = before.clone();
        locked.set_readonly(true);
        fs::set_permissions(&path, locked).unwrap();
        let result = replace_file(&path, b"new", &FileStamp::of(b"old"));
        fs::set_permissions(&path, before).unwrap();
        assert_eq!(result, Err(READ_ONLY_ERROR));
        assert_eq!(fs::read(&path).unwrap(), b"old");
        assert_eq!(folder.names(), ["a.docx"]);
    }

    /// Another program has the file open and lets nobody write it, or lets
    /// nobody take it away: the save fails at two different steps.
    #[cfg(windows)]
    #[test]
    fn a_file_in_use_is_left_alone() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = Folder::new("in-use");
        let path = folder.0.join("a.docx");
        fs::write(&path, "old").unwrap();
        const READ: u32 = 1;
        const WRITE: u32 = 2;
        for share in [READ, READ | WRITE] {
            let held = OpenOptions::new()
                .read(true)
                .share_mode(share)
                .open(&path)
                .unwrap();
            assert!(replace_file(&path, b"new", &FileStamp::of(b"old")).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"old");
            assert_eq!(folder.names(), ["a.docx"]);
            drop(held);
        }
        replace_file(&path, b"new", &FileStamp::of(b"old")).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    /// The folder takes no new files, so the new one cannot be written.
    #[cfg(unix)]
    #[test]
    fn a_failed_write_leaves_the_old_file_and_links_stay_links() {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::new("folder");
        let path = folder.0.join("a.docx");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        fs::set_permissions(&folder.0, fs::Permissions::from_mode(0o555)).unwrap();
        // The administrator writes anywhere, and has nothing to test here.
        let refused = fs::write(folder.0.join("probe"), "").is_err();
        let result = replace_file(&path, b"new", &FileStamp::of(b"old"));
        fs::set_permissions(&folder.0, fs::Permissions::from_mode(0o755)).unwrap();
        if refused {
            assert!(result.is_err());
            assert_eq!(fs::read(&path).unwrap(), b"old");
            let link = folder.0.join("link.docx");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            replace_file(&link, b"new", &FileStamp::of(b"old")).unwrap();
            assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
            assert_eq!(fs::read(&path).unwrap(), b"new");
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o640);
        }
    }

    #[test]
    fn a_stamp_survives_as_text() {
        let stamp = FileStamp::of(b"abc");
        assert_eq!(FileStamp::from_text(&stamp.to_text()), Some(stamp));
        assert_ne!(stamp, FileStamp::of(b"abd"));
        assert_eq!(FileStamp::from_text("x"), None);
    }
}

// SPDX-License-Identifier: MPL-2.0
//! Saving over the file a document was opened from.
//!
//! The new file is written in full beside the old one and then takes its
//! place, so the old one is whole until the new one is. A file that is
//! read-only, open in another program, or changed since it was read is left
//! alone.
use crate::{
    write::{temporary_of, temporary_parts, write_temporary},
    Result,
};
use std::{
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::{Path, PathBuf},
};

/// The file is not the one that was opened: something else wrote it since.
pub const CHANGED_ERROR: &str = "the file changed on disk since it was opened";
/// The file or its folder may not be written.
pub const READ_ONLY_ERROR: &str = "the file is read-only";
/// Another program holds the file.
pub const IN_USE_ERROR: &str = "the file is open in another program";
/// The file was moved or deleted.
pub const GONE_ERROR: &str = "the file is no longer there";
/// The save stopped halfway and the old file could not be put back: it is
/// beside the document under another name, which [`stranded`] finds.
pub const STRANDED_ERROR: &str = "the old file was left under another name";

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
    let path = resolve(path)?;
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

/// The file a path leads to, through any links. Some drives, such as some
/// memory and virtual ones, cannot tell the full name of a file: there a file
/// that is no link is itself, and a link is followed by hand.
fn resolve(path: &Path) -> Result<PathBuf> {
    resolve_after(path, fs::canonicalize(path))
}
fn resolve_after(path: &Path, full: std::io::Result<PathBuf>) -> Result<PathBuf> {
    let error = match full {
        Ok(full) => return Ok(full),
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(GONE_ERROR),
        Err(error) => error,
    };
    let mut at = std::path::absolute(path).map_err(|_| reason(&error))?;
    for _ in 0..40 {
        let meta = fs::symlink_metadata(&at).map_err(|e| reason(&e))?;
        if !meta.file_type().is_symlink() {
            return Ok(at);
        }
        let target = fs::read_link(&at).map_err(|e| reason(&e))?;
        at = match at.parent() {
            Some(folder) if target.is_relative() => folder.join(target),
            _ => target,
        };
    }
    Err(reason(&error))
}

/// Where the old file is after a save that failed with [`STRANDED_ERROR`].
pub fn stranded(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty())?;
    fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|entry| {
            entry.file_name().to_str().is_some_and(|file| {
                file.strip_suffix(".old")
                    .is_some_and(|t| temporary_of(t, name).is_some())
            })
        })
        .max_by_key(|entry| entry.metadata().and_then(|m| m.modified()).ok())
        .map(|entry| entry.path())
}

/// Remove what saves of the file at `path` left beside it when their program
/// ended before they did: temporary files of processes that are gone. The
/// old file a failed save left under another name stays.
pub fn sweep(path: &Path) -> usize {
    let (Some(name), Some(folder)) = (
        path.file_name().and_then(|n| n.to_str()),
        path.parent().filter(|p| !p.as_os_str().is_empty()),
    ) else {
        return 0;
    };
    sweep_folder(folder, |file| temporary_of(file, name))
}

/// The process that wrote a temporary file of a save, when `file` is the name
/// of one, whatever file it was for.
pub fn temporary_writer(file: &str) -> Option<u32> {
    temporary_parts(file).map(|(_, pid)| pid)
}

/// Remove the files in `folder` that `owner` says a process wrote, when that
/// process is gone.
pub fn sweep_folder(folder: &Path, owner: impl Fn(&str) -> Option<u32>) -> usize {
    let Ok(entries) = fs::read_dir(folder) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(&owner) else {
            continue;
        };
        let plain = entry.file_type().is_ok_and(|t| t.is_file());
        if plain
            && pid != std::process::id()
            && !running(pid)
            && fs::remove_file(entry.path()).is_ok()
        {
            removed += 1
        }
    }
    removed
}

/// The process is still there. When the system will not say, it is.
#[cfg(windows)]
pub fn running(pid: u32) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
        fn GetExitCodeProcess(process: *mut std::ffi::c_void, code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
    }
    const QUERY_LIMITED: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const INVALID_PARAMETER: i32 = 87;
    // SAFETY: plain calls with no pointers but the handle, which is closed.
    unsafe {
        let process = OpenProcess(QUERY_LIMITED, 0, pid);
        if process.is_null() {
            // No such process. Denied access means there is one.
            return std::io::Error::last_os_error().raw_os_error() != Some(INVALID_PARAMETER);
        }
        let mut code = 0;
        let known = GetExitCodeProcess(process, &mut code) != 0;
        CloseHandle(process);
        !known || code == STILL_ACTIVE
    }
}
#[cfg(unix)]
pub fn running(pid: u32) -> bool {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    const NO_SUCH_PROCESS: i32 = 3;
    let Ok(pid) = i32::try_from(pid) else {
        return true;
    };
    // SAFETY: signal 0 only asks whether the process is there.
    let there = unsafe { kill(pid, 0) } == 0;
    there || std::io::Error::last_os_error().raw_os_error() != Some(NO_SUCH_PROCESS)
}
#[cfg(not(any(windows, unix)))]
pub fn running(_: u32) -> bool {
    true
}

/// A replacement stopped between its two steps: the old file is the backup
/// and the new one is not in its place. The new file takes the place, or else
/// the old one goes back. When neither can, the old one is left as the
/// backup, and the error says so.
#[cfg_attr(not(windows), allow(dead_code))]
fn halfway(new: &Path, old: &Path, backup: &Path) -> Result<()> {
    if fs::rename(new, old).is_ok() {
        let _ = fs::remove_file(backup);
        return Ok(());
    }
    if backup.exists() && fs::rename(backup, old).is_err() && !old.exists() {
        return Err(STRANDED_ERROR);
    }
    Err("failed to commit saved file")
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
    // A backup under this name already is the old file of a save that
    // stopped halfway: the system would write over it without a word.
    if fs::symlink_metadata(&backup).is_ok() {
        return Err("failed to commit saved file");
    }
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
        return halfway(new, old, &backup);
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

    /// A process that has ended.
    fn gone() -> u32 {
        let mut child = if cfg!(windows) {
            std::process::Command::new("cmd")
                .args(["/c", "exit"])
                .spawn()
                .unwrap()
        } else {
            std::process::Command::new("true").spawn().unwrap()
        };
        let pid = child.id();
        child.wait().unwrap();
        pid
    }

    #[test]
    fn a_name_near_the_limit_still_saves() {
        let folder = Folder::new("long");
        // 250 characters: the temporary name the save used to make was
        // longer than any file system takes.
        for name in [
            format!("{}.docx", "a".repeat(245)),
            format!("{}.docx", "ت".repeat(120)),
        ] {
            let path = folder.0.join(&name);
            fs::write(&path, "old").unwrap();
            let stamp = replace_file(&path, b"new", &FileStamp::of(b"old")).unwrap();
            replace_file(&path, b"newer", &stamp).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"newer");
            assert_eq!(folder.names(), std::slice::from_ref(&name));
            fs::remove_file(&path).unwrap();
            let temporary = crate::write::temporary_name(&name, u32::MAX, 63);
            assert!(temporary.len() + ".old".len() <= 244, "{temporary}");
            assert_eq!(temporary_of(&temporary, &name), Some(u32::MAX));
            assert_eq!(temporary_of(&temporary, "other.docx"), None);
        }
        let short = crate::write::temporary_name("a.docx", 7, 2);
        assert_eq!(short, ".a.docx.tmp.7.2");
        assert_eq!(temporary_of(&short, "a.docx"), Some(7));
        assert_eq!(temporary_of(&short, "b.docx"), None);
        assert_eq!(temporary_of(".a.docx.tmp.7.2.old", "a.docx"), None);
        assert_eq!(temporary_writer(".anything.tmp.12.0"), Some(12));
        assert_eq!(temporary_writer("a.docx"), None);
    }

    #[test]
    fn leftovers_of_saves_that_ended_with_their_program_are_swept() {
        let folder = Folder::new("sweep");
        let path = folder.0.join("a.docx");
        fs::write(&path, "doc").unwrap();
        let (dead, own) = (gone(), std::process::id());
        assert!(!running(dead));
        assert!(running(own));
        let stray = format!(".a.docx.tmp.{dead}.0");
        let kept = [
            "a.docx".to_owned(),
            // A save of this process, under way.
            format!(".a.docx.tmp.{own}.1"),
            // Another document's.
            format!(".b.docx.tmp.{dead}.0"),
            // The old file a failed save left: it may be all there is.
            format!(".a.docx.tmp.{dead}.3.old"),
        ];
        for name in kept.iter().skip(1).chain([&stray]) {
            fs::write(folder.0.join(name), "x").unwrap();
        }
        assert_eq!(sweep(&path), 1);
        let mut names = folder.names();
        names.sort();
        let mut kept = kept;
        kept.sort();
        assert_eq!(names, kept);
        assert_eq!(
            stranded(&path),
            Some(folder.0.join(format!(".a.docx.tmp.{dead}.3.old")))
        );
    }

    #[test]
    fn a_save_that_stops_halfway_ends_whole_or_says_where_the_old_file_is() {
        let folder = Folder::new("halfway");
        let (old, new, backup) = (
            folder.0.join("a.docx"),
            folder.0.join(".a.docx.tmp.1.0"),
            folder.0.join(".a.docx.tmp.1.0.old"),
        );
        // The new file can still take the place.
        fs::write(&new, "new").unwrap();
        fs::write(&backup, "old").unwrap();
        assert_eq!(halfway(&new, &old, &backup), Ok(()));
        assert_eq!(fs::read(&old).unwrap(), b"new");
        assert_eq!(folder.names(), ["a.docx"]);
        // It cannot: the old one goes back.
        fs::remove_file(&old).unwrap();
        fs::write(&backup, "old").unwrap();
        assert_eq!(
            halfway(&new, &old, &backup),
            Err("failed to commit saved file")
        );
        assert_eq!(fs::read(&old).unwrap(), b"old");
        // Neither can: the old one stays where it is, and the error says so.
        let gone_folder = folder.0.join("gone").join("a.docx");
        fs::remove_file(&old).unwrap();
        fs::write(&backup, "old").unwrap();
        assert_eq!(halfway(&new, &gone_folder, &backup), Err(STRANDED_ERROR));
        assert_eq!(fs::read(&backup).unwrap(), b"old");
        assert_eq!(stranded(&old), Some(backup));
    }

    #[test]
    fn a_later_save_keeps_the_old_file_an_earlier_one_left() {
        let folder = Folder::new("stranded-again");
        let path = folder.0.join("a.docx");
        // An earlier save of this program stopped halfway and left the old
        // file under the first temporary name.
        let name = crate::write::temporary_name("a.docx", std::process::id(), 0);
        let backup = folder.0.join(format!("{name}.old"));
        fs::write(&backup, "older").unwrap();
        fs::write(&path, "old").unwrap();
        let stamp = replace_file(&path, b"new", &FileStamp::of(b"old")).unwrap();
        replace_file(&path, b"newer", &stamp).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"newer");
        assert_eq!(fs::read(&backup).unwrap(), b"older");
        assert_eq!(stranded(&path), Some(backup.clone()));
        let mut names = folder.names();
        names.sort();
        assert_eq!(names, [format!("{name}.old"), "a.docx".to_owned()]);
        // The replacement itself does not write over a backup either.
        #[cfg(windows)]
        {
            let new = folder.0.join(&name);
            fs::write(&new, "newest").unwrap();
            assert_eq!(swap(&new, &path), Err("failed to commit saved file"));
            assert_eq!(fs::read(&backup).unwrap(), b"older");
            assert_eq!(fs::read(&path).unwrap(), b"newer");
        }
    }

    #[test]
    fn a_drive_that_cannot_tell_full_names_still_saves() {
        let folder = Folder::new("names");
        let path = folder.0.join("a.docx");
        fs::write(&path, "old").unwrap();
        let unknown = || Err(std::io::Error::other("no full name"));
        assert_eq!(
            resolve_after(&path, unknown()),
            Ok(std::path::absolute(&path).unwrap())
        );
        assert_eq!(
            resolve_after(&folder.0.join("missing.docx"), unknown()),
            Err(GONE_ERROR)
        );
        #[cfg(unix)]
        {
            let link = folder.0.join("link.docx");
            std::os::unix::fs::symlink("a.docx", &link).unwrap();
            assert_eq!(resolve_after(&link, unknown()), Ok(path.clone()));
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

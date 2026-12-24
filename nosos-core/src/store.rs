// SPDX-License-Identifier: MPL-2.0
//! The file a document was opened from: whether it changed or can be written,
//! and what unfinished saves left beside it. The app writes over it with the
//! writer of Maktab-Kit.
use crate::{
    write::{temporary_of, temporary_parts},
    Result,
};
use std::{
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::Path,
};

/// The file is not the one that was opened: something else wrote it since.
pub const CHANGED_ERROR: &str = "the file changed on disk since it was opened";
/// The file is not the one that was to be replaced: something else wrote it
/// while the new one was made ready.
pub const CHANGED_MEANWHILE: &str =
    "another program changed the file meanwhile, so it was not replaced";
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
    fn a_temporary_name_fits_and_tells_its_document() {
        // 250 characters: the temporary name the save used to make was
        // longer than any file system takes.
        for name in [
            format!("{}.docx", "a".repeat(245)),
            format!("{}.docx", "ت".repeat(120)),
        ] {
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
    }

    #[test]
    fn a_stamp_survives_as_text() {
        let stamp = FileStamp::of(b"abc");
        assert_eq!(FileStamp::from_text(&stamp.to_text()), Some(stamp));
        assert_ne!(stamp, FileStamp::of(b"abd"));
        assert_eq!(FileStamp::from_text("x"), None);
    }
}

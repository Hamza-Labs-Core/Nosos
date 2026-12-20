// SPDX-License-Identifier: MPL-2.0
//! Copies of unsaved work, for getting it back after a crash.
//!
//! While a document has unsaved changes, a copy of it is kept in a folder of
//! the app, written by a worker. Saving, discarding or closing removes the
//! copy. One that is still there when its window is gone is from a window that
//! never got to close, and the next start offers it. Each window holds a lock
//! on its copy, which the system lets go of however the window ends.
use nosos_core::{
    edit::EditSession,
    store::FileStamp,
    write::{write_bytes_atomic, write_docx},
};
use std::{
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    time::SystemTime,
};

/// The folder the app keeps its recovery copies in, for this user only.
pub fn recovery_folder() -> Option<PathBuf> {
    let var = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let base = if cfg!(windows) {
        var("LOCALAPPDATA")?
    } else if cfg!(target_os = "macos") {
        var("HOME")?.join("Library/Application Support")
    } else {
        var("XDG_STATE_HOME").or_else(|| Some(var("HOME")?.join(".local/state")))?
    };
    Some(base.join("Nosos").join("recovery"))
}

/// Where one window keeps its copy.
struct Place {
    folder: PathBuf,
    id: String,
    /// Held for as long as the window lives.
    _lock: File,
    /// Goes up when the copy is removed, so that a worker which started
    /// before does not put it back.
    round: u32,
}
impl Place {
    fn file(&self, extension: &str) -> PathBuf {
        self.folder.join(format!("{}.{extension}", self.id))
    }
    fn remove(&self) {
        let _ = fs::remove_file(self.file("docx"));
        let _ = fs::remove_file(self.file("txt"));
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        // A copy that was not removed on purpose stays to be found.
        if !self.file("docx").exists() {
            let _ = fs::remove_file(self.file("lock"));
        }
    }
}

/// The recovery copy of one window.
pub(crate) struct Recovery {
    place: Arc<Mutex<Place>>,
    busy: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    /// The revision of the last copy.
    copied: Option<u64>,
}

fn held(place: &Mutex<Place>) -> MutexGuard<'_, Place> {
    place.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock(folder: &Path, id: &str) -> Option<File> {
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join(format!("{id}.lock")))
        .ok()?;
    match file.try_lock() {
        Ok(()) => Some(file),
        // Some file systems have no locks. A copy there is found by the next
        // start even while its window is open, which is better than never.
        Err(TryLockError::Error(_)) => Some(file),
        Err(TryLockError::WouldBlock) => None,
    }
}

impl Recovery {
    pub fn start(folder: &Path) -> Option<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        fs::create_dir_all(folder).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
        }
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let id = format!(
            "{now:x}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let lock = lock(folder, &id)?;
        Some(Self::at(Place {
            folder: folder.to_owned(),
            id,
            _lock: lock,
            round: 0,
        }))
    }

    fn at(place: Place) -> Self {
        Self {
            place: Arc::new(Mutex::new(place)),
            busy: Arc::default(),
            failed: Arc::default(),
            copied: None,
        }
    }

    /// Keep a copy of the document as it is now, unless the last one is of the
    /// same revision. The work is done on a worker.
    pub fn copy(&mut self, edit: &EditSession, path: Option<&Path>, stamp: Option<FileStamp>) {
        if self.copied == Some(edit.revision()) || self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        self.copied = Some(edit.revision());
        let round = held(&self.place).round;
        let (place, busy, failed) = (self.place.clone(), self.busy.clone(), self.failed.clone());
        // The session shares the document, so this copies no text.
        let edit = edit.clone();
        let note = format!(
            "{}\n{}\n",
            stamp.map_or_else(String::new, FileStamp::to_text),
            path.map_or_else(String::new, |p| p.to_string_lossy().into_owned())
        );
        let work = move || {
            let written = write_docx(edit.document()).and_then(|bytes| {
                let place = held(&place);
                if place.round == round {
                    write_bytes_atomic(note.as_bytes(), &place.file("txt"), None, true)?;
                    write_bytes_atomic(&bytes, &place.file("docx"), None, true)?;
                }
                Ok(())
            });
            failed.store(written.is_err(), Ordering::Release);
            busy.store(false, Ordering::Release);
        };
        if std::thread::Builder::new().spawn(work).is_err() {
            self.busy.store(false, Ordering::Release);
            self.copied = None;
        }
    }

    /// The work is saved, or not wanted.
    pub fn clear(&mut self) {
        self.copied = None;
        let mut place = held(&self.place);
        place.round = place.round.wrapping_add(1);
        place.remove();
    }

    /// The last copy could not be made.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    #[cfg(test)]
    fn wait(&self) {
        while self.busy.load(Ordering::Acquire) {
            std::thread::yield_now()
        }
    }
}

/// Unsaved work of a window that did not get to close.
pub struct Recovered {
    place: Place,
    /// The file the document was opened from, if it was opened from one.
    pub path: Option<PathBuf>,
    /// What that file held.
    pub(crate) stamp: Option<FileStamp>,
    pub when: SystemTime,
}
impl Recovered {
    pub(crate) fn read(&self) -> Option<Vec<u8>> {
        fs::read(self.place.file("docx")).ok()
    }
    pub(crate) fn discard(self) {
        self.place.remove()
    }
    /// Go on keeping the copy, for the window that shows it now.
    pub(crate) fn adopt(self) -> Recovery {
        Recovery::at(self.place)
    }
}

/// The unsaved work left in `folder`, the latest first. Work of a window that
/// is still open is not listed.
pub fn recovered(folder: &Path) -> Vec<Recovered> {
    let Ok(entries) = fs::read_dir(folder) else {
        return vec![];
    };
    let mut out = vec![];
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(id) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".docx"))
            .filter(|id| !id.starts_with('.'))
        else {
            continue;
        };
        let Some(lock) = lock(folder, id) else {
            continue;
        };
        let place = Place {
            folder: folder.to_owned(),
            id: id.to_owned(),
            _lock: lock,
            round: 0,
        };
        let note = fs::read_to_string(place.file("txt")).unwrap_or_default();
        let (stamp, name) = note.split_once('\n').unwrap_or_default();
        let name = name.trim_end_matches('\n');
        out.push(Recovered {
            path: (!name.is_empty()).then(|| PathBuf::from(name)),
            stamp: FileStamp::from_text(stamp),
            when: entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or_else(|_| SystemTime::now()),
            place,
        })
    }
    out.sort_by_key(|found| std::cmp::Reverse(found.when));
    out
}

/// How long ago something was, in words.
pub(crate) fn ago(when: SystemTime, arabic: bool) -> String {
    let minutes = when.elapsed().map_or(0, |d| d.as_secs() / 60);
    let (count, unit) = match minutes {
        0 => {
            return if arabic {
                "قبل لحظات"
            } else {
                "a moment ago"
            }
            .into()
        }
        1..=59 => (minutes, 0),
        60..=1439 => (minutes / 60, 1),
        _ => (minutes / 1440, 2),
    };
    if !arabic {
        let unit = ["minute", "hour", "day"][unit];
        let many = if count == 1 { "" } else { "s" };
        return format!("{count} {unit}{many} ago");
    }
    let [one, two, few, many] = [
        ["دقيقة", "دقيقتين", "دقائق", "دقيقة"],
        ["ساعة", "ساعتين", "ساعات", "ساعة"],
        ["يوم", "يومين", "أيام", "يومًا"],
    ][unit];
    match count {
        1 => format!("قبل {one}"),
        2 => format!("قبل {two}"),
        3..=10 => format!("قبل {count} {few}"),
        _ => format!("قبل {count} {many}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("nosos-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        path
    }
    fn typed(text: &str) -> EditSession {
        let mut edit = EditSession::new_blank(true);
        edit.insert_text(Default::default(), text, None, false)
            .unwrap();
        edit
    }

    #[test]
    fn work_is_found_only_when_its_window_is_gone() {
        let folder = folder("recovery");
        assert!(recovered(&folder).is_empty());
        let mut window = Recovery::start(&folder).unwrap();
        let stamp = FileStamp::of(b"original");
        let path = Path::new("/documents/تقرير.docx");
        window.copy(&typed("عمل لم يحفظ"), Some(path), Some(stamp));
        window.wait();
        assert!(!window.failed());
        // The window is open: the copy is its own.
        assert!(recovered(&folder).is_empty());
        // It ends without saving or discarding, as in a crash.
        drop(window);
        let mut found = recovered(&folder);
        assert_eq!(found.len(), 1);
        let found = found.remove(0);
        assert_eq!(found.path.as_deref(), Some(path));
        assert_eq!(found.stamp, Some(stamp));
        let bytes = found.read().unwrap();
        assert_eq!(
            EditSession::open(&bytes).unwrap().full_text(),
            "عمل لم يحفظ"
        );
        // While one window offers it, another does not.
        assert!(recovered(&folder).is_empty());
        // Taken over and then saved, it is gone.
        let mut window = found.adopt();
        window.clear();
        drop(window);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_copy_that_comes_after_the_save_is_not_kept() {
        let folder = folder("late");
        let mut window = Recovery::start(&folder).unwrap();
        // The worker waits for the place, which the save takes first.
        let place = window.place.clone();
        let guard = held(&place);
        let round = guard.round;
        drop(guard);
        window.copy(&typed("late"), None, None);
        window.clear();
        window.wait();
        assert_ne!(held(&place).round, round);
        assert!(!held(&place).file("docx").exists());
        drop((window, place));
        assert!(recovered(&folder).is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn times_are_told_in_words() {
        let at = |minutes: u64| SystemTime::now() - Duration::from_secs(minutes * 60 + 5);
        assert_eq!(ago(at(0), false), "a moment ago");
        assert_eq!(ago(at(1), false), "1 minute ago");
        assert_eq!(ago(at(125), false), "2 hours ago");
        assert_eq!(ago(at(2), true), "قبل دقيقتين");
        assert_eq!(ago(at(7), true), "قبل 7 دقائق");
        assert_eq!(ago(at(25), true), "قبل 25 دقيقة");
        assert_eq!(ago(at(3 * 1440), true), "قبل 3 أيام");
    }
}

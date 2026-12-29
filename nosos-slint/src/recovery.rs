// SPDX-License-Identifier: MPL-2.0
//! Copies of unsaved work, for getting it back after a crash.
//!
//! While a document has unsaved changes, a copy of it is kept in a folder of
//! the app, written by a worker. Saving, discarding or closing removes the
//! copy. One that is still there when its window is gone is from a window that
//! never got to close, and the next start offers it. Each window holds a lock
//! on its copy, which the system lets go of however the window ends. Where the
//! drive has no locks, the window writes to that file every second instead, and
//! who finds a copy looks for a moment whether somebody does.
use crate::download_mark::Mark;
use nosos_core::{
    edit::EditSession,
    plain::{plain_copy, Lost},
    store::{sweep_folder, temporary_writer, FileStamp},
    write::{write_bytes_atomic, write_docx, write_prepared},
};
use std::{
    fs::{self, File, TryLockError},
    io::{Seek, Write},
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc, Mutex, PoisonError,
    },
    time::{Duration, Instant, SystemTime},
};

/// Starts the note of a copy that is a new file.
const PLAIN: &str = "plain";

/// Why no recovery copy could be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// The document cannot be written as a Word file, for this reason.
    Document(&'static str),
    /// The recovery folder cannot be written.
    Folder,
}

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

/// What tells the others that a window is open, for as long as it lives.
enum Sign {
    /// The system lets go of it with the window.
    Lock { _file: File },
    /// The drive has no locks.
    Beat { _beat: Beat },
}

/// How often a window without a lock shows that it is there, and for how long
/// another one looks for that.
const BEAT: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 1000 });
const LOOK: Duration = Duration::from_millis(2500);
/// Without locks, what has not changed for this long is of no open window.
const FORGOTTEN: Duration = Duration::from_secs(24 * 60 * 60);

/// Writes something new to a file from time to time, until it is dropped.
struct Beat {
    _stop: mpsc::Sender<()>,
}
impl Beat {
    fn start(mut file: File) -> Self {
        let (stop, stopped) = mpsc::channel();
        // Always of the same length, so that nothing older shows at its end.
        let token = unique();
        let mut beat = move |count: u64| {
            let line = format!("{token:032x} {count:016x}\n");
            file.rewind()
                .and_then(|()| file.write_all(line.as_bytes()))
                .and_then(|()| file.sync_data())
        };
        // The first one is there before the window has anything to copy.
        if beat(0).is_err() {
            tracing::warn!("a window on a drive without locks cannot show that it is open");
        }
        let work = move || {
            for count in 1.. {
                match stopped.recv_timeout(BEAT) {
                    // One that fails is tried again the next time.
                    Err(RecvTimeoutError::Timeout) => drop(beat(count)),
                    _ => break,
                }
            }
        };
        // Nobody waits for it: the drive may have stopped answering.
        if std::thread::Builder::new().spawn(work).is_err() {
            tracing::warn!("no thread to show that a window is open");
        }
        Self { _stop: stop }
    }
}

/// Which of these files are being written to. Looks at all of them together,
/// and no longer than it takes to know. An empty one is of a Nosos that did not
/// do this yet.
fn beating(files: &[PathBuf]) -> Vec<bool> {
    let read = |file: &PathBuf| fs::read(file).unwrap_or_default();
    let first: Vec<_> = files.iter().map(read).collect();
    let mut open = vec![false; files.len()];
    let start = Instant::now();
    let unknown = |open: &[bool]| {
        first
            .iter()
            .zip(open)
            .any(|(f, open)| !open && !f.is_empty())
    };
    while unknown(&open) && start.elapsed() < LOOK {
        std::thread::sleep(BEAT.min(Duration::from_millis(50)));
        for ((file, first), open) in files.iter().zip(&first).zip(&mut open) {
            *open |= !first.is_empty() && read(file) != *first;
        }
    }
    open
}

/// A number that no other window has.
fn unique() -> u128 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let own = u64::from(std::process::id()) << 32;
    let count = u64::from(NEXT.fetch_add(1, Ordering::Relaxed));
    (u128::from(now) << 64) | u128::from(own | count)
}

/// Where one window keeps its copy.
struct Place {
    folder: PathBuf,
    id: String,
    _sign: Sign,
}
impl Place {
    fn new(folder: &Path, id: &str, lock: Lock) -> Self {
        Self {
            folder: folder.to_owned(),
            id: id.to_owned(),
            _sign: match lock {
                Lock::Held(file) => Sign::Lock { _file: file },
                Lock::Unsupported(file) => Sign::Beat {
                    _beat: Beat::start(file),
                },
            },
        }
    }
    fn file(&self, extension: &str) -> PathBuf {
        self.folder.join(format!("{}.{extension}", self.id))
    }
    fn remove(&self) {
        let _ = fs::remove_file(self.file("docx"));
        let _ = fs::remove_file(self.file("txt"));
    }
    /// Say that a copy which comes later is of work that was saved or
    /// discarded, and is not to be offered.
    fn disown(&self) {
        if fs::write(self.file(DONE), "").is_err() {
            tracing::warn!("a late recovery copy could not be marked as unwanted");
        }
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        // A copy that was not removed on purpose stays to be found.
        if !self.file("docx").exists() {
            let _ = fs::remove_file(self.file(DONE));
            let _ = fs::remove_file(self.file("lock"));
        }
    }
}
/// The ending of the file that says so.
const DONE: &str = "done";

/// The recovery copy of one window.
pub(crate) struct Recovery {
    place: Arc<Place>,
    /// Goes up when the copy is removed, so that a worker which started
    /// before takes away what it wrote. Nothing waits on a worker while the
    /// window is open: it never stops for a copy being written. Only the
    /// end of the window waits, so that the end of the app does not stop a
    /// worker before it takes away a copy of saved or discarded work.
    round: Arc<AtomicU32>,
    busy: Arc<AtomicBool>,
    failed: Arc<Mutex<Option<Failure>>>,
    /// The revision of the last copy.
    copied: Option<(u64, u64)>,
    /// The copy was removed, and no copy was started since.
    cleared: bool,
    /// `finish` already settled this window, so `Drop` does not wait again.
    finished: bool,
    #[cfg(test)]
    pause_after_idle: Option<std::sync::mpsc::SyncSender<()>>,
}

/// How long the end of a window waits for a copy being written: one that
/// takes longer is on a drive that has stopped answering.
pub(crate) const LAST_COPY: Duration = Duration::from_secs(10);
/// How long it waits when nobody wants that copy.
const SOON: Duration = Duration::from_millis(300);

/// The file of a window that nobody else holds.
enum Lock {
    Held(File),
    /// Some file systems have no locks. Whether a window is open there only
    /// shows in what it writes.
    Unsupported(File),
}

fn lock(folder: &Path, id: &str) -> Option<Lock> {
    let file = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join(format!("{id}.lock")))
        .ok()?;
    match try_lock(&file, folder) {
        Ok(()) => Some(Lock::Held(file)),
        Err(TryLockError::Error(_)) => Some(Lock::Unsupported(file)),
        Err(TryLockError::WouldBlock) => None,
    }
}

#[cfg(not(test))]
fn try_lock(file: &File, _: &Path) -> Result<(), TryLockError> {
    file.try_lock()
}
/// In a test the name of a folder can say that its drive has no locks.
#[cfg(test)]
fn try_lock(file: &File, folder: &Path) -> Result<(), TryLockError> {
    if folder.to_string_lossy().contains("no-locks") {
        return Err(TryLockError::Error(std::io::ErrorKind::Unsupported.into()));
    }
    file.try_lock()
}

impl Recovery {
    pub fn start(folder: &Path) -> Option<Self> {
        fs::create_dir_all(folder).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
        }
        let id = format!("{:x}", unique());
        let lock = lock(folder, &id)?;
        if matches!(lock, Lock::Unsupported(_)) {
            tracing::info!("the drive of the recovery copies has no file locks");
        }
        Some(Self::at(Place::new(folder, &id, lock)))
    }

    fn at(place: Place) -> Self {
        Self {
            place: Arc::new(place),
            round: Arc::default(),
            busy: Arc::default(),
            failed: Arc::default(),
            copied: None,
            cleared: false,
            finished: false,
            #[cfg(test)]
            pause_after_idle: None,
        }
    }

    /// A copy with no header or footer open.
    #[cfg(test)]
    pub fn copy(&mut self, edit: &EditSession, path: Option<&Path>, stamp: Option<FileStamp>) {
        self.copy_with(edit, 0, path, stamp, &Mark::default())
    }

    /// Keep a copy of the document as it is now, unless the last one is of the
    /// same state. The work is done on a worker. `part` tells the states of an
    /// open header or footer from each other; it is 0 when none is open. The
    /// copy has the download `mark` of the document.
    pub fn copy_with(
        &mut self,
        edit: &EditSession,
        part: u64,
        path: Option<&Path>,
        stamp: Option<FileStamp>,
        mark: &Mark,
    ) {
        if std::mem::replace(&mut self.finished, false) {
            // The window goes on after all, and wants its copies again.
            let _ = fs::remove_file(self.place.file(DONE));
        }
        // A copy that failed is tried again, though nothing changed: the
        // folder may take it now.
        let done = self.copied == Some((edit.revision(), part)) && self.failed().is_none();
        if done || self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        self.copied = Some((edit.revision(), part));
        self.cleared = false;
        let round = self.round.load(Ordering::Acquire);
        let (place, rounds, busy, failed) = (
            self.place.clone(),
            self.round.clone(),
            self.busy.clone(),
            self.failed.clone(),
        );
        let doc = edit.document().clone();
        let download = mark.clone();
        let stamp = stamp.map_or_else(String::new, FileStamp::to_text);
        let odt = path.map_or_else(
            || doc.odt_origin.is_some(),
            |p| {
                let ext = p.extension().unwrap_or_default();
                ["odt", "fodt", "ott"]
                    .iter()
                    .any(|own| ext.eq_ignore_ascii_case(own))
            },
        );
        let path = path.map_or_else(String::new, |p| p.to_string_lossy().into_owned());
        #[cfg(test)]
        let pause_after_idle = self.pause_after_idle.take();
        let work = move || {
            let current = || rounds.load(Ordering::Acquire) == round;
            // A copy never depends on the file taking the changes: when it does
            // not, what is on screen is written as a new file, and the note
            // has what that one lacks in the place of the stamp.
            let written = catch_unwind(AssertUnwindSafe(|| {
                if odt {
                    nosos_core::write::write_odt(&doc)
                } else {
                    write_docx(&doc)
                }
            }))
            .unwrap_or(Err("the document cannot be written"));
            let written = written.map(|bytes| (bytes, stamp)).or_else(|reason| {
                let copy = plain_copy(&doc).map_err(|_| reason)?;
                let mut mark = PLAIN.to_owned();
                for lost in copy.lost {
                    mark.push(' ');
                    mark.push_str(lost.name())
                }
                Ok((copy.bytes, mark))
            });
            let failure = match written {
                Err(reason) => Some(Failure::Document(reason)),
                Ok(_) if !current() => None,
                Ok((bytes, mark)) => {
                    let note = format!("{mark}\n{path}\n");
                    let copy = place.file("docx");
                    // Marked before it has its name, so that a copy which is
                    // found is never without its mark.
                    let written =
                        write_bytes_atomic(note.as_bytes(), &place.file("txt"), None, true)
                            .and_then(|()| {
                                write_prepared(&bytes, &copy, None, true, |file| {
                                    download.settle(file, &bytes)
                                })
                            });
                    // And without the mark of the copy that it replaced.
                    if written.is_ok() {
                        download.settle(&copy, &bytes);
                    }
                    // The work was saved or discarded while this was written.
                    // The copy goes, as the save took it away before it came.
                    if !current() {
                        place.remove()
                    }
                    written.err().map(|_| Failure::Folder)
                }
            };
            *failed.lock().unwrap_or_else(PoisonError::into_inner) = failure;
            // An idle worker must not keep a closed window's recovery file locked.
            drop(place);
            busy.store(false, Ordering::Release);
            #[cfg(test)]
            if let Some(done) = pause_after_idle {
                let _ = done.send(());
            }
        };
        if std::thread::Builder::new().spawn(work).is_err() {
            self.busy.store(false, Ordering::Release);
            self.copied = None;
        }
    }

    /// The session of the computer ends: keep a copy of the document as it is
    /// now, and return when it is written, or when `left` is over. Whether it
    /// is written.
    pub fn copy_now(
        &mut self,
        edit: &EditSession,
        part: u64,
        path: Option<&Path>,
        stamp: Option<FileStamp>,
        mark: &Mark,
        left: Duration,
    ) -> bool {
        let start = Instant::now();
        // The copy being written may be of an older state.
        if !self.settle(left) {
            return false;
        }
        self.copy_with(edit, part, path, stamp, mark);
        self.settle(left.saturating_sub(start.elapsed()))
            && self.failed().is_none()
            && self.copied == Some((edit.revision(), part))
    }

    /// The work is saved, or not wanted.
    pub fn clear(&mut self) {
        self.copied = None;
        self.cleared = true;
        self.round.fetch_add(1, Ordering::AcqRel);
        self.place.remove();
    }

    /// A copy may be there, or on its way.
    pub fn kept(&self) -> bool {
        self.copied.is_some()
    }

    /// The last copy that was asked for is there.
    pub fn is_whole(&self) -> bool {
        self.copied.is_some() && !self.busy.load(Ordering::Acquire) && self.failed().is_none()
    }

    /// Why the last copy could not be made.
    pub fn failed(&self) -> Option<Failure> {
        *self.failed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wait for a copy being written, for at most `limit`. Whether no copy
    /// is being written now.
    fn settle(&self, limit: Duration) -> bool {
        let start = Instant::now();
        while self.busy.load(Ordering::Acquire) {
            if start.elapsed() >= limit {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5))
        }
        true
    }

    /// The window is closed: a copy being written ends first, and one of
    /// work that was saved or discarded does not stay to be offered.
    pub fn finish(&mut self) {
        self.finish_in(LAST_COPY)
    }

    /// The same, with no more than `limit` for the wait.
    pub fn finish_in(&mut self, limit: Duration) {
        if std::mem::replace(&mut self.finished, true) {
            return;
        }
        if !self.cleared {
            // Work that is nowhere else is worth the wait.
            if !self.settle(limit) {
                tracing::warn!("the window ended while its last copy was being written");
            }
            return;
        }
        if self.settle(limit.min(SOON)) {
            self.place.remove();
            return;
        }
        // Nobody wants that copy, so nobody waits for a slow drive. If the app
        // ends before the worker can take it away, the next start does.
        tracing::info!("the window ended before a copy that nobody wants was written");
        let place = self.place.clone();
        let (done, told) = mpsc::channel();
        let mark = move || {
            place.disown();
            place.remove();
            drop(place);
            let _ = done.send(());
        };
        if std::thread::Builder::new().spawn(mark).is_ok() {
            let _ = told.recv_timeout(SOON);
        }
    }

    #[cfg(test)]
    fn wait(&self) {
        self.settle(Duration::MAX);
    }
}
impl Drop for Recovery {
    fn drop(&mut self) {
        self.finish()
    }
}

/// Unsaved work of a window that did not get to close.
pub struct Recovered {
    place: Place,
    /// The file the document was opened from, if it was opened from one.
    pub path: Option<PathBuf>,
    /// What that file held.
    pub(crate) stamp: Option<FileStamp>,
    /// What the copy lacks, when the file could not take the changes.
    pub(crate) lost: Option<Vec<Lost>>,
    pub when: SystemTime,
}
impl Recovered {
    /// The folder of the file, in words: files in two folders can have the
    /// same name.
    pub(crate) fn folder(&self, arabic: bool) -> Option<String> {
        let folder = self.path.as_deref()?.parent()?;
        // What could turn the text around it is left out.
        let turns = |c: char| {
            c.is_control()
                || matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        };
        let folder: String = folder
            .to_string_lossy()
            .chars()
            .filter(|c| !turns(*c))
            .collect();
        let word = if arabic { "المجلد" } else { "Folder" };
        (!folder.is_empty()).then(|| format!("{word}: \u{2068}{folder}\u{2069}"))
    }
    pub(crate) fn read(&self) -> Option<Vec<u8>> {
        fs::read(self.place.file("docx")).ok()
    }
    /// The download mark of the document. A copy of an older Nosos has none,
    /// so the file the document was opened from is asked too.
    pub(crate) fn mark(&self) -> Mark {
        let mark = Mark::of(&self.place.file("docx"));
        match &self.path {
            Some(path) if mark == Mark::default() => Mark::of(path),
            _ => mark,
        }
    }
    pub(crate) fn discard(self) {
        self.place.remove()
    }
    /// Go on keeping the copy, for the window that shows it now.
    pub(crate) fn adopt(self) -> Recovery {
        Recovery::at(self.place)
    }
}

/// Remove what windows that are gone left in `folder` besides their copies:
/// notes and locks without a copy, copies of work that was saved or discarded,
/// and files that were being written.
fn sweep(folder: &Path) {
    sweep_folder(folder, temporary_writer);
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(id) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.rsplit_once('.'))
            .filter(|(id, ending)| !id.starts_with('.') && matches!(*ending, "lock" | "txt" | DONE))
            .map(|(id, _)| id)
        else {
            continue;
        };
        // Gone together with another file of the same window.
        if !path.exists() {
            continue;
        }
        let file = |ending: &str| folder.join(format!("{id}.{ending}"));
        let unwanted = file(DONE).exists();
        if file("docx").exists() && !unwanted {
            continue;
        }
        // A window that is open holds its lock.
        let Some(lock) = lock(folder, id) else {
            continue;
        };
        if matches!(lock, Lock::Unsupported(_)) {
            // Without locks only time tells. A copy that nobody wants can go.
            if unwanted {
                let _ = fs::remove_file(file("docx"));
                let _ = fs::remove_file(file("txt"));
            }
            let quiet = |file: &Path| {
                let changed = fs::metadata(file).and_then(|m| m.modified());
                changed.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > FORGOTTEN))
            };
            let endings = ["txt", DONE, "lock"].map(file);
            if endings.iter().all(|file| !file.exists() || quiet(file)) {
                for file in endings {
                    let _ = fs::remove_file(file);
                }
            }
            continue;
        }
        let place = Place::new(folder, id, lock);
        place.remove();
        // Dropping it takes the lock away, as there is no copy.
    }
}

/// The unsaved work left in `folder`, the latest first. Work of a window that
/// is still open is not listed.
pub fn recovered(folder: &Path) -> Vec<Recovered> {
    sweep(folder);
    let Ok(entries) = fs::read_dir(folder) else {
        return vec![];
    };
    let mut free = vec![];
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
        if folder.join(format!("{id}.{DONE}")).exists() {
            continue;
        }
        if let Some(lock) = lock(folder, id) {
            free.push((id.to_owned(), entry, lock));
        }
    }
    let unsure: Vec<PathBuf> = free
        .iter()
        .filter(|(.., lock)| matches!(lock, Lock::Unsupported(_)))
        .map(|(id, ..)| folder.join(format!("{id}.lock")))
        .collect();
    let mut open = beating(&unsure).into_iter();
    if !unsure.is_empty() {
        tracing::debug!(
            copies = unsure.len(),
            "looked for open windows without locks"
        );
    }
    let mut out = vec![];
    for (id, entry, lock) in free {
        if matches!(lock, Lock::Unsupported(_)) && open.next() == Some(true) {
            continue;
        }
        let place = Place::new(folder, &id, lock);
        let note = fs::read_to_string(place.file("txt")).unwrap_or_default();
        let (stamp, name) = note.split_once('\n').unwrap_or_default();
        let name = name.trim_end_matches('\n');
        out.push(Recovered {
            path: (!name.is_empty()).then(|| PathBuf::from(name)),
            stamp: FileStamp::from_text(stamp),
            lost: stamp
                .strip_prefix(PLAIN)
                .map(|names| names.split(' ').filter_map(Lost::from_name).collect()),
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
    let forms = [
        crate::plural::ArabicForms {
            zero: "قبل لحظات",
            one: "قبل دقيقة",
            two: "قبل دقيقتين",
            few: "قبل {n} دقائق",
            many: "قبل {n} دقيقة",
            other: "قبل {n} دقيقة",
        },
        crate::plural::ArabicForms {
            zero: "قبل لحظات",
            one: "قبل ساعة",
            two: "قبل ساعتين",
            few: "قبل {n} ساعات",
            many: "قبل {n} ساعة",
            other: "قبل {n} ساعة",
        },
        crate::plural::ArabicForms {
            zero: "قبل لحظات",
            one: "قبل يوم",
            two: "قبل يومين",
            few: "قبل {n} أيام",
            many: "قبل {n} يومًا",
            other: "قبل {n} يوم",
        },
    ][unit];
    forms.format(count)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// The copies found once a window is closed. On macOS and Linux a process
    /// that another test starts at the same moment shares this one's locks
    /// until it runs its own program, so a copy may need a second look.
    fn after_close(folder: &Path, expected: usize) -> Vec<Recovered> {
        let start = std::time::Instant::now();
        loop {
            let found = recovered(folder);
            if found.len() >= expected || start.elapsed() > Duration::from_secs(5) {
                return found;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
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
        assert_eq!(window.failed(), None);
        // The window is open: the copy is its own.
        assert!(recovered(&folder).is_empty());
        // It ends without saving or discarding, as in a crash.
        drop(window);
        let mut found = after_close(&folder, 1);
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

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn recovered_work_from_a_downloaded_file_is_marked() {
        use crate::download_mark::tests::put;
        let folder = folder("recovery-mark");
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("report.docm");
        fs::write(&path, "text").unwrap();
        put(&path);
        let mark = Mark::of(&path);
        let copies = folder.join("copies");
        let mut window = Recovery::start(&copies).unwrap();
        window.copy_with(&typed("work"), 0, Some(&path), None, &mark);
        window.wait();
        assert_eq!(window.failed(), None);
        drop(window);
        fs::remove_file(&path).unwrap();
        let found = after_close(&copies, 1).remove(0);
        assert!(found.mark() == mark);
        found.discard();
        // A copy without one, as an older Nosos left it.
        let mut window = Recovery::start(&copies).unwrap();
        window.copy(&typed("work"), Some(&path), None);
        window.wait();
        drop(window);
        let found = after_close(&copies, 1).remove(0);
        assert!(found.mark() == Mark::default());
        fs::write(&path, "text").unwrap();
        put(&path);
        assert!(found.mark() == mark);
        found.discard();
        fs::remove_dir_all(folder).unwrap();
    }

    /// The safety net: the file refuses the changes, and the text comes back.
    #[test]
    fn work_the_file_refuses_is_recovered_too() {
        let folder = folder("refused");
        let bytes = write_docx(typed("first words").document()).unwrap();
        let mut doc = EditSession::open(&bytes).unwrap().document().clone();
        // An end of a section that the file does not know of.
        doc.sections = vec![(1, Default::default())];
        let mut edit = EditSession::from_document(doc);
        edit.insert_text(Default::default(), "عمل جديد ", None, false)
            .unwrap();
        assert!(write_docx(edit.document()).is_err());
        let mut window = Recovery::start(&folder).unwrap();
        let path = Path::new("/documents/report.docx");
        window.copy(&edit, Some(path), Some(FileStamp::of(&bytes)));
        window.wait();
        assert_eq!(window.failed(), None);
        drop(window);
        let found = after_close(&folder, 1).remove(0);
        assert_eq!(found.path.as_deref(), Some(path));
        // It is not that file: a save asks for a name.
        assert_eq!(found.stamp, None);
        assert_eq!(found.lost, Some(vec![Lost::Styles]));
        let copy = EditSession::open(&found.read().unwrap()).unwrap();
        assert_eq!(copy.full_text(), "عمل جديد first words");
        found.discard();
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_end_of_the_session_waits_for_the_newest_copy_but_not_for_ever() {
        let folder = folder("session");
        let mut window = Recovery::start(&folder).unwrap();
        // A copy of an older state is being written.
        let mut edit = typed("first ");
        window.copy(&edit, None, None);
        edit.insert_text(Default::default(), "newest ", None, false)
            .unwrap();
        let own = Mark::default();
        assert!(window.copy_now(&edit, 0, None, None, &own, Duration::from_secs(60)));
        // Nothing waits here: the file is there already.
        let bytes = fs::read(window.place.file("docx")).unwrap();
        let copy = EditSession::open(&bytes).unwrap();
        assert_eq!(copy.full_text(), "newest first ");
        // The same state again is there already.
        assert!(window.copy_now(&edit, 0, None, None, &own, Duration::ZERO));
        // A drive that does not answer holds nothing up.
        window.busy.store(true, Ordering::Release);
        let start = Instant::now();
        assert!(!window.copy_now(&edit, 0, None, None, &own, Duration::from_millis(20)));
        assert!(start.elapsed() < Duration::from_secs(30));
        window.busy.store(false, Ordering::Release);
        window.clear();
        drop(window);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_copy_that_comes_after_the_save_is_not_kept() {
        let folder = folder("late");
        let mut window = Recovery::start(&folder).unwrap();
        for _ in 0..20 {
            // The save comes while the worker writes. It does not wait for
            // the worker, and the copy does not outlive it.
            window.copy(&typed("late"), None, None);
            window.clear();
            window.wait();
            assert!(!window.place.file("docx").exists());
            assert!(!window.kept());
        }
        drop(window);
        assert!(recovered(&folder).is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn closing_a_window_keeps_only_undiscarded_work() {
        let folder = folder("closing");
        let long = "كلمات لم تحفظ بعد. ".repeat(3_000);
        for discarded in [true, false] {
            let mut window = Recovery::start(&folder).unwrap();
            // Hold the worker at the idle signal until after the scan. A
            // worker still holding the lock would hide the unsaved copy.
            let (done, resume) = std::sync::mpsc::sync_channel(0);
            window.pause_after_idle = Some(done);
            window.copy(&typed(&long), None, None);
            let (busy, failed) = (window.busy.clone(), window.failed.clone());
            if discarded {
                // Discarded or saved, and the window closes at once.
                window.clear();
            }
            drop(window);
            // Nobody waits long for what nobody wants.
            assert!(discarded || !busy.load(Ordering::Acquire));
            assert_eq!(*failed.lock().unwrap(), None);
            // The worker is still held here, so a lock it kept would keep
            // the copy hidden for good.
            let found = after_close(&folder, usize::from(!discarded));
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
            // Work that was neither saved nor discarded stays, whole.
            assert_eq!(found.len(), usize::from(!discarded), "{discarded}");
            for found in found {
                let bytes = found.read().unwrap();
                assert_eq!(EditSession::open(&bytes).unwrap().full_text(), long);
                found.discard();
            }
        }
        assert!(recovered(&folder).is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    /// The files of a folder, without their numbers.
    fn endings(folder: &Path) -> Vec<String> {
        let files = fs::read_dir(folder).unwrap();
        let mut endings: Vec<_> = files
            .map(|file| file.unwrap().file_name().to_string_lossy().into_owned())
            .map(|name| name.rsplit_once('.').unwrap().1.to_owned())
            .collect();
        endings.sort();
        endings
    }

    /// The files left once what still runs in the background has ended.
    fn settled(folder: &Path, expected: &[&str]) {
        let start = Instant::now();
        while endings(folder) != expected {
            let late = start.elapsed() > Duration::from_secs(5);
            assert!(!late, "{:?} and not {expected:?}", endings(folder));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The drive is stuck while the window closes. The work was saved, so the
    /// window goes at once, and the copy that comes later is never offered.
    #[test]
    fn a_window_whose_work_is_saved_does_not_wait_for_a_slow_drive() {
        for name in ["slow", "slow-no-locks"] {
            let folder = folder(name);
            let mut window = Recovery::start(&folder).unwrap();
            window.busy.store(true, Ordering::Release);
            // What a worker holds that does not get on.
            let worker = window.place.clone();
            window.clear();
            let start = Instant::now();
            drop(window);
            assert!(start.elapsed() < Duration::from_secs(5), "{name}");
            settled(&folder, &["done", "lock"]);
            // It gets on after all, and the app ends before it can tidy up.
            fs::write(worker.file("docx"), "late").unwrap();
            fs::write(worker.file("txt"), "\n\n").unwrap();
            drop(worker);
            assert_eq!(endings(&folder), ["docx", "done", "lock", "txt"]);
            // Without locks the small files go a day later.
            let left: &[&str] = match name {
                "slow" => &[],
                _ => &["done", "lock"],
            };
            let start = Instant::now();
            while endings(&folder) != left && start.elapsed() < Duration::from_secs(5) {
                assert!(recovered(&folder).is_empty(), "{name}");
                std::thread::sleep(Duration::from_millis(10));
            }
            settled(&folder, left);
            fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn a_window_that_is_open_keeps_its_copy_on_a_drive_without_locks() {
        let folder = folder("open-no-locks");
        let mut window = Recovery::start(&folder).unwrap();
        assert!(matches!(window.place._sign, Sign::Beat { .. }));
        // Nothing of it is swept away before it has a copy.
        assert!(recovered(&folder).is_empty());
        assert_eq!(endings(&folder), ["lock"]);
        window.copy(&typed("عمل لم يحفظ"), None, None);
        window.wait();
        assert!(recovered(&folder).is_empty());
        // It ends without saving or discarding, as in a crash.
        drop(window);
        let found = after_close(&folder, 1).remove(0);
        let bytes = found.read().unwrap();
        assert_eq!(
            EditSession::open(&bytes).unwrap().full_text(),
            "عمل لم يحفظ"
        );
        // While one window offers it, another does not.
        assert!(recovered(&folder).is_empty());
        // Taken over it is of an open window again.
        let mut window = found.adopt();
        assert!(recovered(&folder).is_empty());
        window.clear();
        drop(window);
        settled(&folder, &[]);
        // A copy that an older Nosos left there is offered as before.
        fs::write(folder.join("a1.docx"), "old").unwrap();
        fs::write(folder.join("a1.lock"), "").unwrap();
        let found = recovered(&folder).remove(0);
        assert_eq!(found.read().unwrap(), b"old");
        found.discard();
        settled(&folder, &[]);
        fs::remove_dir_all(folder).unwrap();
    }

    /// Without locks, small files that nobody has written to for a day go.
    #[test]
    fn old_files_are_swept_from_a_drive_without_locks() {
        let folder = folder("sweep-no-locks");
        fs::create_dir_all(&folder).unwrap();
        for name in ["a1.lock", "a1.txt", "b2.lock", "c3.txt"] {
            fs::write(folder.join(name), "x").unwrap();
        }
        let old = SystemTime::now() - FORGOTTEN - Duration::from_secs(60);
        for name in ["a1.lock", "a1.txt"] {
            let file = File::options().write(true).open(folder.join(name)).unwrap();
            file.set_modified(old).unwrap();
        }
        assert!(recovered(&folder).is_empty());
        for (name, left) in [("a1.lock", false), ("a1.txt", false), ("b2.lock", true)] {
            assert_eq!(folder.join(name).exists(), left, "{name}");
        }
        assert!(folder.join("c3.txt").exists());
        fs::remove_dir_all(folder).unwrap();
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
    fn what_windows_that_are_gone_left_is_swept_away() {
        let folder = folder("sweep");
        fs::create_dir_all(&folder).unwrap();
        let dead = gone();
        let own = std::process::id();
        let stray = [
            "a1.txt".to_owned(),
            "a1.lock".to_owned(),
            "b2.txt".to_owned(),
            format!(".c3.docx.tmp.{dead}.0"),
            format!(".c3.txt.tmp.{dead}.4"),
        ];
        for name in &stray {
            fs::write(folder.join(name), "x").unwrap();
        }
        // A save of this process that is under way, and a window that is open.
        let busy = format!(".d4.docx.tmp.{own}.0");
        fs::write(folder.join(&busy), "x").unwrap();
        let mut open = Recovery::start(&folder).unwrap();
        open.copy(&typed("open"), None, None);
        open.wait();
        // Work of a window that ended is kept to be offered.
        let mut ended = Recovery::start(&folder).unwrap();
        ended.copy(&typed("ended"), None, None);
        ended.wait();
        drop(ended);
        let found = recovered(&folder);
        assert_eq!(found.len(), 1);
        let names: Vec<String> = fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        for name in &stray {
            assert!(!names.contains(name), "{name} was left in {names:?}");
        }
        assert!(names.contains(&busy));
        for extension in ["docx", "txt", "lock"] {
            assert!(open.place.file(extension).exists());
        }
        assert_eq!(names.len(), 1 + 3 + 3, "{names:?}");
        drop((found, open));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_copy_that_cannot_be_made_says_why() {
        let folder = folder("why");
        let mut window = Recovery::start(&folder).unwrap();
        // The document cannot be written as a Word file.
        let mut doc = typed("cut short").document().clone();
        doc.truncated = true;
        window.copy(&EditSession::from_document(doc), None, None);
        window.wait();
        assert!(matches!(window.failed(), Some(Failure::Document(_))));
        // The folder cannot be written: it is a file now.
        let lock = window.place.file("lock");
        let moved = folder.with_extension("moved");
        let _ = fs::remove_dir_all(&moved);
        let blocked = fs::rename(&folder, &moved).is_ok() && fs::write(&folder, "x").is_ok();
        if blocked {
            window.copy(&typed("text"), None, None);
            window.wait();
            assert_eq!(window.failed(), Some(Failure::Folder));
            fs::remove_file(&folder).unwrap();
            fs::rename(&moved, &folder).unwrap();
        }
        // The same work is copied again once it can be, and that clears the
        // failure.
        window.copy(&typed("text"), None, None);
        window.wait();
        assert_eq!(window.failed(), None);
        assert!(lock.exists());
        drop(window);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_folder_tells_files_with_one_name_apart() {
        let kept = folder("where");
        let of = |path: Option<&Path>| {
            let mut window = Recovery::start(&kept).unwrap();
            window.copy(&typed("text"), path, None);
            window.wait();
            drop(window);
            let found = after_close(&kept, 1).remove(0);
            let told = [found.folder(false), found.folder(true)];
            found.discard();
            told
        };
        let [here, there] = ["one", "two\u{202e}"].map(|name| {
            let path = std::env::temp_dir().join(name).join("a.docx");
            of(Some(&path))
        });
        assert_ne!(here, there);
        assert!(here[0].as_deref().unwrap().starts_with("Folder: "));
        assert!(here[1].as_deref().unwrap().starts_with("المجلد: "));
        assert!(!there[0].as_deref().unwrap().contains('\u{202e}'));
        // A new document has none, nor has a name alone.
        assert_eq!(of(None), [None, None]);
        assert_eq!(of(Some(Path::new("a.docx"))), [None, None]);
        fs::remove_dir_all(kept).unwrap();
    }

    #[test]
    fn times_are_told_in_words() {
        let at = |minutes: u64| SystemTime::now() - Duration::from_secs(minutes * 60 + 5);
        assert_eq!(ago(at(0), false), "a moment ago");
        assert_eq!(ago(at(1), false), "1 minute ago");
        assert_eq!(ago(at(125), false), "2 hours ago");
        assert_eq!(ago(at(0), true), "قبل لحظات");
        assert_eq!(ago(at(1), true), "قبل دقيقة");
        assert_eq!(ago(at(2), true), "قبل دقيقتين");
        assert_eq!(ago(at(3), true), "قبل 3 دقائق");
        assert_eq!(ago(at(7), true), "قبل 7 دقائق");
        assert_eq!(ago(at(11), true), "قبل 11 دقيقة");
        assert_eq!(ago(at(25), true), "قبل 25 دقيقة");
        assert_eq!(ago(at(1440), true), "قبل يوم");
        assert_eq!(ago(at(2 * 1440), true), "قبل يومين");
        assert_eq!(ago(at(3 * 1440), true), "قبل 3 أيام");
        assert_eq!(ago(at(11 * 1440), true), "قبل 11 يومًا");
        assert_eq!(ago(at(100 * 1440), true), "قبل 100 يوم");
        assert_eq!(ago(at(101 * 1440), true), "قبل 101 يوم");
        assert_eq!(ago(at(105 * 1440), true), "قبل 105 أيام");
        assert_eq!(ago(at(111 * 1440), true), "قبل 111 يومًا");
        // Counts 3, 11, 100 keep matching numeric values in both languages.
        for days in [3u64, 11, 100] {
            let n = days.to_string();
            assert!(ago(at(days * 1440), false).contains(&n));
            assert!(ago(at(days * 1440), true).contains(&n));
        }
    }
}

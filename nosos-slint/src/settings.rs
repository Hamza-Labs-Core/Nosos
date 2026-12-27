// SPDX-License-Identifier: MPL-2.0
//! What the user chose, kept between starts.
use nosos_core::{
    write::{replace_file, write_bytes_atomic},
    Color, Result,
};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The file the author name is kept in.
const AUTHOR: &str = "author.txt";
/// The file the choice of the page is kept in: the number of the shade, less
/// than zero while the page is white.
const PAGE: &str = "page-view";
/// The longest author name kept, in characters.
const LONGEST: usize = 255;
/// The author name could not be kept.
pub(crate) const AUTHOR_NOT_KEPT: &str = "the author name cannot be kept";
/// The window is asked to close while a new author name is typed.
pub(crate) const AUTHOR_WAITS: &str = "the author name is not saved yet";

/// The folder the app keeps the user's choices in, for this user only.
pub fn settings_folder() -> Option<PathBuf> {
    Some(crate::recovery_folder()?.parent()?.to_owned())
}

fn read_page_view(file: &Path) -> Option<i32> {
    let choice: i32 = fs::read_to_string(file).ok()?.trim().parse().ok()?;
    maktab_kit::paper::theme(choice.checked_abs()?).map(|_| choice)
}

/// The page the user chose. `None` when they never did.
pub(crate) fn page_view(folder: &Path) -> Option<i32> {
    read_page_view(&folder.join(PAGE))
}

pub(crate) fn set_page_view(folder: &Path, choice: i32) -> Result<()> {
    const NOT_KEPT: &str = "the page view cannot be kept";
    fs::create_dir_all(folder).map_err(|_| NOT_KEPT)?;
    write_bytes_atomic(
        choice.to_string().as_bytes(),
        &folder.join(PAGE),
        None,
        true,
    )
    .map_err(|_| NOT_KEPT)
}

/// Up to 0.1.31 the choice of the page was kept in the folder for settings of
/// the system, outside that of the app. Bring it into `folder`, once, so that
/// "Delete my data" removes it too. Where that fails it stays, and still counts:
/// the shared settings take it over from either place, `folder` first.
pub fn move_page_view(folder: &Path) {
    let var = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let old = if cfg!(windows) {
        var("APPDATA")
    } else {
        var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))
    };
    if let Some(old) = old {
        move_page_view_from(&old, folder);
    }
}

fn move_page_view_from(settings: &Path, folder: &Path) {
    let suite = settings.join("Maktab");
    let app = suite.join("Nosos");
    let file = app.join(PAGE);
    if !file.is_file() {
        return;
    }
    // What was chosen since counts.
    if page_view(folder).is_none() {
        if let Some(choice) = read_page_view(&file) {
            if set_page_view(folder, choice).is_err() {
                return;
            }
        }
    }
    let _ = fs::remove_file(&file);
    // Each goes only when nothing else is in it.
    if fs::remove_dir(&app).is_ok() {
        let _ = fs::remove_dir(&suite);
    }
}

/// The name tracked changes made here are recorded under, as the user
/// chose it. Blank when the user chose none: nothing is taken from the
/// computer without being asked.
pub fn author(folder: &Path) -> String {
    let name = fs::read_to_string(folder.join(AUTHOR)).unwrap_or_default();
    name.trim().chars().take(LONGEST).collect()
}

/// Keep `name` as the author name, and record changes made from now on
/// under it. A blank name records them as Word does without one.
pub(crate) fn set_author(folder: &Path, name: &str) -> Result<String> {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let name: String = name.trim().chars().take(LONGEST).collect();
    fs::create_dir_all(folder).map_err(|_| AUTHOR_NOT_KEPT)?;
    write_bytes_atomic(name.as_bytes(), &folder.join(AUTHOR), None, true)
        .map_err(|_| AUTHOR_NOT_KEPT)?;
    nosos_core::edit::set_author(&name);
    Ok(name)
}

/// The file of the words the user added to the dictionary, one on each line.
const WORDS: &str = "words.txt";
/// The file a window holds while it changes them.
const WORDS_LOCK: &str = "words.lock";
/// The file that is there when spelling is not checked.
const SPELLING_OFF: &str = "spelling-off.txt";
/// The most words kept, and the longest file that is read.
const MOST_WORDS: usize = 50_000;
const LONGEST_WORDS: u64 = 4 * 1024 * 1024;
/// A word could not be added to the user's dictionary, or taken out.
pub(crate) const WORDS_NOT_KEPT: &str = "the dictionary cannot be kept";
/// Words are not in the dictionary because it is full.
pub(crate) const WORDS_FULL: &str = "the dictionary is full";
/// Another window or program holds the dictionary now. Later it can be kept.
pub(crate) const WORDS_IN_USE: &str = "the dictionary is in use";
/// Windows says so of a file that may not be written, but also of one that
/// another program holds. Only trying again tells which it is.
pub(crate) const WORDS_DENIED: &str = "the dictionary cannot be reached now";
/// The time between two attempts.
const PAUSE: Duration = Duration::from_millis(5);
/// The choice to check spelling or not could not be kept.
pub(crate) const SPELLING_NOT_KEPT: &str = "the choice of spelling cannot be kept";

/// A word as the user's dictionary keeps it: vowel marks make no difference.
pub(crate) fn dictionary_word(word: &str) -> String {
    nosos_spell::letters(word)
        .chars()
        .filter(|c| !matches!(c, '\u{64b}'..='\u{652}' | '\u{670}' | '\u{640}'))
        .map(|c| if c == '\u{2019}' { '\'' } else { c })
        .collect()
}
/// The suite stores settings under roaming/config, while the old dictionary
/// follows Nosos recovery data under local/state.
pub(crate) fn shared_dictionary() -> Option<PathBuf> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    if let Some(root) = absolute("MAKTAB_SETTINGS_DIR") {
        return Some(root.join("Dictionary"));
    }
    let root = if cfg!(windows) {
        absolute("APPDATA")?
    } else if cfg!(target_os = "macos") {
        absolute("HOME")?.join("Library/Application Support")
    } else {
        absolute("XDG_CONFIG_HOME").or_else(|| Some(absolute("HOME")?.join(".config")))?
    };
    Some(root.join("Maktab/Dictionary"))
}

pub(crate) const WORDS_NOT_SHARED: &str = "the shared dictionary cannot be updated";

pub(crate) fn both_words(local: &Path, shared: Option<&Path>) -> HashSet<String> {
    let mut known = words(local);
    if let Some(folder) = shared {
        known.extend(words(folder));
    }
    known
}

/// Commit locally first. Retry a busy shared file with the existing pending
/// changes. Never copy the union into either file, even during a retry.
pub(crate) fn keep_both(
    local: &Path,
    shared: Option<&Path>,
    changes: &[(String, bool)],
    patience: Duration,
) -> Result<Kept> {
    let start = Instant::now();
    let mut kept = keep_words(local, changes, patience)?;
    if let Some(folder) = shared {
        let other = keep_words(folder, changes, patience.saturating_sub(start.elapsed())).map_err(
            |why| {
                tracing::warn!(
                    busy = why == WORDS_IN_USE,
                    "shared dictionary update deferred or refused"
                );
                match why {
                    WORDS_IN_USE | WORDS_DENIED => why,
                    _ => WORDS_NOT_SHARED,
                }
            },
        )?;
        kept.words.extend(other.words);
        kept.full |= other.full;
    }
    tracing::debug!(
        shared = shared.is_some(),
        full = kept.full,
        "dictionary change committed"
    );
    Ok(kept)
}

/// The words the user added to the dictionary.
pub fn words(folder: &Path) -> HashSet<String> {
    let path = folder.join(WORDS);
    if fs::metadata(&path).map_or(0, |m| m.len()) > LONGEST_WORDS {
        return HashSet::new();
    }
    let text = fs::read_to_string(path).unwrap_or_default();
    if text.contains('\0') {
        return HashSet::new();
    }
    lines(&text)
        .take(MOST_WORDS)
        .map(|word| dictionary_word(&word))
        .filter(|word| !word.is_empty())
        .collect()
}
fn lines(text: &str) -> impl Iterator<Item = String> + '_ {
    let lines = text.trim_start_matches('\u{feff}').lines();
    lines.map(|l| l.trim().to_owned()).filter(|l| !l.is_empty())
}

/// What became of words for the dictionary.
#[derive(Debug, PartialEq)]
pub(crate) struct Kept {
    /// All of its words.
    pub words: HashSet<String>,
    /// Some of them did not fit.
    pub full: bool,
}

/// Add words to the user's dictionary, or take them out where the second is
/// false. In all it waits this long for another window or program, and gives
/// [`WORDS_IN_USE`] or [`WORDS_DENIED`] when that was not enough.
pub(crate) fn keep_words(
    folder: &Path,
    changes: &[(String, bool)],
    patience: Duration,
) -> Result<Kept> {
    let path = folder.join(WORDS);
    let until = Instant::now() + patience;
    fs::create_dir_all(folder).map_err(|_| WORDS_NOT_KEPT)?;
    // Another window may add a word at this moment: one after the other.
    let _turn = turn(&folder.join(WORDS_LOCK), until)?;
    // What the others wrote until now is read again each time. A file that is
    // there but cannot be read is not written over.
    if fs::symlink_metadata(&path).is_ok_and(|m| m.is_symlink() || m.len() > LONGEST_WORDS) {
        return Err(WORDS_NOT_KEPT);
    }
    let mut all: HashSet<String> = match again(until, || fs::read_to_string(&path)) {
        Ok(text) if text.len() as u64 > LONGEST_WORDS || text.contains('\0') => {
            return Err(WORDS_NOT_KEPT)
        }
        Ok(text) => lines(&text).collect(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => HashSet::new(),
        Err(error) => return Err(refused(&error)),
    };
    // What is taken out makes room for the others.
    for (word, _) in changes.iter().filter(|(_, keep)| !keep) {
        let small = word.to_lowercase();
        all.retain(|w| {
            let value = dictionary_word(w);
            value != *word && value != small
        });
    }
    let mut length: usize = all.iter().map(|w| w.len() + 1).sum();
    let mut full = false;
    for (word, _) in changes.iter().filter(|(_, keep)| *keep) {
        if all.contains(word) {
            continue;
        }
        let longer = length + word.len() + 1;
        if all.len() >= MOST_WORDS || longer as u64 > LONGEST_WORDS {
            full = true;
            continue;
        }
        length = longer;
        all.insert(word.clone());
    }
    let mut lines: Vec<&str> = all.iter().map(String::as_str).collect();
    lines.sort_unstable();
    let mut text = lines.join("\n");
    text.push('\n');
    // One that is longer would not be read again.
    if text.len() as u64 > LONGEST_WORDS {
        return Err(WORDS_NOT_KEPT);
    }
    let left = until.saturating_duration_since(Instant::now());
    replace_file(text.as_bytes(), &path, left).map_err(|error| refused(&error))?;
    Ok(Kept {
        words: all.into_iter().map(|word| dictionary_word(&word)).collect(),
        full,
    })
}

/// Whether another program holds the file at this moment: a sharing violation
/// or a lock violation of Windows.
fn in_use(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))
}
fn refused(error: &io::Error) -> &'static str {
    if in_use(error) {
        WORDS_IN_USE
    } else if cfg!(windows) && error.raw_os_error() == Some(5) {
        WORDS_DENIED
    } else {
        WORDS_NOT_KEPT
    }
}
/// Try until then while another program holds the file.
fn again<T>(until: Instant, mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    loop {
        match attempt() {
            Err(error) if in_use(&error) && Instant::now() < until => std::thread::sleep(PAUSE),
            done => return done,
        }
    }
}

/// Hold the file at `path` until the result is dropped.
fn turn(path: &Path, until: Instant) -> Result<fs::File> {
    let mut options = fs::File::options();
    options.write(true).create(true).truncate(false);
    let file = again(until, || options.open(path)).map_err(|error| refused(&error))?;
    loop {
        match file.try_lock() {
            Err(fs::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(PAUSE)
            }
            Err(fs::TryLockError::WouldBlock) => return Err(WORDS_IN_USE),
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::Error(error)) => return Err(refused(&error)),
        }
    }
}

/// Whether the user turned the checking of spelling off.
pub(crate) fn spelling_off(folder: &Path) -> bool {
    folder.join(SPELLING_OFF).exists()
}
pub(crate) fn set_spelling_off(folder: &Path, off: bool) -> Result<()> {
    let path = folder.join(SPELLING_OFF);
    if off {
        fs::create_dir_all(folder).map_err(|_| SPELLING_NOT_KEPT)?;
        fs::write(path, "").map_err(|_| SPELLING_NOT_KEPT)
    } else if path.exists() {
        fs::remove_file(path).map_err(|_| SPELLING_NOT_KEPT)
    } else {
        Ok(())
    }
}

/// The file of the characters inserted last, the code of one on each line.
const SYMBOLS: &str = "symbols.txt";
const MOST_SYMBOLS: usize = 30;

/// The characters inserted last from the list of symbols, the newest first.
pub(crate) fn symbols(folder: &Path) -> Vec<char> {
    let path = folder.join(SYMBOLS);
    if fs::metadata(&path).map_or(0, |m| m.len()) > 4096 {
        return vec![];
    }
    let mut all = vec![];
    for line in fs::read_to_string(path).unwrap_or_default().lines() {
        let sign = u32::from_str_radix(line.trim(), 16).ok();
        if let Some(sign) = sign.and_then(char::from_u32).filter(|c| !c.is_control()) {
            if !all.contains(&sign) {
                all.push(sign)
            }
        }
    }
    all.truncate(MOST_SYMBOLS);
    all
}
/// Keep them. Nothing is lost when that cannot be done.
pub(crate) fn keep_symbols(folder: &Path, all: &[char]) {
    let lines = all.iter().take(MOST_SYMBOLS);
    let text: String = lines.map(|c| format!("{:04X}\n", u32::from(*c))).collect();
    if fs::create_dir_all(folder).is_ok() {
        let _ = write_bytes_atomic(text.as_bytes(), &folder.join(SYMBOLS), None, true);
    }
}

/// The fonts chosen last, and the colours, one on each line.
const FONTS: &str = "fonts.txt";
const INKS: &str = "colors.txt";
const MOST_CHOICES: usize = 10;

fn choices(folder: &Path, file: &str) -> Vec<String> {
    let path = folder.join(file);
    if fs::metadata(&path).map_or(0, |m| m.len()) > 4096 {
        return vec![];
    }
    let mut all: Vec<String> = vec![];
    for line in fs::read_to_string(path).unwrap_or_default().lines() {
        let line = line.trim();
        if !line.is_empty() && line.len() <= 128 && all.iter().all(|other| other != line) {
            all.push(line.to_owned())
        }
    }
    all.truncate(MOST_CHOICES);
    all
}
fn keep_choices(folder: &Path, file: &str, all: impl Iterator<Item = String>) {
    let text: String = all.take(MOST_CHOICES).map(|line| line + "\n").collect();
    // Nothing is lost when they cannot be kept.
    if fs::create_dir_all(folder).is_ok() {
        let _ = write_bytes_atomic(text.as_bytes(), &folder.join(file), None, true);
    }
}
/// The fonts chosen last, the newest first.
pub(crate) fn fonts(folder: &Path) -> Vec<String> {
    choices(folder, FONTS)
}
pub(crate) fn keep_fonts(folder: &Path, all: &[String]) {
    keep_choices(folder, FONTS, all.iter().cloned())
}
/// The colours of text chosen last that were mixed or typed.
pub(crate) fn inks(folder: &Path) -> Vec<Color> {
    let all = choices(folder, INKS).into_iter();
    all.filter(|line| line.len() == 6)
        .filter_map(|line| u32::from_str_radix(&line, 16).ok())
        .map(|v| [(v >> 16) as u8, (v >> 8) as u8, v as u8])
        .collect()
}
pub(crate) fn keep_inks(folder: &Path, all: &[Color]) {
    let line = |[r, g, b]: &Color| format!("{r:02X}{g:02X}{b:02X}");
    keep_choices(folder, INKS, all.iter().map(line))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fonts_and_colours_chosen_last_are_kept_in_their_order() {
        let folder = std::env::temp_dir().join(format!("nosos-choices-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        assert!(fonts(&folder).is_empty() && inks(&folder).is_empty());
        let names = ["Traditional Arabic", "ثلث", "Georgia"].map(String::from);
        keep_fonts(&folder, &names);
        assert_eq!(fonts(&folder), names);
        keep_inks(&folder, &[[0x2f, 0x54, 0x96], [0, 1, 2]]);
        assert_eq!(inks(&folder), [[0x2f, 0x54, 0x96], [0, 1, 2]]);
        // Damaged lines are passed over.
        fs::write(folder.join(INKS), "2F5496\r\nzzzzzz\n12\n\n2F5496\n000102").unwrap();
        assert_eq!(inks(&folder), [[0x2f, 0x54, 0x96], [0, 1, 2]]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_characters_used_last_are_kept_in_their_order() {
        let folder = std::env::temp_dir().join(format!("nosos-symbols-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        assert!(symbols(&folder).is_empty());
        keep_symbols(&folder, &['✓', '😀', '\u{a0}']);
        assert_eq!(symbols(&folder), ['✓', '😀', '\u{a0}']);
        // Damaged lines are passed over, and a file that is too long is not read.
        fs::write(folder.join(SYMBOLS), "2713\r\nzz\n\nD800\n0007\n2713\n20AC").unwrap();
        assert_eq!(symbols(&folder), ['✓', '€']);
        fs::write(folder.join(SYMBOLS), "2713\n".repeat(1000)).unwrap();
        assert!(symbols(&folder).is_empty());
        let many: Vec<char> = ('a'..='z').chain('A'..='Z').collect();
        keep_symbols(&folder, &many);
        assert_eq!(symbols(&folder), many[..MOST_SYMBOLS]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn dictionaries_keep_distinct_histories_and_share_only_explicit_changes() {
        let base = std::env::temp_dir().join(format!("nosos-share-{}", std::process::id()));
        let local = base.join("Nosos");
        let shared = base.join("Maktab/Dictionary");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join(WORDS), "Older\n").unwrap();
        let change = |word: &str, keep| {
            keep_both(
                &local,
                Some(&shared),
                &[(word.to_owned(), keep)],
                Duration::ZERO,
            )
        };
        change("كتاب", true).unwrap();
        assert_eq!(fs::read_to_string(shared.join(WORDS)).unwrap(), "كتاب\n");
        fs::write(shared.join(WORDS), "Other\nكتاب\n").unwrap();
        assert_eq!(both_words(&local, Some(&shared)).len(), 3);
        let kept = change("Across", true).unwrap();
        assert_eq!(kept.words.len(), 4);
        assert_eq!(
            fs::read_to_string(local.join(WORDS)).unwrap(),
            "Across\nOlder\nكتاب\n"
        );
        assert_eq!(
            fs::read_to_string(shared.join(WORDS)).unwrap(),
            "Across\nOther\nكتاب\n"
        );
        change("كتاب", false).unwrap();
        assert!(!both_words(&local, Some(&shared)).contains("كتاب"));
        fs::remove_dir_all(&local).unwrap();
        assert_eq!(
            both_words(&local, Some(&shared)),
            HashSet::from(["Across".into(), "Other".into()])
        );
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn busy_or_unreadable_shared_file_never_costs_local_words() {
        let base = std::env::temp_dir().join(format!("nosos-busy-{}", std::process::id()));
        let local = base.join("Nosos");
        let shared = base.join("Maktab/Dictionary");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&shared).unwrap();
        let change = |word: &str| {
            keep_both(
                &local,
                Some(&shared),
                &[(word.to_owned(), true)],
                Duration::ZERO,
            )
        };
        change("one").unwrap();
        let held = turn(&shared.join(WORDS_LOCK), Instant::now()).unwrap();
        assert_eq!(change("two"), Err(WORDS_IN_USE));
        assert!(words(&local).contains("two"));
        assert_eq!(words(&shared).len(), 1);
        drop(held);
        change("two").unwrap();
        assert_eq!(words(&shared), words(&local));
        for bytes in [
            vec![0xff, 0xfe],
            b"one\0two".to_vec(),
            vec![b'a'; LONGEST_WORDS as usize + 1],
        ] {
            fs::write(shared.join(WORDS), &bytes).unwrap();
            assert_eq!(change("three"), Err(WORDS_NOT_SHARED));
            assert_eq!(fs::read(shared.join(WORDS)).unwrap(), bytes);
            assert_eq!(
                both_words(&local, Some(&shared)),
                HashSet::from(["one".into(), "two".into(), "three".into()])
            );
        }
        fs::remove_dir_all(base).unwrap();
    }

    /// Another program that looks at the file for a moment, as a virus scanner
    /// does, is waited for. One that keeps it is told apart from a file that
    /// cannot be written.
    #[cfg(windows)]
    #[test]
    fn a_dictionary_that_is_held_is_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = std::env::temp_dir().join(format!("nosos-words-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let add = |word: &str, patience| keep_words(&folder, &[(word.into(), true)], patience);
        add("one", Duration::from_secs(60)).unwrap();
        let hold = || {
            let mut options = fs::File::options();
            options.read(true).share_mode(0);
            again(Instant::now() + Duration::from_secs(60), || {
                options.open(folder.join(WORDS))
            })
            .unwrap()
        };
        let held = hold();
        assert_eq!(add("two", Duration::ZERO), Err(WORDS_IN_USE));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                drop(held)
            });
            assert_eq!(add("two", Duration::from_secs(60)).unwrap().words.len(), 2);
        });
        assert_eq!(words(&folder).len(), 2);
        // What is no text is not written over, and waiting does not help.
        fs::write(folder.join(WORDS), [0xff, 0xfe, 0]).unwrap();
        assert_eq!(add("two", Duration::ZERO), Err(WORDS_NOT_KEPT));
        fs::remove_dir_all(&folder).unwrap();
    }

    /// A list that is full refuses the word that does not fit, and nothing
    /// else. What is taken out makes room.
    #[test]
    fn a_full_dictionary_refuses_only_what_does_not_fit() {
        let folder = std::env::temp_dir().join(format!("nosos-full-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(WORDS);
        let list: String = (0..MOST_WORDS).map(|i| format!("w{i}\n")).collect();
        fs::write(&file, list).unwrap();
        let change = |changes: &[(&str, bool)]| {
            let changes: Vec<_> = changes.iter().map(|(w, k)| (w.to_string(), *k)).collect();
            keep_words(&folder, &changes, Duration::from_secs(60)).unwrap()
        };
        let kept = change(&[("one", true), ("two", true), ("w7", false)]);
        assert!(kept.full && kept.words.len() == MOST_WORDS);
        assert!(kept.words.contains("one") && !kept.words.contains("two"));
        assert!(!kept.words.contains("w7"));
        assert_eq!(words(&folder), kept.words);
        // The same for a file that would be too long to be read again.
        fs::write(&file, "x".repeat(LONGEST_WORDS as usize - 5) + "\n").unwrap();
        let kept = change(&[("three", true), ("one", true)]);
        assert!(kept.full && kept.words.len() == 2 && kept.words.contains("one"));
        assert_eq!(words(&folder), kept.words);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_page_view_moves_into_the_folder_of_the_app_once() {
        let root = std::env::temp_dir().join(format!("nosos-page-view-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join("Roaming"), root.join("Local").join("Nosos"));
        let suite = old.join("Maktab");
        let file = suite.join("Nosos").join("page-view");
        let keep = |choice: &str| {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, choice).unwrap();
        };
        // Nothing was chosen: nothing is made.
        move_page_view_from(&old, &new);
        assert_eq!(page_view(&new), None);
        assert!(!new.exists());
        // White stays white, and nothing is left behind.
        keep("-2");
        move_page_view_from(&old, &new);
        assert_eq!(page_view(&new), Some(-2));
        assert!(!suite.exists() && old.exists());
        // An older version wrote again. The choice made here counts, and what
        // other apps keep there stays.
        keep("1");
        fs::create_dir_all(suite.join("Shared")).unwrap();
        set_page_view(&new, 3).unwrap();
        move_page_view_from(&old, &new);
        assert_eq!(page_view(&new), Some(3));
        assert!(!file.exists() && suite.join("Shared").exists());
        // What is no choice is none.
        for text in ["", "9", "-9", "white", "-2147483648"] {
            fs::write(new.join(PAGE), text).unwrap();
            assert_eq!(page_view(&new), None, "{text}");
        }
        // Where nothing can be written the old one stays.
        keep("2");
        fs::write(root.join("blocked"), "").unwrap();
        move_page_view_from(&old, &root.join("blocked"));
        assert!(file.exists());
        fs::remove_dir_all(&root).unwrap();
    }
}

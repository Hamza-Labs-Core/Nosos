// SPDX-License-Identifier: MPL-2.0
//! What the user chose, kept between starts.
use nosos_core::{write::write_bytes_atomic, Result};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

/// The file the author name is kept in.
const AUTHOR: &str = "author.txt";
/// The longest author name kept, in characters.
const LONGEST: usize = 255;
/// The author name could not be kept.
pub(crate) const AUTHOR_NOT_KEPT: &str = "the author name cannot be kept";

/// The folder the app keeps the user's choices in, for this user only.
pub fn settings_folder() -> Option<PathBuf> {
    Some(crate::recovery_folder()?.parent()?.to_owned())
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
/// The choice to check spelling or not could not be kept.
pub(crate) const SPELLING_NOT_KEPT: &str = "the choice of spelling cannot be kept";

/// The words the user added to the dictionary.
pub fn words(folder: &Path) -> HashSet<String> {
    let path = folder.join(WORDS);
    if fs::metadata(&path).map_or(0, |m| m.len()) > LONGEST_WORDS {
        return HashSet::new();
    }
    let text = fs::read_to_string(path).unwrap_or_default();
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .take(MOST_WORDS)
        .collect()
}

/// Add a word to the user's dictionary, or take it out. Gives all of its words.
pub(crate) fn keep_word(folder: &Path, word: &str, keep: bool) -> Result<HashSet<String>> {
    let path = folder.join(WORDS);
    fs::create_dir_all(folder).map_err(|_| WORDS_NOT_KEPT)?;
    // Another window may add a word at this moment: one after the other.
    let _turn = turn(&folder.join(WORDS_LOCK)).ok_or(WORDS_NOT_KEPT)?;
    // A file that is there but cannot be read is not written over.
    if fs::metadata(&path).is_ok_and(|m| m.len() > LONGEST_WORDS)
        || fs::read_to_string(&path).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
    {
        return Err(WORDS_NOT_KEPT);
    }
    let mut all = words(folder);
    if keep {
        if all.len() >= MOST_WORDS {
            return Err(WORDS_NOT_KEPT);
        }
        all.insert(word.to_owned());
    } else {
        all.retain(|w| w != word && *w != word.to_lowercase());
    }
    let mut lines: Vec<&str> = all.iter().map(String::as_str).collect();
    lines.sort_unstable();
    let mut text = lines.join("\n");
    text.push('\n');
    write_bytes_atomic(text.as_bytes(), &path, None, true).map_err(|_| WORDS_NOT_KEPT)?;
    Ok(all)
}

/// Hold the file at `path` until the result is dropped. Gives nothing when
/// another window does not let go of it: a word takes no time to write.
fn turn(path: &Path) -> Option<fs::File> {
    let mut options = fs::File::options();
    let options = options.write(true).create(true).truncate(false);
    let file = options.open(path).ok()?;
    let start = std::time::Instant::now();
    loop {
        match file.try_lock() {
            Err(fs::TryLockError::WouldBlock) if start.elapsed().as_secs() < 2 => {
                std::thread::sleep(std::time::Duration::from_millis(5))
            }
            Err(fs::TryLockError::WouldBlock) => return None,
            // Some file systems have no locks.
            Ok(()) | Err(fs::TryLockError::Error(_)) => return Some(file),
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

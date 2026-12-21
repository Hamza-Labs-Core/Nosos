// SPDX-License-Identifier: MPL-2.0
//! What the user chose, kept between starts.
use nosos_core::{write::write_bytes_atomic, Result};
use std::{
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

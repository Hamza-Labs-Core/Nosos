// SPDX-License-Identifier: MPL-2.0
//! Saving over the open file, with the writer the Maktab apps share.
use maktab_kit::store::{replace, Document, Recovered, Refused};
use nosos_core::store::{self, FileStamp};
use std::path::Path;

/// The writer of the suite says what happened, in its own words.
pub(crate) const TOLD: &str = "what the save says";
/// An interrupted save left another version beside the file.
pub(crate) const INTERRUPTED: &str = "an earlier save was interrupted";

/// Another program changed the file that was to be replaced by this one.
pub(crate) const CHANGED_MEANWHILE: &str = "the file changed during saving";

/// Put `bytes` in the place of the file at `path`, if it still is as `stamp`
/// says. An edit made by another program until the last moment is kept.
pub(crate) fn save(
    path: &Path,
    bytes: &[u8],
    stamp: FileStamp,
    arabic: bool,
) -> Result<(), Refused> {
    let known = |now: &[u8]| FileStamp::of(now) == stamp;
    // The writer itself compares what it reads back with `bytes`.
    replace(path, bytes, known, |_| true, arabic)
}

/// What the notice tells about a refused save.
pub(crate) fn reason(refused: &Refused) -> &'static str {
    match refused {
        Refused::Changed => store::CHANGED_ERROR,
        Refused::Gone => store::GONE_ERROR,
        Refused::ReadOnly => store::READ_ONLY_ERROR,
        Refused::InUse => store::IN_USE_ERROR,
        Refused::Failed => "failed to commit saved file",
        _ => TOLD,
    }
}

/// The same for a file that is not the open one, but was chosen to be replaced.
pub(crate) fn reason_elsewhere(refused: &Refused) -> &'static str {
    match refused {
        Refused::Changed | Refused::Busy => CHANGED_MEANWHILE,
        _ => reason(refused),
    }
}

/// The version an interrupted save left beside the file at `path`. It gets a
/// name of its own there, so it is told of once.
pub(crate) fn interrupted(path: &Path, arabic: bool) -> Option<Recovered> {
    // Read the file again only when there is something to compare it with.
    if Document::from_input(path, vec![])
        .recovery_files()
        .is_empty()
    {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    Document::from_input(path, bytes).take_recovery(arabic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_file_that_changed_meanwhile_is_not_replaced() {
        let folder = std::env::temp_dir().join(format!("nosos-over-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("export.txt");
        fs::write(&path, "theirs").unwrap();
        let refused = save(&path, b"ours", FileStamp::of(b"before"), false).unwrap_err();
        assert_eq!(reason_elsewhere(&refused), CHANGED_MEANWHILE);
        assert_eq!(fs::read(&path).unwrap(), b"theirs");
        save(&path, b"ours", FileStamp::of(b"theirs"), false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"ours");
        fs::remove_dir_all(folder).unwrap();
    }
}

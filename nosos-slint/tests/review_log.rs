// SPDX-License-Identifier: MPL-2.0
//! Writing a review into a file of another kind is in the log, without its
//! text, its authors, its comments or the path. Alone in its program: there is
//! one log for all of it.
use nosos_slint::nosos_core::{
    edit::{DocPos, DocRange, EditSession},
    parse,
    write::{write_docx, write_odt},
};

#[test]
fn a_rewritten_review_is_logged_without_what_is_in_it() {
    let folder = std::env::temp_dir().join(format!("nosos-review-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    nosos_slint::start_logging(&folder);
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::default(), "canary text", None, false)
        .unwrap();
    let range = DocRange::new(DocPos::default(), DocPos::new(0, 6));
    edit.comment(range, 0, "add", "canary ملاحظة").unwrap();
    edit.insert_note(DocPos::new(0, 11), true, "canary note")
        .unwrap();
    edit.set_tracking(true).unwrap();
    edit.insert_text(DocPos::default(), "canary ", None, false)
        .unwrap();
    let odt = write_odt(edit.document()).unwrap();
    assert!(write_docx(&parse(&odt).unwrap()).is_ok());
    let log = std::fs::read_to_string(folder.join("nosos.log")).unwrap();
    for module in [
        "INFO nosos_core::write::marks:",
        "INFO nosos_core::write::odt:",
    ] {
        assert!(log.contains(module), "{module} is not in\n{log}");
    }
    for told in ["canary", "ملاحظة", "nosos-review-log"] {
        assert!(!log.contains(told), "{log}");
    }
    std::fs::remove_dir_all(folder).unwrap();
}

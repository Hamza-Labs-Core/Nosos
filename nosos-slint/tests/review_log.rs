// SPDX-License-Identifier: MPL-2.0
//! Writing a review into a file of another kind is in the log, without its
//! text, its authors, its comments or the path. Alone in its program: there is
//! one log for all of it.
use nosos_slint::{
    nosos_core::{
        edit::{DocPos, DocRange, EditSession},
        parse,
        write::{write_docx, write_odt},
    },
    EditorController, EditorWindow,
};
use slint::ComponentHandle;
use std::{
    fmt::Write,
    path::Path,
    sync::{Arc, Mutex},
};
use tracing::{
    field::{Field, Visit},
    span::{Attributes, Id, Record},
    Event, Metadata, Subscriber,
};

#[path = "../../nosos-core/tests/support/rich.rs"]
mod rich;

/// Every event of a save, with all of its fields.
#[derive(Clone, Default)]
struct Seen(Arc<Mutex<Vec<String>>>);
struct Line(String);
impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        write!(self.0, "{}={value:?};", field.name()).unwrap()
    }
}
impl Subscriber for Seen {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut line = Line(String::new());
        event.record(&mut line);
        if line.0.contains("document.save.") {
            self.0.lock().unwrap().push(line.0)
        }
    }
}

/// Save a text with an object that is not drawn into a new Word file, and then
/// as OpenDocument text, which has no room for it.
fn save_an_object(folder: &Path) {
    let drawn = r#"<w:p><w:r><w:t>canary text</w:t></w:r><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><wp:docPr id="1" name="canary"/><a:graphic><a:graphicData uri="urn:canary"/></a:graphic></wp:inline></w:drawing></w:r></w:p>"#;
    let mut doc = parse(&rich::docx(drawn, &[])).unwrap();
    assert!(doc.undrawn);
    doc.origin = None;
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = EditorController::new(EditSession::from_document(doc), None).unwrap();
    let _editor = editor.attach(&ui);
    ui.show().unwrap();
    for (name, saved) in [("canary.docx", true), ("canary.odt", false)] {
        let path = folder.join(name);
        ui.invoke_dispatch("write".into(), path.to_str().unwrap().into());
        assert_eq!(path.exists(), saved, "{}", ui.get_notice());
    }
    ui.hide().unwrap();
}

#[test]
fn a_rewritten_review_is_logged_without_what_is_in_it() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = std::env::temp_dir().join(format!("nosos-review-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let seen = Seen::default();
    let first = folder.join("first");
    std::fs::create_dir_all(&first).unwrap();
    tracing::subscriber::with_default(seen.clone(), || save_an_object(&first));
    let seen = seen.0.lock().unwrap().clone();
    for event in ["assess", "rebuild", "preserve", "verify", "refused"] {
        let name = format!("document.save.{event}\"");
        assert!(seen.iter().any(|e| e.contains(&name)), "{event}: {seen:?}");
    }
    for told in ["canary", "nosos-review-log"] {
        assert!(!seen.iter().any(|e| e.contains(told)), "{seen:?}");
    }
    nosos_slint::start_logging(&folder);
    save_an_object(&folder);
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
        "INFO nosos_core::write::objects:",
        "INFO nosos_core::write:",
        "INFO nosos_slint::editor:",
        "WARN nosos_slint::editor:",
    ] {
        assert!(log.contains(module), "{module} is not in\n{log}");
    }
    for told in ["canary", "ملاحظة", "nosos-review-log"] {
        assert!(!log.contains(told), "{log}");
    }
    std::fs::remove_dir_all(folder).unwrap();
}

// SPDX-License-Identifier: MPL-2.0
//! The log of a save that loses something has the number of things alone, not
//! the name of the file or its text. Alone in its program: whether an event is
//! wanted is remembered for all of it.
use nosos_slint::{
    nosos_core::{parse, rtf::rtf_losses},
    rtf_export_note, EditorController, EditorWindow,
};
use slint::ComponentHandle;
use std::{
    fmt::Write,
    fs,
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

/// Every event about RTF, with all of its fields.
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
        if line.0.contains("RTF") {
            self.0.lock().unwrap().push(line.0)
        }
    }
}

#[test]
fn a_save_that_loses_something_logs_how_many_things() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("canary-rtf-log-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    let word = folder.join("canary.docx");
    let bytes = rich::report();
    fs::write(&word, &bytes).unwrap();
    let count = rtf_losses(&parse(&bytes).unwrap()).len();
    let seen = Seen::default();
    tracing::subscriber::with_default(seen.clone(), || {
        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::from_file(&word, &bytes, false, false).unwrap();
        let _editor = editor.attach(&ui);
        ui.show().unwrap();
        let act = |name: &str, value: &str| ui.invoke_dispatch(name.into(), value.into());
        act("save-as", "");
        act("write", folder.join("canary.rtf").to_str().unwrap());
        act("write", "");
        assert!(folder.join("canary.rtf").exists(), "{}", ui.get_notice());
        ui.hide().unwrap();
        // The command line writes such a file without a window.
        let note = rtf_export_note(&parse(&bytes).unwrap()).unwrap();
        assert!(note.contains(&count.to_string()), "{note}");
        assert!(note.contains(".docx") && !note.contains(".docm"), "{note}");
        let macros = parse(&rich::with_macros(rich::docx(rich::PLAIN, &[]))).unwrap();
        let note = rtf_export_note(&macros).unwrap();
        assert!(note.contains(".docm") && !note.contains(".docx"), "{note}");
        let simple = parse(&rich::docx(rich::SIMPLE, &[])).unwrap();
        assert_eq!(rtf_export_note(&simple), None);
        // A file that was opened, with things in it that are not read.
        parse(rich::rtf(r"{\header canary}{\*\annotation canary}").as_bytes()).unwrap();
    });
    let seen = seen.0.lock().unwrap();
    for (event, counts) in [
        ("needs an answer", &[count][..]),
        ("goes on", &[count]),
        ("export left out", &[count, 1]),
        ("not read in full", &[2]),
    ] {
        let told = seen.iter().filter(|line| line.contains(event));
        let told: Vec<_> = told.collect();
        assert_eq!(told.len(), counts.len(), "{event}: {seen:?}");
        for (told, count) in told.iter().zip(counts) {
            assert!(told.contains(&format!("losses={count};")), "{told:?}");
        }
    }
    for line in seen.iter() {
        for told in ["canary", "letter", "Reviewer", "report"] {
            assert!(!line.contains(told), "{line}");
        }
    }
    fs::remove_dir_all(folder).unwrap();
}

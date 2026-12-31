// SPDX-License-Identifier: MPL-2.0
//! Search, styles, content controls, notes, equations, sources, grammar and
//! mail merge are in the log, without any text, name or path. Alone in its
//! program: there is one log for all of it.
use nosos_slint::{nosos_core::edit::EditSession, EditorController, EditorWindow};
use slint::{ComponentHandle, Model};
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

/// The modules that this is about.
const MODULES: [&str; 10] = [
    "nosos_core::edit::notes",
    "nosos_core::merge",
    "nosos_core::merge::aside",
    "nosos_core::patch::organizer",
    "nosos_core::patch::scholar::bibliography",
    "nosos_core::patch::scholar::content",
    "nosos_core::patch::scholar::math",
    "nosos_slint::editor::merge",
    "nosos_slint::editor::replace",
    "nosos_slint::editor::writing",
];

/// Every event of these modules with all of its fields, which the log on disk
/// does not have.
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
        let module = event.metadata().module_path().unwrap_or_default();
        let near = ["nosos_slint::matching", "nosos_slint::editor::research"];
        if MODULES.contains(&module) || near.iter().any(|n| module.starts_with(n)) {
            let mut line = Line(format!("{module}: "));
            event.record(&mut line);
            self.0.lock().unwrap().push(line.0)
        }
    }
}

fn show(edit: EditSession) -> EditorWindow {
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    // The window keeps the editor for as long as it is there.
    let _editor = EditorController::new(edit, None).unwrap().attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    ui
}
fn send(ui: &EditorWindow, command: &str, value: &str) {
    ui.invoke_dispatch(command.into(), value.into());
}

const STYLE: &str = r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="Canary"><w:name w:val="canary style"/></w:style>"#;
const FIELD: &str = r#"<w:p><w:fldSimple w:instr=" MERGEFIELD Canary "><w:r><w:t>«canary»</w:t></w:r></w:fldSimple></w:p>"#;

/// Search, and bring a style in.
fn search_and_styles(folder: &Path) {
    let ui = show(EditSession::open(&rich::docx(rich::PLAIN, &[])).unwrap());
    send(&ui, "text", "canary كناري ");
    ui.set_finding(true);
    ui.set_find_mode(1);
    ui.set_find_text("(canar)y".into());
    ui.set_replace_text(r"\1ies".into());
    send(&ui, "replace-all", "");
    assert_eq!(ui.get_notice(), "1 match was replaced.");
    ui.set_finding(false);

    let path = folder.join("canary.dotx");
    let file = rich::docx("<w:p/>", &[("styles", "styles", "styles", STYLE)]);
    std::fs::write(&path, file).unwrap();
    send(&ui, "organizer", "");
    let mut form = ui.get_organizer();
    form.path = path.to_str().unwrap().into();
    ui.set_organizer(form);
    send(&ui, "organizer-action", "open");
    let mut form = ui.get_organizer();
    (form.own, form.other) = (-1, 0);
    ui.set_organizer(form);
    send(&ui, "organizer-action", "copy");
    assert_eq!(ui.get_notice(), "Style copied.");
    send(&ui, "organizer-action", "attach");
    assert!(ui.get_organizer().attached, "{}", ui.get_notice());
    send(&ui, "cancel", "");
    ui.hide().unwrap();
}

/// Write a control, a note, an equation and a source, and check the grammar.
fn writing() {
    let ui = show(EditSession::new_blank(false));
    send(&ui, "content-control", "");
    let mut form = ui.get_content_form();
    form.title = "canary title".into();
    form.tag = "canary".into();
    form.text = "canary كناري".into();
    ui.set_content_form(form);
    send(&ui, "content-action", "apply");
    assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
    ui.hide().unwrap();

    let ui = show(EditSession::new_blank(false));
    send(&ui, "text", "canary the the end");
    send(&ui, "footnote", "");
    send(&ui, "footnote-save", "canary\nكناري");
    send(&ui, "footnote-edit", "");
    send(&ui, "footnote-save", "canary\ncanary\nكناري");
    assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
    send(&ui, "grammar", "");
    assert_eq!(ui.get_dialog(), "grammar", "{}", ui.get_notice());
    send(&ui, "cancel", "");
    ui.hide().unwrap();

    let ui = show(EditSession::new_blank(false));
    send(&ui, "research", "equation");
    let mut form = ui.get_research();
    form.formula = r"\binom{canary}{k}".into();
    ui.set_research(form);
    send(&ui, "research-action", "apply-equation");
    assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
    ui.hide().unwrap();

    let ui = show(EditSession::new_blank(false));
    send(&ui, "research", "sources");
    let mut form = ui.get_research();
    form.tag = "canary".into();
    form.title = "canary title".into();
    form.author = "كناري، canary".into();
    form.year = "2020".into();
    ui.set_research(form);
    send(&ui, "research-action", "source-save");
    let count = ui.get_research_choices().row_count();
    assert_eq!(count, 2, "{}", ui.get_notice());
    send(&ui, "cancel", "");
    ui.hide().unwrap();
}

/// Letters with the name of the person at the top.
fn merging(folder: &Path) {
    let letter = rich::docx(
        &format!("{FIELD}{}", rich::HEADED),
        &[("header1", "header", "hdr", FIELD)],
    );
    let ui = show(EditSession::open(&letter).unwrap());
    let command = |action: &str| ui.invoke_command("mail-merge".into(), action.into());
    let list = folder.join("canary.csv");
    std::fs::write(&list, "Canary\ncanary one\nكناري").unwrap();
    command("");
    ui.set_merge_source(list.to_str().unwrap().into());
    command("load");
    command("");
    assert!(ui.get_merge_preview().contains("canary one"));
    ui.set_merge_output(folder.join("canary").to_str().unwrap().into());
    command("odt");
    assert!(folder.join("canary.odt").exists());
    ui.hide().unwrap();
}

fn all(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    search_and_styles(folder);
    writing();
    merging(folder);
}

#[test]
fn new_work_with_word_files_is_logged_without_what_is_in_it() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = std::env::temp_dir().join(format!("nosos-word-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let seen = Seen::default();
    tracing::subscriber::with_default(seen.clone(), || all(&folder.join("first")));
    let seen = seen.0.lock().unwrap().join("\n");
    nosos_slint::start_logging(&folder);
    all(&folder.join("second"));
    let log = std::fs::read_to_string(folder.join("nosos.log")).unwrap();
    for module in MODULES {
        assert!(seen.contains(&format!("{module}: ")), "{module}\n{seen}");
        let line = format!("INFO {module}:");
        assert!(log.contains(&line), "{line} is not in\n{log}");
    }
    for told in ["canar", "Canar", "كناري", "nosos-word-log"] {
        assert!(!seen.contains(told), "{seen}");
        assert!(!log.contains(told), "{log}");
    }
    std::fs::remove_dir_all(folder).unwrap();
}

// SPDX-License-Identifier: MPL-2.0
use nosos_slint::nosos_core::{edit::EditSession, parse};
use nosos_slint::{EditorController, EditorWindow};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model};
use std::fs;
use std::io::{Cursor, Write};
use zip::write::SimpleFileOptions;

fn package() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in [
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>body</w:t></w:r></w:p></w:body></w:document>"#,
        ),
        ("word/webExtensions/taskpanes.xml", "<panes/>"),
        ("word/embeddings/report.pdf", "%PDF-data"),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn warning_gates_saving_and_escape_cancels_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::open(&package()).unwrap(), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    let folder = std::env::temp_dir().join(format!(
        "nosos-tools-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&folder).unwrap();
    let open = |task: &str| ui.invoke_dispatch("file-tools".into(), task.into());
    let apply = || ui.invoke_dispatch("file-apply".into(), "".into());
    for ar in [false, true] {
        ui.set_ui_rtl(ar);
        ui.invoke_dispatch("refresh".into(), "".into());
        let notice = ui.get_automation_notice();
        assert!(notice.contains(if ar { "أبدًا" } else { "never runs" }));
        open("extract");
        assert!(!ui.get_file_warning_accepted());
        assert_eq!(ui.get_embedded_names().row_count(), 1);
        let file = folder.join(format!("report-{ar}.pdf"));
        ui.set_file_output(file.to_string_lossy().as_ref().into());
        apply();
        assert!(!file.exists());
        ui.set_file_warning_accepted(true);
        apply();
        assert_eq!(fs::read(&file).unwrap(), b"%PDF-data");
        assert_eq!(ui.get_dialog(), "");
        fs::remove_file(file).unwrap();
        open("extract");
        assert!(!ui.get_file_warning_accepted());
        slint::platform::update_timers_and_animations();
        for event in [
            WindowEvent::KeyPressed {
                text: Key::Escape.into(),
            },
            WindowEvent::KeyReleased {
                text: Key::Escape.into(),
            },
        ] {
            ui.window().dispatch_event(event);
        }
        assert_eq!(ui.get_dialog(), "");
    }
    let copy = folder.join("copy.docx");
    open("clean");
    ui.set_file_output(copy.to_string_lossy().as_ref().into());
    apply();
    assert!(!parse(&fs::read(&copy).unwrap()).unwrap().has_automation());
    assert!(editor.borrow().session().document().has_automation());
    fs::remove_file(copy).unwrap();
    fs::remove_dir(folder).unwrap();
}

#[test]
fn file_dialog_accessibility_and_ribbon_actions_are_wired() {
    let source = include_str!("../ui/editor.slint");
    for task in ["compare", "combine", "insert", "extract", "clean"] {
        assert!(source.contains(&format!(r#"id: "file-tools", value: "{task}""#)));
    }
    let panel = include_str!("../ui/file-tools.slint");
    for phrase in [
        "accessible-label",
        "accessible-live-region",
        "Key.Escape",
        "self.focus()",
        "ملف",
        "Embedded file",
        "Original",
        "Revised",
    ] {
        assert!(panel.contains(phrase), "{phrase}");
    }
}

#[test]
fn compare_and_insert_do_not_replace_the_open_file() {
    use nosos_slint::nosos_core::edit::DocPos;
    use nosos_slint::nosos_core::write::write_docx;
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    let dir = std::env::temp_dir().join(format!("nosos-compare-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let original = dir.join("original.docx");
    let revised = dir.join("revised.docx");
    let output = dir.join("result.docx");
    let mut session = EditSession::new_blank(false);
    fs::write(&original, write_docx(session.document()).unwrap()).unwrap();
    session
        .insert_text(DocPos::new(0, 0), "revision", None, false)
        .unwrap();
    fs::write(&revised, write_docx(session.document()).unwrap()).unwrap();
    let dispatch = |command: &str, arg: &str| ui.invoke_dispatch(command.into(), arg.into());
    dispatch("file-tools", "compare");
    assert_eq!(ui.get_file_task(), "compare");
    assert!(ui.get_compare_body());
    assert!(ui.get_compare_tables());
    assert!(ui.get_compare_notes());
    assert!(ui.get_compare_headers());
    assert!(!ui.get_ignore_marks());
    assert!(!ui.get_ignore_tatweel());
    let compare = |include_body: bool| {
        ui.set_file_original(original.to_string_lossy().as_ref().into());
        ui.set_file_revised(revised.to_string_lossy().as_ref().into());
        ui.set_file_output(output.to_string_lossy().as_ref().into());
        dispatch("file-apply", "");
        assert_eq!(ui.get_dialog(), "", "{}", ui.get_file_error());
        let compared = parse(&fs::read(&output).unwrap()).unwrap();
        assert_eq!(compared.has_revisions, include_body);
        fs::remove_file(&output).unwrap();
    };
    compare(true);
    dispatch("file-tools", "compare");
    ui.set_compare_body(false);
    compare(false);
    assert!(editor.borrow().session().full_text().is_empty());
    dispatch("file-tools", "insert");
    ui.set_file_original(revised.to_string_lossy().as_ref().into());
    dispatch("file-apply", "");
    assert_eq!(editor.borrow().session().full_text(), "revision");
    dispatch("undo", "");
    assert!(editor.borrow().session().full_text().is_empty());
    for path in [original, revised] {
        fs::remove_file(path).unwrap()
    }
    fs::remove_dir(dir).unwrap();
}

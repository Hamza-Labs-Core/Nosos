// SPDX-License-Identifier: MPL-2.0
use i_slint_core::{
    accessibility::{AccessibilityAction, AccessibleStringProperty},
    items::{AccessibleRole, ItemRc},
    window::WindowInner,
};
use nosos_core::{edit::EditSession, Block};
use nosos_slint::{EditorController, EditorWindow};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};

fn key(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

fn shortcut(ui: &EditorWindow, letter: &str) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    key(ui, letter);
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}

#[test]
fn keyboard_and_shell() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let controller = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    let action = |name: &str| ui.invoke_dispatch(name.into(), "".into());
    assert!(!ui.get_state().dirty);
    key(&ui, "a");
    key(&ui, Key::Return);
    key(&ui, "بِ");
    assert_eq!(controller.borrow().session().full_text(), "a\nبِ");
    key(&ui, Key::Backspace);
    key(&ui, Key::Backspace);
    assert_eq!(controller.borrow().session().full_text(), "a");
    assert!(ui.get_state().dirty && ui.get_state().undo);
    shortcut(&ui, "a");
    shortcut(&ui, "b");
    shortcut(&ui, "i");
    shortcut(&ui, "u");
    action("rtl");
    {
        let editor = controller.borrow();
        let Block::Paragraph(p) = &editor.session().document().blocks[0] else {
            panic!()
        };
        let f = &p.runs[0].format;
        assert!(f.bold && f.italic && f.underline);
        assert_eq!(p.format.bidi, Some(true));
    }
    action("table");
    key(&ui, "اسم");
    assert!(controller.borrow().session().full_text().contains("اسم"));
    shortcut(&ui, "z");
    assert!(ui.get_state().redo);
    assert!(!controller.borrow().session().full_text().contains("اسم"));
    shortcut(&ui, "y");
    assert!(controller.borrow().session().full_text().contains("اسم"));
    action("break");
    assert_eq!(ui.get_state().pages, 2);
    assert_eq!(ui.get_state().page, 1);
    let rtl = ui.get_ui_rtl();
    for name in ["nav", "inspector", "theme", "language"] {
        action(name);
    }
    assert!(!ui.get_nav_open() && ui.get_inspector_open());
    assert!(ui.get_dark());
    assert_ne!(ui.get_ui_rtl(), rtl);
    ui.hide().unwrap();
}

#[test]
fn safe_save_and_export() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::env::temp_dir().join(format!("nosos-editor-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("original.docx");
    let original = nosos_core::write::write_docx(EditSession::new_blank(false).document()).unwrap();
    std::fs::write(&source, &original).unwrap();
    let ui = EditorWindow::new().unwrap();
    let c = EditorController::new(EditSession::open(&original).unwrap(), Some(source.clone()))
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    key(&ui, "Hello");
    let write = |name: &str| {
        ui.invoke_dispatch(
            "write".into(),
            dir.join(name).to_string_lossy().as_ref().into(),
        )
    };
    write("original.docx");
    assert!(ui.get_state().dirty && !ui.get_notice().is_empty());
    assert_eq!(std::fs::read(&source).unwrap(), original);
    for name in ["copy.html", "copy.md", "copy.txt"] {
        write(name);
        assert!(std::fs::read_to_string(dir.join(name))
            .unwrap()
            .contains("Hello"));
        assert!(ui.get_state().dirty);
    }
    shortcut(&ui, "s");
    assert_eq!(ui.get_dialog(), "save");
    write("copy.docx");
    assert!(!ui.get_state().dirty);
    let saved = std::fs::read(dir.join("copy.docx")).unwrap();
    assert_eq!(
        EditSession::open(&saved).unwrap().full_text(),
        c.borrow().session().full_text()
    );
    ui.invoke_focus_editor();
    key(&ui, "!");
    write("copy.docx");
    assert!(ui.get_state().dirty && !ui.get_notice().is_empty());
    assert_eq!(std::fs::read(dir.join("copy.docx")).unwrap(), saved);
    ui.hide().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rejected_replacement_keeps_document_and_selection() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let c = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.invoke_dispatch("text".into(), "keep".into());
    ui.invoke_dispatch("all".into(), "".into());
    ui.invoke_dispatch(
        "text".into(),
        "x".repeat(nosos_core::edit::MAX_INSERT_BYTES + 1).into(),
    );
    assert_eq!(c.borrow().session().full_text(), "keep");
    assert!(!ui.get_notice().is_empty());
    ui.invoke_dispatch("text".into(), "replace".into());
    assert_eq!(c.borrow().session().full_text(), "replace");
    ui.invoke_dispatch("undo".into(), "".into());
    assert_eq!(c.borrow().session().full_text(), "keep");
    let doc = nosos_core::Document {
        truncated: true,
        ..Default::default()
    };
    // A document that was not read in full is shown, and never edited.
    let cut = EditorController::new(EditSession::from_document(doc), None).unwrap();
    assert!(cut.read_only_reason(false).is_some());
}

#[test]
fn hit_test_format_and_navigate_across_pages_and_table_cells() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let c = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    let send = |command: &str, value: &str| ui.invoke_dispatch(command.into(), value.into());
    send("text", "abc");
    let y = ui.get_state().y + 3.;
    ui.invoke_hit(ui.get_state().page, 0., y, false);
    send("delete", "");
    assert_eq!(c.borrow().session().full_text(), "bc");
    ui.invoke_hit(ui.get_state().page, 0., y, false);
    ui.invoke_hit(ui.get_state().page, 580., y, true);
    // A style takes the place of the look before it, not of that after it.
    send("heading", "2");
    send("font", "Caladea");
    send("size", "16");
    send("ink", "2686eb");
    send("center", "");
    send("decimal", "");
    {
        let editor = c.borrow();
        let Block::Paragraph(p) = &editor.session().document().blocks[0] else {
            panic!()
        };
        // The number of the item stands before the text.
        assert!(p.runs[0].format.generated_marker && p.runs[0].text.starts_with("1."));
        let run = &p.runs[1].format;
        assert_eq!(&*run.font, "Caladea");
        assert_eq!(run.size, Some(16.));
        assert_eq!(run.color, Some([38, 134, 235]));
        assert_eq!(p.format.heading, 2);
        assert_eq!(&*p.format.align, "center");
        assert_eq!(ui.get_state().list, "decimal");
    }
    send("bullet", "");
    assert_eq!(ui.get_state().list, "bullet");
    send("table", "");
    send("text", "one");
    send("next", "");
    send("text", "two");
    // To the row below, and out of the table.
    send("down", "");
    send("down", "");
    send("text", "after");
    assert_eq!(
        c.borrow().session().full_text(),
        "•  bc\none\ttwo\n\t\nafter"
    );
    send("break", "");
    send("text", "page two");
    assert_eq!(ui.get_state().page, 1);
    send("page", "0");
    assert_eq!(ui.get_state().page, 0);
    send("zoom", "10");
    assert_eq!(ui.get_state().zoom, 110);
    assert!(
        ui.invoke_thumbnail(0, false, ui.get_state().version)
            .size()
            .width
            > 0
    );
    send("block", "0");
    assert_eq!(ui.get_state().block, 0);
    assert!(ui.get_notice().is_empty());
}

#[test]
fn tracked_cell_save_is_rejected_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let mut session = EditSession::new_blank(false);
    session.insert_table(0, 1, 1).unwrap();
    session.set_cell_text(1, 0, 0, "removed").unwrap();
    let mut doc = session.document().clone();
    let Block::Table(rows) = &mut doc.blocks[1] else {
        panic!()
    };
    rows[0][0].paragraphs[0].runs[0].format.change = Some(nosos_core::Change::Deletion);
    let ui = EditorWindow::new().unwrap();
    let _editor = EditorController::new(EditSession::from_document(doc), None)
        .unwrap()
        .attach(&ui);
    let path = std::env::temp_dir().join(format!("nosos-revisions-{}.docx", std::process::id()));
    ui.invoke_dispatch("text".into(), "unsaved".into());
    for (rtl, notice) in [(true, "المراجعة"), (false, "tracked changes")] {
        ui.set_ui_rtl(rtl);
        // Leave the offer of a copy that the last one ended with.
        ui.set_dialog("".into());
        ui.invoke_dispatch("write".into(), path.to_string_lossy().as_ref().into());
        assert!(
            ui.get_notice().as_str().contains(notice),
            "{}",
            ui.get_notice()
        );
        assert_eq!(ui.get_dialog(), "save-copy");
        assert!(ui.get_state().dirty && !path.exists());
    }
}

#[test]
fn layout_failure_preserves_selection_undo_and_saving() {
    i_slint_backend_testing::init_no_event_loop();
    let mut doc = EditSession::new_blank(false).document().clone();
    // Undo keeps only the blocks an edit changed: the size of the rest of the
    // document does not take it away.
    doc.external
        .push("x".repeat(nosos_core::edit::MAX_HISTORY_BYTES).into());
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::from_document(doc), None)
        .unwrap()
        .attach(&ui);
    let send = |cmd: &str, value: &str| ui.invoke_dispatch(cmd.into(), value.into());
    send("text", "keep");
    assert!(ui.get_state().undo);
    send("undo", "");
    assert_eq!(editor.borrow().session().full_text(), "");
    send("redo", "");
    assert_eq!(editor.borrow().session().full_text(), "keep");
    send("all", "");
    let rev = editor.borrow().session().revision();
    // One grapheme exceeding the shaper's limit passes the aggregate edit limits.
    send("text", &format!("x{}", "\u{301}".repeat(1024)));
    assert!(!ui.get_notice().is_empty());
    assert_eq!(editor.borrow().session().revision(), rev);
    assert_eq!(editor.borrow().session().full_text(), "keep");
    assert!(ui.get_state().dirty && ui.get_state().undo);
    for ext in ["txt", "docx"] {
        let path =
            std::env::temp_dir().join(format!("nosos-rollback-{}.{ext}", std::process::id()));
        send("write", path.to_str().unwrap());
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        if ext == "txt" {
            assert!(String::from_utf8(bytes).unwrap().contains("keep"));
        } else {
            assert_eq!(EditSession::open(&bytes).unwrap().full_text(), "keep");
        }
    }
    send("text", "replacement");
    assert_eq!(editor.borrow().session().full_text(), "replacement");
    // Undo takes back each edit in turn, and nothing of the refused one.
    for text in ["keep", ""] {
        assert!(ui.get_state().undo);
        send("undo", "");
        assert_eq!(editor.borrow().session().full_text(), text);
    }
    assert!(!ui.get_state().undo);
}

#[test]
fn an_edit_larger_than_the_undo_budget_is_kept_without_undo() {
    i_slint_backend_testing::init_no_event_loop();
    let mut doc = EditSession::new_blank(false).document().clone();
    let mut large = doc.blocks[0].clone();
    let Block::Paragraph(p) = &mut large else {
        panic!()
    };
    // One paragraph alone is more than undo may keep.
    p.runs = vec![nosos_core::Run {
        text: "large".into(),
        format: nosos_core::Format {
            link: Some("x".repeat(nosos_core::edit::MAX_HISTORY_BYTES).into()),
            ..Default::default()
        },
        picture: None,
    }];
    doc.blocks.push(large);
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::from_document(doc), None)
        .unwrap()
        .attach(&ui);
    let send = |cmd: &str, value: &str| ui.invoke_dispatch(cmd.into(), value.into());
    let text = || editor.borrow().session().full_text();
    // An edit beside it can be undone.
    send("text", "keep");
    assert!(ui.get_state().undo);

    // An edit of it that cannot be laid out is refused. The undo step from
    // before is still there, and works.
    send("all", "");
    send("text", &format!("x{}", "\u{301}".repeat(1024)));
    assert!(!ui.get_notice().is_empty());
    assert_eq!(text(), "keep\nlarge");
    assert!(ui.get_state().undo);
    send("undo", "");
    assert_eq!(text(), "\nlarge");
    send("redo", "");
    assert_eq!(text(), "keep\nlarge");

    // One that can be laid out stays. Its old text is too large to keep, so
    // no undo is offered, and asking for it changes nothing.
    send("all", "");
    send("text", "replacement");
    assert_eq!(text(), "replacement");
    assert!(ui.get_state().dirty && !ui.get_state().undo && !ui.get_state().redo);
    send("undo", "");
    assert_eq!(text(), "replacement");
    let path = std::env::temp_dir().join(format!("nosos-budget-{}.docx", std::process::id()));
    send("write", path.to_str().unwrap());
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(
        EditSession::open(&bytes).unwrap().full_text(),
        "replacement"
    );

    // The next edit can be undone again.
    send("text", " more");
    assert!(ui.get_state().undo);
    send("undo", "");
    assert_eq!(text(), "replacement");
}

// The high-level element query API needs SLINT_EMIT_DEBUG_INFO. Walk the
// actual accessibility properties instead, including in release builds.
fn try_accessible(ui: &EditorWindow, label: &str, role: AccessibleRole) -> Option<ItemRc> {
    use std::ops::ControlFlow;
    let window = WindowInner::from_pub(ui.window());
    let find = |root: ItemRc| {
        root.visit_descendants(|item| {
            if item.accessible_role() == role
                && item
                    .accessible_string_property(AccessibleStringProperty::Label)
                    .is_some_and(|s| s == label)
            {
                ControlFlow::Break(item.clone())
            } else {
                ControlFlow::Continue(())
            }
        })
    };
    find(ItemRc::new_root(window.component())).or_else(|| {
        window
            .active_popups()
            .iter()
            .find_map(|popup| find(ItemRc::new_root(popup.component.clone())))
    })
}

fn accessible(ui: &EditorWindow, label: &str, role: AccessibleRole) -> ItemRc {
    try_accessible(ui, label, role).unwrap_or_else(|| panic!("missing {label}"))
}

#[test]
fn native_composition_commits_once_and_flushes_before_commands() {
    use i_slint_core::input::{InternalKeyEvent, KeyEventType};
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    let input = |preedit: &str, commit: &str| {
        let mut event = InternalKeyEvent {
            event_type: if commit.is_empty() {
                KeyEventType::UpdateComposition
            } else {
                KeyEventType::CommitComposition
            },
            preedit_text: preedit.into(),
            ..Default::default()
        };
        event.key_event.text = commit.into();
        ui.window().dispatch_event(WindowEvent::internal(event));
    };
    let text = || editor.borrow().session().full_text();
    ui.set_more_open(true);
    input("first", "");
    for label in ["حفظ", "تراجع"] {
        let button = accessible(&ui, label, AccessibleRole::Button);
        assert_eq!(
            button
                .accessible_string_property(AccessibleStringProperty::Enabled)
                .unwrap(),
            "true"
        );
    }
    key(&ui, Key::Escape);
    assert!(!ui.get_state().dirty);
    key(&ui, "ab");
    key(&ui, Key::LeftArrow);
    input("k", "");
    input("ka", "");
    assert_eq!(text(), "ab");
    input("", "か");
    assert_eq!(text(), "aかb");
    shortcut(&ui, "z");
    assert_eq!(text(), "ab");
    input("漢", "");
    shortcut(&ui, "s");
    assert_eq!(ui.get_dialog(), "save");
    assert_eq!(text(), "a漢b");
    ui.invoke_dispatch("cancel".into(), "".into());
    input("字", "");
    shortcut(&ui, "z");
    assert_eq!(text(), "a漢b");
    shortcut(&ui, "y");
    assert_eq!(text(), "a漢字b");
    input("ع", "");
    shortcut(&ui, "a");
    assert_eq!(text(), "a漢字عb");
    input("discard", "");
    key(&ui, Key::Escape);
    assert_eq!(text(), "a漢字عb");
    input("ب", "");
    input("", "بِ");
    assert_eq!(text(), "بِ");
    ui.hide().unwrap();
}

#[test]
fn accessible_actions_edit_the_active_paragraph_and_follow_ui_language() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    let find = |label: &str, role| accessible(&ui, label, role);
    let input = find("نص المستند", AccessibleRole::TextInput);
    input.accessible_action(&AccessibilityAction::SetValue("aبc".into()));
    let value = || {
        input
            .accessible_string_property(AccessibleStringProperty::Value)
            .unwrap()
    };
    assert_eq!(value(), "aبc");
    input.accessible_action(&AccessibilityAction::SetSelectionOffsets(3, 1));
    {
        let field = input.downcast::<i_slint_core::items::TextInput>().unwrap();
        let field = field.as_pin_ref();
        assert_eq!(field.anchor_position(&value()), 3);
        assert_eq!(field.cursor_position(&value()), 1);
    }
    key(&ui, "X");
    assert_eq!(editor.borrow().session().full_text(), "aXc");
    shortcut(&ui, "z");
    key(&ui, "Y");
    assert_eq!(value(), "aYc");
    ui.set_more_open(true);
    ui.set_inspector_open(true);
    for label in [
        "غامق",
        "مائل",
        "تسطير",
        "يتوسطه خط",
        "محاذاة إلى البداية",
        "توسيط",
        "محاذاة إلى النهاية",
        "ضبط النص",
        "قائمة نقطية",
        "قائمة مرقمة",
        "من اليمين إلى اليسار",
        "من اليسار إلى اليمين",
        "نوع الخط",
        "أحجام شائعة",
        "لون النص",
        "تباعد الأسطر",
    ] {
        find(label, AccessibleRole::Button);
    }
    // A size is typed: its box is a field, with the list of sizes beside it.
    find("حجم الخط", AccessibleRole::TextInput);
    ui.invoke_dispatch("language".into(), "".into());
    find("Document text", AccessibleRole::TextInput);
    find("Bold", AccessibleRole::Button);
    let style = find("Paragraph style", AccessibleRole::Button);
    assert_eq!(
        style
            .accessible_string_property(AccessibleStringProperty::Value)
            .unwrap(),
        "Normal"
    );
    style.accessible_action(&AccessibilityAction::Default);
    find("Heading 1", AccessibleRole::ListItem).accessible_action(&AccessibilityAction::Default);
    assert_eq!(ui.get_state().heading, 1);
    ui.hide().unwrap();
}

#[test]
fn exceeding_page_limit_preserves_undo_and_redo_branches() {
    i_slint_backend_testing::init_no_event_loop();
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks
        .extend(std::iter::repeat_n(Block::Break, nosos_core::MAX_PAGES - 1));
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::from_document(doc), None)
        .unwrap()
        .attach(&ui);
    let send = |cmd: &str, value: &str| ui.invoke_dispatch(cmd.into(), value.into());
    send("text", "first");
    send("text", "second");
    send("undo", "");
    assert_eq!(ui.get_state().pages, nosos_core::MAX_PAGES as i32);
    send("break", "");
    assert!(!ui.get_notice().is_empty());
    assert_eq!(ui.get_state().pages, nosos_core::MAX_PAGES as i32);
    assert_eq!(ui.get_state().page, 0);
    assert!(ui.get_state().undo && ui.get_state().redo);
    send("redo", "");
    assert_eq!(
        editor.borrow().session().paragraph_text(0).unwrap(),
        "firstsecond"
    );
    send("undo", "");
    send("undo", "");
    assert!(!ui.get_state().dirty);
}

#[test]
fn save_as_and_export_refused_inside_default_install_dir() {
    i_slint_backend_testing::init_no_event_loop();
    let Ok(install_dir) = maktab_kit::update::default_install_dir("Nosos") else {
        return;
    };
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let _editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_dispatch("text".into(), "protect me".into());
    assert!(ui.get_state().dirty);

    let inside_docx = install_dir
        .join("__nosos_test_never_created__")
        .join("doc.docx");
    ui.set_dialog("save".into());
    ui.invoke_dispatch(
        "write".into(),
        inside_docx.to_string_lossy().as_ref().into(),
    );
    assert!(ui.get_state().dirty);
    assert!(!inside_docx.exists());
    assert!(
        ui.get_notice().contains("installation folder"),
        "expected EN install-dir refusal notice, got: {}",
        ui.get_notice()
    );

    // Switch to Arabic and verify export refusal notice is localized too.
    ui.invoke_dispatch("language".into(), "".into());
    ui.set_dialog("export".into());
    let inside_txt = install_dir
        .join("__nosos_test_never_created__")
        .join("doc.txt");
    ui.invoke_dispatch("write".into(), inside_txt.to_string_lossy().as_ref().into());
    assert!(ui.get_state().dirty);
    assert!(!inside_txt.exists());
    assert!(
        ui.get_notice().contains("مجلد تثبيت «نصوص»"),
        "expected AR install-dir refusal notice, got: {}",
        ui.get_notice()
    );
    ui.hide().unwrap();
}

#[test]
fn inspector_captions_show_only_the_active_language() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let _editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.set_inspector_open(true);
    let ar = ["الخط", "الفقرة", "لون النص"];
    let en = ["Typography", "Paragraph", "Ink"];

    ui.set_ui_rtl(true);
    for label in ar {
        assert!(
            try_accessible(&ui, label, AccessibleRole::Text).is_some(),
            "expected Arabic caption {label:?}"
        );
    }
    for label in en {
        assert!(
            try_accessible(&ui, label, AccessibleRole::Text).is_none(),
            "unexpected English caption {label:?} in Arabic UI"
        );
    }

    ui.set_ui_rtl(false);
    for label in en {
        assert!(
            try_accessible(&ui, label, AccessibleRole::Text).is_some(),
            "expected English caption {label:?}"
        );
    }
    for label in ar {
        assert!(
            try_accessible(&ui, label, AccessibleRole::Text).is_none(),
            "unexpected Arabic caption {label:?} in English UI"
        );
    }
    ui.hide().unwrap();
}

#[test]
fn alexandria_mixed_script_round_trip() {
    use nosos_text::{measure, ttf_parser::GlyphId, Font, Span, Style};
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::new_blank(true), None)
        .unwrap()
        .attach(&ui);
    let send = |cmd: &str, value: &str| ui.invoke_dispatch(cmd.into(), value.into());
    let text = "بيبي فَنٌّ يُحَيِّي Studio 123";
    send("font", "Alexandria");
    send("text", text);
    let bytes = nosos_core::write::write_docx(editor.borrow().session().document()).unwrap();
    let reopened = nosos_core::parse(&bytes).unwrap();
    let Block::Paragraph(p) = &reopened.blocks[0] else {
        panic!()
    };
    let format = &p.runs[0].format;
    assert_eq!(&*format.font, "Alexandria");
    assert_eq!(&*format.cs_font, "Alexandria");
    let mut widths = vec![];
    for bold in [false, true] {
        let font = Font::resolve("Alexandria", bold, false);
        assert!(font.is_alexandria());
        let span = Span {
            range: 0..text.len(),
            style: Style {
                font,
                size: 24.,
                ..Default::default()
            },
        };
        let line = measure(text, &[span], Default::default()).unwrap();
        widths.push(line.width);
        let face = font.try_face().unwrap();
        let isolated = face.glyph_index('ب').unwrap().0;
        assert!(line.glyphs.iter().any(|g| g.byte == 0 && g.id != isolated));
        assert!(line.glyphs.iter().any(|g| g.advance == 0. && g.y != 0.));
        let latin: Vec<_> = line
            .glyphs
            .iter()
            .filter(|g| g.byte >= text.find("Studio").unwrap())
            .map(|g| g.byte)
            .collect();
        assert!(latin.len() >= 9 && latin.windows(2).all(|w| w[0] < w[1]));
        for g in line.glyphs {
            assert_eq!(g.font, font);
            assert_ne!(g.id, 0);
            if let Some(b) = face.glyph_bounding_box(GlyphId(g.id)) {
                let scale = g.size * g.fit / f32::from(face.units_per_em());
                assert!(f32::from(b.y_max) * scale - g.y <= line.metrics.ascent + 0.01);
                assert!(g.y - f32::from(b.y_min) * scale <= line.metrics.descent + 0.01);
            }
        }
    }
    assert_ne!(widths[0], widths[1]);
}

#[test]
fn thousand_page_document_edits_first_and_last_page_smoothly() {
    i_slint_backend_testing::init_no_event_loop();
    let mut doc = EditSession::new_blank(true).document().clone();
    doc.blocks.clear();
    for i in 0..1_000usize {
        if i > 0 {
            doc.blocks.push(Block::Break);
        }
        doc.blocks
            .push(Block::Paragraph(Box::new(nosos_core::Paragraph {
                format: nosos_core::Format {
                    bidi: Some(true),
                    rtl: true,
                    ..Default::default()
                },
                runs: vec![nosos_core::Run {
                    text: format!("الصفحة {i} من المستند الطويل"),
                    format: nosos_core::Format {
                        rtl: true,
                        ..Default::default()
                    },
                    picture: None,
                }],
            })));
    }
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::from_document(doc), None)
        .unwrap()
        .attach(&ui);
    let send = |cmd: &str, value: &str| ui.invoke_dispatch(cmd.into(), value.into());
    assert!(ui.get_notice().is_empty());
    assert_eq!(ui.get_state().pages, 1_000);
    assert_eq!(ui.get_state().page, 0);

    // Type on page 0 without laying out all 1,000 pages.
    send("text", "بداية ");
    assert!(ui.get_notice().is_empty());
    assert!(editor
        .borrow()
        .session()
        .paragraph_text(0)
        .unwrap()
        .starts_with("بداية "));

    // Jump to the final page (page 999) and edit it too.
    send("page", "999");
    assert_eq!(ui.get_state().page, 999);
    send("text", "ختام ");
    assert!(ui.get_notice().is_empty());
    let last_block = editor.borrow().session().block_count() - 1;
    assert!(editor
        .borrow()
        .session()
        .paragraph_text(last_block)
        .unwrap()
        .starts_with("ختام "));

    // Undo and redo both work cleanly on the 1,000-page document.
    send("undo", "");
    assert!(!editor
        .borrow()
        .session()
        .paragraph_text(last_block)
        .unwrap()
        .starts_with("ختام "));
    send("redo", "");
    assert!(editor
        .borrow()
        .session()
        .paragraph_text(last_block)
        .unwrap()
        .starts_with("ختام "));

    // Save to DOCX and verify nothing was lost.
    let saved = nosos_core::write::write_docx(editor.borrow().session().document()).unwrap();
    let reopened = nosos_core::parse(&saved).unwrap();
    assert!(!reopened.truncated);
    let rs = EditSession::from_document(reopened);
    assert!(rs.paragraph_text(0).unwrap().starts_with("بداية "));
    assert!(rs
        .paragraph_text(rs.block_count() - 1)
        .unwrap()
        .starts_with("ختام "));
    ui.hide().unwrap();
}

#[test]
fn list_keys_and_arabic_restart_are_undoable() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::new_blank(true), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    let send = |cmd: &str, arg: &str| ui.invoke_dispatch(cmd.into(), arg.into());
    send("text", "بند");
    send("list-style", "hindiNumbers");
    key(&ui, Key::Tab);
    assert_eq!(ui.get_state().list_level, 2);
    key(&ui, Key::Backtab);
    assert_eq!(ui.get_state().list_level, 1);
    key(&ui, Key::F8);
    assert_eq!(ui.get_dialog(), "lists");
    accessible(&ui, "إعادة الترقيم من", AccessibleRole::TextInput);
    send("cancel", "");
    send("list-restart", "١٢");
    assert_eq!(editor.borrow().session().full_text(), "١٢.  بند");
    send("undo", "");
    assert_eq!(editor.borrow().session().full_text(), "١.  بند");
    send("redo", "");
    assert_eq!(editor.borrow().session().full_text(), "١٢.  بند");
}

#[test]
fn review_is_bilingual_keyboard_accessible_and_read_only() {
    use slint::Model;
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};
    i_slint_backend_testing::init_no_event_loop();
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:del w:id="1" w:author="Ada" w:date="2025-02-03T10:11:12Z"><w:r><w:delText>past</w:delText></w:r></w:del><w:ins w:id="2" w:author="Jo"><w:r><w:t>present</w:t></w:r></w:ins></w:p></w:body></w:document>"#).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    let ui = EditorWindow::new().unwrap();
    let controller = EditorController::new(EditSession::open(&bytes).unwrap(), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    let original = controller.borrow().session().full_text();
    for (rtl, kind) in [(false, "Deleted"), (true, "حذف")] {
        ui.set_ui_rtl(rtl);
        ui.invoke_dispatch("review".into(), "".into());
        assert_eq!(ui.get_dialog(), "review");
        let projection = nosos_core::review::Review::new(
            controller.borrow().session().document(),
            nosos_core::review::View::All,
        );
        let pages = nosos_core::layout(&projection.document).unwrap();
        let page = &pages[0];
        let rect = page
            .items
            .iter()
            .find_map(|item| match item {
                nosos_core::Item::Link(rect, link) if link.as_ref() == "review:0" => Some(rect),
                _ => None,
            })
            .unwrap();
        ui.invoke_command(
            "review".into(),
            format!(
                "hover {} {}",
                (rect.x + rect.w / 2.) / page.width,
                (rect.y + rect.h / 2.) / page.height
            )
            .into(),
        );
        assert!(ui.get_review_hover().contains("Ada"));
        let items = ui.get_review_items();
        assert_eq!(items.row_count(), 2);
        let label = items.row_data(0).unwrap();
        assert!(
            label.contains(kind) && label.contains("Ada") && label.contains("2025-02-03T10:11:12Z")
        );
        accessible(&ui, &label, AccessibleRole::Text);
        let review = |arg: &str| ui.invoke_command("review".into(), arg.into());
        review("next");
        assert_eq!(ui.get_review_index(), 1);
        review("prev");
        assert_eq!(ui.get_review_index(), 0);
        review("2");
        assert!(!ui.get_review_text().contains("past"));
        review("3");
        assert!(!ui.get_review_text().contains("present"));
        key(&ui, Key::Escape);
        assert_eq!(ui.get_dialog(), "");
        assert!(!ui.get_state().dirty);
        assert_eq!(controller.borrow().session().full_text(), original);
    }
}

fn review_chord(ui: &EditorWindow, modifier: Key, letter: &str) {
    let modifier = SharedString::from(modifier);
    for k in [SharedString::from(Key::Control), modifier.clone()] {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: k });
    }
    key(ui, letter);
    for k in [modifier, SharedString::from(Key::Control)] {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: k });
    }
}
#[test]
fn bilingual_review_keyboard_and_accessibility_actions() {
    use slint::Model;
    i_slint_backend_testing::init_no_event_loop();
    for rtl in [false, true] {
        let ui = EditorWindow::new().unwrap();
        let controller = EditorController::new(EditSession::new_blank(rtl), None)
            .unwrap()
            .attach(&ui);
        ui.set_ui_rtl(rtl);
        ui.show().unwrap();
        ui.invoke_focus_editor();
        let press = |en: &str, ar: &str| {
            let label = if rtl { ar } else { en };
            accessible(&ui, label, AccessibleRole::Button)
                .accessible_action(&AccessibilityAction::Default);
        };
        let send = |cmd: &str, arg: &str| ui.invoke_dispatch(cmd.into(), arg.into());
        send("text", "abc");
        review_chord(&ui, Key::Alt, "m");
        assert_eq!(ui.get_dialog(), "comments");
        ui.set_destination("ملاحظة".into());
        press("Add Comment", "إضافة تعليق");
        assert_eq!(ui.get_review_items().row_count(), 1);
        ui.set_destination("response".into());
        press("Reply", "رد");
        assert_eq!(ui.get_review_items().row_count(), 2);
        press("Previous Comment", "التعليق السابق");
        assert_eq!(ui.get_review_index(), 0);
        press("Resolve / Reopen", "حل أو إعادة فتح");
        assert!(controller.borrow().session().comments().unwrap()[0].resolved);
        press("Resolve / Reopen", "حل أو إعادة فتح");
        assert!(!controller.borrow().session().comments().unwrap()[0].resolved);
        press("Next Comment", "التعليق التالي");
        assert_eq!(ui.get_review_index(), 1);
        key(&ui, Key::Escape);
        assert_eq!(ui.get_dialog(), "");
        ui.invoke_focus_editor();
        review_chord(&ui, Key::Shift, "E");
        assert!(ui.get_tracking());
        send("text", "A");
        send("text", "B");
        review_chord(&ui, Key::Shift, "E");
        assert!(!ui.get_tracking());
        send("review", "");
        assert_eq!(ui.get_review_items().row_count(), 2);
        press("Next Change", "التغيير التالي");
        assert_eq!(ui.get_review_index(), 1);
        press("Previous Change", "التغيير السابق");
        assert_eq!(ui.get_review_index(), 0);
        press("Accept", "قبول");
        assert_eq!(ui.get_review_items().row_count(), 1);
        press("Reject", "رفض");
        assert_eq!(ui.get_review_items().row_count(), 0);
        key(&ui, Key::Escape);
        send("undo", "");
        send("undo", "");
        send("review", "");
        press("Reject all", "رفض الكل");
        assert_eq!(ui.get_review_items().row_count(), 0);
        key(&ui, Key::Escape);
        send("undo", "");
        send("review", "");
        assert_eq!(ui.get_review_items().row_count(), 2);
        press("Accept all", "قبول الكل");
        assert_eq!(ui.get_review_items().row_count(), 0);
        ui.hide().unwrap();
    }
}

#[test]
fn a_review_without_a_word_package_is_saved_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    for rtl in [false, true] {
        let mut session = EditSession::new_blank(rtl);
        session
            .insert_text(Default::default(), "text", None, false)
            .unwrap();
        session.set_tracking(true).unwrap();
        session
            .insert_text(Default::default(), "new ", None, false)
            .unwrap();
        let mut doc = session.document().clone();
        doc.origin = None;
        let ui = EditorWindow::new().unwrap();
        let _editor = EditorController::new(EditSession::from_document(doc), None)
            .unwrap()
            .attach(&ui);
        ui.set_ui_rtl(rtl);
        let name = format!("nosos-review-save-{}-{rtl}.docx", std::process::id());
        let path = std::env::temp_dir().join(name);
        ui.invoke_dispatch("write".into(), path.to_string_lossy().as_ref().into());
        assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        let saved = EditSession::open(&bytes).unwrap();
        assert!(saved.document().has_revisions && saved.document().track_changes);
        assert_eq!(saved.full_text(), "new text");
    }
}

#[test]
fn a_save_that_would_lose_an_object_writes_nothing() {
    i_slint_backend_testing::init_no_event_loop();
    let source = {
        use std::io::{Cursor, Write};
        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, text) in [
            ("mimetype", "application/vnd.oasis.opendocument.text"),
            (
                "content.xml",
                r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:xlink="http://www.w3.org/1999/xlink"><office:body><office:text><text:p>text <draw:frame><draw:object xlink:href="./Object 1"/></draw:frame></text:p></office:text></office:body></office:document-content>"#,
            ),
            (
                "Object 1/content.xml",
                r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"><office:body><office:chart/></office:body></office:document-content>"#,
            ),
        ] {
            zip.start_file(name, stored).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    };
    let folder = std::env::temp_dir().join(format!("nosos-object-save-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let (own, there) = (folder.join("own.odt"), folder.join("there.docx"));
    std::fs::write(&own, &source).unwrap();
    std::fs::write(&there, "what was there").unwrap();
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::from_file(&own, &source, false, false)
        .unwrap()
        .attach(&ui);
    ui.set_ui_rtl(false);
    assert!(editor.borrow().session().document().undrawn);
    ui.invoke_dispatch("text".into(), "new ".into());
    assert!(ui.get_state().dirty);
    let text = editor.borrow().session().full_text();
    for path in [folder.join("new.docx"), there.clone()] {
        ui.set_dialog("save-as".into());
        ui.invoke_dispatch("write".into(), path.to_string_lossy().as_ref().into());
        assert!(!ui.get_notice().is_empty());
        assert!(ui.get_state().dirty);
        assert_eq!(ui.get_state().name, "own.odt");
        assert_eq!(editor.borrow().session().full_text(), text);
    }
    assert!(!folder.join("new.docx").exists());
    assert_eq!(std::fs::read(&there).unwrap(), b"what was there");
    assert!(std::fs::read(&own).unwrap() == source);
    // Nothing else was left beside them.
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
    std::fs::remove_dir_all(folder).unwrap();
}

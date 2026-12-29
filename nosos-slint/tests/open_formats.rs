// SPDX-License-Identifier: MPL-2.0
//! The open formats in the window: OpenDocument, Markdown and plain text files
//! are saved back as what they are, every dialog offers them in both
//! languages, and new documents can start as one of them.
use maktab_kit::{
    files::{self, Answer},
    settings,
    shared::{Choices, Language, Theme},
};
use nosos_slint::{
    default_format,
    nosos_core::{
        edit::{DocPos, EditSession},
        parse_as,
        write::write_as,
        DocumentFormat,
    },
    set_default_format, Desktop, EditorController, EditorWindow, MaktabSettings, SettingsWindow,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, SharedString,
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

type Editor = Rc<RefCell<EditorController>>;

/// Not the system's temporary folder: files there can be copies that do not
/// last.
fn folder(name: &str) -> PathBuf {
    let path =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("open-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn show(editor: EditorController) -> (EditorWindow, Editor) {
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(false);
    let editor = editor.attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    (ui, editor)
}

fn open(path: &Path) -> (EditorWindow, Editor) {
    let bytes = fs::read(path).unwrap();
    show(EditorController::from_file(path, &bytes, false, false).unwrap())
}

fn blank(rtl: bool, settings: &Path) -> EditorController {
    EditorController::new(EditSession::new_blank(rtl), None)
        .unwrap()
        .with_settings(settings)
}

fn act(ui: &EditorWindow, name: &str, value: &str) {
    ui.invoke_dispatch(name.into(), value.into())
}

fn save(ui: &EditorWindow) {
    let control: SharedString = Key::Control.into();
    let window = ui.window();
    for text in [control.clone(), "s".into()] {
        window.dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in ["s".into(), control] {
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
}

/// The text of a document that has the format its extension says.
fn text(path: &Path) -> String {
    let extension = path.extension().unwrap().to_str().unwrap();
    let doc = parse_as(&fs::read(path).unwrap(), extension).unwrap();
    assert_eq!(
        Some(doc.format),
        DocumentFormat::from_extension(extension),
        "{extension}"
    );
    EditSession::from_document(doc).full_text()
}

fn sample(format: DocumentFormat) -> Vec<u8> {
    let mut edit = EditSession::new_blank(true);
    edit.insert_text(DocPos::new(0, 0), "نص", None, false)
        .unwrap();
    write_as(edit.document(), format).unwrap()
}

#[test]
fn every_open_file_is_saved_back_as_what_it_is() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("in-place");
    for ext in ["odt", "fodt", "md", "markdown", "txt", "rtf", "docx"] {
        let path = folder.join(format!("letter.{ext}"));
        let format = DocumentFormat::from_extension(ext).unwrap();
        fs::write(&path, sample(format)).unwrap();
        let (ui, _editor) = open(&path);
        assert_eq!(ui.get_state().protection, "", "{ext}");
        act(&ui, "text", "س");
        save(&ui);
        assert_eq!(
            (ui.get_dialog(), ui.get_notice()),
            Default::default(),
            "{ext}"
        );
        assert!(!ui.get_state().dirty, "{ext}");
        assert_eq!(text(&path).trim_end(), "سنص", "{ext}");
        // Under another name it is offered as the same.
        act(&ui, "save-as", "");
        let offered = PathBuf::from(ui.get_destination().as_str());
        let offered = offered.extension().unwrap().to_str().unwrap();
        assert_eq!(DocumentFormat::from_extension(offered), Some(format));
        ui.hide().unwrap();
    }
    let markdown = fs::read_to_string(folder.join("letter.md")).unwrap();
    assert_eq!(markdown, "سنص\n");
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn only_what_was_edited_changes_in_a_markdown_file() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("markdown");
    let path = folder.join("notes.md");
    fs::write(&path, "Title\r\n=====\r\n\r\n* one\r\n* two\r\n").unwrap();
    let (ui, _editor) = open(&path);
    act(&ui, "text", "A ");
    save(&ui);
    assert_eq!((ui.get_dialog(), ui.get_notice()), Default::default());
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.starts_with("# A Title\r\n"), "{saved:?}");
    assert!(saved.ends_with("* one\r\n* two\r\n"), "{saved:?}");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn save_as_goes_on_with_the_text_file_and_export_does_not() {
    i_slint_backend_testing::init_no_event_loop();
    for (arabic, told) in [(false, "page layout"), (true, "تخطيط الصفحة")] {
        let folder = folder(if arabic { "save-as-ar" } else { "save-as-en" });
        let word = folder.join("letter.docx");
        let original = sample(DocumentFormat::Word);
        fs::write(&word, &original).unwrap();
        let (ui, _editor) = open(&word);
        ui.set_ui_rtl(arabic);
        for ext in ["md", "txt"] {
            // An export leaves the document where it is.
            act(&ui, "text", "س");
            let copy = folder.join(format!("copy.{ext}"));
            act(&ui, "export", "");
            act(&ui, "extension", ext);
            act(&ui, "write", copy.to_str().unwrap());
            assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
            assert!(ui.get_state().dirty);
            assert!(text(&copy).contains("نص"));
            // A save goes on with the new file, and says what is not in it.
            let path = folder.join(format!("letter.{ext}"));
            act(&ui, "save-as", "");
            act(&ui, "extension", ext);
            assert!(ui.get_destination().ends_with(ext));
            act(&ui, "write", path.to_str().unwrap());
            assert_eq!(ui.get_dialog(), "");
            assert_eq!(ui.get_state().name, format!("letter.{ext}"));
            assert!(!ui.get_state().dirty);
            if ext == "md" {
                assert!(ui.get_notice().contains(told), "{}", ui.get_notice());
            }
            act(&ui, "text", "ق");
            save(&ui);
            assert!(!ui.get_state().dirty, "{}", ui.get_notice());
            assert!(text(&path).contains('ق'));
        }
        assert_eq!(fs::read(&word).unwrap(), original);
        // And back to a Word file, which is one again.
        act(&ui, "save-as", "");
        act(&ui, "extension", "docx");
        let back = folder.join("back.docx");
        act(&ui, "write", back.to_str().unwrap());
        assert!(text(&back).contains("نص"));
        ui.hide().unwrap();
        fs::remove_dir_all(folder).unwrap();
    }
}

#[test]
fn an_opendocument_template_starts_a_new_document() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("template");
    let path = folder.join("form.ott");
    let bytes = sample(DocumentFormat::OpenDocumentTemplate);
    fs::write(&path, &bytes).unwrap();
    let (ui, _editor) = open(&path);
    assert!(!ui.get_state().stored && ui.get_state().dirty);
    save(&ui);
    assert_eq!(ui.get_dialog(), "save");
    assert!(ui.get_destination().ends_with(".odt"));
    let copy = folder.join("form.odt");
    act(&ui, "write", copy.to_str().unwrap());
    assert_eq!(text(&copy), "نص");
    // Any document can be saved as a template, or as one XML file.
    for ext in ["ott", "fodt"] {
        act(&ui, "save-as", "");
        act(&ui, "extension", ext);
        let to = folder.join(format!("again.{ext}"));
        act(&ui, "write", to.to_str().unwrap());
        assert_eq!(ui.get_dialog(), "", "{}", ui.get_notice());
        assert_eq!(text(&to), "نص");
    }
    assert_eq!(fs::read(&path).unwrap(), bytes);
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_file_named_as_another_kind_is_not_saved_over() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("named");
    for (name, format) in [
        ("word.md", DocumentFormat::Word),
        ("open.txt", DocumentFormat::OpenDocument),
        ("flat.odt", DocumentFormat::FlatOpenDocument),
    ] {
        let path = folder.join(name);
        fs::write(&path, sample(format)).unwrap();
        let (ui, _editor) = open(&path);
        assert_eq!(ui.get_state().protection, "format", "{name}");
        act(&ui, "save-as", "");
        let offered = PathBuf::from(ui.get_destination().as_str());
        assert_eq!(
            offered.extension().unwrap().to_str(),
            Some(format.extension()),
            "{name}"
        );
        ui.hide().unwrap();
    }
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn every_dialog_offers_the_open_formats_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let settings = folder("dialogs");
    for arabic in [false, true] {
        let editor = blank(arabic, &settings).with_desktop(Desktop {
            pick: true,
            ..Desktop::default()
        });
        let (ui, _editor) = show(editor);
        ui.set_ui_rtl(arabic);
        let word = |en: &'static str, ar: &'static str| if arabic { ar } else { en };
        let names = [
            ("odt", "OpenDocument"),
            ("fodt", "OpenDocument"),
            ("ott", word("OpenDocument template", "قالب OpenDocument")),
            ("md", "Markdown"),
            ("txt", word("Plain text", "نص عادي")),
        ];
        files::stand_in_save(move |save| {
            for (ext, name) in names {
                let kind = save.kinds.iter().find(|kind| kind.1 == [ext]);
                assert!(kind.is_some_and(|kind| kind.0.contains(name)), "{ext}");
            }
            Answer::Cancelled
        });
        act(&ui, "save-as", "");
        act(&ui, "export", "");
        files::stand_in(|ask| {
            for ext in ["odt", "fodt", "ott", "md", "markdown", "txt"] {
                assert!(ask.kinds[0].1.iter().any(|e| e == ext), "{ext}");
            }
            Answer::Cancelled
        });
        act(&ui, "open", "");
        act(&ui, "file-tools", "insert");
        act(&ui, "file-browse", "original");
        act(&ui, "cancel", "");
        // A name the app cannot save: it says which it can.
        files::stand_in_save(|_| Answer::Unavailable);
        act(&ui, "save-as", "");
        act(&ui, "write", settings.join("a.pdf").to_str().unwrap());
        for ext in [".docx", ".odt", ".fodt", ".ott", ".md", ".txt"] {
            assert!(ui.get_notice().contains(ext), "{}", ui.get_notice());
        }
        ui.hide().unwrap();
    }
    fs::remove_dir_all(settings).unwrap();
}

#[test]
fn a_markdown_file_goes_into_the_document() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("insert");
    let path = folder.join("part.md");
    fs::write(&path, "# عنوان\n\n- بند\n").unwrap();
    let (ui, editor) = show(blank(true, &folder));
    act(&ui, "file-tools", "insert");
    ui.set_file_original(path.to_str().unwrap().into());
    act(&ui, "file-apply", "");
    assert_eq!(ui.get_dialog(), "", "{}", ui.get_file_error());
    let text = editor.borrow().session().full_text();
    assert!(text.contains("عنوان") && text.contains("بند"), "{text}");
    assert!(!text.contains('#'), "{text}");
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_default_format_is_that_of_new_documents_only() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder("default");
    let kept = folder.join("settings");
    assert_eq!(default_format(&kept), DocumentFormat::Word);
    // What another program wrote there does not count.
    fs::create_dir_all(&kept).unwrap();
    fs::write(kept.join("default-format.txt"), "exe").unwrap();
    assert_eq!(default_format(&kept), DocumentFormat::Word);
    let word = folder.join("letter.docx");
    fs::write(&word, sample(DocumentFormat::Word)).unwrap();
    for (format, ending) in [
        (DocumentFormat::OpenDocument, ".odt"),
        (DocumentFormat::Markdown, ".md"),
        (DocumentFormat::Word, ".docx"),
    ] {
        set_default_format(&kept, format).unwrap();
        assert_eq!(default_format(&kept), format);
        let (ui, _editor) = show(blank(false, &kept));
        act(&ui, "text", "one");
        save(&ui);
        assert_eq!(ui.get_dialog(), "save");
        let offered = ui.get_destination();
        assert!(offered.ends_with(ending), "{offered}");
        let path = folder.join(format!("new{ending}"));
        act(&ui, "write", path.to_str().unwrap());
        assert_eq!(ui.get_state().name, format!("new{ending}"));
        assert_eq!(text(&path).trim_end(), "one");
        ui.hide().unwrap();
        // A file that is there keeps its own.
        let bytes = fs::read(&word).unwrap();
        let editor = EditorController::from_file(&word, &bytes, false, false)
            .unwrap()
            .with_settings(&kept);
        let (ui, _editor) = show(editor);
        act(&ui, "save-as", "");
        assert!(ui.get_destination().ends_with(".docx"));
        ui.hide().unwrap();
    }
    // Only a Word file can have a password.
    set_default_format(&kept, DocumentFormat::Markdown).unwrap();
    let (ui, _editor) = show(blank(false, &kept));
    act(&ui, "text", "one");
    act(&ui, "protect", "");
    act(&ui, "password", "عقد 123");
    act(&ui, "save-as", "");
    assert!(ui.get_destination().ends_with(".docx"));
    ui.hide().unwrap();
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn settings_choose_the_format_of_new_documents() {
    i_slint_backend_testing::init_no_event_loop();
    settings::start_in(
        None,
        Choices {
            language: Some(Language::Arabic),
            theme: Some(Theme::Dark),
            ..Choices::default()
        },
    );
    let kept = folder("settings");
    set_default_format(&kept, DocumentFormat::OpenDocument).unwrap();
    let (ui, _editor) = show(blank(true, &kept));
    // By its command, as by the gear.
    act(&ui, "default-format", "");
    let window = settings::window::<SettingsWindow>().unwrap();
    assert!(window.window().is_visible());
    assert_eq!(window.get_new_format(), 1);
    window.invoke_choose_new_format(2);
    assert_eq!(window.get_new_format(), 2);
    assert!(!window.get_new_format_lost());
    assert_eq!(default_format(&kept), DocumentFormat::Markdown);
    window.invoke_choose_new_format(0);
    assert_eq!(default_format(&kept), DocumentFormat::Word);
    act(&ui, "text", "نص");
    act(&ui, "save-as", "");
    assert!(ui.get_destination().ends_with(".docx"));
    assert!(ui.global::<MaktabSettings>().get_ready());
    window.hide().unwrap();
    ui.hide().unwrap();
    fs::remove_dir_all(kept).unwrap();
}

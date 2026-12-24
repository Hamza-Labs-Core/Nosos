// SPDX-License-Identifier: MPL-2.0
//! Settings and help in the window of Nosos: how they open, that language,
//! theme and page are one choice for all Maktab apps, also while the user
//! types, and that help asks in Nosos before it opens a web page.
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    input::{FocusReason, InternalKeyEvent, KeyEventType},
    items::{AccessibleRole as Role, FocusScope, ItemRc},
    window::WindowInner,
};
use maktab_kit::{
    settings,
    shared::{Choices, Language, Store, Theme},
};
use nosos_slint::{
    nosos_core::edit::EditSession, start_settings, Desktop, EditorController, EditorWindow,
    HelpWindow, KitText, MaktabHelp, PageView, SettingsWindow, Tokens, UpdatePhase,
};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, LogicalPosition, LogicalSize, SharedString,
};
use std::{cell::RefCell, ops::ControlFlow, path::PathBuf, rc::Rc, time::Duration};

type Editor = Rc<RefCell<EditorController>>;

thread_local! {
    static BROWSED: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
}

fn wait(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
}

fn choose(language: Language, theme: Theme) -> Choices {
    Choices {
        language: Some(language),
        theme: Some(theme),
        ..Choices::default()
    }
}

/// A window on a blank document, with settings in memory.
fn window() -> (EditorWindow, Editor) {
    i_slint_backend_testing::init_no_event_loop();
    settings::start_in(None, choose(Language::English, Theme::Light));
    show()
}

fn show() -> (EditorWindow, Editor) {
    let ui = EditorWindow::new().unwrap();
    let editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .with_spelling(false)
        .with_desktop(Desktop {
            browse: |url| {
                BROWSED.with_borrow_mut(|all| all.push(url.to_owned()));
                true
            },
            ..Desktop::default()
        })
        .attach(&ui);
    ui.on_launch(|_| {});
    ui.show().unwrap();
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.invoke_focus_editor();
    wait(1);
    (ui, editor)
}

fn press<T: ComponentHandle>(ui: &T, held: &[Key], text: impl Into<SharedString>) {
    let text = text.into();
    let keys = held.iter().map(|key| SharedString::from(*key));
    let keys: Vec<_> = keys.chain([text]).collect();
    for text in keys.iter().cloned() {
        ui.window().dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in keys.into_iter().rev() {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
    wait(1);
}

fn type_text(ui: &EditorWindow, text: &str) {
    for c in text.chars() {
        press(ui, &[], c);
    }
}

fn click(ui: &EditorWindow, label: &str) {
    let element = labelled(ui, Role::Button, label);
    // Beside the middle, where a button with words has its text.
    let mut at = element.geometry().center();
    at.x = element.geometry().min_x() + 5.;
    let at = element.map_to_native_window(at);
    let position = LogicalPosition::new(at.x, at.y);
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        ui.window().dispatch_event(event);
    }
    wait(1);
}

fn labelled(ui: &EditorWindow, role: Role, label: &str) -> ItemRc {
    ItemRc::new_root(WindowInner::from_pub(ui.window()).component())
        .visit_descendants(|item| {
            let named = item.accessible_role() == role
                && item
                    .accessible_string_property(AccessibleStringProperty::Label)
                    .is_some_and(|s| s == label);
            if named && item.is_visible() {
                ControlFlow::Break(item.clone())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap_or_else(|| panic!("nothing named {label:?}"))
}

/// Give the keyboard to a button of the title bar, as Tab does.
fn focus_button(ui: &EditorWindow, label: &str) {
    let scope = labelled(ui, Role::Button, label)
        .visit_descendants(|item| match item.downcast::<FocusScope>() {
            Some(_) => ControlFlow::Break(item.clone()),
            None => ControlFlow::Continue(()),
        })
        .expect("a focus scope in the button");
    WindowInner::from_pub(ui.window()).set_focus_item(&scope, true, FocusReason::TabNavigation);
    wait(1);
}

/// Whether the Settings or help window shows. Closes it for the next try.
fn shows<T: ComponentHandle + 'static>() -> bool {
    settings::window::<T>().is_some_and(|window| {
        let shown = window.window().is_visible();
        window.hide().unwrap();
        shown
    })
}

fn run_command(ui: &EditorWindow, name: &str) {
    ui.invoke_focus_editor();
    press(ui, &[Key::Alt], "q");
    type_text(ui, name);
    press(ui, &[], Key::Return);
}

#[test]
fn settings_and_help_open_from_buttons_keys_and_commands() {
    let (ui, editor) = window();
    for (language, names, comma) in [
        (Language::English, ["Settings", "Help"], ","),
        // The key of the comma types a letter on an Arabic keyboard.
        (Language::Arabic, ["الإعدادات", "المساعدة"], "و"),
    ] {
        settings::change(choose(language, Theme::Dark));
        wait(1);
        assert_eq!(ui.global::<KitText>().get_settings(), names[0]);
        assert!(!shows::<SettingsWindow>() && !shows::<HelpWindow>());
        click(&ui, names[0]);
        assert!(shows::<SettingsWindow>(), "the gear, {language:?}");
        click(&ui, names[1]);
        assert!(shows::<HelpWindow>(), "the Help button, {language:?}");
        run_command(&ui, names[0]);
        assert!(shows::<SettingsWindow>(), "the command, {language:?}");
        run_command(&ui, names[1]);
        assert!(shows::<HelpWindow>(), "the Help command, {language:?}");

        let places = [
            "the page",
            "the title bar",
            "the commands",
            "the update",
            "a dialog",
            "the paragraph window",
        ];
        for place in places {
            let go = || match place {
                "the page" => ui.invoke_focus_editor(),
                "the title bar" => focus_button(&ui, names[0]),
                "the commands" => {
                    ui.invoke_focus_editor();
                    press(&ui, &[Key::Alt], "q");
                }
                "a dialog" => {
                    ui.invoke_dispatch("export".into(), "".into());
                    assert_eq!(ui.get_dialog(), "export");
                }
                "the paragraph window" => {
                    ui.invoke_dispatch("paragraph".into(), "".into());
                    assert_eq!(ui.get_dialog(), "paragraph");
                }
                _ => {
                    ui.set_update_phase(UpdatePhase::Available);
                    wait(1);
                    assert!(ui.invoke_focus_update_banner());
                    assert!(ui.get_update_banner_has_focus());
                }
            };
            go();
            press(&ui, &[Key::Control], comma);
            assert!(shows::<SettingsWindow>(), "Ctrl+, in {place}, {language:?}");
            assert!(!shows::<HelpWindow>());
            go();
            press(&ui, &[], Key::F1);
            assert!(shows::<HelpWindow>(), "F1 in {place}, {language:?}");
            assert!(!shows::<SettingsWindow>());
            // Word has other commands on these. Nosos has none.
            go();
            for held in [Key::Control, Key::Shift] {
                press(&ui, &[held], Key::F1);
                assert!(!shows::<HelpWindow>(), "{held:?}+F1 in {place}");
            }
            if place == "the commands" {
                press(&ui, &[], Key::Escape);
            }
            if matches!(place, "a dialog" | "the paragraph window") {
                ui.invoke_dispatch("cancel".into(), "".into());
            }
            ui.set_update_phase(UpdatePhase::Idle);
        }
    }
    // None of these keys wrote anything.
    assert_eq!(editor.borrow().session().full_text().trim(), "");
}

#[test]
fn language_theme_and_page_are_one_choice_for_all_maktab_apps() {
    let folder = std::env::temp_dir().join(format!("nosos-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let another_app = Store::at(&folder);
    i_slint_backend_testing::init_no_event_loop();
    settings::start_in(
        Some(Store::at(&folder)),
        choose(Language::English, Theme::Light),
    );
    let (ui, editor) = show();
    let look = |ui: &EditorWindow| {
        wait(1);
        let tokens = ui.global::<Tokens>();
        assert_eq!(tokens.get_dark(), ui.get_dark());
        assert_eq!(tokens.get_rtl(), ui.get_ui_rtl());
        (ui.get_ui_rtl(), ui.get_dark())
    };
    assert_eq!(look(&ui), (false, false));
    assert_eq!(ui.get_state().name, "Untitled");
    assert!(!ui.get_state().rtl);

    // Another app changes both. The open window follows, its blank document
    // and the words the editor put there too, and a new window starts so.
    another_app
        .change(&choose(Language::Arabic, Theme::Dark))
        .unwrap();
    settings::refresh();
    assert_eq!(look(&ui), (true, true));
    assert_eq!(ui.get_state().name, "بدون عنوان");
    assert!(ui.get_state().rtl && !ui.get_state().dirty);
    let (next, _next) = show();
    assert_eq!(look(&next), (true, true));

    // The page chosen in one window is that of the other, and of every app.
    assert!(ui.global::<PageView>().get_active() > 0);
    next.global::<PageView>().invoke_choose(0);
    wait(1);
    assert_eq!(ui.global::<PageView>().get_active(), 0);
    assert_eq!(another_app.read().unwrap().dark_pages, Some(false));

    // So are the commands of Nosos.
    ui.invoke_dispatch("theme".into(), "".into());
    ui.invoke_dispatch("language".into(), "".into());
    assert_eq!(look(&ui), (false, false));
    assert_eq!(look(&next), (false, false));
    let kept = another_app.read().unwrap();
    assert_eq!(kept.language, Some(Language::English));
    assert_eq!(kept.theme, Some(Theme::Light));

    // `--lang=ar` counts for this run and is not kept.
    assert!(start_settings(Some(true), None));
    assert_eq!(look(&ui), (true, false));
    let kept = another_app.read().unwrap();
    assert_eq!(kept.language, Some(Language::English));
    settings::change(choose(Language::English, Theme::Light));
    assert_eq!(look(&ui), (false, false));
    // The blank document has turned back too, after several turns.
    assert_eq!(ui.get_state().name, "Untitled");
    assert!(!ui.get_state().rtl && !ui.get_state().dirty);

    // A change arrives between two keys: typing goes on, and the direction of
    // the paragraph stays. Undo takes it back as if nothing had happened.
    let text = || editor.borrow().session().full_text().trim().to_owned();
    ui.invoke_focus_editor();
    type_text(&ui, "one twx");
    press(&ui, &[], Key::Backspace);
    another_app
        .change(&choose(Language::Arabic, Theme::Dark))
        .unwrap();
    settings::refresh();
    assert_eq!(look(&ui), (true, true));
    type_text(&ui, "o");
    assert_eq!(text(), "one two");
    assert!(!ui.get_state().rtl);

    // One arrives while a word is selected: it stays selected.
    let by_word = if cfg!(target_os = "macos") {
        Key::Alt
    } else {
        Key::Control
    };
    press(&ui, &[by_word, Key::Shift], Key::LeftArrow);
    another_app
        .change(&choose(Language::English, Theme::Light))
        .unwrap();
    settings::refresh();
    assert_eq!(look(&ui), (false, false));
    type_text(&ui, "2");
    assert_eq!(text(), "one 2");

    // And one while the input method has a word that is not finished.
    let compose = |preedit: &str, commit: &str| {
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
    compose("thr", "");
    another_app
        .change(&choose(Language::Arabic, Theme::Dark))
        .unwrap();
    settings::refresh();
    wait(500);
    assert_eq!(look(&ui), (true, true));
    assert!(ui.get_has_composition(), "the unfinished word stays");
    compose("", "three");
    wait(500);
    assert_eq!(text(), "one 2three");
    assert_eq!(ui.get_state().name, "بدون عنوان");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn help_asks_in_nosos_before_it_opens_the_website() {
    let (ui, _editor) = window();
    for (language, guide, answers, dialog) in [
        (
            Language::English,
            "/guide/",
            ["Cancel", "Open"],
            "paragraph",
        ),
        (Language::Arabic, "/ar/guide/", ["إلغاء", "فتح"], "export"),
    ] {
        settings::change(choose(language, Theme::Light));
        wait(1);
        press(&ui, &[], Key::F1);
        let help = settings::window::<HelpWindow>().expect("help opens");
        // A dialog that is open is answered first. Then it asks, once.
        ui.invoke_dispatch(dialog.into(), "".into());
        help.global::<MaktabHelp>().invoke_online();
        help.global::<MaktabHelp>().invoke_online();
        wait(500);
        assert_eq!(ui.get_dialog(), dialog);
        ui.invoke_dispatch("cancel".into(), "".into());
        wait(500);
        assert_eq!(ui.get_dialog(), "link");
        help.global::<MaktabHelp>().invoke_online();
        ui.invoke_dispatch("cancel".into(), "".into());
        wait(500);
        assert_eq!(ui.get_dialog(), "");
        for answer in answers {
            help.global::<MaktabHelp>().invoke_online();
            wait(1);
            assert_eq!(ui.get_dialog(), "link");
            let site = format!("https://nosos.hamzalabs.dev{guide}");
            let address = ui.get_destination();
            assert!(address.starts_with(&site), "{address}");
            assert!(BROWSED.take().is_empty(), "nothing opens unasked");
            click(&ui, answer);
            assert_eq!(ui.get_dialog(), "");
        }
        assert_eq!(BROWSED.take().len(), 1, "only Open opens it");
        help.hide().unwrap();
    }
}

/// Another app changes the language while Nosos asks something, and after
/// something went wrong.
#[test]
fn a_change_of_language_leaves_questions_and_errors_alone() {
    let (ui, _editor) = window();
    press(&ui, &[], Key::F1);
    let help = settings::window::<HelpWindow>().unwrap();
    help.global::<MaktabHelp>().invoke_online();
    wait(1);
    assert_eq!(ui.get_dialog(), "link");
    settings::change(choose(Language::Arabic, Theme::Dark));
    wait(500);
    click(&ui, "فتح");
    assert_eq!(BROWSED.take().len(), 1, "Open still opens it");
    // The blank document turns once the question is answered.
    wait(500);
    assert!(ui.get_state().rtl);

    ui.invoke_dispatch("symbol-code".into(), "".into());
    let arabic = ui.get_notice();
    assert!(!arabic.is_empty());
    settings::change(choose(Language::Arabic, Theme::Light));
    wait(1);
    assert_eq!(ui.get_notice(), arabic);
    settings::change(choose(Language::English, Theme::Light));
    wait(1);
    assert!(ui.get_notice().is_ascii() && !ui.get_notice().is_empty());
    assert!(!ui.get_state().rtl);
}

/// Where the user types when help asks, the answer gives the keyboard back, at
/// the same place in the text.
#[test]
fn typing_goes_on_where_it_was_after_the_question() {
    for place in ["page", "cell", "header", "find", "replace"] {
        for answer in ["Escape", "Cancel", "Open"] {
            // Each window is on a thread of its own, as in the app.
            std::thread::spawn(move || {
                let (ui, editor) = window();
                let send = |command: &str| ui.invoke_dispatch(command.into(), "".into());
                match place {
                    "cell" => send("table"),
                    "header" => send("header"),
                    "find" => send("find"),
                    "replace" => {
                        ui.set_find_text("x".into());
                        send("replace-open");
                    }
                    _ => {}
                }
                wait(1);
                type_text(&ui, "Hd");
                press(&ui, &[], Key::LeftArrow);
                ask_and_answer(&ui, answer);
                type_text(&ui, "ea");
                let found = match place {
                    "find" => ui.get_find_text().to_string(),
                    "replace" => ui.get_replace_text().to_string(),
                    _ => {
                        if place == "header" {
                            assert!(ui.get_margin().shown, "the header stays open");
                            press(&ui, &[], Key::Escape);
                        }
                        format!("{:?}", editor.borrow().session().document())
                    }
                };
                assert!(found.contains("Head"), "{place}, {answer}: {found}");
            })
            .join()
            .unwrap();
        }
    }
}

fn ask_and_answer(ui: &EditorWindow, answer: &str) {
    ui.global::<MaktabHelp>().invoke_open("".into());
    let help = settings::window::<HelpWindow>().unwrap();
    // The click is in the help window: this one is not active meanwhile.
    let active = |active| {
        let event = WindowEvent::WindowActiveChanged(active);
        ui.window().dispatch_event(event);
        wait(1);
    };
    active(false);
    help.global::<MaktabHelp>().invoke_online();
    wait(1);
    active(true);
    assert_eq!(ui.get_dialog(), "link");
    match answer {
        "Escape" => press(ui, &[], Key::Escape),
        button => click(ui, button),
    }
    assert_eq!(ui.get_dialog(), "");
    assert_eq!(BROWSED.take().len(), usize::from(answer == "Open"));
    // The field of the width gets the keyboard once it is told.
    wait(1);
}

#[test]
fn the_width_of_a_picture_keeps_what_is_typed_during_the_question() {
    let mut png = std::io::Cursor::new(vec![]);
    image::RgbImage::from_pixel(200, 100, image::Rgb([40, 120, 200]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let file: PathBuf =
        std::env::temp_dir().join(format!("nosos-question-{}.png", std::process::id()));
    std::fs::write(&file, png.get_ref()).unwrap();
    let (ui, _editor) = window();
    ui.invoke_dispatch("drop".into(), file.to_str().unwrap().into());
    assert!(ui.get_picture().shown, "{}", ui.get_notice());
    let field = labelled(&ui, Role::TextInput, "Picture width in centimeters");
    WindowInner::from_pub(ui.window()).set_focus_item(&field, true, FocusReason::TabNavigation);
    press(&ui, &[Key::Control], "a");
    type_text(&ui, "42");
    press(&ui, &[], Key::LeftArrow);
    for (i, answer) in ["Escape", "Cancel", "Open"].into_iter().enumerate() {
        ask_and_answer(&ui, answer);
        if i == 0 {
            type_text(&ui, ".");
        }
    }
    press(&ui, &[], Key::Return);
    assert_eq!(ui.get_picture().width, "4.2");
    std::fs::remove_file(&file).unwrap();
}

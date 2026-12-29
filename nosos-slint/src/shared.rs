// SPDX-License-Identifier: MPL-2.0
//! What Nosos shares with the other Maktab apps: the Settings window, whose
//! language, theme and page are one choice for all of them, and the help window
//! with the guide in `docs/guide`.
use crate::{
    reopen::View,
    settings::{default_format, set_default_format, NEW_FORMATS},
    EditorController, EditorWindow, SettingsWindow,
};
use maktab_kit::{
    paper::Reader,
    settings::{self, Look},
    shared::{system, Choices, Language, Theme},
    App,
};
use slint::ComponentHandle;
use std::{cell::RefCell, path::PathBuf, rc::Weak};

/// The user guide, checked and embedded by `build.rs`.
static GUIDE: maktab_kit::guide::Source = include!(concat!(env!("OUT_DIR"), "/guide.rs"));

/// Where "Open online" finds the same guide.
const SITE: &str = "https://nosos.hamzalabs.dev";

/// Read the settings the Maktab apps share, before the first window, and say
/// whether the interface is Arabic. `arabic` is a language asked for on the
/// command line: it counts for this run and is not kept. `closed` is what a
/// window that an update closed told about itself.
pub fn start_settings(arabic: Option<bool>, closed: Option<&str>) -> bool {
    let older = closed.and_then(View::parse).and_then(|view| view.older);
    let look = older.map_or_else(Choices::default, |(arabic, dark)| {
        chosen(arabic, dark, language_before())
    });
    settings::start(look.or(Reader::kept_by(App::Nosos)));
    if let Some(arabic) = arabic {
        settings::for_this_run(Choices {
            language: Some(language(arabic)),
            ..Choices::default()
        });
    }
    settings::look().is_some_and(|look| look.rtl)
}

fn language(arabic: bool) -> Language {
    if arabic {
        Language::Arabic
    } else {
        Language::English
    }
}

/// What the user chose in a window of an older version, which started light and
/// in the language `before`. What it started with is nobody's choice.
fn chosen(arabic: bool, dark: bool, before: bool) -> Choices {
    Choices {
        language: (arabic != before).then(|| language(arabic)),
        theme: dark.then_some(Theme::Dark),
        ..Choices::default()
    }
}

/// Whether the versions before the shared settings started in Arabic here. On
/// macOS they did not ask the system, only the locale of the terminal.
fn language_before() -> bool {
    if !cfg!(target_os = "macos") {
        return system::arabic();
    }
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].map(|name| std::env::var(name).ok());
    let tag = locale.into_iter().flatten().find(|tag| !tag.is_empty());
    tag.is_some_and(|tag| {
        let code = tag.split(|c: char| !c.is_ascii_alphanumeric()).next();
        code.is_some_and(|code| code.eq_ignore_ascii_case("ar"))
    })
}

/// Give the window the shared Settings and help. From here on it follows the
/// shared choices.
pub(crate) fn install(ui: &EditorWindow, editor: &Weak<RefCell<EditorController>>) {
    let follower = editor.clone();
    let chooser = editor.clone();
    maktab_kit::install_settings! {
        ui: *ui, app: App::Nosos, types: crate, window: SettingsWindow,
        applied: |ui: &EditorWindow, look: &Look| {
            ui.set_dark(look.dark);
            ui.set_ui_rtl(look.rtl);
            EditorController::follow_look(&follower, ui);
        },
        opened: |window: &SettingsWindow| {
            let folder = chooser.upgrade().and_then(|editor| {
                let editor = editor.try_borrow().ok()?;
                editor.settings_kept_in().map(PathBuf::from)
            });
            choose_new_format(window, folder)
        },
    }
    let (editor, weak) = (editor.clone(), ui.as_weak());
    maktab_kit::install_help! {
        ui: *ui, app: App::Nosos, types: crate, guide: &GUIDE,
        site: SITE,
        // The same question as for a link in a document, in the same window.
        online: move |address: &str| {
            if let Some(ui) = weak.upgrade() {
                EditorController::ask_online(&editor, &ui, address);
                crate::update::raise(&ui);
            }
        },
    }
}

/// Show and keep the format of new documents.
fn choose_new_format(window: &SettingsWindow, folder: Option<PathBuf>) {
    let row = |folder: &PathBuf| {
        let format = default_format(folder);
        let row = NEW_FORMATS.iter().position(|own| *own == format);
        row.unwrap_or_default() as i32
    };
    window.set_new_format(folder.as_ref().map_or(0, row));
    let weak = window.as_weak();
    window.on_choose_new_format(move |row| {
        let Some(window) = weak.upgrade() else { return };
        let format = usize::try_from(row)
            .ok()
            .and_then(|row| NEW_FORMATS.get(row).copied());
        let Some(format) = format else { return };
        let kept = folder
            .as_ref()
            .is_some_and(|folder| set_default_format(folder, format).is_ok());
        window.set_new_format_lost(!kept);
        if kept {
            window.set_new_format(row)
        }
    });
}

/// The kit draws icons of Tabler Icons, whose license asks to be shipped.
#[test]
fn the_license_of_the_icons_is_in_the_notices() {
    let file = std::path::Path::new(env!("MAKTAB_KIT_UI")).join("icons/tabler-LICENSE.txt");
    let license = std::fs::read_to_string(file).unwrap().replace('\r', "");
    let notices = include_str!("../../THIRD-PARTY-NOTICES.txt").replace('\r', "");
    assert!(notices.contains(license.trim()));
}

/// A font of the kit is shipped under a license this repository has: the
/// release lists those next to the fonts of the text.
#[test]
fn the_licenses_of_the_kit_fonts_are_here() {
    let words = |path: &std::path::Path| {
        let text = std::fs::read_to_string(path).unwrap();
        text.split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let kit = std::path::Path::new(env!("MAKTAB_KIT_UI")).join("fonts");
    let here = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nosos-text/fonts");
    let mut fonts = 0;
    for entry in std::fs::read_dir(&kit).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if let Some(font) = name.strip_suffix(".ttf") {
            let license = format!("{}-OFL.txt", font.split('-').next().unwrap());
            assert_eq!(words(&kit.join(&license)), words(&here.join(&license)));
            fonts += 1;
        }
    }
    assert!(fonts > 0);
}

#[test]
fn only_what_differs_from_the_start_of_an_older_version_was_chosen() {
    for before in [true, false] {
        assert!(chosen(before, false, before).is_empty());
        let other = chosen(!before, true, before);
        assert_eq!(other.language, Some(language(!before)));
        assert_eq!(other.theme, Some(Theme::Dark));
        assert_eq!((other.dark_page, other.dark_pages), (None, None));
    }
}

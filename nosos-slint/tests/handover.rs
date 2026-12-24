// SPDX-License-Identifier: MPL-2.0
//! The first start with the shared settings: what the user chose in an older
//! Nosos counts where no Maktab app has a choice yet.
use maktab_kit::{
    settings,
    shared::{Choices, Language, Store, Theme},
};
use nosos_slint::{move_page_view, settings_folder, start_settings};
use std::{fs, path::Path};

/// One start of the app: what it shows, and what is kept for all apps then.
/// The settings belong to a thread, so each start has one of its own.
fn start(shared: &Path, view: Option<&'static str>) -> (settings::Look, Choices) {
    let shared = shared.to_owned();
    std::thread::spawn(move || {
        settings::start_in(Some(Store::at(&shared)), Choices::default());
        // As in `main`.
        move_page_view(&settings_folder().unwrap());
        start_settings(None, view);
        let kept = Store::at(&shared).read().unwrap_or_default();
        (settings::look().unwrap(), kept)
    })
    .join()
    .unwrap()
}

// The only test here: it sends the folders of the whole process elsewhere.
#[test]
fn choices_from_before_the_shared_settings_are_kept() {
    let home = std::env::temp_dir().join(format!("nosos-handover-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    for name in ["APPDATA", "XDG_CONFIG_HOME"] {
        std::env::set_var(name, home.join("settings"));
    }
    for name in ["LOCALAPPDATA", "HOME"] {
        std::env::set_var(name, home.join("own"));
    }
    for name in ["XDG_DATA_HOME", "XDG_STATE_HOME"] {
        std::env::remove_var(name);
    }
    language_and_theme(&home);
    page(&home);
    fs::remove_dir_all(&home).unwrap();
}

fn language_and_theme(home: &Path) {
    // What an older version told about its window when an update closed it.
    const ARABIC_DARK: &str = "1 1 1 0 100 0 0 0 0 - - 0 0";
    const ARABIC_LIGHT: &str = "1 1 0 0 100 0 0 0 0 - - 0 0";
    const ENGLISH_LIGHT: &str = "1 0 0 0 100 0 0 0 0 - - 0 0";
    // The same from this version on.
    const NOW: &str = "2 0 100 0 0 0 0 - - 0 0";
    let (arabic, english) = (Some(Language::Arabic), Some(Language::English));
    let (light, dark) = (Some(Theme::Light), Some(Theme::Dark));
    let cases = [
        ("en_US.UTF-8", ARABIC_DARK, (None, None), (arabic, dark)),
        // What it started with is nobody's choice.
        ("en_US.UTF-8", ENGLISH_LIGHT, (None, None), (None, None)),
        ("ar_EG.UTF-8", ARABIC_LIGHT, (None, None), (None, None)),
        ("ar_EG.UTF-8", ENGLISH_LIGHT, (None, None), (english, None)),
        // A choice made in any Maktab app wins, each for itself.
        (
            "en_US.UTF-8",
            ARABIC_DARK,
            (english, light),
            (english, light),
        ),
        ("en_US.UTF-8", ARABIC_DARK, (None, light), (arabic, light)),
        ("en_US.UTF-8", NOW, (None, None), (None, None)),
        ("en_US.UTF-8", "?", (None, None), (None, None)),
    ];
    for (i, (locale, view, before, after)) in cases.into_iter().enumerate() {
        std::env::set_var("LC_ALL", locale);
        let shared = home.join(format!("look-{i}"));
        let (language, theme) = before;
        if before != (None, None) {
            let chosen = Choices {
                language,
                theme,
                ..Choices::default()
            };
            Store::at(&shared).change(&chosen).unwrap();
        }
        let (look, kept) = start(&shared, Some(view));
        assert_eq!((kept.language, kept.theme), after, "case {i}");
        if let Some(language) = after.0 {
            assert_eq!(look.rtl, language == Language::Arabic, "case {i}");
        }
        if let Some(theme) = after.1 {
            assert_eq!(look.dark, theme == Theme::Dark, "case {i}");
        }
        // The next start says the same, without a window that was closed.
        assert_eq!(start(&shared, None), (look, kept), "case {i}");
    }
}

fn page(home: &Path) {
    let own = settings_folder().unwrap();
    assert!(own.starts_with(home), "{}", own.display());
    // Up to 0.1.31 it was here.
    let old = home.join("settings/Maktab/Nosos/page-view");
    let write = |file: &Path, text: &str| {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    };
    for (i, (in_own, in_old, page)) in [
        // White, another shade, and both: the newer one counts.
        (None, Some("-1"), -1),
        (None, Some("2"), 2),
        (Some("3"), Some("-1"), 3),
        (Some("-2"), None, -2),
        // No choice: the page is dark in the dark theme, as before.
        (None, Some("?"), 1),
        (None, None, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let _ = fs::remove_dir_all(&own);
        let _ = fs::remove_file(&old);
        if let Some(text) = in_own {
            write(&own.join("page-view"), text);
        }
        if let Some(text) = in_old {
            write(&old, text);
        }
        let (look, kept) = start(&home.join(format!("page-{i}")), None);
        assert_eq!(look.page, page, "case {i}");
        let chosen = (page != 1).then_some(page > 0);
        assert_eq!(kept.dark_pages, chosen, "case {i}");
        // Nothing stays outside the folder that "Delete my data" removes.
        assert!(!old.exists(), "case {i}");
    }

    // The data folder cannot be written: a file has its place. The white page
    // the user chose still counts, and its file stays for the next start.
    let _ = fs::remove_dir_all(&own);
    write(&own, "in the way");
    write(&old, "-1");
    let shared = home.join("page-blocked");
    let (look, kept) = start(&shared, None);
    assert_eq!((look.page, kept.dark_pages), (-1, Some(false)));
    assert_eq!(fs::read_to_string(&old).unwrap(), "-1");
    assert_eq!(fs::read_to_string(&own).unwrap(), "in the way");
}

// SPDX-License-Identifier: MPL-2.0
use slint::ComponentHandle;
use std::{fs::File, io::Read};
/// Whether a language tag such as `ar_EG.UTF-8` or `en-GB` is Arabic. `None`
/// when the tag names no language.
fn arabic(tag: &str) -> Option<bool> {
    let code = tag
        .split(['_', '-', '.', '@'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match code.as_str() {
        "" | "c" | "posix" => None,
        "ar" => Some(true),
        _ => Some(false),
    }
}
/// The language of the user's desktop, where the system says.
#[cfg(windows)]
fn desktop() -> Option<bool> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: the function takes no arguments and only reads a setting.
    let id = unsafe { GetUserDefaultUILanguage() };
    // The primary language is the low ten bits. Arabic is 1.
    Some(id & 0x3ff == 1)
}
#[cfg(not(windows))]
fn desktop() -> Option<bool> {
    None
}
/// The language of the interface, from the first of these that says:
///
/// 1. `--lang`, when it names a language.
/// 2. The locale of messages. As POSIX has it, that is the first of
///    `LC_ALL`, `LC_MESSAGES` and `LANG` that is set and not empty, and that
///    one alone: `LC_ALL=C` is not overruled by `LANG=ar`. The neutral
///    locales `C` and `POSIX` ask for no language and give English.
/// 3. The language of the desktop, where the system tells (Windows).
/// 4. English.
fn choose(flag: Option<&str>, locale: [Option<&str>; 3], desktop: Option<bool>) -> bool {
    if let Some(choice) = flag.and_then(arabic) {
        return choice;
    }
    match locale.into_iter().flatten().find(|value| !value.is_empty()) {
        Some(tag) => arabic(tag).unwrap_or(false),
        None => desktop.unwrap_or(false),
    }
}
fn interface_is_arabic(flag: Option<&str>) -> bool {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].map(|name| std::env::var(name).ok());
    choose(flag, [0, 1, 2].map(|i| locale[i].as_deref()), desktop())
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut path = None;
    let mut language = None;
    for arg in std::env::args_os().skip(1) {
        match arg.to_str().and_then(|a| a.strip_prefix("--lang=")) {
            Some(tag) => language = Some(tag.to_owned()),
            None if path.is_none() => path = Some(arg),
            None => (),
        }
    }
    let path = path.ok_or("usage: nosos [--lang=ar|en] <document.docx|document.odt>")?;
    let rtl = interface_is_arabic(language.as_deref());
    let mut bytes = vec![];
    File::open(path)?
        .take((32 << 20) + 1)
        .read_to_end(&mut bytes)?;
    let result = std::thread::spawn(move || nosos_slint::Session::open(&bytes))
        .join()
        .map_err(|_| "document worker failed")?;
    let win = match result {
        Ok(session) => nosos_slint::window(session)?,
        Err(e) => {
            let w = nosos_slint::ViewerWindow::new()?;
            w.set_error_text(e.into());
            w
        }
    };
    win.set_rtl(rtl);
    win.on_link(|url| println!("Link selected: {url:?}"));
    win.run()?;
    Ok(())
}

#[test]
fn language_tags() {
    assert_eq!(arabic("ar"), Some(true));
    assert_eq!(arabic("ar_EG.UTF-8"), Some(true));
    assert_eq!(arabic("AR-sa"), Some(true));
    assert_eq!(arabic("en_US.UTF-8"), Some(false));
    assert_eq!(arabic("en"), Some(false));
    assert_eq!(arabic("fr-FR"), Some(false));
    assert_eq!(arabic("C.UTF-8"), None);
    assert_eq!(arabic("POSIX"), None);
    assert_eq!(arabic(""), None);
}

#[test]
fn language_precedence() {
    const NONE: [Option<&str>; 3] = [None; 3];
    // The command line wins, unless it names no language.
    assert!(choose(Some("ar"), [Some("en_US.UTF-8"), None, None], Some(false)));
    assert!(!choose(Some("en"), [Some("ar_EG"), None, Some("ar")], Some(true)));
    assert!(choose(Some("C"), [None, None, Some("ar_SA.UTF-8")], None));
    // The first locale variable that is set decides alone.
    assert!(!choose(None, [Some("C"), None, Some("ar")], None));
    assert!(!choose(None, [Some("C"), Some("ar"), Some("ar")], Some(true)));
    assert!(!choose(None, [Some("en_GB"), Some("ar"), Some("ar")], None));
    assert!(choose(None, [Some("ar_EG.UTF-8"), Some("en"), Some("en")], None));
    assert!(choose(None, [None, Some("ar_SA"), Some("en_US")], None));
    assert!(!choose(None, [None, Some("POSIX"), Some("ar")], None));
    assert!(choose(None, [None, None, Some("ar")], Some(false)));
    // A variable set to nothing is not set.
    assert!(choose(None, [Some(""), Some(""), Some("ar")], None));
    assert!(!choose(None, [Some(""), None, Some("C.UTF-8")], Some(true)));
    // With no locale the desktop decides, and without one it is English.
    assert!(choose(None, NONE, Some(true)));
    assert!(!choose(None, NONE, Some(false)));
    assert!(!choose(None, NONE, None));
}

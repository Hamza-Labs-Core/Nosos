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
/// The interface is Arabic unless the user asked for, or works in, another
/// language: `--lang`, then the locale variables, then the desktop.
fn interface_is_arabic(choice: Option<&str>) -> bool {
    choice
        .and_then(arabic)
        .or_else(|| {
            ["LC_ALL", "LC_MESSAGES", "LANG"]
                .iter()
                .find_map(|name| std::env::var(name).ok().and_then(|tag| arabic(&tag)))
        })
        .or_else(desktop)
        .unwrap_or(true)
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
    // A choice on the command line wins over the environment.
    assert!(interface_is_arabic(Some("ar")));
    assert!(!interface_is_arabic(Some("en")));
}

// SPDX-License-Identifier: MPL-2.0
//! What the editor asks of the system: the content of a file, a window for
//! another document, and the browser for a link the user confirmed.
use std::{ffi::OsString, fs::File, io::Read, path::Path, process::Command};

/// The most a document may hold, and one byte more: the reader refuses it
/// as too large.
const LIMIT: u64 = (64 << 20) + 1;

/// The content of a document, as far as the reader takes it.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    // Its name can be missing after a save that was cut short.
    maktab_kit::store::restore_missing(path);
    let mut bytes = vec![];
    File::open(path)?.take(LIMIT).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The arguments that start the app on the document at `path`, or on a new one.
pub fn arguments(path: Option<&Path>, arabic: bool) -> Vec<OsString> {
    let language = if arabic { "--lang=ar" } else { "--lang=en" };
    let path = path.map(|path| path.as_os_str().to_owned());
    [language.into()].into_iter().chain(path).collect()
}

/// Starts the app again on the document at `path`, or on a new one, in the same
/// language.
pub(crate) fn window(path: Option<&Path>, arabic: bool) -> bool {
    std::env::current_exe()
        .and_then(|exe| Command::new(exe).args(arguments(path, arabic)).spawn())
        .is_ok()
}

/// The address a link leads to, as it is shown and then opened: a web or mail
/// address and nothing else. What an address cannot hold as such, like quotes
/// and spaces, is percent-encoded, as a browser does. Otherwise a mail program
/// could read it as the end of the address and the start of another argument.
pub(crate) fn address(link: &str) -> Option<String> {
    use nosos_core::LinkScheme::{Http, Https, Mailto};
    // Marks that turn the direction of text are there to mislead.
    let turns = |c| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    if link.contains(turns) || !matches!(nosos_core::classify_link(link), Http | Https | Mailto) {
        return None;
    }
    let url = url::Url::parse(link.trim()).ok()?;
    let bytes = url.as_str().as_bytes();
    let mut out = String::with_capacity(bytes.len());
    for (i, &byte) in bytes.iter().enumerate() {
        let escape = || {
            bytes
                .get(i + 1..i + 3)
                .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
        };
        if byte.is_ascii_alphanumeric()
            || b"-._~:/?#[]@!$&'()*+,;=".contains(&byte)
            || (byte == b'%' && escape())
        {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    Some(out)
}

#[test]
fn an_address_is_one_plain_argument() {
    for (link, expected) in [
        (
            r#"mailto:a@b.c" --attach "C:/secret.txt"#,
            "mailto:a@b.c%22%20--attach%20%22C:/secret.txt",
        ),
        (
            r#"https://ok.example/" --flag "x"#,
            "https://ok.example/%22%20--flag%20%22x",
        ),
        (
            "https://ok.example/a?q=<b> \"c\" `d`|{e}^#\"f g",
            "https://ok.example/a?q=%3Cb%3E%20%22c%22%20%60d%60%7C%7Be%7D%5E#%22f%20g",
        ),
        (
            "mailto:a@b.c?subject=<a>\u{a0}b",
            "mailto:a@b.c?subject=%3Ca%3E%C2%A0b",
        ),
        ("https://ok.example/100%", "https://ok.example/100%25"),
        // Ordinary links stay as they are.
        (
            "https://ok.example/a%20b?c=d&e=f#g",
            "https://ok.example/a%20b?c=d&e=f#g",
        ),
        ("mailto:info@example.test", "mailto:info@example.test"),
        (
            "mailto:a@example.test,b@example.test?cc=c@example.test&subject=Hello%20there",
            "mailto:a@example.test,b@example.test?cc=c@example.test&subject=Hello%20there",
        ),
        // Arabic text arrives whole, in the form addresses have for it.
        (
            "mailto:info@example.test?subject=مرحبا بكم",
            "mailto:info@example.test?subject=%D9%85%D8%B1%D8%AD%D8%A8%D8%A7%20%D8%A8%D9%83%D9%85",
        ),
        (
            "https://ok.example/مرحبا",
            "https://ok.example/%D9%85%D8%B1%D8%AD%D8%A8%D8%A7",
        ),
        ("https://مثال.إختبار/", "https://xn--mgbh0fb.xn--kgbechtv/"),
    ] {
        let found = address(link).unwrap();
        assert_eq!(found, expected, "{link}");
        assert!(found.bytes().all(|b| b.is_ascii_graphic()));
        assert_eq!(address(&found).unwrap(), found, "shown and opened the same");
    }
    for refused in [
        "mailto:a@b.c\r\nX",
        "mailto:a@b.c\u{7f}",
        r"mailto:a@b.c\x",
        r"https://ok.example\x",
        "https://",
        "https://ok example/",
        "https://ok.example/\u{202e}gro",
        "file:///secret",
        "javascript:alert(1)",
    ] {
        assert_eq!(address(refused), None, "{refused}");
    }
}

/// Opens a web or mail address in the program the user chose for it.
#[cfg(windows)]
pub(crate) fn browse(url: &str) -> bool {
    use std::{ffi::c_void, ptr::null};
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            window: *const c_void,
            verb: *const u16,
            file: *const u16,
            parameters: *const u16,
            folder: *const u16,
            show: i32,
        ) -> isize;
    }
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, url) = (wide("open"), wide(url));
    // SAFETY: both strings end in a NUL and outlive the call, and the other
    // pointers may be null. 1 is SW_SHOWNORMAL; more than 32 is success.
    unsafe { ShellExecuteW(null(), verb.as_ptr(), url.as_ptr(), null(), null(), 1) > 32 }
}
#[cfg(not(windows))]
pub(crate) fn browse(url: &str) -> bool {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program).arg(url).spawn().is_ok()
}

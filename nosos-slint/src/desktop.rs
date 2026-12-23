// SPDX-License-Identifier: MPL-2.0
//! What the editor asks of the system: the content of a file, a window for
//! another document, and the browser for a link the user confirmed.
use std::{fs::File, io::Read, path::Path, process::Command};

/// The most a document may hold, and one byte more: the reader refuses it
/// as too large.
const LIMIT: u64 = (32 << 20) + 1;

/// The content of a document, as far as the reader takes it.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![];
    File::open(path)?.take(LIMIT).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// Starts the app again on the document at `path`, in the same language.
pub(crate) fn window(path: &Path, arabic: bool) -> bool {
    let language = if arabic { "--lang=ar" } else { "--lang=en" };
    std::env::current_exe()
        .and_then(|exe| Command::new(exe).arg(language).arg(path).spawn())
        .is_ok()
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

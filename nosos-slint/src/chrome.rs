// SPDX-License-Identifier: MPL-2.0
//! What the title bar asks of the host: the command palette's matching, the
//! apps of the Maktab suite, and the window buttons.
use std::path::PathBuf;
use unicode_casefold::UnicodeCaseFold;

/// Where the apps of the suite can be had.
pub const SUITE_SITE: &str = "https://maktab.hamzalabs.dev";

/// The app this is, as the suite switcher names it.
pub const CURRENT_APP: &str = "nosos";

fn fold(text: &str) -> String {
    text.chars().case_fold().collect()
}

/// Whether a command's label matches what was typed: every word typed is in
/// the label, without regard to case.
pub fn matches(label: &str, query: &str) -> bool {
    let label = fold(label);
    fold(query)
        .split_whitespace()
        .all(|word| label.contains(word))
}

/// The names the executable of an app of the suite goes by.
fn executables(app: &str) -> &'static [&'static str] {
    match app {
        "maktab" => &["Maktab", "maktab"],
        "nosos" => &["Nosos", "nosos"],
        "jadawel" => &["Jadawel", "jadawel"],
        "shara2e7" => &["Shara2e7", "shara2e7"],
        "wathaeq" => &["Wathaeq", "wathaeq"],
        "rosoom" => &["Rosoom", "rosoom"],
        "bareed" => &["Bareed", "bareed", "bareed-desktop"],
        _ => &[],
    }
}

/// The folders an app of the suite is looked for in: next to this app, then
/// where the per-user installer puts it.
fn folders(app: &str) -> Vec<PathBuf> {
    let mut out = vec![];
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
    {
        out.push(dir);
    }
    let title = executables(app).first().copied().unwrap_or_default();
    if cfg!(windows) {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let programs = PathBuf::from(local).join("Programs").join(title);
            out.push(programs.join("current"));
            out.push(programs);
        }
    }
    out
}

/// The executable of an app of the suite, if it is on this device.
pub fn installed(app: &str) -> Option<PathBuf> {
    if app == CURRENT_APP {
        return std::env::current_exe().ok();
    }
    folders(app).into_iter().find_map(|dir| {
        executables(app)
            .iter()
            .map(|name| dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
            .find(|path| path.is_file())
    })
}

/// Opens a web page in the browser of the user.
fn open_site(url: &str) {
    let mut command = if cfg!(windows) {
        std::process::Command::new("explorer")
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    // A failure leaves the switcher as it was; there is nothing else to do.
    let _ = command.arg(url).spawn();
}

/// Starts another app of the suite, or, when it is not on this device, opens
/// the page where it can be had. Nothing happens for this app.
pub fn switch_to(app: &str) {
    if app == CURRENT_APP {
        return;
    }
    match installed(app) {
        Some(path) => {
            if std::process::Command::new(&path).spawn().is_err() {
                open_site(SUITE_SITE);
            }
        }
        None => open_site(SUITE_SITE),
    }
}

/// Maximizes the window, or restores it when it is maximized.
pub fn toggle_maximized(window: &slint::Window) -> bool {
    let maximized = !window.is_maximized();
    window.set_maximized(maximized);
    maximized
}

/// Asks the window to close, as the close button of a system frame does.
pub fn request_close(window: &slint::Window) {
    window.dispatch_event(slint::platform::WindowEvent::CloseRequested);
}

#[test]
fn commands_match_every_word() {
    assert!(matches("Paragraph style: Heading 1", "head 1"));
    assert!(matches("Save as…", "SAVE"));
    assert!(matches("محاذاة إلى البداية", "محاذاة"));
    assert!(matches("Anything", ""));
    assert!(!matches("Bold", "italic"));
}

#[test]
fn only_known_apps_are_found() {
    assert!(installed("nosos").is_some());
    assert_eq!(installed("unknown"), None);
}

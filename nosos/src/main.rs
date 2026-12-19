// SPDX-License-Identifier: MPL-2.0
use nosos_slint::nosos_core::{
    self,
    edit::EditSession,
    write::{export_text_with_options, save_docx_atomic, write_bytes_atomic, ExportFormat},
};
use slint::ComponentHandle;
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};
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
/// The window has no system frame: the Maktab title bar moves it and its
/// edges resize it, through the system, so snapping and the maximized bounds
/// stay those of the desktop.
mod frame {
    use slint::winit_030::{winit::window::ResizeDirection, WinitWindowAccessor};
    pub fn drag(window: &slint::Window) {
        window.with_winit_window(|w| w.drag_window().ok());
    }
    pub fn resize(window: &slint::Window, edge: &str) {
        let direction = match edge {
            "n" => ResizeDirection::North,
            "s" => ResizeDirection::South,
            "e" => ResizeDirection::East,
            "w" => ResizeDirection::West,
            "ne" => ResizeDirection::NorthEast,
            "nw" => ResizeDirection::NorthWest,
            "se" => ResizeDirection::SouthEast,
            "sw" => ResizeDirection::SouthWest,
            _ => return,
        };
        window.with_winit_window(|w| w.drag_resize_window(direction).ok());
    }
    /// Keeps the shadow of the system around the frameless window. The
    /// system window exists once the event loop runs.
    pub fn shadow<C: slint::ComponentHandle + 'static>(ui: &C) {
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(ui) = weak.upgrade() {
                #[cfg(windows)]
                ui.window().with_winit_window(|w| {
                    use slint::winit_030::winit::platform::windows::WindowExtWindows;
                    w.set_undecorated_shadow(true);
                });
                #[cfg(not(windows))]
                let _ = ui;
            }
        });
    }
}
fn read_bounded(path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut bytes = vec![];
    File::open(path)?
        .take((32 << 20) + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn run_cli_new(args: &[OsString]) -> Result<(), Box<dyn std::error::Error>> {
    let mut rtl = false;
    let mut force = false;
    let mut out: Option<PathBuf> = None;
    for arg in args {
        match arg.to_str() {
            Some("--rtl") => rtl = true,
            Some("--ltr") => rtl = false,
            Some("--force") => force = true,
            Some(s) if s.starts_with('-') => {
                return Err("usage: nosos new [--rtl|--ltr] [--force] <output.docx>".into());
            }
            _ if out.is_none() => out = Some(PathBuf::from(arg)),
            _ => return Err("usage: nosos new [--rtl|--ltr] [--force] <output.docx>".into()),
        }
    }
    let out = out.ok_or("usage: nosos new [--rtl|--ltr] [--force] <output.docx>")?;
    let session = EditSession::new_blank(rtl);
    save_docx_atomic(session.document(), &out, None, force).map_err(|e| e.to_string())?;
    Ok(())
}

fn run_cli_export(args: &[OsString]) -> Result<(), Box<dyn std::error::Error>> {
    let mut format = ExportFormat::Markdown;
    let mut force = false;
    let mut allow_partial = false;
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].to_str() {
            Some("--format") => {
                i += 1;
                let val = args
                    .get(i)
                    .and_then(|s| s.to_str())
                    .ok_or("missing value for --format (md|html|txt)")?;
                format = parse_export_format(val)?;
            }
            Some(s) if s.strip_prefix("--format=").is_some() => {
                if let Some(val) = s.strip_prefix("--format=") {
                    format = parse_export_format(val)?;
                }
            }
            Some("--force") => force = true,
            Some("--allow-partial") => allow_partial = true,
            Some("-o") | Some("--output") => {
                i += 1;
                let val = args.get(i).ok_or("missing value for -o/--output")?;
                output = Some(PathBuf::from(val));
            }
            Some(s) if s.starts_with('-') => {
                return Err(
                    "usage: nosos export [--format=md|html|txt] [--force] [--allow-partial] <in> [-o <out>]"
                        .into(),
                );
            }
            _ if input.is_none() => input = Some(PathBuf::from(&args[i])),
            _ => {
                return Err(
                    "usage: nosos export [--format=md|html|txt] [--force] [--allow-partial] <in> [-o <out>]"
                        .into(),
                )
            }
        }
        i += 1;
    }
    let input = input.ok_or(
        "usage: nosos export [--format=md|html|txt] [--force] [--allow-partial] <in> [-o <out>]",
    )?;
    let bytes = read_bounded(&input)?;
    let doc = nosos_core::parse(&bytes).map_err(|e| e.to_string())?;
    let exported =
        export_text_with_options(&doc, format, allow_partial).map_err(|e| e.to_string())?;
    if let Some(out) = output {
        write_bytes_atomic(exported.as_bytes(), &out, Some(&input), force)
            .map_err(|e| e.to_string())?;
    } else {
        print!("{exported}");
    }
    Ok(())
}

fn parse_export_format(val: &str) -> Result<ExportFormat, Box<dyn std::error::Error>> {
    match val.to_ascii_lowercase().as_str() {
        "txt" | "text" | "plain" => Ok(ExportFormat::PlainText),
        "md" | "markdown" => Ok(ExportFormat::Markdown),
        "html" | "htm" => Ok(ExportFormat::Html),
        _ => Err("unsupported --format value (expected txt, md, or html)".into()),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(cmd) = args.first().and_then(|a| a.to_str()) {
        if cmd == "new" {
            return run_cli_new(&args[1..]);
        }
        if cmd == "export" {
            return run_cli_export(&args[1..]);
        }
    }
    let mut edit = false;
    let mut path = None;
    let mut language = None;
    for arg in args {
        if arg == "--edit" || (arg == "edit" && path.is_none()) {
            edit = true;
            continue;
        }
        match arg.to_str().and_then(|a| a.strip_prefix("--lang=")) {
            Some(tag) => language = Some(tag.to_owned()),
            None if path.is_none() => path = Some(PathBuf::from(arg)),
            None => return Err("expected one input document".into()),
        }
    }
    let rtl = interface_is_arabic(language.as_deref());
    if edit {
        let session = match &path {
            Some(p) => EditSession::open(&read_bounded(p)?)?,
            None => EditSession::new_blank(rtl),
        };
        let controller = nosos_slint::EditorController::new(session, path).map_err(|error| {
            if rtl && error == nosos_core::edit::FLOATING_PICTURE_ERROR {
                "لا يمكن تحرير مستند يحتوي على صور عائمة. افتحه في العارض للقراءة فقط."
            } else {
                error
            }
        })?;
        let window = nosos_slint::EditorWindow::new()?;
        window.set_ui_rtl(rtl);
        controller.attach(&window);
        let weak = window.as_weak();
        window.on_start_drag(move || {
            if let Some(w) = weak.upgrade() {
                frame::drag(w.window());
            }
        });
        let weak = window.as_weak();
        window.on_start_resize(move |edge| {
            if let Some(w) = weak.upgrade() {
                frame::resize(w.window(), &edge);
            }
        });
        frame::shadow(&window);
        window.invoke_focus_editor();
        window.run()?;
        return Ok(());
    }
    let path = path.ok_or("usage: nosos edit [--lang=ar|en] [file] | nosos [--lang=ar|en] <document.docx|document.odt> | nosos new [--rtl] <out.docx> | nosos export [--format=md|html|txt] <in> [-o <out>]")?;
    let bytes = read_bounded(&path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let result = std::thread::spawn(move || nosos_slint::Session::open(&bytes))
        .join()
        .map_err(|_| "document worker failed")?;
    let win = match result {
        Ok(session) => nosos_slint::window(session)?,
        Err(e) => {
            let w = nosos_slint::ViewerWindow::new()?;
            nosos_slint::attach_chrome(&w);
            w.set_error_text(e.into());
            w
        }
    };
    win.set_rtl(rtl);
    win.set_doc_title(name.into());
    let weak = win.as_weak();
    win.on_start_drag(move || {
        if let Some(w) = weak.upgrade() {
            frame::drag(w.window());
        }
    });
    let weak = win.as_weak();
    win.on_start_resize(move |edge| {
        if let Some(w) = weak.upgrade() {
            frame::resize(w.window(), &edge);
        }
    });
    frame::shadow(&win);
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
    assert!(choose(
        Some("ar"),
        [Some("en_US.UTF-8"), None, None],
        Some(false)
    ));
    assert!(!choose(
        Some("en"),
        [Some("ar_EG"), None, Some("ar")],
        Some(true)
    ));
    assert!(choose(Some("C"), [None, None, Some("ar_SA.UTF-8")], None));
    // The first locale variable that is set decides alone.
    assert!(!choose(None, [Some("C"), None, Some("ar")], None));
    assert!(!choose(
        None,
        [Some("C"), Some("ar"), Some("ar")],
        Some(true)
    ));
    assert!(!choose(None, [Some("en_GB"), Some("ar"), Some("ar")], None));
    assert!(choose(
        None,
        [Some("ar_EG.UTF-8"), Some("en"), Some("en")],
        None
    ));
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

#[test]
fn cli_new_and_export_roundtrip() {
    let dir = std::env::temp_dir().join(format!("nosos-cli-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let docx = dir.join("arabic.docx");
    let html = dir.join("arabic.html");
    let _ = std::fs::remove_file(&docx);
    let _ = std::fs::remove_file(&html);
    run_cli_new(&[OsString::from("--rtl"), docx.as_os_str().to_os_string()]).unwrap();
    // Refuses to overwrite existing file without --force.
    assert!(run_cli_new(&[OsString::from("--rtl"), docx.as_os_str().to_os_string()]).is_err());
    // Refuses to clobber input file even with --force.
    assert!(run_cli_export(&[
        OsString::from("--format=html"),
        OsString::from("--force"),
        docx.as_os_str().to_os_string(),
        OsString::from("-o"),
        docx.as_os_str().to_os_string(),
    ])
    .is_err());
    run_cli_export(&[
        OsString::from("--format=html"),
        docx.as_os_str().to_os_string(),
        OsString::from("-o"),
        html.as_os_str().to_os_string(),
    ])
    .unwrap();
    let html_str = std::fs::read_to_string(&html).unwrap();
    assert!(html_str.contains("dir=\"rtl\""));
    let _ = std::fs::remove_file(&docx);
    let _ = std::fs::remove_file(&html);
    let _ = std::fs::remove_dir(&dir);
}

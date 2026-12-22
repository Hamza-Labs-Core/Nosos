// SPDX-License-Identifier: MPL-2.0
// A GUI program on Windows: starting it from the Start menu opens no console
// window. `console` keeps the command line and the errors working.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
mod picker;
use maktab_kit::console;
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
    process::ExitCode,
};
/// The name of the app, for the title of a message box.
const APP: &str = "Nosos · نصوص";
const USAGE: &str = "usage: nosos [--lang=ar|en] [document.docx|document.odt]
       nosos edit [--lang=ar|en] [--attachment] [file]
       nosos new [--rtl|--ltr] [--force] <out.docx>
       nosos export [--format=md|html|txt] [--force] [--allow-partial] <in> [-o <out>]

With no document, the viewer opens on its welcome state.";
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
/// The window has no system frame: the Maktab title bar of the kit moves,
/// resizes and snaps it through the system. Only the shadow is the app's.
mod frame {
    #[cfg(windows)]
    use slint::winit_030::WinitWindowAccessor;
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

const INSTALL_DIR_CLI_REFUSAL: &str = "refusing to write inside the Nosos installation folder because updates replace it; choose another folder";

fn reject_install_dir_output(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if nosos_slint::update::is_inside_managed_install_dir(path) {
        return Err(INSTALL_DIR_CLI_REFUSAL.into());
    }
    Ok(())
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
    reject_install_dir_output(&out)?;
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
    if let Some(ref out) = output {
        reject_install_dir_output(out)?;
    }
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

/// The document at this path, laid out for the viewer.
fn load(path: &Path) -> Result<nosos_slint::Session, String> {
    let bytes = read_bounded(path).map_err(|error| error.to_string())?;
    paginate(bytes)
}

/// Parses and lays out a document off the thread of the interface.
fn paginate(bytes: Vec<u8>) -> Result<nosos_slint::Session, String> {
    std::thread::spawn(move || nosos_slint::Session::open(&bytes))
        .join()
        .map_err(|_| "document worker failed".to_owned())?
        .map_err(|error| error.to_owned())
}

/// The name of the file, for the title bar.
fn title(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The path typed in the welcome state, without the quotes that "Copy as
/// path" puts around it. `None` when nothing was typed.
fn typed(text: &str) -> Option<PathBuf> {
    let path = text.trim().trim_matches('"').trim();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// The viewer with no document: the welcome state. Its Open action shows
/// the document the user types or picks in the same window.
fn welcome() -> Result<nosos_slint::ViewerWindow, slint::PlatformError> {
    let win = nosos_slint::welcome()?;
    win.set_can_browse(picker::AVAILABLE);
    opens(&win, picker::pick, load);
    Ok(win)
}

/// Connects the Open action of the welcome state. `pick` asks the user for
/// a document when no path was typed, in Arabic or English; `load` reads
/// and lays out the document, on a worker.
fn opens(
    win: &nosos_slint::ViewerWindow,
    pick: impl Fn(bool) -> Option<PathBuf> + 'static,
    load: impl Fn(&Path) -> Result<nosos_slint::Session, String> + Send + Sync + 'static,
) {
    let load = std::sync::Arc::new(load);
    let weak = win.as_weak();
    win.on_open_file(move |text| {
        let Some(win) = weak.upgrade() else { return };
        if win.get_opening() {
            return;
        }
        let Some(path) = typed(&text).or_else(|| pick(win.get_rtl())) else {
            return;
        };
        // Reading and laying out a long document takes a while: a worker
        // does it, and the window stays alive, saying that it is opening.
        win.set_error_text("".into());
        win.set_opening(true);
        let (weak, load) = (win.as_weak(), load.clone());
        std::thread::spawn(move || {
            let loaded = load(&path);
            let _ = weak.upgrade_in_event_loop(move |win| {
                win.set_opening(false);
                match loaded {
                    Ok(session) => {
                        win.set_doc_title(title(&path).into());
                        nosos_slint::show_with_path(&win, session, path);
                    }
                    Err(error) => win.set_error_text(error.into()),
                }
            });
        });
    });
}

/// What the arguments ask for, when it is not a command of the terminal.
#[derive(Debug, PartialEq)]
enum Start {
    /// The editor, on this document or on a blank one.
    Edit(Option<PathBuf>),
    /// The editor, on a copy that is not saved over, such as a mail attachment.
    EditCopy(PathBuf),
    /// The viewer, on this document.
    View(PathBuf),
    /// The viewer with no document: the welcome state.
    Welcome,
}

/// Reads the arguments of a start of the window: what to open, and the
/// language asked for with `--lang`.
fn start(args: Vec<OsString>) -> Result<(Start, Option<String>), &'static str> {
    let mut edit = false;
    let mut copy = false;
    let mut path = None;
    let mut language = None;
    for arg in args {
        if arg == "--edit" || (arg == "edit" && path.is_none()) {
            edit = true;
            continue;
        }
        if arg == "--attachment" {
            copy = true;
            continue;
        }
        match arg.to_str().and_then(|a| a.strip_prefix("--lang=")) {
            Some(tag) => language = Some(tag.to_owned()),
            None if path.is_none() => path = Some(PathBuf::from(arg)),
            None => return Err("expected one input document"),
        }
    }
    let start = match (edit, path) {
        (true, Some(path)) if copy => Start::EditCopy(path),
        (true, path) => Start::Edit(path),
        (false, Some(path)) => Start::View(path),
        (false, None) => Start::Welcome,
    };
    Ok((start, language))
}

fn main() -> ExitCode {
    console::attach();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let first = args.first().and_then(|a| a.to_str());
    // The help of the app, wherever it is asked for. A command keeps its
    // own: `nosos export --help`.
    let terminal = matches!(first, Some("new" | "export"));
    if !terminal && args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    // The commands of the terminal open no window: their errors go to
    // standard error alone.
    let command = match first {
        Some("new") => Some(run_cli_new(&args[1..])),
        Some("export") => Some(run_cli_export(&args[1..])),
        _ => None,
    };
    if let Some(result) = command {
        return match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{error}");
                ExitCode::FAILURE
            }
        };
    }
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            console::fail(APP, &error.to_string());
            ExitCode::FAILURE
        }
    }
}

/// The editor, on the file at `path` or on a blank document. `copy` says that
/// the file is one that does not last, and is not to be saved over.
fn edit(
    path: Option<PathBuf>,
    copy: bool,
    rtl: bool,
    recovery: Option<&Path>,
    resume: Option<(i32, &str)>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Tracked changes made here are recorded under the name the user chose,
    // and under Word's "Author" until they choose one: the name they log in
    // with is never written into their files without being asked.
    if let Some(folder) = nosos_slint::settings_folder() {
        nosos_core::edit::set_author(&nosos_slint::author(&folder))
    }
    let mut controller = match path {
        Some(path) => {
            let bytes = read_bounded(&path)?;
            let session = EditSession::open(&bytes)?;
            nosos_slint::EditorController::for_file(session, path, &bytes, copy)?
        }
        None => nosos_slint::EditorController::new(EditSession::new_blank(rtl), None)?,
    };
    if let Some(folder) = recovery {
        controller = controller.with_recovery(folder);
    }
    let window = nosos_slint::EditorWindow::new()?;
    window.set_ui_rtl(rtl);
    // It is held for as long as the window is open: it keeps the timer.
    let controller = controller.attach(&window);
    if let Some((choice, data)) = resume {
        window.global::<nosos_slint::PageView>().set_choice(choice);
        controller.borrow_mut().resume_view(&window, data);
    }
    frame::shadow(&window);
    window.invoke_focus_editor();
    // The window outlives the terminal the app was started from.
    console::detach();
    let ran = window.run();
    controller.borrow_mut().closed();
    ran?;
    Ok(())
}

fn run(args: Vec<OsString>) -> Result<(), Box<dyn std::error::Error>> {
    let (start, language) = start(args)?;
    let rtl = interface_is_arabic(language.as_deref());
    let recovery = nosos_slint::recovery_folder();
    // Work left by a crash is offered first, before another document is open.
    let left = |folder: &PathBuf| !nosos_slint::recovered(folder).is_empty();
    let request = nosos_slint::update::default_update_config()
        .ok()
        .and_then(|config| {
            maktab_kit::update::reopen::startup(
                &config,
                matches!(
                    &start,
                    Start::Edit(Some(_)) | Start::EditCopy(_) | Start::View(_)
                ),
            )
        });
    let notice = if rtl {
        "تعذر إعادة فتح المستند بعد التحديث."
    } else {
        "Could not reopen the document after the update."
    };
    let win = if let Some((path, view)) = request {
        let mut parts = view.splitn(3, ' ');
        let mode = parts.next();
        let choice = parts
            .next()
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(-1)
            .clamp(-1, 4);
        let data = parts.next().unwrap_or_default();
        if mode == Some("editor") {
            if edit(
                Some(path),
                data.starts_with("[true,"),
                rtl,
                recovery.as_deref(),
                Some((choice, data)),
            )
            .is_ok()
            {
                return Ok(());
            }
            let w = welcome()?;
            w.set_error_text(notice.into());
            w
        } else if let Ok(session) = read_bounded(&path)
            .map_err(|_| ())
            .and_then(|bytes| paginate(bytes).map_err(|_| ()))
        {
            let w = nosos_slint::window_with_path(session, Some(path.clone()))?;
            w.set_doc_title(title(&path).into());
            w.global::<nosos_slint::PageView>().set_choice(choice);
            if let Some((zoom, y)) = data.split_once(' ') {
                if let Ok(z) = zoom.parse::<f32>() {
                    if (0.0..=16.0).contains(&z) {
                        w.set_zoom(z)
                    }
                }
                if let Ok(y) = y.parse::<f32>() {
                    if y.is_finite() {
                        w.set_restart_y(y.min(0.0))
                    }
                }
            }
            w
        } else {
            let w = welcome()?;
            w.set_error_text(notice.into());
            w
        }
    } else {
        match start {
            Start::Edit(path) => return edit(path, false, rtl, recovery.as_deref(), None),
            Start::EditCopy(path) => return edit(Some(path), true, rtl, recovery.as_deref(), None),
            Start::Welcome if recovery.as_ref().is_some_and(left) => {
                return edit(None, false, rtl, recovery.as_deref(), None)
            }
            Start::View(path) => {
                let bytes = read_bounded(&path)?;
                let win = match paginate(bytes) {
                    Ok(session) => nosos_slint::window_with_path(session, Some(path.clone()))?,
                    Err(e) => {
                        let w = nosos_slint::ViewerWindow::new()?;
                        nosos_slint::attach_chrome_with_path(&w, Some(path.clone()));
                        w.set_error_text(e.into());
                        w
                    }
                };
                win.set_doc_title(title(&path).into());
                win
            }
            Start::Welcome => welcome()?,
        }
    };
    win.set_rtl(rtl);
    frame::shadow(&win);
    win.on_link(|url| println!("Link selected: {url:?}"));
    // The window outlives the terminal the app was started from.
    console::detach();
    win.run()?;
    Ok(())
}

#[test]
fn no_document_starts_the_welcome_state() {
    let os = |args: &[&str]| args.iter().map(OsString::from).collect::<Vec<_>>();
    assert_eq!(start(os(&[])), Ok((Start::Welcome, None)));
    assert_eq!(
        start(os(&["--lang=ar"])),
        Ok((Start::Welcome, Some("ar".into())))
    );
    assert_eq!(
        start(os(&["a.docx"])),
        Ok((Start::View("a.docx".into()), None))
    );
    assert_eq!(start(os(&["edit"])), Ok((Start::Edit(None), None)));
    assert_eq!(
        start(os(&["--edit", "a.docx"])),
        Ok((Start::Edit(Some("a.docx".into())), None))
    );
    assert_eq!(
        start(os(&["edit", "--attachment", "a.docx"])),
        Ok((Start::EditCopy("a.docx".into()), None))
    );
    assert!(start(os(&["a.docx", "b.docx"])).is_err());
}

/// The Open action hands the document to a worker and returns: the window
/// stays alive while a long document is read. Until the worker is done the
/// action is refused, and the document reaches the window on its own thread.
#[test]
fn the_open_action_does_not_wait_for_the_document() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    };
    use std::time::{Duration, Instant};

    i_slint_backend_testing::init_integration_test_with_system_time();
    // Runs what is queued on the event loop, and returns.
    let pump = || {
        slint::quit_event_loop().unwrap();
        slint::run_event_loop().unwrap();
    };
    let win = nosos_slint::welcome().unwrap();
    win.show().unwrap();
    // The loader waits here until the test lets it go.
    let (release, gate) = mpsc::channel::<()>();
    let gate = Mutex::new(gate);
    let loads = Arc::new(AtomicUsize::new(0));
    let (counted, picks) = (loads.clone(), Arc::new(AtomicUsize::new(0)));
    let picked = picks.clone();
    opens(
        &win,
        move |_| {
            picked.fetch_add(1, Ordering::SeqCst);
            None
        },
        move |path| {
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = gate.lock().unwrap().recv();
            if path.ends_with("broken.docx") {
                return Err("not a document".to_owned());
            }
            nosos_slint::Session::from_edit_session(&EditSession::new_blank(false))
                .map_err(str::to_owned)
        },
    );
    let wait = |win: &nosos_slint::ViewerWindow| {
        let started = Instant::now();
        while win.get_opening() {
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the document never reached the window"
            );
            pump();
            std::thread::sleep(Duration::from_millis(5));
        }
    };

    // The action returns while the loader still waits: nothing was blocked.
    win.invoke_open_file("broken.docx".into());
    assert!(win.get_opening());
    assert!(win.get_welcome());
    // A second request is refused while the first is being read.
    win.invoke_open_file("other.docx".into());
    release.send(()).unwrap();
    wait(&win);
    // The failure is shown, and the welcome state stays for another try.
    assert_eq!(win.get_error_text(), "not a document");
    assert!(win.get_welcome());

    win.invoke_open_file("  \"report.docx\" ".into());
    assert!(win.get_opening());
    assert_eq!(win.get_error_text(), "");
    win.invoke_open_file("other.docx".into());
    release.send(()).unwrap();
    wait(&win);
    assert!(!win.get_welcome());
    assert_eq!(win.get_doc_title(), "report.docx");
    assert!(win.get_pages() >= 1);

    // A loader started by a refused request would be counted by now.
    for _ in 0..20 {
        pump();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(loads.load(Ordering::SeqCst), 2);
    // A path was typed each time: the picker was never asked.
    assert_eq!(picks.load(Ordering::SeqCst), 0);
    win.hide().unwrap();
}

#[test]
fn a_typed_path_loses_its_quotes() {
    assert_eq!(typed(""), None);
    assert_eq!(typed("  \"\" "), None);
    assert_eq!(typed(" report.docx "), Some("report.docx".into()));
    assert_eq!(
        typed("\"C:\\My files\\report.docx\""),
        Some("C:\\My files\\report.docx".into())
    );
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

#[test]
fn cli_new_and_export_refuse_managed_install_dir() {
    let managed_dirs = nosos_slint::update::managed_install_dirs();
    assert!(
        !managed_dirs.is_empty(),
        "expected at least one managed installation directory"
    );
    let install_dir = &managed_dirs[0];

    // 1. `nosos new` refuses direct, nested, and `..`-traversal paths inside install_dir.
    let direct_new = install_dir.join(format!("nosos-cli-refused-{}.docx", std::process::id()));
    let nested_new = install_dir
        .join("nested")
        .join(format!("nosos-cli-refused-{}.docx", std::process::id()));
    let traversal_new = install_dir
        .join("nested")
        .join("..")
        .join(format!("nosos-cli-traversal-{}.docx", std::process::id()));

    for candidate in [&direct_new, &nested_new, &traversal_new] {
        let err = run_cli_new(&[
            OsString::from("--force"),
            candidate.as_os_str().to_os_string(),
        ])
        .expect_err("nosos new must refuse paths inside the managed installation directory");
        assert!(
            err.to_string().contains("installation folder"),
            "unexpected error for {}: {err}",
            candidate.display()
        );
        assert!(
            !candidate.exists(),
            "refused output must not be created: {}",
            candidate.display()
        );
    }

    // 2. `nosos export` refuses `-o` paths inside install_dir even with `--force`.
    let temp_dir =
        std::env::temp_dir().join(format!("nosos-cli-export-guard-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&temp_dir);
    let input_docx = temp_dir.join("source.docx");
    let _ = std::fs::remove_file(&input_docx);
    run_cli_new(&[input_docx.as_os_str().to_os_string()]).unwrap();

    let refused_export = install_dir.join(format!("nosos-cli-refused-{}.html", std::process::id()));
    let err = run_cli_export(&[
        OsString::from("--format=html"),
        OsString::from("--force"),
        input_docx.as_os_str().to_os_string(),
        OsString::from("-o"),
        refused_export.as_os_str().to_os_string(),
    ])
    .expect_err("nosos export must refuse output paths inside the managed installation directory");
    assert!(
        err.to_string().contains("installation folder"),
        "unexpected export error: {err}"
    );
    assert!(!refused_export.exists());

    let _ = std::fs::remove_file(&input_docx);
    let _ = std::fs::remove_dir(&temp_dir);
}

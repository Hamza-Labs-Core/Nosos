// SPDX-License-Identifier: MPL-2.0
// A GUI program on Windows: starting it from the Start menu opens no console
// window. `console` keeps the command line and the errors working.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
use maktab_kit::{console, update::reopen};
#[cfg(test)]
use maktab_kit::{
    settings,
    shared::{Choices, Language, Theme},
};
use nosos_slint::{
    desktop,
    nosos_core::{
        self,
        edit::EditSession,
        write::{export_text_with_options, write_as, write_bytes_atomic, ExportFormat},
        DocumentFormat,
    },
    Desktop, EditorController, EditorWindow,
};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    ffi::OsString,
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
};
/// The name of the app, for the title of a message box.
const APP: &str = "Nosos · نصوص";
const USAGE: &str = "usage: nosos [--lang=ar|en] [--attachment] [document]
       nosos new [--rtl|--ltr] [--force] <out.docx|out.odt|out.md|...>
       nosos export [--format=docx|odt|fodt|ott|rtf|md|txt|html|pdf] [--force] [--allow-partial] <in> [-o <out>]

Documents are .docx, .docm, .doc, .odt, .fodt, .rtf, .md and .txt files, and
.dotx, .dotm and .ott templates. Without --format, the name of the output says
the format, and Markdown is written when that does not say it either.

With no document, a blank one opens. --attachment says that the file is a copy
that does not last: it is not saved over.";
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
/// Files dropped on the window: a document is opened, and a picture is put
/// where it was dropped.
mod drop {
    use nosos_slint::EditorWindow;
    use slint::{
        winit_030::{winit::event::WindowEvent, EventResult, WinitWindowAccessor},
        ComponentHandle,
    };

    pub fn accept(ui: &EditorWindow) {
        let weak = ui.as_weak();
        ui.window().on_winit_window_event(move |_, event| {
            if let WindowEvent::DroppedFile(path) = event {
                // The event comes in the middle of the system's own drag and
                // drop, so the work waits for its end.
                let (weak, path) = (weak.clone(), path.clone());
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    let (Some(ui), Some(path)) = (weak.upgrade(), path.to_str()) else {
                        return;
                    };
                    if let Some([x, y]) = pointer(&ui) {
                        ui.invoke_point_at(x, y);
                    }
                    ui.invoke_dispatch("drop".into(), path.into());
                });
                return EventResult::PreventDefault;
            }
            EventResult::Propagate
        });
    }

    /// Where the pointer is in the window. While a file is dragged over it
    /// the window hears of no moves, so the system is asked.
    #[cfg(windows)]
    fn pointer(ui: &EditorWindow) -> Option<[f32; 2]> {
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetCursorPos(point: *mut Point) -> i32;
        }
        let mut at = Point { x: 0, y: 0 };
        // SAFETY: the system writes the two numbers of `at`, which has the
        // layout of its POINT, and nothing else.
        if unsafe { GetCursorPos(&mut at) } == 0 {
            return None;
        }
        let corner = ui
            .window()
            .with_winit_window(|w| w.inner_position().ok())
            .flatten()?;
        let scale = ui.window().scale_factor();
        Some([
            (at.x - corner.x) as f32 / scale,
            (at.y - corner.y) as f32 / scale,
        ])
    }
    /// Elsewhere what is dropped goes to the caret.
    #[cfg(not(windows))]
    fn pointer(_: &EditorWindow) -> Option<[f32; 2]> {
        None
    }
}
const INSTALL_DIR_CLI_REFUSAL: &str = "refusing to write inside the Nosos installation folder because updates replace it; choose another folder";

fn reject_install_dir_output(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if nosos_slint::update::is_inside_managed_install_dir(path) {
        return Err(INSTALL_DIR_CLI_REFUSAL.into());
    }
    Ok(())
}

const NEW_USAGE: &str =
    "usage: nosos new [--rtl|--ltr] [--force] <out.docx|out.odt|out.fodt|out.ott|out.rtf|out.md|out.txt>";
const EXPORT_USAGE: &str = "usage: nosos export [--format=docx|odt|fodt|ott|rtf|md|txt|html|pdf] [--force] [--allow-partial] <in> [-o <out>]";

/// The ending of a file name, or nothing.
fn ending(path: &Path) -> &str {
    path.extension().and_then(|e| e.to_str()).unwrap_or("")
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
                return Err(NEW_USAGE.into());
            }
            _ if out.is_none() => out = Some(PathBuf::from(arg)),
            _ => return Err(NEW_USAGE.into()),
        }
    }
    let out = out.ok_or(NEW_USAGE)?;
    reject_install_dir_output(&out)?;
    let session = EditSession::new_blank(rtl);
    let format = DocumentFormat::from_extension(ending(&out)).unwrap_or_default();
    let bytes = write_as(session.document(), format).map_err(|e| e.to_string())?;
    write_bytes_atomic(&bytes, &out, None, force).map_err(|e| e.to_string())?;
    Ok(())
}

fn run_cli_export(args: &[OsString]) -> Result<(), Box<dyn std::error::Error>> {
    let mut format = None;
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
                    .ok_or("missing value for --format (docx|odt|fodt|ott|rtf|md|txt|html|pdf)")?;
                format = Some(parse_export_format(val)?);
            }
            Some(s) if s.strip_prefix("--format=").is_some() => {
                if let Some(val) = s.strip_prefix("--format=") {
                    format = Some(parse_export_format(val)?);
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
                return Err(EXPORT_USAGE.into());
            }
            _ if input.is_none() => input = Some(PathBuf::from(&args[i])),
            _ => return Err(EXPORT_USAGE.into()),
        }
        i += 1;
    }
    let input = input.ok_or(EXPORT_USAGE)?;
    if let Some(ref out) = output {
        reject_install_dir_output(out)?;
    }
    let bytes = desktop::read(&input)?;
    let doc = nosos_core::parse_as(&bytes, ending(&input)).map_err(|e| e.to_string())?;
    let named = output.as_deref().map(ending);
    let format = format
        .or_else(|| parse_export_format(named?).ok())
        .unwrap_or(Export::File(DocumentFormat::Markdown));
    if format == Export::Pdf {
        // Pages are not text for a terminal.
        let output = output.ok_or("a PDF needs a file: -o <out.pdf>")?;
        let title = input.file_stem().unwrap_or_default().to_string_lossy();
        let printout = nosos_slint::print::to_pdf(doc, &title)?;
        if printout.partial && !allow_partial {
            return Err("part of the document cannot be drawn; use --allow-partial".into());
        }
        write_bytes_atomic(&printout.pdf, &output, Some(&input), force)
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    // A part of a document is only ever written as text.
    let text = |format| {
        export_text_with_options(&doc, format, allow_partial).map(|text| text.into_bytes())
    };
    let exported = match format {
        Export::File(DocumentFormat::Markdown) if doc.incomplete() => text(ExportFormat::Markdown),
        Export::File(DocumentFormat::PlainText) if doc.incomplete() => {
            text(ExportFormat::PlainText)
        }
        Export::File(format) => {
            if output.is_none() && !format.is_text() {
                return Err("this format needs a file: -o <out>".into());
            }
            write_as(&doc, format)
        }
        Export::Html | Export::Pdf => text(ExportFormat::Html),
    }
    .map_err(|e| e.to_string())?;
    if let Some(out) = output {
        write_bytes_atomic(&exported, &out, Some(&input), force).map_err(|e| e.to_string())?;
        if format == Export::File(DocumentFormat::RichText) {
            // Only once there is a file, and never its name or its text.
            if let Some(note) = nosos_slint::rtf_export_note(&doc) {
                eprintln!("{note}");
            }
        }
    } else {
        print!("{}", String::from_utf8_lossy(&exported));
    }
    Ok(())
}

/// What `nosos export` writes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Export {
    /// A file that Nosos opens again.
    File(DocumentFormat),
    Html,
    Pdf,
}

fn parse_export_format(val: &str) -> Result<Export, Box<dyn std::error::Error>> {
    match val.to_ascii_lowercase().as_str() {
        "text" | "plain" => Ok(Export::File(DocumentFormat::PlainText)),
        "html" | "htm" => Ok(Export::Html),
        "pdf" => Ok(Export::Pdf),
        other => DocumentFormat::from_extension(other).map(Export::File).ok_or_else(|| {
            "unsupported --format value (expected docx, odt, fodt, ott, rtf, md, txt, html, or pdf)"
                .into()
        }),
    }
}

/// What the arguments ask for, when it is not a command of the terminal.
#[derive(Debug, PartialEq)]
enum Start {
    /// The editor, on this document or on a blank one.
    Edit(Option<PathBuf>),
    /// The editor, on a copy that is not saved over, such as a mail attachment.
    EditCopy(PathBuf),
    Template(String),
    /// The document an update closed, and where the user was in it.
    Again(PathBuf, String),
}

/// Reads the arguments of a start of the window: what to open, and the
/// language asked for with `--lang`. `edit` and `--edit`, which used to ask
/// for the editor, are still accepted and change nothing.
fn start(args: Vec<OsString>) -> Result<(Start, Option<String>), &'static str> {
    let mut copy = false;
    let mut path = None;
    let mut language = None;
    for arg in args {
        if arg == "--edit" || (arg == "edit" && path.is_none()) {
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
    if let Some(id) = path
        .as_deref()
        .and_then(Path::to_str)
        .and_then(|s| s.strip_prefix("--template="))
    {
        return Ok((Start::Template(id.to_owned()), language));
    }
    let start = match path {
        Some(path) if copy => Start::EditCopy(path),
        path => Start::Edit(path),
    };
    Ok((start, language))
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(mode) = nosos_slint::hub::Mode::from_args(&args) {
        // Preserve the inherited pipes. No settings, logs or file access
        // before the OS has identified the installed Hub and its user.
        if !nosos_slint::hub::parent::authenticated() {
            return ExitCode::FAILURE;
        }
        let Some(folder) = nosos_slint::settings_folder() else {
            return ExitCode::FAILURE;
        };
        nosos_slint::start_logging(&folder);
        return nosos_slint::hub::run(
            mode,
            &folder,
            std::io::stdin().lock(),
            std::io::stdout().lock(),
        );
    }
    console::attach();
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

/// The window of the app, with the editor in it.
struct Opened {
    window: EditorWindow,
    // It is held for as long as the window is open: it keeps the timer.
    controller: Rc<RefCell<EditorController>>,
}

/// Opens the window on what the start asks for. A file that is there but
/// cannot be shown gives a blank document and a notice that says why.
/// Unsaved work found in the folder `recovery` is offered first. `lost` says
/// that an update closed documents that did not come back. The list of recent
/// files is in the folder `recent`.
fn open(
    start: Start,
    rtl: bool,
    recovery: Option<&Path>,
    recent: Option<&Path>,
    lost: bool,
) -> Result<Opened, Box<dyn std::error::Error>> {
    let file = |path: PathBuf, copy| -> Result<_, Box<dyn std::error::Error>> {
        let bytes = desktop::read(&path)?;
        Ok(EditorController::from_file(&path, &bytes, copy, rtl)
            .or_else(|error| EditorController::refused(rtl, &path, error))?)
    };
    let mut controller = match start {
        Start::Edit(Some(path)) => file(path, false)?,
        Start::EditCopy(path) => file(path, true)?,
        Start::Template(id) => EditorController::from_template(&id)?,
        Start::Edit(None) => EditorController::new(EditSession::new_blank(rtl), None)?,
        Start::Again(path, view) => EditorController::reopened(&path, &view, rtl)?,
    }
    .with_desktop(Desktop {
        pick: true,
        ..Desktop::default()
    });
    if !cfg!(test) {
        controller = controller.with_user_dictionary();
    }
    if let Some(folder) = recovery {
        controller = controller.with_recovery(folder);
    }
    if let Some(folder) = recent {
        controller = controller.with_recent(folder);
    }
    if lost {
        controller = controller.some_not_reopened();
    }
    let window = EditorWindow::new()?;
    window.set_ui_rtl(rtl);
    let controller = controller.attach(&window);
    Ok(Opened { window, controller })
}

fn run(args: Vec<OsString>) -> Result<(), Box<dyn std::error::Error>> {
    // A start that asks for nothing brings back what an update closed.
    let (closed, lost) = reopen::plain_start(&args, nosos_slint::update::default_update_config);
    let (mut start, language) = start(args)?;
    // Tracked changes made here are recorded under the name the user chose,
    // and under Word's "Author" until they choose one: the name they log in
    // with is never written into their files without being asked.
    let data = nosos_slint::settings_folder();
    if let Some(folder) = &data {
        if !cfg!(test) {
            nosos_slint::start_logging(folder);
        }
        nosos_core::edit::set_author(&nosos_slint::author(folder));
        nosos_slint::move_page_view(folder);
    }
    // Read beside the start of the window, which does not wait for them
    // unless the document asks for one.
    nosos_slint::use_installed_fonts();
    let recovery = nosos_slint::recovery_folder();
    // Language, theme and page are one choice for all Maktab apps. `--lang`
    // counts for this run only.
    let rtl = nosos_slint::start_settings(
        language.as_deref().and_then(arabic),
        closed.as_ref().map(|(_, view)| view.as_str()),
    );
    if let Some((path, view)) = closed {
        start = Start::Again(path, view);
    }
    let Opened { window, controller } =
        open(start, rtl, recovery.as_deref(), data.as_deref(), lost)?;
    window.set_app_menu(cfg!(target_os = "macos"));
    frame::shadow(&window);
    drop::accept(&window);
    // Shutdown, sign-out and Quit from the Dock do not close the window.
    EditorController::hear_the_end(&controller, &window);
    window.invoke_focus_editor();
    // The window outlives the terminal the app was started from.
    console::detach();
    let ran = window.run();
    controller.borrow_mut().closed();
    ran?;
    Ok(())
}

#[test]
fn every_start_opens_the_editor() {
    let os = |args: &[&str]| args.iter().map(OsString::from).collect::<Vec<_>>();
    let edit = |path: &str| Start::Edit(Some(path.into()));
    // The shortcut, and a file that is opened.
    assert_eq!(start(os(&[])), Ok((Start::Edit(None), None)));
    assert_eq!(
        start(os(&["--lang=ar"])),
        Ok((Start::Edit(None), Some("ar".into())))
    );
    assert_eq!(start(os(&["a.docx"])), Ok((edit("a.docx"), None)));
    // What asked for the editor before still does.
    assert_eq!(start(os(&["edit"])), Ok((Start::Edit(None), None)));
    assert_eq!(start(os(&["--edit", "a.docx"])), Ok((edit("a.docx"), None)));
    // An attachment is a copy, with or without `edit`.
    for args in [
        &["edit", "--attachment", "a.docx"][..],
        &["--attachment", "a.docx"],
        &["a.docx", "--attachment"],
    ] {
        assert_eq!(
            start(os(args)),
            Ok((Start::EditCopy("a.docx".into()), None))
        );
    }
    assert!(start(os(&["a.docx", "b.docx"])).is_err());
}

/// Settings in memory, in English and light: never those of the person at this
/// computer.
#[cfg(test)]
fn settings_of_this_test() {
    settings::start_in(
        None,
        Choices {
            language: Some(Language::English),
            theme: Some(Theme::Light),
            ..Choices::default()
        },
    );
}

/// Starts the app the way the shortcut and an opened file do, up to the
/// window, and closes it.
#[test]
fn the_shortcut_and_an_opened_file_show_the_editor_and_leave_no_trace() {
    use slint::platform::WindowEvent;
    i_slint_backend_testing::init_no_event_loop();
    settings_of_this_test();
    let dir = std::env::temp_dir().join(format!("nosos-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let recovery = dir.join("recovery");
    let data = dir.join("data");
    let documents = dir.join("documents");
    std::fs::create_dir_all(&documents).unwrap();
    let path = documents.join("report.docx");
    run_cli_new(&[path.as_os_str().to_os_string()]).unwrap();
    let odd = documents.join("odd.docx");
    std::fs::write(&odd, b"not a document").unwrap();
    let before = std::fs::read(&path).unwrap();
    let time = std::fs::metadata(&path).unwrap().modified().unwrap();
    let start_with = |args: &[&std::ffi::OsStr]| {
        let args = args.iter().map(|a| a.to_os_string()).collect();
        open(
            start(args).unwrap().0,
            false,
            Some(&recovery),
            Some(&data),
            false,
        )
        .unwrap()
    };
    let close = |app: Opened| {
        app.window
            .window()
            .dispatch_event(WindowEvent::CloseRequested);
        assert_eq!(app.window.get_dialog(), "", "closing asked something");
        assert!(!app.window.window().is_visible());
        app.controller.borrow_mut().closed();
    };

    let app = start_with(&[]);
    app.window.show().unwrap();
    let state = app.window.get_state();
    assert_eq!((state.name.as_str(), state.pages), ("Untitled", 1));
    assert!(!state.dirty && !state.read_only);
    assert_eq!(app.window.get_notice(), "");
    close(app);

    for args in [
        &[path.as_os_str()][..],
        &["edit".as_ref(), path.as_os_str()],
    ] {
        let app = start_with(args);
        app.window.show().unwrap();
        let state = app.window.get_state();
        assert_eq!(state.name, "report.docx");
        assert!(state.stored && !state.dirty && !state.read_only);
        close(app);
    }

    // A new document runs the way the interface does and is saved so. Opened
    // again, it keeps its direction whatever the interface is.
    for (flag, rtl) in [("--lang=ar", true), ("--lang=en", false)] {
        let (asked, language) = start(vec![flag.into()]).unwrap();
        let interface = nosos_slint::start_settings(language.as_deref().and_then(arabic), None);
        assert_eq!(interface, rtl);
        let app = open(asked, interface, Some(&recovery), Some(&data), false).unwrap();
        app.window.show().unwrap();
        let direction = |app: &Opened| {
            let state = app.window.get_state();
            // "start" is the right side of a right-to-left paragraph.
            (state.rtl, state.align.to_string())
        };
        assert_eq!(direction(&app), (rtl, "start".into()));
        app.window.invoke_dispatch("text".into(), "123".into());
        app.window.invoke_dispatch("enter".into(), "".into());
        assert_eq!(direction(&app), (rtl, "start".into()));
        let saved = dir.join(format!("new-{rtl}.docx"));
        let name = saved.to_str().unwrap();
        app.window.invoke_dispatch("write".into(), name.into());
        assert!(!app.window.get_state().dirty);
        close(app);
        for interface in [true, false] {
            assert_eq!(
                nosos_slint::start_settings(Some(interface), None),
                interface
            );
            let start = Start::Edit(Some(saved.clone()));
            let app = open(start, interface, Some(&recovery), Some(&data), false).unwrap();
            app.window.show().unwrap();
            assert_eq!(app.window.get_ui_rtl(), interface);
            assert_eq!(direction(&app), (rtl, "start".into()));
            let controller = app.controller.borrow();
            let section = &controller.session().document().section;
            assert_eq!(section.rtl == Some(true), rtl);
            drop(controller);
            close(app);
        }
    }

    // A file that is no document: the editor says so, and it stays as it was.
    let app = start_with(&[odd.as_os_str()]);
    app.window.show().unwrap();
    assert_eq!(app.window.get_state().name, "Untitled");
    assert!(app.window.get_notice().contains("odd.docx"));
    close(app);

    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), time);
    assert_eq!(std::fs::read(&odd).unwrap(), b"not a document");
    assert_eq!(std::fs::read_dir(&documents).unwrap().count(), 2);
    assert_eq!(std::fs::read_dir(&recovery).unwrap().count(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// New starts the app the way the shortcut does, but never brings back what an
/// update closed.
#[test]
fn new_starts_a_blank_document_and_brings_nothing_back() {
    let args = desktop::arguments(None);
    let (closed, lost) = reopen::plain_start(&args, || panic!("not a plain start"));
    assert!(closed.is_none() && !lost);
    assert_eq!(start(args), Ok((Start::Edit(None), None)));
    let path = PathBuf::from("a b.docx");
    assert_eq!(
        start(desktop::arguments(Some(&path))),
        Ok((Start::Edit(Some(path)), None))
    );
}

#[test]
fn recent_files_are_the_ones_opened_and_saved_in_any_window() {
    use maktab_kit::{
        files::{stand_in, Answer},
        recent::Store,
    };
    use nosos_slint::{PageView, RecentFiles};
    use slint::Model;
    use std::time::Duration;
    i_slint_backend_testing::init_no_event_loop();
    settings_of_this_test();
    let dir = std::env::temp_dir().join(format!("nosos-recent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (data, documents) = (dir.join("data"), dir.join("مستندات"));
    std::fs::create_dir_all(&documents).unwrap();
    // The list leaves out what is in the folder for temporary files.
    maktab_kit::recent::stand_in_temporary(dir.join("none"));
    let file = |name: &str| {
        let path = documents.join(name);
        run_cli_new(&[path.as_os_str().to_os_string()]).unwrap();
        path
    };
    let (report, plan, mail) = (file("report.docx"), file("خطة.docx"), file("mail.docx"));
    let show = |start: Start| {
        let app = open(start, false, None, Some(&data), false).unwrap();
        app.window.show().unwrap();
        app
    };
    let names = |app: &Opened| {
        let recent = app.window.global::<RecentFiles>();
        recent.invoke_refresh();
        let files = recent.get_files();
        let names = files.iter().map(|file| file.name.to_string());
        names.collect::<Vec<_>>()
    };
    // Waits for the disk to say whether the file is there.
    let settle = |done: &dyn Fn() -> bool| {
        for _ in 0..200 {
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
            i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(60));
        }
        panic!("nothing happened");
    };

    let first = show(Start::Edit(Some(report.clone())));
    assert_eq!(names(&first), ["report.docx"]);
    // A mail attachment is a passing copy and is not listed, nor is a file
    // that could not be opened.
    let copy = show(Start::EditCopy(mail));
    let odd = documents.join("odd.docx");
    std::fs::write(&odd, b"odd").unwrap();
    let refused = show(Start::Edit(Some(odd)));
    assert_eq!(names(&refused), ["report.docx"]);
    drop((copy, refused));

    // The system's window starts in the last folder and knows the kinds.
    let second = show(Start::Edit(None));
    let (folder, answer) = (documents.clone(), plan.clone());
    stand_in(move |ask| {
        assert_eq!(ask.folder.as_deref(), Some(folder.as_path()));
        assert_eq!(
            ask.kinds[0].1,
            [
                "doc", "docx", "docm", "odt", "fodt", "ott", "md", "markdown", "txt", "rtf",
                "dotx", "dotm"
            ]
        );
        assert!(ask.many && ask.title == "Open a document");
        Answer::Files(vec![answer.clone()])
    });
    second.window.invoke_dispatch("open".into(), "".into());
    assert_eq!(second.window.get_state().name, "خطة.docx");
    // The other window lists it as well, once its menu opens.
    assert_eq!(names(&first), ["خطة.docx", "report.docx"]);
    // Save as.
    let saved = documents.join("saved.docx");
    let name = saved.to_str().unwrap();
    second.window.invoke_dispatch("write".into(), name.into());
    assert_eq!(names(&second), ["saved.docx", "خطة.docx", "report.docx"]);

    // From the list into a new window, the way the menu does it.
    let third = show(Start::Edit(None));
    assert_eq!(names(&third).len(), 3);
    let recent = third.window.global::<RecentFiles>();
    recent.invoke_pin(2);
    recent.invoke_open(0);
    settle(&|| third.window.get_state().name == "report.docx");

    // A file that is gone: the window asks, and the document stays.
    std::fs::remove_file(&saved).unwrap();
    names(&third);
    recent.invoke_open(1);
    settle(&|| recent.get_missing() == "saved.docx");
    assert_eq!(third.window.get_state().name, "report.docx");
    recent.invoke_answer(true);
    assert_eq!(recent.get_missing(), "");
    assert_eq!(names(&first), ["report.docx", "خطة.docx"]);

    // It is all in the app's own folder, which "Delete my data" removes.
    let list = Store::at(&data).read();
    assert!(list.files[0].pinned && list.files[0].path == report);
    // Clearing keeps what is pinned.
    recent.invoke_clear();
    assert_eq!(names(&first), ["report.docx"]);
    recent.invoke_pin(0);
    recent.invoke_clear();
    assert!(names(&first).is_empty());
    assert!(Store::at(&data).read().files.is_empty());

    // The page chosen in one window is that of the others and of the next.
    // It is a choice for all Maktab apps, so it is not in this folder.
    settings::change(Choices {
        theme: Some(Theme::Dark),
        ..Choices::default()
    });
    let view = third.window.global::<PageView>();
    assert!(view.get_active() > 0);
    view.invoke_choose(0);
    assert_eq!(view.get_active(), 0);
    assert_eq!(second.window.global::<PageView>().get_active(), 0);
    assert!(!data.join("page-view").exists());
    let next = show(Start::Edit(None));
    assert_eq!(next.window.global::<PageView>().get_active(), 0);
    drop(next);
    drop((first, second, third));
    std::fs::remove_dir_all(&dir).unwrap();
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
fn cli_reads_and_writes_the_open_formats() {
    use nosos_slint::nosos_core::parse_as;
    let dir = std::env::temp_dir().join(format!("nosos-cli-open-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = |name: &str| dir.join(name).into_os_string();
    let read = |name: &str| {
        let extension = name.rsplit('.').next().unwrap();
        let doc = parse_as(&std::fs::read(dir.join(name)).unwrap(), extension).unwrap();
        let format = DocumentFormat::from_extension(extension);
        assert_eq!(Some(doc.format), format, "{name}");
        EditSession::from_document(doc).full_text()
    };
    // A new document is of the kind that its name says.
    for ext in ["docx", "odt", "ott", "fodt", "rtf", "md", "txt"] {
        let name = format!("new.{ext}");
        run_cli_new(&["--rtl".into(), file(&name)]).unwrap();
        assert_eq!(read(&name).trim(), "", "{ext}");
        assert!(run_cli_new(&[file(&name)]).is_err(), "{ext}");
    }
    // A text file is read as what its name says, and becomes any other.
    std::fs::write(dir.join("notes.md"), "# عنوان\n\n- [x] **بند**\n").unwrap();
    for ext in ["docx", "odt", "ott", "fodt", "rtf", "md", "txt"] {
        let name = format!("by-format.{ext}");
        let format = format!("--format={ext}");
        run_cli_export(&[format.into(), file("notes.md"), "-o".into(), file(&name)]).unwrap();
        let text = read(&name);
        assert!(text.contains("عنوان") && text.contains("بند"), "{ext}");
        // Without a format, the name of the output says it.
        let name = format!("by-name.{ext}");
        run_cli_export(&[file("notes.md"), "-o".into(), file(&name)]).unwrap();
        assert!(read(&name).contains("بند"), "{ext}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.join("by-name.md")).unwrap(),
        "# عنوان\n\n- [x] **بند**\n"
    );
    // Bytes are not for a terminal.
    assert!(run_cli_export(&["--format=odt".into(), file("notes.md")]).is_err());
    assert!(run_cli_export(&["--format=exe".into(), file("notes.md")]).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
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

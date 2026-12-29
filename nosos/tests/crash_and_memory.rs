// SPDX-License-Identifier: MPL-2.0
//! The real app, started as a user starts it, and the editor with document
//! after document: nothing crashes, and the memory stays within its limits. CI
//! runs this for a release build, and for a debug build, which also stops at a
//! failed `debug_assert!` and at a number that overflows. The figures go into
//! the summary of the run.
//!
//! The gates need a display, and nothing else that runs at the same time:
//! `cargo test --test crash_and_memory -- --ignored --nocapture --test-threads=1`
use maktab_kit::{
    settings,
    shared::{Choices, Language, Theme},
};
use nosos_slint::{
    nosos_core::{edit::EditSession, parse_as},
    EditorController, EditorWindow,
};
use slint::{
    platform::{
        self,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        WindowEvent,
    },
    ComponentHandle, PhysicalSize, Rgb8Pixel, SharedPixelBuffer,
};
use std::{
    cell::RefCell,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus},
    rc::Rc,
    time::{Duration, Instant},
};

#[path = "support/memory.rs"]
mod memory;
use memory::{own_peak, run, MIB};

const APP: &str = env!("CARGO_BIN_EXE_nosos");
const DEBUG: bool = cfg!(debug_assertions);
const MODE: &str = if DEBUG { "debug" } else { "release" };

/// The memory a program may have at its peak, in MiB. One with less was not
/// measured at all.
const LEAST: u64 = 1;
const MOST: u64 = if DEBUG { 320 } else { 220 };
/// How much more it may be after many documents than after the first ones.
const GROWTH: u64 = 32;

/// The formats that Nosos both opens and saves without a loss of text.
const FORMATS: [&str; 6] = ["docx", "odt", "fodt", "ott", "md", "txt"];
/// The language, the option of `nosos new`, and a word of the last line.
const LANGUAGES: [(&str, &str, &str); 2] =
    [("en", "--ltr", "epilogue"), ("ar", "--rtl", "الخاتمة")];

/// A program that takes longer hangs, or waits for an answer.
const PATIENCE: Duration = Duration::from_secs(300);
/// The same for the one that opens all documents, one after the other.
const LONG: Duration = Duration::from_secs(1800);
/// The time a window has to show its document, from when it was read.
const SETTLE: Duration = Duration::from_secs(if DEBUG { 12 } else { 4 });

/// What this program does when a test starts it again.
const CASE: &str = "NOSOS_GATE_CASE";
const FOLDER: &str = "NOSOS_GATE_FOLDER";

/// How a program has to end.
#[derive(Clone, Copy, Debug)]
enum End {
    /// By itself, with 0.
    Clean,
    /// By itself, with 0 or with the 1 of an error that it reports.
    Reported,
    /// Not before it is told to from outside, and by that.
    Told,
}

impl End {
    fn is(self, status: ExitStatus, told: bool) -> bool {
        match self {
            Self::Clean => status.success(),
            Self::Reported => matches!(status.code(), Some(0 | 1)),
            Self::Told => told && was_told(status),
        }
    }
}

#[cfg(unix)]
fn was_told(status: ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    status.signal() == Some(libc::SIGTERM)
}

/// `Child::kill` ends a program with 1.
#[cfg(windows)]
fn was_told(status: ExitStatus) -> bool {
    status.code() == Some(1)
}

/// Every program is measured before the test fails, so that the table is whole.
struct Gate {
    folder: PathBuf,
    started: usize,
    wrong: Vec<String>,
}

impl Gate {
    fn new(name: &str) -> Self {
        // Not the system's temporary folder: files there are not listed as
        // recent ones.
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("gate-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        // The name of the test is on the line before.
        println!();
        Self {
            folder,
            started: 0,
            wrong: vec![],
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.folder.join(name)
    }

    /// A program with a user profile of its own, which is the second value:
    /// nothing of the person at this computer is read or changed.
    fn program(&mut self, program: impl AsRef<OsStr>) -> (Command, PathBuf) {
        self.started += 1;
        let state = self.folder.join(format!("state-{}", self.started));
        fs::create_dir_all(&state).unwrap();
        let mut command = Command::new(program);
        for name in [
            "LOCALAPPDATA",
            "APPDATA",
            "HOME",
            "XDG_STATE_HOME",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "XDG_CACHE_HOME",
        ] {
            command.env(name, &state);
        }
        command.env("MAKTAB_SETTINGS_DIR", state.join("settings"));
        (command, state)
    }

    /// Runs a program and gives its peak.
    fn check(&mut self, what: &str, end: End, command: &mut Command) -> u64 {
        self.check_with(what, end, PATIENCE, command, |_| false)
    }

    fn check_with(
        &mut self,
        what: &str,
        end: End,
        patience: Duration,
        command: &mut Command,
        tell: impl FnMut(&mut Child) -> bool,
    ) -> u64 {
        let ended = run(command, &self.folder, patience, tell);
        let mut wrong = vec![];
        if ended.late {
            wrong.push("it took too long and was killed".to_owned());
        }
        if !end.is(ended.status, ended.told) {
            let told = if ended.told { "after" } else { "before" };
            let status = ended.status;
            wrong.push(format!("{status}, {told} it was told to end, not {end:?}"));
        }
        // A panic on a thread in the background, or one that was caught, does
        // not show in the status.
        for word in ["panicked", "overflow", "fatal runtime error"] {
            if ended.said.contains(word) {
                wrong.push(format!("it said “{word}”"));
            }
        }
        if !(LEAST * MIB..=MOST * MIB).contains(&ended.peak) {
            let peak = ended.peak;
            wrong.push(format!("{peak} bytes are not {LEAST} to {MOST} MiB"));
        }
        if !wrong.is_empty() {
            let wrong = wrong.join("; ");
            self.wrong.push(format!("{what}: {wrong}\n{}", ended.said));
        }
        ended.peak
    }

    /// Not a crash, but a result that is not there.
    fn expect(&mut self, what: &str, right: bool) {
        if !right {
            self.wrong.push(what.to_owned());
        }
    }

    fn end(self) {
        assert!(self.wrong.is_empty(), "\n{}", self.wrong.join("\n\n"));
        fs::remove_dir_all(&self.folder).unwrap();
    }
}

/// A row of the table in the summary. The script of the workflow looks for the
/// word at its start.
fn row(what: &str, peak: u64, least: u64, most: u64) {
    let peak = peak as f64 / MIB as f64;
    println!("memory | {MODE} | {what} | {peak:.1} | {least} to {most} |");
}

/// A report of several pages, with headings, lists and tables.
fn report(arabic: bool) -> String {
    let (title, section, words, items, table, last) = if arabic {
        (
            "التقرير السنوي",
            "القسم",
            "تعمل **الفرق** معًا كل أسبوع لمراجعة ما أُنجز وما بقي من *الخطة* قبل نهاية العام. ",
            "- بند أول\n- بند ثانٍ\n",
            "| الصنف | العدد |\n| --- | ---: |\n| ورق | 12 |\n| أقلام | 40 |\n",
            "هذه هي الخاتمة.",
        )
    } else {
        (
            "Annual report",
            "Section",
            "The **teams** meet every week to go over what is done and what is left of the *plan*. ",
            "- First item\n- Second item\n",
            "| Item | Count |\n| --- | ---: |\n| Paper | 12 |\n| Pens | 40 |\n",
            "This is the epilogue.",
        )
    };
    let mut text = format!("# {title}\n\n");
    for i in 1..=30 {
        text += &format!(
            "## {section} {i}\n\n{}\n\n{items}\n",
            words.repeat(6).trim()
        );
        if i % 5 == 0 {
            text += &format!("{table}\n");
        }
    }
    text + last + "\n"
}

/// The report in every format, as the app itself writes it.
fn reports(gate: &mut Gate) {
    for (language, ..) in LANGUAGES {
        let source = gate.file(&format!("{language}-source.md"));
        fs::write(&source, report(language == "ar")).unwrap();
        for format in FORMATS {
            let file = gate.file(&format!("{language}.{format}"));
            let (mut command, _) = gate.program(APP);
            command.arg("export").arg(&source).arg("-o").arg(&file);
            gate.check(
                &format!("write {language}.{format}"),
                End::Clean,
                &mut command,
            );
        }
    }
}

#[test]
#[ignore = "needs a quiet computer, see above"]
fn the_commands_end_well_and_stay_in_their_memory() {
    let mut gate = Gate::new("commands");
    let mut highest = [0; FORMATS.len()];
    let mut pdf = 0;
    for (language, direction, last) in LANGUAGES {
        let source = gate.file(&format!("{language}-source.md"));
        fs::write(&source, report(language == "ar")).unwrap();
        for (format, highest) in FORMATS.into_iter().zip(&mut highest) {
            let name = format!("{language}.{format}");
            let blank = gate.file(&format!("blank-{name}"));
            let (mut command, _) = gate.program(APP);
            command.arg("new").arg(direction).arg(&blank);
            let peak = gate.check(&format!("new {name}"), End::Clean, &mut command);
            *highest = peak.max(*highest);
            gate.expect(&format!("new {name}: no file"), blank.is_file());

            // Written from another format, and read again.
            let file = gate.file(&name);
            let page = gate.file(&format!("{name}.html"));
            for (from, to) in [(&source, &file), (&file, &page)] {
                let (mut command, _) = gate.program(APP);
                command.arg("export").arg(from).arg("-o").arg(to);
                let what = format!("export to {}", to.file_name().unwrap().to_string_lossy());
                *highest = gate.check(&what, End::Clean, &mut command).max(*highest);
            }
            let text = fs::read_to_string(&page).unwrap_or_default();
            gate.expect(&format!("{name}: the end is missing"), text.contains(last));

            // A file that was cut short is refused or read in part.
            let bytes = fs::read(&file).unwrap_or_default();
            let cut = gate.file(&format!("cut-{name}"));
            fs::write(&cut, &bytes[..bytes.len() / 2]).unwrap();
            let (mut command, _) = gate.program(APP);
            command.args(["export", "--format=html"]).arg(&cut);
            let what = format!("export of half of {name}");
            *highest = gate.check(&what, End::Reported, &mut command).max(*highest);

            if matches!(format, "docx" | "odt") {
                let print = gate.file(&format!("{name}.pdf"));
                let (mut command, _) = gate.program(APP);
                command.arg("export").arg(&file).arg("-o").arg(&print);
                let what = format!("PDF of {name}");
                pdf = gate.check(&what, End::Clean, &mut command).max(pdf);
                let printed = fs::read(&print).is_ok_and(|bytes| bytes.starts_with(b"%PDF"));
                gate.expect(&format!("{what}: no pages"), printed);
            }
        }
    }
    for (format, highest) in FORMATS.into_iter().zip(highest) {
        row(
            &format!("`nosos new` and `export`, .{format}"),
            highest,
            LEAST,
            MOST,
        );
    }
    row("`nosos export` to PDF", pdf, LEAST, MOST);
    gate.end();
}

/// Closes the window as its button does. A new document from a template is not
/// saved anywhere yet, so there the app asks, and stays until it is killed.
#[cfg(windows)]
fn close(child: &mut Child, since: Duration, template: bool) -> bool {
    if template && since > SETTLE + Duration::from_secs(4) {
        return child.kill().is_ok();
    }
    let id = child.id().to_string();
    // Without /F this is the message of the button, and no force.
    let _ = Command::new("taskkill").args(["/PID", &id]).output();
    std::thread::sleep(Duration::from_millis(500));
    false
}

/// Only a signal reaches the window from outside.
#[cfg(unix)]
fn close(child: &mut Child, _: Duration, _: bool) -> bool {
    // SAFETY: plain numbers, and a program that is not collected yet.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) == 0 }
}

#[test]
#[ignore = "needs a display and a quiet computer, see above"]
fn the_window_opens_every_format_and_stays_in_its_memory() {
    let mut gate = Gate::new("window");
    reports(&mut gate);
    for format in FORMATS {
        let mut highest = 0;
        for (language, ..) in LANGUAGES {
            let name = format!("{language}.{format}");
            let template = format == "ott";
            let (mut command, state) = gate.program(APP);
            command.arg(format!("--lang={language}"));
            command.arg(gate.file(&name));
            let own = if cfg!(target_os = "macos") {
                state.join("Library/Application Support/Nosos")
            } else {
                state.join("Nosos")
            };
            // The folder is made once the document is read.
            let (copies, mut read, mut told) = (own.join("recovery"), None, false);
            let end = if cfg!(windows) && !template {
                End::Clean
            } else {
                End::Told
            };
            let what = format!("the window with {name}");
            let peak = gate.check_with(&what, end, PATIENCE, &mut command, |child| {
                if read.is_none() && copies.is_dir() {
                    read = Some(Instant::now());
                }
                let since = read.map_or(Duration::ZERO, |read| read.elapsed());
                if !told && since > SETTLE {
                    told = close(child, since, template);
                }
                told
            });
            highest = peak.max(highest);
            gate.expect(&format!("{what}: it was never read"), read.is_some());
            // A window that says why it cannot open a file does not list it.
            let recent = fs::read_to_string(own.join("recent.json")).unwrap_or_default();
            let opened = template || recent.contains(&name);
            gate.expect(&format!("{what}: it was not opened"), opened);
        }
        row(&format!("the window, .{format}"), highest, LEAST, MOST);
    }
    gate.end();
}

#[test]
#[ignore = "needs a quiet computer, see above"]
fn documents_that_are_closed_leave_no_memory_behind() {
    let mut gate = Gate::new("editor");
    reports(&mut gate);
    let mut command = again(&mut gate, "documents");
    let what = "documents opened, edited, saved and closed";
    let peak = gate.check_with(what, End::Clean, LONG, &mut command, |_| false);
    row(&format!("editor: 36 {what}"), peak, LEAST, MOST);
    let peaks = fs::read_to_string(gate.file("peaks")).unwrap_or_default();
    let peaks: Vec<u64> = peaks.split(' ').filter_map(|n| n.parse().ok()).collect();
    if let [first, last] = peaks[..] {
        let grown = last - first;
        row("editor: growth after the first 12", grown, 0, GROWTH);
        let what = format!("from {first} to {last} bytes, more than {GROWTH} MiB");
        gate.expect(&what, grown <= GROWTH * MIB);
    } else {
        gate.expect("the editor did not get to its end", false);
    }
    gate.end();
}

/// A screen for each window, drawn by the renderer of the app.
#[derive(Clone, Default)]
struct Screen(Rc<RefCell<Option<Rc<MinimalSoftwareWindow>>>>);

impl platform::Platform for Screen {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn platform::WindowAdapter>, slint::PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        *self.0.borrow_mut() = Some(window.clone());
        Ok(window)
    }
}

const SIZE: PhysicalSize = PhysicalSize {
    width: 1360,
    height: 840,
};

/// Draws the window, and all pages in it.
fn draw(ui: &EditorWindow, window: &MinimalSoftwareWindow) {
    let start = Instant::now();
    let mut frame = SharedPixelBuffer::<Rgb8Pixel>::new(SIZE.width, SIZE.height);
    loop {
        // What follows from a change comes with the next rounds.
        for _ in 0..3 {
            platform::update_timers_and_animations();
        }
        if ui.get_drawing() {
            assert!(start.elapsed() < PATIENCE, "the pages are never drawn");
            std::thread::sleep(Duration::from_millis(4));
            continue;
        }
        window.request_redraw();
        assert!(window.draw_if_needed(|renderer| {
            renderer.render(frame.make_mut_slice(), SIZE.width as usize);
        }));
        platform::update_timers_and_animations();
        if !ui.get_drawing() {
            return;
        }
    }
}

/// One document: opened, read to its third page, edited, saved and closed.
fn document(screen: &Screen, file: &Path, state: &Path) {
    let name = file.file_name().unwrap().to_str().unwrap();
    let act = |ui: &EditorWindow, name: &str, value: &str| {
        ui.invoke_dispatch(name.into(), value.into());
    };
    let arabic = name.starts_with("ar");
    let bytes = fs::read(file).unwrap();
    let editor = EditorController::from_file(file, &bytes, false, arabic)
        .unwrap()
        .with_settings(state);
    let ui = EditorWindow::new().unwrap();
    ui.window().set_size(SIZE);
    let window = screen.0.borrow_mut().take().unwrap();
    ui.set_ui_rtl(arabic);
    let editor = editor.attach(&ui);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    draw(&ui, &window);
    let shown = ui.get_state();
    assert!(shown.pages >= 3 && !shown.read_only, "{name}: {shown:?}");
    for height in [1200., 2400., 0.] {
        ui.invoke_scroll_canvas(height);
        draw(&ui, &window);
    }

    let typed = if arabic { "تعديل" } else { "edited" };
    act(&ui, "text", typed);
    assert!(ui.get_state().dirty, "{name}");
    draw(&ui, &window);
    act(&ui, "save", "");
    let mut saved = file.to_owned();
    if file.extension().is_some_and(|e| e == "ott") {
        // A template starts a new document, which has no file yet.
        assert_eq!(ui.get_dialog(), "save", "{name}");
        saved = file.with_extension("ott.odt");
        act(&ui, "write", saved.to_str().unwrap());
    }
    assert_eq!(ui.get_dialog(), "", "{name}: {}", ui.get_notice());
    assert!(!ui.get_state().dirty, "{name}: {}", ui.get_notice());
    draw(&ui, &window);
    let extension = saved.extension().unwrap().to_str().unwrap();
    let doc = parse_as(&fs::read(&saved).unwrap(), extension).unwrap();
    let text = EditSession::from_document(doc).full_text();
    let last = LANGUAGES[usize::from(arabic)].2;
    assert!(text.contains(typed) && text.contains(last), "{name}");

    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(!ui.window().is_visible(), "{name}: closing asked something");
    editor.borrow_mut().closed();
    fs::remove_file(&saved).unwrap();
}

/// Every document three times. Writes down the peak after the first time, and
/// at the end.
fn documents(folder: &Path) {
    let screen = Screen::default();
    platform::set_platform(Box::new(screen.clone())).unwrap();
    settings::start_in(
        None,
        Choices {
            language: Some(Language::English),
            theme: Some(Theme::Light),
            ..Choices::default()
        },
    );
    let work = folder.join("work");
    fs::create_dir_all(&work).unwrap();
    let mut peaks = vec![];
    for _ in 0..3 {
        for format in FORMATS {
            for (language, ..) in LANGUAGES {
                let name = format!("{language}.{format}");
                let file = work.join(&name);
                fs::copy(folder.join(&name), &file).unwrap();
                document(&screen, &file, &work);
            }
        }
        peaks.push(own_peak());
    }
    let peaks = format!("{} {}", peaks[0], peaks[2]);
    fs::write(folder.join("peaks"), peaks).unwrap();
}

/// Not a test of its own: the tests start this program again to measure it.
#[test]
fn a_program_for_the_other_tests() {
    let Ok(case) = std::env::var(CASE) else {
        return;
    };
    let folder = PathBuf::from(std::env::var_os(FOLDER).unwrap());
    match case.as_str() {
        "documents" => documents(&folder),
        "hold" => {
            let held = std::hint::black_box(vec![1u8; 64 * MIB as usize]);
            fs::write(folder.join("own"), own_peak().to_string()).unwrap();
            drop(held);
        }
        "panic" => panic!("on purpose"),
        "thread" => {
            let thread = std::thread::spawn(|| panic!("on purpose"));
            assert!(thread.join().is_err());
        }
        "overflow" => {
            let most = std::hint::black_box(i32::MAX);
            std::hint::black_box(most + 1);
        }
        "abort" => std::process::abort(),
        other => panic!("no case {other}"),
    }
}

/// This program, for one of the cases above. It runs on the thread of a test,
/// which has 2 MB of stack: less than the main thread of the app.
fn again(gate: &mut Gate, case: &str) -> Command {
    let (mut command, _) = gate.program(std::env::current_exe().unwrap());
    command
        .args(["--exact", "a_program_for_the_other_tests"])
        .args(["--nocapture", "--test-threads=1"])
        .env(CASE, case)
        .env(FOLDER, &gate.folder);
    command
}

/// 64 MiB are 64 MiB on every system, for this program and for one it starts.
#[test]
fn memory_is_measured_in_bytes() {
    let mut gate = Gate::new("bytes");
    let mut command = again(&mut gate, "hold");
    let peak = gate.check("64 MiB", End::Clean, &mut command);
    let own = fs::read_to_string(gate.file("own")).unwrap();
    for peak in [own.parse().unwrap(), peak] {
        assert!((64 * MIB..200 * MIB).contains(&peak), "{peak}");
    }
    gate.end();
}

/// The gate itself: what it must not let through, and what it must.
#[test]
fn a_crash_is_noticed() {
    let mut gate = Gate::new("crash");
    for (case, end, signs) in [
        ("panic", End::Clean, &["not Clean", "“panicked”"][..]),
        // A program that ends well all the same.
        ("thread", End::Clean, &["“panicked”"]),
        ("abort", End::Reported, &["not Reported"]),
        // Nobody told it to.
        ("hold", End::Told, &["before it was told"]),
        // Only a debug build looks at numbers.
        (
            "overflow",
            End::Clean,
            if DEBUG { &["“overflow”"] } else { &[] },
        ),
    ] {
        let mut command = again(&mut gate, case);
        gate.check(case, end, &mut command);
        let wrong = std::mem::take(&mut gate.wrong).join("\n");
        assert_eq!(wrong.is_empty(), signs.is_empty(), "{case}: {wrong}");
        for sign in signs {
            assert!(wrong.contains(sign), "{case}: {wrong}");
        }
    }
    gate.end();
}

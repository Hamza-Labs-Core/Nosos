// SPDX-License-Identifier: MPL-2.0
//! "Update now" with several windows open. Every window is a real process of
//! its own, as in the app: this test program, copied into an install folder
//! and drawn without a display. Only the installer is replaced.
#[path = "support/installer.rs"]
mod installer;
use installer::{Attach, UpdateBackend};
use maktab_kit::update::{
    command_without_console,
    peers::{Handoff, Initiator, Progress, Stopped},
    reopen, AuthenticodePolicy, Lang, ReleaseAsset, StagedUpdate, UpdateConfig, UpdateError,
};
use maktab_kit::{
    settings,
    shared::{Choices, Language, Store, Theme},
};
use nosos_core::{
    edit::{DocPos, EditSession},
    write::write_docx,
};
use nosos_slint::{
    desktop,
    update::{parse_release_public_key, RELEASE_PUB_HEX},
    EditorController, EditorWindow,
};
use slint::{platform::WindowEvent, ComponentHandle, LogicalPosition, LogicalSize};
use std::{
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};

/// What a window process should do: its part, its name, the test folder and
/// the file it opens, one a line.
const PART: &str = "NOSOS_REOPEN_TEST";
/// Set by the Kit for a window it opens again.
const AGAIN: &str = "MAKTAB_UPDATE_WINDOW";
const OLD: &str = "0.1.22";
const NEW: &str = "0.2.0";

fn config(root: &Path, version: &str) -> UpdateConfig {
    let mut config = UpdateConfig::with_dirs(
        "Nosos",
        "نصوص",
        version,
        "https://example.org/release.json",
        parse_release_public_key(RELEASE_PUB_HEX).unwrap(),
        root.join("install"),
        root.join("staging"),
    );
    config.authenticode_policy = AuthenticodePolicy::RequireValid;
    config
}

/// Write a whole file at once: another process is waiting for it.
fn publish(path: &Path, text: &str) {
    let part = path.with_extension(format!("part-{}", std::process::id()));
    std::fs::write(&part, text).unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    while std::fs::rename(&part, path).is_err() {
        assert!(Instant::now() < end, "cannot write {}", path.display());
        std::thread::sleep(Duration::from_millis(5));
    }
}

// ---------------------------------------------------------------------------
// A window
// ---------------------------------------------------------------------------

struct Installer(PathBuf);

impl UpdateBackend for Installer {
    fn staged(&self) -> StagedUpdate {
        StagedUpdate {
            version: NEW.into(),
            target: "windows-x64".into(),
            path: self.0.join("setup"),
            asset: ReleaseAsset {
                size: 1,
                sha256: "0".repeat(64),
                url: None,
                filename: None,
            },
        }
    }

    fn install(
        &self,
        initiator: &Initiator,
        staged: &StagedUpdate,
        _: Lang,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Handoff<()>, Stopped> {
        let replace = || {
            if self.0.join("broken").exists() {
                return Err(UpdateError::Io("disk".into()));
            }
            std::fs::write(self.0.join("replaced"), "").map_err(UpdateError::from)
        };
        initiator.update(&staged.version, cancel, progress, replace, |()| Ok(()))
    }
}

fn state(ui: &EditorWindow) -> String {
    let state = ui.get_state();
    format!(
        "{:?} [{}] file=[{}] zoom={} block={} page={} y={} dark={} ar={} dirty={} asked={} \
         dialog=[{}] frozen={} notice=[{}]",
        ui.get_update_phase(),
        ui.get_update_message(),
        state.name,
        state.zoom,
        state.block,
        state.page,
        ui.get_reading_y().round(),
        ui.get_dark(),
        ui.get_ui_rtl(),
        state.dirty,
        ui.get_asking_update(),
        ui.get_dialog(),
        ui.get_update_installing(),
        ui.get_notice(),
    )
}

/// The window process. In a normal test run this does nothing.
#[test]
fn window() {
    let Ok(part) = std::env::var(PART) else {
        return;
    };
    let mut lines = part.split('\n');
    let mut next = || lines.next().unwrap().to_owned();
    let (mut part, mut name, root, mut file) = (next(), next(), PathBuf::from(next()), next());
    if std::env::var_os(AGAIN).is_some() {
        // The Kit opened this one, without arguments, for a waiting document.
        if part != "new" {
            part = "old".into();
        }
        name = format!("again-{}", std::process::id());
        // The file is that of the window which opened this one.
        file.clear();
    }
    let version = if part == "new" { NEW } else { OLD };
    let config = config(&root, version);
    i_slint_backend_testing::init_integration_test_with_system_time();

    // The settings all windows of the test share, in English and light.
    settings::start_in(
        Some(Store::at(root.join("shared"))),
        Choices {
            language: Some(Language::English),
            theme: Some(Theme::Light),
            ..Choices::default()
        },
    );
    let ui = EditorWindow::new().unwrap();
    // As in `main`: no argument, or a file alone.
    let args: Vec<_> = (!file.is_empty())
        .then(|| root.join(&file))
        .into_iter()
        .collect();
    let (closed, lost) = if part == "open" {
        (None, false)
    } else {
        reopen::plain_start(&args, || Ok(config.clone()))
    };
    let mut editor = match (closed, args.first()) {
        (Some((path, view)), _) => EditorController::reopened(&path, &view, false),
        (None, Some(path)) => {
            let bytes = desktop::read(path).unwrap();
            EditorController::for_file(
                EditSession::open(&bytes).unwrap(),
                path.clone(),
                &bytes,
                false,
            )
        }
        (None, None) => EditorController::new(EditSession::new_blank(false), None),
    }
    .unwrap();
    if lost {
        editor = editor.some_not_reopened();
    }
    // Only "a" runs the scripted installer. All other processes use the
    // real controller with automatic network checks disabled.
    let editor = if part == "open" && name == "a" {
        editor.attach_with_updater(&ui, config, false, Arc::new(Installer(root.clone())))
    } else {
        editor.attach_with_update_driver(&ui, config, false, nosos_slint::update::kit_driver)
    };
    ui.show().unwrap();
    ui.window().set_size(LogicalSize::new(1360., 840.));

    let path = |kind: &str| root.join(format!("{name}.{kind}"));
    let end = Instant::now() + Duration::from_secs(120);
    let mut last = String::new();
    while ui.window().is_visible() && Instant::now() < end {
        let _ = slint::quit_event_loop();
        slint::run_event_loop().unwrap();
        if let Ok(order) = std::fs::read_to_string(path("do")) {
            let mut words = order.splitn(2, ' ');
            let (verb, rest) = (words.next().unwrap(), words.next().unwrap_or_default());
            match verb {
                "block" => ui.invoke_command("block".into(), rest.into()),
                "zoom" => ui.invoke_command("zoom-to".into(), rest.into()),
                "scroll" => ui.window().dispatch_event(WindowEvent::PointerScrolled {
                    position: LogicalPosition::new(680., 450.),
                    delta_x: 0.,
                    delta_y: rest.parse().unwrap(),
                }),
                "dark" => ui.invoke_dispatch("theme".into(), "".into()),
                "type" => ui.invoke_dispatch("text".into(), rest.into()),
                "check" => ui.invoke_check_updates(),
                "update" => ui.invoke_install_update(),
                "retry" => ui.invoke_retry_update(),
                "cancel" => ui.invoke_dismiss_update(),
                "keep" => ui.invoke_dispatch("cancel".into(), "".into()),
                "discard" => ui.invoke_dispatch("discard".into(), "".into()),
                "save" => {
                    ui.invoke_dispatch("save-close".into(), "".into());
                    if ui.get_dialog() == "save" {
                        let file = root.join(rest);
                        ui.invoke_dispatch("write".into(), file.to_string_lossy().as_ref().into());
                    }
                }
                "close" => ui.window().dispatch_event(WindowEvent::CloseRequested),
                "quit" => ui.hide().unwrap(),
                _ => panic!("unknown order {order}"),
            }
            std::fs::remove_file(path("do")).unwrap();
        }
        let now = state(&ui);
        if now != last {
            publish(&path("state"), &now);
            last = now;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(Instant::now() < end, "left open: {last}");
    editor.borrow_mut().closed();
}

// ---------------------------------------------------------------------------
// The user
// ---------------------------------------------------------------------------

struct App {
    root: PathBuf,
    windows: Vec<(String, Child)>,
}

/// Three pages of short paragraphs.
fn document() -> Vec<u8> {
    let mut edit = EditSession::new_blank(false);
    let mut at = DocPos::default();
    for i in 0..120 {
        at = edit
            .insert_text(at, &format!("Paragraph {i}"), None, false)
            .unwrap();
        at = edit.split_paragraph(at).unwrap();
    }
    write_docx(edit.document()).unwrap()
}

/// `None` inside a window process, which runs only [`window`].
fn app(name: &str) -> Option<App> {
    if std::env::var_os(PART).is_some() {
        return None;
    }
    // Windows can name the temporary folder in short, like RUNNER~1. The Kit
    // knows the windows of the app by the real path of the program.
    let temp = std::env::temp_dir().canonicalize().unwrap();
    let root = temp.join(format!("nosos-reopen-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("install")).unwrap();
    std::fs::create_dir_all(root.join("staging")).unwrap();
    #[cfg(windows)]
    let root = PathBuf::from(root.to_str().unwrap().trim_start_matches(r"\\?\"));
    let app = App {
        root,
        windows: vec![],
    };
    std::fs::copy(std::env::current_exe().unwrap(), app.exe()).unwrap();
    for name in ["a", "b", "c"] {
        std::fs::write(app.root.join(format!("{name}.docx")), document()).unwrap();
    }
    Some(app)
}

impl App {
    fn exe(&self) -> PathBuf {
        let name = if cfg!(windows) { "Nosos.exe" } else { "nosos" };
        self.root.join("install").join(name)
    }

    fn start(&mut self, part: &str, name: &str, file: &str) {
        let end = Instant::now() + Duration::from_secs(5);
        let child = loop {
            let mut command = command_without_console(self.exe());
            command
                .args(["--exact", "window", "--test-threads=1"])
                .env(
                    PART,
                    format!("{part}\n{name}\n{}\n{file}", self.root.display()),
                )
                .env_remove(AGAIN)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            match command.spawn() {
                // On Unix another test may still hold the new copy open.
                Err(e)
                    if e.kind() == std::io::ErrorKind::ExecutableFileBusy
                        && Instant::now() < end =>
                {
                    std::thread::sleep(Duration::from_millis(20))
                }
                child => break child.unwrap(),
            }
        };
        self.windows.push((name.into(), child));
        self.until(name, &["Idle"]);
    }

    fn open(&mut self, name: &str, file: &str) {
        self.start("open", name, file);
    }

    fn state(&self, name: &str) -> String {
        std::fs::read_to_string(self.root.join(format!("{name}.state"))).unwrap_or_default()
    }

    /// Wait until the window shows all of this.
    fn until(&self, name: &str, all: &[&str]) {
        self.wait(name, || {
            let state = self.state(name);
            all.iter().all(|part| state.contains(part))
        });
    }

    fn wait(&self, what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !done() {
            if Instant::now() > end {
                let all: Vec<_> = self
                    .windows
                    .iter()
                    .map(|(n, _)| (n, self.state(n)))
                    .collect();
                panic!("timed out: {what}\n{all:#?}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn tell(&self, name: &str, order: &str) {
        let file = self.root.join(format!("{name}.do"));
        publish(&file, order);
        self.wait(order, || !file.exists());
    }

    fn update_from(&self, name: &str) {
        self.tell(name, "check");
        self.until(name, &["Available"]);
        self.tell(name, "update");
    }

    fn all_closed(&mut self) {
        for (name, mut child) in std::mem::take(&mut self.windows) {
            let end = Instant::now() + Duration::from_secs(60);
            let status = loop {
                match child.try_wait().unwrap() {
                    Some(status) => break status,
                    None if Instant::now() > end => {
                        let _ = child.kill();
                        panic!("{name} stayed open: {}", self.state(&name));
                    }
                    None => std::thread::sleep(Duration::from_millis(20)),
                }
            };
            assert!(status.success(), "{name}: {}", self.state(&name));
        }
        assert!(self.root.join("replaced").exists());
    }

    fn all_open(&mut self) {
        for (name, child) in &mut self.windows {
            assert!(child.try_wait().unwrap().is_none(), "{name} closed");
        }
        assert!(!self.root.join("replaced").exists());
    }

    /// The states of the windows the Kit opened again.
    fn again(&self) -> Vec<String> {
        let mut states: Vec<_> = self
            .root
            .read_dir()
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter_map(|n| Some(self.state(n.strip_suffix(".state")?)))
            .collect();
        let known: Vec<_> = self.windows.iter().map(|(n, _)| self.state(n)).collect();
        states.retain(|s| !known.contains(s));
        states
    }

    /// Start the app once, as from its shortcut, and list the documents that
    /// come back. A second start must bring back none of them again.
    fn come_back(&mut self, part: &str, count: usize) -> Vec<String> {
        for entry in self.root.read_dir().unwrap().flatten() {
            if entry.path().extension().is_some_and(|e| e == "state") {
                std::fs::remove_file(entry.path()).unwrap();
            }
        }
        self.start(part, "first", "");
        let mut found = Vec::new();
        self.wait("the documents", || {
            found = self.again();
            found.push(self.state("first"));
            found.len() == count
        });
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(self.again().len() + 1, count);
        self.start(part, "second", "");
        self.until("second", &["file=[Untitled]", "notice=[]"]);
        found.sort();
        found
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Windows the Kit opened are not our children: ask them to end.
        for entry in self.root.read_dir().into_iter().flatten().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "state") {
                let _ = std::fs::write(path.with_extension("do"), "quit");
            }
        }
        let end = Instant::now() + Duration::from_secs(10);
        for (_, child) in &mut self.windows {
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        while std::fs::remove_dir_all(&self.root).is_err() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn has(states: &[String], all: &[&str]) {
    let found = states
        .iter()
        .filter(|s| all.iter().all(|part| s.contains(part)));
    assert_eq!(found.count(), 1, "{all:?} in {states:#?}");
}

/// Everything about the place of the user in a window.
fn place(state: &str) -> &str {
    let from = state.find("zoom=").unwrap();
    &state[from..state.find(" dirty=").unwrap()]
}

#[test]
fn every_window_agrees_and_comes_back_once_where_it_was() {
    let Some(mut app) = app("all") else { return };
    app.open("a", "a.docx");
    app.open("b", "b.docx");
    app.open("unsaved", "");
    app.open("empty", "");
    app.tell("a", "zoom 150");
    app.tell("a", "block 90");
    app.until("a", &["zoom=150 block=90"]);
    // The caret and the part of the page on screen are kept apart. Both carets
    // are near the top of their page, where the page is not scrolled yet.
    app.tell("a", "scroll -150");
    app.until("a", &["y=-150 "]);
    // The theme is one choice for every window, those that come back too.
    app.tell("b", "dark");
    app.until("a", &["dark=true"]);
    app.tell("b", "block 5");
    app.tell("b", "scroll -200");
    app.until("b", &["block=5 ", "y=-200 dark=true"]);
    app.tell("unsaved", "type new words");
    app.until("unsaved", &["dirty=true"]);
    std::thread::sleep(Duration::from_millis(200));
    let places = ["a", "b"].map(|name| place(&app.state(name)).to_owned());

    // Nothing closes while one window still asks its user.
    app.update_from("a");
    app.until("unsaved", &["asked=true", "dialog=[close]"]);
    app.until("b", &["Closing", "frozen=true"]);
    app.until("empty", &["frozen=true"]);
    app.until(
        "a",
        &["Waiting [Checking the other Nosos windows…]", "frozen=true"],
    );
    app.all_open();

    app.tell("unsaved", "save new.docx");
    app.all_closed();

    // The documents come back once, and the empty window does not.
    let back = app.come_back("new", 3);
    let settled = |places: &[String; 2]| {
        [("a.docx", &places[0]), ("b.docx", &places[1])].map(|(file, place)| {
            [
                format!("file=[{file}]"),
                place.clone(),
                "dirty=false".to_owned(),
                "notice=[]".to_owned(),
            ]
        })
    };
    // The page is put in place once the window has its size.
    app.wait("the documents to be where they were", || {
        let mut states = app.again();
        states.push(app.state("first"));
        settled(&places).iter().all(|all| {
            states
                .iter()
                .any(|s| all.iter().all(|p| s.contains(p.as_str())))
        })
    });
    has(&back, &["file=[new.docx]", "dirty=false", "notice=[]"]);
}

#[test]
fn any_cancel_keeps_every_window_and_its_changes() {
    let Some(mut app) = app("cancel") else {
        return;
    };
    app.open("a", "a.docx");
    app.open("b", "b.docx");
    app.open("clean", "c.docx");
    app.tell("b", "type more ");
    app.until("b", &["dirty=true"]);
    let typed = app.state("b");

    // In the window that is asked.
    app.update_from("a");
    app.until("b", &["asked=true"]);
    app.until("clean", &["frozen=true"]);
    app.tell("b", "keep");
    app.until(
        "a",
        &[
            "Blocked [The update was canceled in another Nosos window. Nothing was closed.]",
            "frozen=false",
        ],
    );
    app.until("clean", &["Idle", "frozen=false"]);
    app.wait("b as it was", || app.state("b") == typed);
    app.all_open();

    // In the window that updates: the question of the other one goes away.
    app.tell("a", "retry");
    app.until("b", &["asked=true"]);
    app.tell("a", "cancel");
    app.until("a", &["The update was canceled.", "frozen=false"]);
    app.until("b", &["asked=false", "dialog=[]"]);
    app.until("clean", &["Idle", "frozen=false"]);
    app.wait("b as it was", || app.state("b") == typed);
    app.all_open();

    // With the close button of the window: it asks as it always does.
    app.tell("a", "retry");
    app.until("b", &["asked=true"]);
    app.tell("b", "close");
    app.until("b", &["asked=false", "dialog=[close]"]);
    app.until("a", &["Blocked", "frozen=false"]);
    app.tell("b", "keep");
    app.wait("b as it was", || app.state("b") == typed);
    app.all_open();

    // Nothing is left behind to open these documents a second time.
    app.start("new", "later", "");
    app.until("later", &["file=[Untitled]", "notice=[]"]);
}

#[test]
fn a_missing_file_is_named_and_the_others_still_come_back() {
    let Some(mut app) = app("gone") else { return };
    app.open("a", "a.docx");
    app.open("b", "b.docx");
    app.open("c", "c.docx");
    // Letting the changes go brings back the document as it is on disk.
    let before = std::fs::read(app.root.join("b.docx")).unwrap();
    app.tell("b", "type more ");
    app.until("b", &["dirty=true"]);
    app.update_from("a");
    app.until("b", &["asked=true"]);
    app.tell("b", "discard");
    app.all_closed();
    assert_eq!(std::fs::read(app.root.join("b.docx")).unwrap(), before);
    std::fs::remove_file(app.root.join("a.docx")).unwrap();

    // Opened by hand first, so the next start does not open it again.
    app.start("new", "by-hand", "c.docx");
    app.until("by-hand", &["file=[c.docx]"]);
    app.tell("by-hand", "quit");
    let back = app.come_back("new", 2);
    has(
        &back,
        &[
            "file=[Untitled]",
            "Couldn't reopen “\u{2068}a.docx\u{2069}” after the update.",
        ],
    );
    has(&back, &["file=[b.docx]", "dirty=false", "notice=[]"]);
}

#[test]
fn a_failed_installation_opens_the_closed_windows_again() {
    let Some(mut app) = app("broken") else { return };
    app.open("a", "a.docx");
    app.open("b", "b.docx");
    app.tell("b", "zoom 120");
    app.tell("b", "block 30");
    app.until("b", &["zoom=120 block=30"]);
    std::fs::write(app.root.join("broken"), "").unwrap();
    app.update_from("a");
    app.until("a", &["Failed", "frozen=false", "file=[a.docx]"]);
    app.wait("the closed window", || {
        app.again()
            .iter()
            .any(|s| s.contains("file=[b.docx]") && s.contains("zoom=120 block=30"))
    });
    assert!(!app.root.join("replaced").exists());
}

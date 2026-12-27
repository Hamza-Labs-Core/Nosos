// SPDX-License-Identifier: MPL-2.0
//! End-to-end UI and controller integration tests for the in-app self-updater
//! in `EditorWindow`.
use i_slint_core::{
    accessibility::{AccessibilityAction, AccessibleStringProperty},
    input::{InternalKeyEvent, KeyEventType},
    items::{AccessibleRole, ItemRc},
    window::WindowInner,
};
use maktab_kit::print::{
    session::Printers,
    system::{JobOptions, Printer},
    Cancel, Printout,
};
#[path = "support/installer.rs"]
mod installer;
use installer::{Attach, UpdateBackend};
use maktab_kit::update::{
    peers::{Handoff, Initiator, Progress, Stopped},
    AuthenticodePolicy, Lang, ReleaseAsset, StagedUpdate, UpdateConfig, UpdateError,
};
use nosos_core::edit::EditSession;
use nosos_slint::{
    update::{parse_release_public_key, RELEASE_PUB_HEX},
    Desktop, EditorController, EditorWindow, KitText, PrintState, UpdatePhase,
};
use slint::{
    platform::{Key, PointerEventButton, WindowEvent},
    ComponentHandle, LogicalPosition, LogicalSize, SharedString,
};
use std::{
    cell::Cell,
    ops::ControlFlow,
    panic::{catch_unwind, resume_unwind, AssertUnwindSafe},
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    time::{Duration, Instant},
};

/// Enough for an answer of the windows on a busy computer.
const LONG: Duration = Duration::from_secs(20);

type UiJob = Box<dyn FnOnce() + Send>;

/// Runs a test body on a single dedicated Slint UI thread where
/// `init_integration_test_with_system_time()` is initialized exactly once.
/// This keeps every `#[test]` function independently runnable and thread-safe
/// even under `--test-threads=2`.
fn run_on_ui_thread(f: impl FnOnce() + Send + 'static) {
    static UI_TX: OnceLock<mpsc::Sender<UiJob>> = OnceLock::new();
    // The text of a panic on the UI thread goes to the output of whichever test
    // started that thread. Keep it for the test that failed.
    static PANIC: Mutex<String> = Mutex::new(String::new());
    const UI: &str = "slint-update-test-ui";
    let tx = UI_TX.get_or_init(|| {
        let print = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if std::thread::current().name() == Some(UI) {
                *PANIC.lock().unwrap() = info.to_string();
            }
            print(info);
        }));
        let (tx, rx) = mpsc::channel::<UiJob>();
        std::thread::Builder::new()
            .name(UI.into())
            .spawn(move || {
                i_slint_backend_testing::init_integration_test_with_system_time();
                while let Ok(job) = rx.recv() {
                    job();
                }
            })
            .expect("failed to spawn Slint test UI thread");
        tx
    });
    let (done_tx, done_rx) = mpsc::channel();
    tx.send(Box::new(move || {
        let res = catch_unwind(AssertUnwindSafe(f));
        let _ = done_tx.send(res);
    }))
    .expect("Slint test UI thread exited unexpectedly");
    if let Err(payload) = done_rx.recv().expect("Slint test UI thread panicked") {
        eprintln!("{}", PANIC.lock().unwrap());
        resume_unwind(payload);
    }
}

fn pump() {
    let _ = slint::quit_event_loop();
    let _ = slint::run_event_loop();
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) {
    let started = Instant::now();
    while !pred() {
        assert!(
            started.elapsed() < timeout,
            "timed out after {timeout:?} waiting for UI/update state"
        );
        pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Wait until the installer runs. Every window has agreed by then.
fn wait_for_installer(ui: &EditorWindow, entered: &mpsc::Receiver<()>) {
    wait_until(LONG, || entered.try_recv().is_ok());
    wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Closing);
    assert!(ui.get_update_installing());
}

fn find(window: &slint::Window, label: &str) -> Option<(f32, f32)> {
    let inner = WindowInner::from_pub(window);
    let visit = |root: ItemRc| {
        root.visit_descendants(|item| {
            let named = item
                .accessible_string_property(AccessibleStringProperty::Label)
                .is_some_and(|s| s == label);
            if named && item.is_visible() {
                let at = item.geometry().center();
                let middle = item.map_to_native_window(at);
                ControlFlow::Break((middle.x, middle.y))
            } else {
                ControlFlow::Continue(())
            }
        })
    };
    visit(ItemRc::new_root(inner.component())).or_else(|| {
        let popups: Vec<_> = inner
            .active_popups()
            .iter()
            .map(|popup| popup.component.clone())
            .collect();
        popups
            .into_iter()
            .find_map(|popup| visit(ItemRc::new_root(popup)))
    })
}

fn tap(window: &slint::Window, (x, y): (f32, f32)) {
    let position = LogicalPosition::new(x, y);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}

fn click(window: &slint::Window, label: &str) {
    let at = find(window, label).unwrap_or_else(|| panic!("no control labelled {label:?}"));
    tap(window, at);
}

/// Press the button with this name, and not a text that reads the same. The
/// last one drawn is on top: a dialog covers the button of the toolbar. A screen
/// reader presses it: the question lets the pointer wait at first.
fn press(window: &slint::Window, label: &str) {
    // An event brings the question up on a window that is not drawn.
    window.dispatch_event(WindowEvent::PointerExited);
    let inner = WindowInner::from_pub(window);
    let root = ItemRc::new_root(inner.component());
    let mut at = None;
    root.visit_descendants(|item| {
        let named = item
            .accessible_string_property(AccessibleStringProperty::Label)
            .is_some_and(|s| s == label);
        if named && item.is_visible() && item.accessible_role() == AccessibleRole::Button {
            at = Some(item.clone());
        }
        ControlFlow::<()>::Continue(())
    });
    at.unwrap_or_else(|| panic!("no button named {label:?}"))
        .accessible_action(&AccessibilityAction::Default);
}

fn key(window: &slint::Window, text: impl Into<SharedString>) {
    let text = text.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
}

fn alt_key(window: &slint::Window, ch: &str) {
    let alt: SharedString = Key::Alt.into();
    let ch: SharedString = ch.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: alt.clone() });
    window.dispatch_event(WindowEvent::KeyPressed { text: ch.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text: ch });
    window.dispatch_event(WindowEvent::KeyReleased { text: alt });
}

fn type_text(window: &slint::Window, text: &str) {
    for c in text.chars() {
        key(window, c);
    }
}

fn send_ime(window: &slint::Window, preedit: &str, commit: &str) {
    let mut event = InternalKeyEvent {
        event_type: if commit.is_empty() {
            KeyEventType::UpdateComposition
        } else {
            KeyEventType::CommitComposition
        },
        preedit_text: preedit.into(),
        ..Default::default()
    };
    event.key_event.text = commit.into();
    window.dispatch_event(WindowEvent::internal(event));
}

fn unique_test_dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("nosos-update-{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn test_config(base_dir: &std::path::Path) -> UpdateConfig {
    let key = parse_release_public_key(RELEASE_PUB_HEX).unwrap();
    let mut cfg = UpdateConfig::with_dirs(
        "Nosos",
        "نصوص",
        "0.1.6",
        "https://github.com/Hamza-Labs-Core/Nosos/releases/latest/download/release.json",
        key,
        base_dir.join("install"),
        base_dir.join("staging"),
    );
    cfg.authenticode_policy = AuthenticodePolicy::RequireValid;
    cfg
}

fn sample_staged(version: &str) -> StagedUpdate {
    StagedUpdate {
        version: version.to_owned(),
        target: "windows-x64".to_owned(),
        path: PathBuf::from("NososSetup-test.exe"),
        asset: ReleaseAsset {
            size: 1024,
            sha256: "0".repeat(64),
            url: None,
            filename: None,
        },
    }
}

type HandoffFn = Box<dyn FnMut(&StagedUpdate, Lang) -> Result<(), UpdateError> + Send>;

struct ScriptedBackend {
    check_calls: AtomicUsize,
    handoff_calls: AtomicUsize,
    replaces_in_place: bool,
    handoff_fn: Mutex<HandoffFn>,
}

impl ScriptedBackend {
    fn new(
        handoff_fn: impl FnMut(&StagedUpdate, Lang) -> Result<(), UpdateError> + Send + 'static,
    ) -> Arc<Self> {
        Self::with_in_place(false, handoff_fn)
    }

    fn with_in_place(
        replaces_in_place: bool,
        handoff_fn: impl FnMut(&StagedUpdate, Lang) -> Result<(), UpdateError> + Send + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            check_calls: AtomicUsize::new(0),
            handoff_calls: AtomicUsize::new(0),
            replaces_in_place,
            handoff_fn: Mutex::new(Box::new(handoff_fn)),
        })
    }
}

impl UpdateBackend for ScriptedBackend {
    fn staged(&self) -> StagedUpdate {
        self.check_calls.fetch_add(1, Ordering::SeqCst);
        sample_staged("0.2.0")
    }

    /// The windows are asked for real. Only the installer is scripted.
    fn install(
        &self,
        initiator: &Initiator,
        staged: &StagedUpdate,
        lang: Lang,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Handoff<()>, Stopped> {
        let run = || {
            self.handoff_calls.fetch_add(1, Ordering::SeqCst);
            (self.handoff_fn.lock().unwrap())(staged, lang)
        };
        let in_place = self.replaces_in_place;
        initiator.update(
            &staged.version,
            cancel,
            progress,
            || if in_place { Ok(()) } else { run() },
            |()| if in_place { run() } else { Ok(()) },
        )
    }

    fn handoff_replaces_in_place(&self) -> bool {
        self.replaces_in_place
    }
}

#[test]
fn editor_palette_and_update_banner_wire_check_install_retry_and_dismiss() {
    run_on_ui_thread(|| {
        let ui = EditorWindow::new().unwrap();
        let _controller = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach(&ui);
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        let checks = Rc::new(Cell::new(0usize));
        let retries = Rc::new(Cell::new(0usize));
        let installs = Rc::new(Cell::new(0usize));
        let dismisses = Rc::new(Cell::new(0usize));

        let c = checks.clone();
        ui.on_check_updates(move || c.set(c.get() + 1));
        let r = retries.clone();
        ui.on_retry_update(move || r.set(r.get() + 1));
        let i = installs.clone();
        ui.on_install_update(move || i.set(i.get() + 1));
        let d = dismisses.clone();
        ui.on_dismiss_update(move || d.set(d.get() + 1));

        // Banner starts hidden (idle).
        assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);

        // Command palette runs "Check for updates" (check-updates, NOT retry-update) in EN and AR.
        for rtl in [false, true] {
            ui.set_ui_rtl(rtl);
            let t = ui.global::<KitText>();
            let before = checks.get();
            click(ui.window(), &t.get_command_field());
            type_text(ui.window(), &t.get_check_for_updates());
            key(ui.window(), Key::Return);
            assert_eq!(
                checks.get(),
                before + 1,
                "palette check-for-updates command should fire (rtl={rtl})"
            );
            assert_eq!(retries.get(), 0);
        }

        // Banner buttons wire to install-update and dismiss-update cleanly.
        ui.set_ui_rtl(false);
        ui.set_update_phase(UpdatePhase::Available);
        ui.set_update_version("0.2.0".into());
        ui.set_update_message("Nosos 0.2.0 is available.".into());
        let t = ui.global::<KitText>();
        click(ui.window(), &t.get_update_now());
        assert_eq!(installs.get(), 1);
        click(ui.window(), &t.get_update_dismiss());
        assert_eq!(dismisses.get(), 1);

        // Error state exposes retry button wired to retry-update (separated from palette check-updates).
        ui.set_update_phase(UpdatePhase::Failed);
        ui.set_update_message("Update failed. Could not reach the update server.".into());
        let before_retries = retries.get();
        let before_checks = checks.get();
        click(ui.window(), &t.get_update_retry());
        assert_eq!(retries.get(), before_retries + 1);
        assert_eq!(checks.get(), before_checks);
        let _ = ui.hide();
    });
}

#[test]
fn delayed_handoff_freezes_typing_ime_and_rejects_palette_check() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("delayed-handoff");
        let cfg = test_config(&dir);
        let log_file = cfg.log_file.clone().unwrap();

        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<Result<(), UpdateError>>();
        let release_rx = Mutex::new(release_rx);
        let entered_tx = Mutex::new(Some(entered_tx));

        let backend = ScriptedBackend::new(move |_staged, _lang| {
            if let Some(tx) = entered_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            release_rx.lock().unwrap().recv().unwrap()
        });

        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();

        // 1. Trigger manual check from the palette and wait for Available.
        let t = ui.global::<KitText>();
        click(ui.window(), &t.get_command_field());
        type_text(ui.window(), &t.get_check_for_updates());
        key(ui.window(), Key::Return);
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);
        assert_eq!(backend.check_calls.load(Ordering::SeqCst), 1);

        // 2. Click "Update now" on clean document -> enters Closing & freezes editor.
        click(ui.window(), &t.get_update_now());
        wait_for_installer(&ui, &entered_rx);
        assert_eq!(ui.get_update_phase(), UpdatePhase::Closing);
        assert!(ui.get_update_busy());
        assert!(ui.get_update_installing());
        assert!(!ui.get_editor_has_focus());

        // 3. Attempt keyboard typing, IME composition, direct commands, and palette checks during handoff.
        ui.invoke_focus_editor();
        assert!(
            !ui.get_editor_has_focus(),
            "focus-editor must not re-enable editing while installing"
        );
        type_text(ui.window(), "SHOULD_NOT_APPEAR");
        key(ui.window(), Key::Return);
        send_ime(ui.window(), "漢", "");
        send_ime(ui.window(), "", "漢字");
        ui.invoke_dispatch("text".into(), "DISPATCH_BLOCKED".into());
        ui.invoke_dispatch("paragraph-text".into(), "A11Y_BLOCKED".into());
        ui.invoke_dispatch("bold".into(), "".into());
        ui.invoke_dispatch("table".into(), "".into());
        ui.invoke_command("text".into(), "DIRECT_BLOCKED".into());
        ui.invoke_input_edited("IME_CALLBACK_BLOCKED".into(), 20);

        // Trigger command palette "Check for updates" and banner retry during delayed handoff.
        ui.invoke_dispatch("check-updates".into(), "".into());
        ui.invoke_check_updates();
        ui.invoke_retry_update();
        pump();

        // Document stayed completely clean and unchanged; no second check started; Closing stayed intact.
        assert_eq!(editor.borrow().session().full_text(), "");
        assert!(!editor.borrow().session().is_dirty());
        assert!(!ui.get_state().dirty);
        assert!(!ui.get_has_composition());
        assert_eq!(
            backend.check_calls.load(Ordering::SeqCst),
            1,
            "manual/palette check must be rejected while installation is in progress"
        );
        assert_eq!(ui.get_update_phase(), UpdatePhase::Closing);

        // 4. Release handoff with Ok(()) -> window hides cleanly.
        release_tx.send(Ok(())).unwrap();
        wait_until(LONG, || !ui.window().is_visible());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);

        // Log file was written inside staging_dir/update.log.
        let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
        assert!(log_text.contains("handoff_started"), "log: {log_text}");
        assert!(
            log_text.contains("manual_check_rejected"),
            "log: {log_text}"
        );
        assert!(log_text.contains("handoff_succeeded"), "log: {log_text}");

        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn handoff_failure_unfreezes_editor_and_restores_editing() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("handoff-failure");
        let cfg = test_config(&dir);

        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<Result<(), UpdateError>>();
        let release_rx = Mutex::new(release_rx);
        let entered_tx = Mutex::new(Some(entered_tx));

        let backend = ScriptedBackend::new(move |_staged, _lang| {
            if let Some(tx) = entered_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            release_rx.lock().unwrap().recv().unwrap()
        });

        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);

        ui.invoke_install_update();
        wait_for_installer(&ui, &entered_rx);
        assert!(ui.get_update_installing());
        assert_eq!(ui.get_update_phase(), UpdatePhase::Closing);

        // Fail handoff -> must unfreeze editor, keep window open, and surface RelaunchFailed.
        release_tx
            .send(Err(UpdateError::LaunchFailed("spawn failed".into())))
            .unwrap();
        wait_until(LONG, || {
            ui.get_update_phase() == UpdatePhase::RelaunchFailed && !ui.get_update_installing()
        });
        assert!(!ui.get_update_installing());
        assert!(!ui.get_update_busy());
        assert!(ui.window().is_visible());

        // Editing works again immediately after unfreeze.
        ui.invoke_focus_editor();
        assert!(ui.get_editor_has_focus());
        type_text(ui.window(), "restored");
        assert_eq!(editor.borrow().session().full_text(), "restored");
        assert!(ui.get_state().dirty);

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn unsaved_work_is_asked_about_and_the_update_can_be_called_off_or_go_on() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("dirty-save-palette");
        let cfg = test_config(&dir);
        let doc_path = dir.join("saved.docx");

        let backend = ScriptedBackend::new(move |_staged, _lang| Ok(()));

        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();

        // 1. Stage an available update.
        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);

        // 2. Make an unsaved edit and click "Update now": the window asks, and stays usable when the user cancels.
        type_text(ui.window(), "unsaved draft");
        assert!(ui.get_state().dirty);
        let t = ui.global::<KitText>();
        click(ui.window(), &t.get_update_now());
        wait_until(LONG, || ui.get_asking_update());
        assert_eq!(ui.get_dialog(), "close");
        ui.window().dispatch_event(WindowEvent::PointerExited);
        assert!(find(ui.window(), "Save your changes before updating?").is_some());
        // The question covers the button of the banner.
        press(ui.window(), "Cancel update");
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Blocked);
        assert!(!ui.get_asking_update());
        assert_eq!(ui.get_dialog(), "");
        assert!(!ui.get_update_installing());
        assert!(ui.get_state().dirty);
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
        ui.invoke_focus_editor();
        type_text(ui.window(), " goes on");
        assert_eq!(
            editor.borrow().session().full_text(),
            "unsaved draft goes on"
        );

        // 3. The banner has the button while the windows are asked. It does the same.
        ui.invoke_retry_update();
        wait_until(LONG, || ui.get_asking_update());
        assert_eq!(ui.get_update_phase(), UpdatePhase::Waiting);
        ui.invoke_dismiss_update();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Blocked);
        wait_until(LONG, || !ui.get_asking_update());
        assert_eq!(ui.get_dialog(), "");

        // 4. Select "Check for updates" from the command palette: MUST NOT auto-install/exit!
        click(ui.window(), &t.get_command_field());
        type_text(ui.window(), &t.get_check_for_updates());
        key(ui.window(), Key::Return);
        pump();

        assert_eq!(
            ui.get_update_phase(),
            UpdatePhase::Available,
            "palette Check for updates must restore Available, never auto-install"
        );
        assert_eq!(ui.get_update_version(), "0.2.0");
        assert_eq!(
            backend.handoff_calls.load(Ordering::SeqCst),
            0,
            "palette Check for updates must NOT invoke installer handoff"
        );
        assert!(ui.window().is_visible());

        // 5. "Update now", and Save in the question. A new document needs a name first.
        click(ui.window(), &t.get_update_now());
        wait_until(LONG, || ui.get_asking_update());
        press(ui.window(), "Save");
        assert_eq!(ui.get_dialog(), "save");
        for _ in 0..30 {
            pump();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ui.get_asking_update(), "it waits for the name");
        ui.invoke_dispatch("write".into(), doc_path.to_string_lossy().as_ref().into());
        assert!(doc_path.is_file());
        assert!(!ui.get_state().dirty);
        wait_until(LONG, || !ui.window().is_visible());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);

        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

static LET_GO: AtomicBool = AtomicBool::new(false);
/// A printer that is not done before it is told.
struct Held;
impl Printers for Held {
    fn list(&self) -> maktab_kit::print::Result<Vec<Printer>> {
        Ok(vec![Printer {
            name: "Office".into(),
            title: "Office".into(),
            default: true,
            duplex: true,
            color: true,
        }])
    }
    fn print(
        &self,
        _: &Printout,
        _: &JobOptions,
        cancel: &Cancel,
    ) -> maktab_kit::print::Result<()> {
        while !LET_GO.load(Ordering::SeqCst) {
            cancel.check()?;
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

#[test]
fn an_update_during_a_print_job_asks_once_and_after_the_job() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("print-job");
        let backend = ScriptedBackend::new(move |_staged, _lang| Ok(()));
        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .with_desktop(Desktop {
                printers: || Arc::new(Held),
                ..Desktop::default()
            })
            .attach_with_updater(&ui, test_config(&dir), false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();
        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);
        type_text(ui.window(), "unsaved draft");
        let state = ui.global::<PrintState>();
        ui.invoke_dispatch("print".into(), "".into());
        wait_until(LONG, || !state.get_busy() && state.get_can_print());
        state.invoke_print();
        wait_until(LONG, || state.get_printing());

        // The windows are asked every 100 ms.
        let turns = || {
            let end = Instant::now() + Duration::from_millis(600);
            while Instant::now() < end {
                pump();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        ui.invoke_install_update();
        turns();
        assert!(state.get_open() && state.get_printing());
        assert!(!ui.get_asking_update() && !ui.get_unsaved_open());
        assert_eq!(ui.get_dialog(), "");

        LET_GO.store(true, Ordering::SeqCst);
        wait_until(LONG, || ui.get_asking_update());
        assert!(!state.get_open(), "the question would be under it");
        assert!(ui.get_unsaved_open() && ui.get_dialog() == "close");
        press(ui.window(), "Cancel update");
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Blocked);
        turns();
        assert!(!ui.get_asking_update() && !ui.get_unsaved_open());
        assert_eq!(ui.get_dialog(), "");
        assert_eq!(editor.borrow().session().full_text(), "unsaved draft");
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
        assert!(ui.window().is_visible());

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn text_that_is_still_composed_joins_the_document_before_the_question() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("ime-flush-block");
        let cfg = test_config(&dir);

        let backend = ScriptedBackend::new(move |_staged, _lang| Ok(()));

        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();

        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);

        // Document is clean until uncommitted IME composition is flushed.
        assert!(!ui.get_state().dirty);
        send_ime(ui.window(), "漢", "");
        assert!(ui.get_has_composition());

        let t = ui.global::<KitText>();
        click(ui.window(), &t.get_update_now());

        // Composition must have been flushed into the document, and the window asks about it.
        wait_until(LONG, || ui.get_asking_update());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
        assert_eq!(editor.borrow().session().full_text(), "漢");
        assert!(ui.get_state().dirty);
        assert!(ui.window().is_visible());

        // Letting the changes go closes the window for the update.
        press(ui.window(), "Discard changes");
        wait_until(LONG, || !ui.window().is_visible());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn a_dialog_that_was_changed_is_asked_about_before_the_update() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("dialog-block");
        let cfg = test_config(&dir);
        let backend = ScriptedBackend::new(move |_staged, _lang| Ok(()));
        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);
        ui.invoke_dispatch("page-setup".into(), "".into());
        let mut form = ui.get_page_form();
        form.top = "wide".into();
        ui.set_page_form(form.clone());

        // What can not be used calls the update off, and the dialog says why.
        ui.invoke_install_update();
        wait_until(LONG, || !ui.get_notice().is_empty());
        assert!(ui.window().is_visible() && !ui.get_asking_update());
        assert_eq!(ui.get_dialog(), "page-setup");
        wait_until(LONG, || !ui.get_update_installing());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);

        form.top = "3".into();
        ui.set_page_form(form);
        wait_until(LONG, || !ui.get_update_busy());
        ui.invoke_install_update();
        wait_until(LONG, || ui.get_asking_update());
        assert!(ui.get_state().dirty && ui.get_unsaved_open());
        let top = editor.borrow().session().document().section.margins[0];
        assert!((top - 85.04).abs() < 0.1);
        press(ui.window(), "Discard changes");
        wait_until(LONG, || !ui.window().is_visible());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

// Signed with the test-only Ed25519 seed [1; 32]. The asset is four
// bytes ("real") and cannot execute as a platform installer.
const FEED: &[u8] = br#"{"body":"{\"version\":\"0.2.0\",\"published\":1760000000,\"assets\":{\"windows-x64\":{\"size\":4,\"sha256\":\"aa33996d60e89311b4d1a920dae03c6d7fa3ae1956c52662e273aad4683e577f\"}}}","signature":"5a0f48ea39319faecbf32e76be813021a096a5fc47704346371ee607768974c0cc1b26097757ae6e4d679115853fcf1e728a28922e75b1ab63d08da6e92aec06"}"#;

struct Feed(std::net::TcpListener);

impl Feed {
    fn start(dir: &std::path::Path) -> (Self, UpdateConfig) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let mut cfg = UpdateConfig::with_dirs(
            "Nosos",
            "نصوص",
            "0.1.6",
            format!("{base}/release.json"),
            parse_release_public_key(
                "8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c",
            )
            .unwrap(),
            dir.join("install"),
            dir.join("staging"),
        );
        cfg.target = "windows-x64".into();
        cfg.download_base_url = Some(base);
        cfg.set_allow_insecure_loopback_for_tests(true);
        (Self(listener), cfg)
    }

    fn request(&self) -> std::net::TcpStream {
        use std::io::BufRead;
        let mut stream = None;
        wait_until(LONG, || {
            stream = self.0.accept().ok().map(|(socket, _)| socket);
            stream.is_some()
        });
        let socket = stream.unwrap();
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(LONG)).unwrap();
        for line in std::io::BufReader::new(&socket).lines() {
            if line.unwrap().is_empty() {
                break;
            }
        }
        socket
    }
}

fn respond(mut socket: std::net::TcpStream, body: &[u8]) {
    use std::io::Write;
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )
    .unwrap();
    socket.write_all(body).unwrap();
}

fn logged(path: &std::path::Path, event: &str) -> usize {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .matches(event)
        .count()
}

#[test]
fn cooperative_cancellation_cleans_up_without_error_banner_and_cancels_on_close() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("coop-cancel");
        let (feed, cfg) = Feed::start(&dir);
        let log = cfg.log_file.clone().unwrap();
        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_update_driver(&ui, cfg, false, nosos_slint::update::kit_driver);
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();
        ui.invoke_check_updates();
        let first = feed.request();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Checking);
        key(ui.window(), Key::F6);
        assert!(ui.get_update_banner_has_focus());
        key(ui.window(), Key::Escape);
        assert!(ui.get_editor_has_focus());
        respond(first, FEED);
        wait_until(LONG, || logged(&log, "check: cancelled") == 1);
        assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
        assert!(!ui.get_update_busy());
        assert!(ui.get_update_message().is_empty());
        ui.invoke_check_updates();
        let second = feed.request();
        editor.borrow_mut().closed();
        respond(second, FEED);
        wait_until(LONG, || logged(&log, "check: cancelled") == 2);
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(dir);
    });
}

#[test]
fn keyboard_banner_access_moves_focus_and_restores_without_breaking_editor_tab() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("keyboard-banner");
        let cfg = test_config(&dir);

        let backend = ScriptedBackend::new(move |_staged, _lang| Ok(()));

        let mut session = EditSession::new_blank(false);
        session.insert_table(0, 1, 2).unwrap();
        session.set_cell_text(1, 0, 0, "A").unwrap();
        session.set_cell_text(1, 0, 1, "B").unwrap();
        session.mark_saved();

        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(session, None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();

        // Show the staged fixture through the editor host.
        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);

        // 1. Tab inside document keeps focus in the editor (navigates into table cell).
        assert!(ui.get_editor_has_focus());
        key(ui.window(), Key::Tab);
        assert!(
            ui.get_editor_has_focus(),
            "Tab inside document must stay in the editor"
        );
        assert_eq!(ui.get_update_phase(), UpdatePhase::Available);

        // 2. F6 moves focus to UpdateBanner; Tab reaches Update now button; Escape restores editor focus.
        key(ui.window(), Key::F6);
        assert!(!ui.get_editor_has_focus());
        assert!(ui.get_update_banner_has_focus());
        key(ui.window(), Key::Tab);
        key(ui.window(), Key::Escape);
        assert!(
            ui.get_editor_has_focus(),
            "Escape from UpdateBanner button must restore focus to document editor"
        );
        assert!(!ui.get_update_banner_has_focus());

        // 3. Alt+U focuses banner, Tab twice reaches Dismiss, Return dismisses and restores editor focus.
        alt_key(ui.window(), "u");
        assert!(ui.get_update_banner_has_focus());
        assert!(!ui.get_editor_has_focus());
        key(ui.window(), Key::Tab); // Update now
        key(ui.window(), Key::Tab); // Dismiss
        key(ui.window(), Key::Return);
        assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
        assert!(
            ui.get_editor_has_focus(),
            "Dismissing UpdateBanner must restore focus to document editor"
        );

        // 4. Re-check -> Available -> F6 -> Tab onto Update now -> Return triggers real install handoff.
        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);
        key(ui.window(), Key::F6);
        assert!(ui.get_update_banner_has_focus());
        key(ui.window(), Key::Tab);
        key(ui.window(), Key::Return);
        wait_until(LONG, || !ui.window().is_visible());
        assert_eq!(
            backend.handoff_calls.load(Ordering::SeqCst),
            1,
            "Tab from banner scope onto Update now button + Return must trigger real install handoff"
        );

        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn a_document_in_the_install_dir_is_not_saved_there_and_does_not_block_the_update() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("install-dir-protect");
        let cfg = test_config(&dir);
        let install_dir = cfg.install_dir.clone();
        let log_file = cfg.log_file.clone().unwrap();
        std::fs::create_dir_all(&install_dir).unwrap();

        let install_doc = install_dir.join("existing.docx");
        let original_bytes =
            nosos_core::write::write_docx(EditSession::new_blank(false).document()).unwrap();
        std::fs::write(&install_doc, &original_bytes).unwrap();

        let backend = ScriptedBackend::new(move |_staged, _lang| Ok(()));

        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::for_file(
            EditSession::open(&original_bytes).unwrap(),
            install_doc.clone(),
            &original_bytes,
            false,
        )
        .unwrap()
        .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();

        // 1. Stage an available update.
        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);

        // 3. Edit document, then attempt in-place Save -> refused, stays dirty, original untouched.
        type_text(ui.window(), "important user work");
        assert!(ui.get_state().dirty);
        ui.invoke_dispatch("save".into(), "".into());
        assert!(ui.get_state().dirty);
        assert!(
            ui.get_notice().contains("installation folder"),
            "expected EN save refusal notice, got: {}",
            ui.get_notice()
        );
        assert_eq!(std::fs::read(&install_doc).unwrap(), original_bytes);
        assert_eq!(ui.get_dialog(), "save");

        // 4. Attempt Save As and Export into install_dir (including `..` traversal) -> all refused.
        let nested_docx = install_dir.join("sub").join("copy.docx");
        ui.invoke_dispatch(
            "write".into(),
            nested_docx.to_string_lossy().as_ref().into(),
        );
        assert!(ui.get_state().dirty);
        assert!(!nested_docx.exists());
        assert!(ui.get_notice().contains("installation folder"));

        let traversal_docx = install_dir.join("sub").join("..").join("traversal.docx");
        ui.invoke_dispatch(
            "write".into(),
            traversal_docx.to_string_lossy().as_ref().into(),
        );
        assert!(ui.get_state().dirty);
        assert!(!install_dir.join("traversal.docx").exists());

        ui.set_dialog("export".into());
        let inside_export = install_dir.join("copy.txt");
        ui.invoke_dispatch(
            "write".into(),
            inside_export.to_string_lossy().as_ref().into(),
        );
        assert!(ui.get_state().dirty);
        assert!(!inside_export.exists());

        // Saving a copy releases the open path. Setup keeps the original.
        let safe_doc = dir.join("saved-safely.docx");
        ui.set_dialog("save".into());
        ui.invoke_dispatch("write".into(), safe_doc.to_string_lossy().as_ref().into());
        assert!(!ui.get_state().dirty);
        assert!(safe_doc.is_file());

        assert!(install_doc.exists());
        ui.invoke_install_update();
        wait_until(LONG, || !ui.window().is_visible());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);

        let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
        assert!(!log_text.contains("existing.docx"));

        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn close_blocked_during_delayed_handoff_and_allowed_after_failure() {
    run_on_ui_thread(|| {
        // Part 1: delayed FAILED handoff keeps the window open on CloseRequested while
        // installing, then allows CloseRequested cleanly once failure unfreezes it.
        let dir1 = unique_test_dir("close-fail");
        let cfg1 = test_config(&dir1);
        let (entered1_tx, entered1_rx) = mpsc::channel::<()>();
        let (release1_tx, release1_rx) = mpsc::channel::<Result<(), UpdateError>>();
        let entered1_tx = Mutex::new(Some(entered1_tx));
        let release1_rx = Mutex::new(release1_rx);

        let backend1 = ScriptedBackend::new(move |_staged, _lang| {
            if let Some(tx) = entered1_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            release1_rx.lock().unwrap().recv().unwrap()
        });

        let ui1 = EditorWindow::new().unwrap();
        let editor1 = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui1, cfg1, false, backend1.clone());
        ui1.show().unwrap();
        ui1.window().set_size(LogicalSize::new(1360., 840.));

        ui1.invoke_check_updates();
        wait_until(LONG, || ui1.get_update_phase() == UpdatePhase::Available);

        ui1.invoke_install_update();
        wait_for_installer(&ui1, &entered1_rx);
        assert!(ui1.get_update_installing());
        assert_eq!(ui1.get_update_phase(), UpdatePhase::Closing);

        // CloseRequested during delayed handoff MUST keep the window shown.
        ui1.window().dispatch_event(WindowEvent::CloseRequested);
        pump();
        assert!(
            ui1.window().is_visible(),
            "the window must stay shown when CloseRequested arrives during handoff"
        );
        assert!(ui1.get_update_installing());
        assert_eq!(ui1.get_update_phase(), UpdatePhase::Closing);

        // Fail handoff -> unfreezes the editor and surfaces RelaunchFailed.
        release1_tx
            .send(Err(UpdateError::LaunchFailed("spawn failed".into())))
            .unwrap();
        wait_until(LONG, || {
            ui1.get_update_phase() == UpdatePhase::RelaunchFailed && !ui1.get_update_installing()
        });
        assert!(!ui1.get_update_installing());
        assert!(ui1.window().is_visible());

        // Now CloseRequested closes cleanly after failure unfreezes it.
        ui1.window().dispatch_event(WindowEvent::CloseRequested);
        pump();
        assert!(
            !ui1.window().is_visible(),
            "the window should close cleanly after failed handoff unfreezes"
        );
        assert_eq!(backend1.handoff_calls.load(Ordering::SeqCst), 1);
        editor1.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(&dir1);

        // Part 2: delayed SUCCESSFUL handoff also blocks CloseRequested while installing,
        // and does not prematurely shut down the handoff before it completes cleanly.
        let dir2 = unique_test_dir("close-ok");
        let cfg2 = test_config(&dir2);
        let (entered2_tx, entered2_rx) = mpsc::channel::<()>();
        let (release2_tx, release2_rx) = mpsc::channel::<Result<(), UpdateError>>();
        let entered2_tx = Mutex::new(Some(entered2_tx));
        let release2_rx = Mutex::new(release2_rx);

        let backend2 = ScriptedBackend::new(move |_staged, _lang| {
            if let Some(tx) = entered2_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            release2_rx.lock().unwrap().recv().unwrap()
        });

        let ui2 = EditorWindow::new().unwrap();
        let editor2 = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui2, cfg2, false, backend2.clone());
        ui2.show().unwrap();
        ui2.window().set_size(LogicalSize::new(1360., 840.));

        ui2.invoke_check_updates();
        wait_until(LONG, || ui2.get_update_phase() == UpdatePhase::Available);

        ui2.invoke_install_update();
        wait_for_installer(&ui2, &entered2_rx);
        assert!(ui2.get_update_installing());

        ui2.window().dispatch_event(WindowEvent::CloseRequested);
        pump();
        assert!(
            ui2.window().is_visible(),
            "the window must stay shown while successful handoff is still in progress"
        );
        assert!(ui2.get_update_installing());

        release2_tx.send(Ok(())).unwrap();
        wait_until(LONG, || !ui2.window().is_visible());
        assert_eq!(backend2.handoff_calls.load(Ordering::SeqCst), 1);
        editor2.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(&dir2);
    });
}

#[test]
fn dismiss_invalidates_queued_successful_check_completion() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("dismiss-race");
        let (feed, cfg) = Feed::start(&dir);
        let log = cfg.log_file.clone().unwrap();
        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_update_driver(&ui, cfg, false, nosos_slint::update::kit_driver);
        ui.invoke_check_updates();
        respond(feed.request(), FEED);
        respond(feed.request(), b"real");
        // Keep Slint stopped until Kit has staged the update.
        let start = Instant::now();
        while logged(&log, "check: staged") == 0 {
            assert!(start.elapsed() < LONG);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ui.get_update_busy());
        ui.invoke_dismiss_update();
        std::thread::sleep(Duration::from_millis(200));
        pump();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
        assert!(!ui.get_update_busy());
        assert!(ui.get_update_message().is_empty());
        assert!(ui.get_update_version().is_empty());
        assert_eq!(logged(&log, "nosos.check_staged"), 0);
        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(dir);
    });
}

#[test]
fn quiet_failure_stays_hidden_and_manual_retry_reaches_the_feed() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("quiet-failure");
        let (feed, mut cfg) = Feed::start(&dir);
        let log = cfg.log_file.clone().unwrap();
        cfg.current_version = "0.2.0".into();
        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_update_driver(&ui, cfg, true, nosos_slint::update::kit_driver);
        respond(feed.request(), b"invalid");
        wait_until(LONG, || logged(&log, "check: failed") == 1);
        std::thread::sleep(Duration::from_millis(200));
        pump();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
        assert!(!ui.get_update_busy());
        ui.invoke_check_updates();
        respond(feed.request(), FEED);
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Latest);
        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(dir);
    });
}

#[test]
fn quiet_check_promotes_and_real_peers_ask_before_install() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("shared-update");
        let (feed, cfg) = Feed::start(&dir);
        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_update_driver(&ui, cfg, true, nosos_slint::update::kit_driver);
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();
        type_text(ui.window(), "draft");
        let quiet = feed.request();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
        ui.invoke_check_updates();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Checking);
        respond(quiet, FEED);
        let download = feed.request();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Downloading);
        respond(download, b"real");
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);
        assert_eq!(ui.get_update_version(), "0.2.0");
        ui.invoke_install_update();
        wait_until(LONG, || ui.get_asking_update());
        assert!(!ui.get_update_installing());
        assert_eq!(ui.get_update_phase(), UpdatePhase::Waiting);
        ui.invoke_dismiss_update();
        wait_until(LONG, || {
            ui.get_update_phase() == UpdatePhase::Blocked && !ui.get_asking_update()
        });
        assert!(ui.get_state().dirty);
        ui.invoke_check_updates();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Available);
        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(dir);
    });
}

#[test]
fn manual_checks_localize_failures_and_latest_while_uninstalled_copies_stay_quiet() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("shared-latest");
        let (feed, mut cfg) = Feed::start(&dir);
        cfg.current_version = "0.2.0".into();
        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_update_driver(&ui, cfg, false, nosos_slint::update::kit_driver);
        std::thread::sleep(Duration::from_millis(200));
        pump();
        assert!(feed.0.accept().is_err());
        for (body, phase) in [
            (b"invalid".as_slice(), UpdatePhase::Failed),
            (FEED, UpdatePhase::Latest),
        ] {
            ui.invoke_check_updates();
            respond(feed.request(), body);
            wait_until(LONG, || ui.get_update_phase() == phase);
            let message = ui.get_update_message();
            assert!(!message.is_empty());
            ui.invoke_dispatch("language".into(), "".into());
            pump();
            assert_ne!(ui.get_update_message(), message);
        }
        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(dir);
    });
}

#[test]
fn nested_documents_do_not_block_handoff_for_an_outside_document() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("nested-preexisting-docs");
        let cfg = test_config(&dir);
        let install_dir = cfg.install_dir.clone();
        use maktab_kit::update::owned_tree::{write_manifest, DEFAULT_MAX_MANIFEST_BYTES};
        std::fs::create_dir_all(&install_dir).unwrap();
        std::fs::write(install_dir.join("Nosos.exe"), b"bin").unwrap();
        std::fs::write(install_dir.join("Nosos.ico"), b"icon").unwrap();
        std::fs::write(install_dir.join("uninstall.exe"), b"uninst").unwrap();
        write_manifest(&install_dir, DEFAULT_MAX_MANIFEST_BYTES).unwrap();
        let nested_dir = install_dir.join("projects").join("2026");
        std::fs::create_dir_all(&nested_dir).unwrap();
        let nested_doc = nested_dir.join("report.txt");
        std::fs::write(&nested_doc, b"important user notes").unwrap();

        let outside_doc = dir.join("outside.docx");
        let bytes =
            nosos_core::write::write_docx(EditSession::new_blank(false).document()).unwrap();
        std::fs::write(&outside_doc, &bytes).unwrap();

        let backend = ScriptedBackend::new(move |_staged, _lang| Ok(()));

        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::for_file(
            EditSession::open(&bytes).unwrap(),
            outside_doc,
            &bytes,
            false,
        )
        .unwrap()
        .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);

        ui.invoke_install_update();
        wait_until(LONG, || !ui.window().is_visible());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);
        assert!(nested_doc.exists());
        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn a_document_opened_later_from_the_install_dir_does_not_block_the_update() {
    run_on_ui_thread(|| {
        // The window starts blank and stages an update. Then a document of the
        // installation folder takes its place. Setup keeps it.
        let dir = unique_test_dir("install-doc-opened-later");
        let cfg = test_config(&dir);
        std::fs::create_dir_all(&cfg.install_dir).unwrap();
        let document = cfg.install_dir.join("opened-later.docx");
        let bytes =
            nosos_core::write::write_docx(EditSession::new_blank(false).document()).unwrap();
        std::fs::write(&document, &bytes).unwrap();

        let backend = ScriptedBackend::new(move |_staged, _lang| Ok(()));
        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);
        ui.invoke_dispatch("open".into(), "".into());
        assert_eq!(ui.get_dialog(), "open");
        ui.invoke_dispatch("write".into(), document.to_string_lossy().as_ref().into());
        assert_eq!(ui.get_state().name, "opened-later.docx");

        ui.invoke_install_update();
        wait_until(LONG, || !ui.window().is_visible());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read(&document).unwrap(), bytes);

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn late_document_does_not_block_exit() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("pre-exit-revalidation-docs");
        let cfg = test_config(&dir);
        let install_dir = cfg.install_dir.clone();
        std::fs::create_dir_all(&install_dir).unwrap();

        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (proceed_tx, proceed_rx) = mpsc::channel::<()>();
        let entered_tx = Mutex::new(Some(entered_tx));
        let proceed_rx = Mutex::new(proceed_rx);

        let backend = ScriptedBackend::new(move |_staged, _lang| {
            if let Some(tx) = entered_tx.lock().unwrap().take() {
                let _ = tx.send(());
            }
            let _ = proceed_rx.lock().unwrap().recv();
            Ok(())
        });

        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);

        ui.invoke_install_update();
        wait_for_installer(&ui, &entered_rx);
        assert!(ui.get_update_installing());

        // Drop a user document into install_dir while handoff is returning Ok(()).
        let late_doc = install_dir.join("dropped-before-exit.docx");
        std::fs::write(&late_doc, b"precious").unwrap();
        proceed_tx.send(()).unwrap();

        wait_until(LONG, || !ui.window().is_visible());
        assert!(late_doc.is_file());

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn unix_in_place_relaunch_failure_shows_bilingual_dismiss_only_notice_and_blocks_retry() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("unix-relaunch-failed");
        let cfg = test_config(&dir);

        let backend = ScriptedBackend::with_in_place(true, move |_staged, _lang| {
            Err(UpdateError::LaunchFailed("exec failed".into()))
        });

        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        ui.invoke_check_updates();
        wait_until(LONG, || ui.get_update_phase() == UpdatePhase::Available);

        ui.invoke_install_update();
        wait_until(LONG, || {
            ui.get_update_phase() == UpdatePhase::Latest && !ui.get_update_installing()
        });
        assert!(!ui.get_update_busy());
        assert!(ui.window().is_visible());
        assert!(
            ui.get_update_message().contains("Close and reopen Nosos"),
            "expected EN close-and-reopen notice, got: {}",
            ui.get_update_message()
        );

        // Switching language keeps the dismiss-only close-and-reopen notice localized in Arabic.
        ui.invoke_dispatch("language".into(), "".into());
        pump();
        assert!(ui.get_ui_rtl());
        assert_eq!(ui.get_update_phase(), UpdatePhase::Latest);
        assert!(
            ui.get_update_message().contains("أغلقه وأعد فتحه"),
            "expected AR close-and-reopen notice after language toggle, got: {}",
            ui.get_update_message()
        );

        // Superseded process refuses further checks, retries, and installs.
        ui.invoke_check_updates();
        ui.invoke_retry_update();
        ui.invoke_install_update();
        pump();
        assert_eq!(backend.check_calls.load(Ordering::SeqCst), 1);
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);
        assert_eq!(ui.get_update_phase(), UpdatePhase::Latest);

        // Dismiss hides the notice cleanly.
        ui.invoke_dismiss_update();
        pump();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

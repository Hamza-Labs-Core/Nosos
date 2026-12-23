// SPDX-License-Identifier: MPL-2.0
//! End-to-end UI and controller integration tests for the in-app self-updater
//! in `EditorWindow` and `ViewerWindow`.
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    input::{InternalKeyEvent, KeyEventType},
    items::ItemRc,
    window::WindowInner,
};
use maktab_kit::update::{
    AuthenticodePolicy, Lang, ReleaseAsset, StagedUpdate, TransferCause, TransferError,
    UpdateConfig, UpdateError,
};
use nosos_core::edit::EditSession;
use nosos_slint::{
    update::{parse_release_public_key, UpdateBackend, RELEASE_PUB_HEX},
    EditorController, EditorWindow, KitText, UpdatePhase, ViewerWindow,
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

type UiJob = Box<dyn FnOnce() + Send>;

/// Runs a test body on a single dedicated Slint UI thread where
/// `init_integration_test_with_system_time()` is initialized exactly once.
/// This keeps every `#[test]` function independently runnable and thread-safe
/// even under `--test-threads=2`.
fn run_on_ui_thread(f: impl FnOnce() + Send + 'static) {
    static UI_TX: OnceLock<mpsc::Sender<UiJob>> = OnceLock::new();
    let tx = UI_TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<UiJob>();
        std::thread::Builder::new()
            .name("slint-update-test-ui".into())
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
        if let Some(message) = payload.downcast_ref::<String>() {
            panic!("UI thread: {message}")
        }
        if let Some(message) = payload.downcast_ref::<&str>() {
            panic!("UI thread: {message}")
        }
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

type CheckFn = Box<
    dyn FnMut(
            &UpdateConfig,
            &AtomicBool,
            &AtomicBool,
        ) -> Result<Option<StagedUpdate>, TransferError>
        + Send,
>;
type HandoffFn =
    Box<dyn FnMut(&UpdateConfig, &StagedUpdate, Lang) -> Result<(), UpdateError> + Send>;

struct ScriptedBackend {
    check_calls: AtomicUsize,
    handoff_calls: AtomicUsize,
    replaces_in_place: bool,
    check_fn: Mutex<CheckFn>,
    handoff_fn: Mutex<HandoffFn>,
}

impl ScriptedBackend {
    fn new(
        check_fn: impl FnMut(
                &UpdateConfig,
                &AtomicBool,
                &AtomicBool,
            ) -> Result<Option<StagedUpdate>, TransferError>
            + Send
            + 'static,
        handoff_fn: impl FnMut(&UpdateConfig, &StagedUpdate, Lang) -> Result<(), UpdateError>
            + Send
            + 'static,
    ) -> Arc<Self> {
        Self::with_in_place(false, check_fn, handoff_fn)
    }

    fn with_in_place(
        replaces_in_place: bool,
        check_fn: impl FnMut(
                &UpdateConfig,
                &AtomicBool,
                &AtomicBool,
            ) -> Result<Option<StagedUpdate>, TransferError>
            + Send
            + 'static,
        handoff_fn: impl FnMut(&UpdateConfig, &StagedUpdate, Lang) -> Result<(), UpdateError>
            + Send
            + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            check_calls: AtomicUsize::new(0),
            handoff_calls: AtomicUsize::new(0),
            replaces_in_place,
            check_fn: Mutex::new(Box::new(check_fn)),
            handoff_fn: Mutex::new(Box::new(handoff_fn)),
        })
    }
}

impl UpdateBackend for ScriptedBackend {
    fn check_and_stage(
        &self,
        config: &UpdateConfig,
        asked: &AtomicBool,
        cancelled: &AtomicBool,
    ) -> Result<Option<StagedUpdate>, TransferError> {
        self.check_calls.fetch_add(1, Ordering::SeqCst);
        let mut f = self.check_fn.lock().unwrap();
        f(config, asked, cancelled)
    }

    fn handoff(
        &self,
        config: &UpdateConfig,
        staged: &StagedUpdate,
        lang: Lang,
    ) -> Result<(), UpdateError> {
        self.handoff_calls.fetch_add(1, Ordering::SeqCst);
        let mut f = self.handoff_fn.lock().unwrap();
        f(config, staged, lang)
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
            click(ui.window(), &t.get_command_field_label());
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
fn viewer_palette_and_keyboard_banner_route_work_bilingually() {
    run_on_ui_thread(|| {
        let ui = ViewerWindow::new().unwrap();
        nosos_slint::attach_chrome(&ui);
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(990., 780.));

        let checks = Rc::new(Cell::new(0usize));
        let c = checks.clone();
        ui.on_check_updates(move || c.set(c.get() + 1));

        for rtl in [false, true] {
            ui.set_rtl(rtl);
            let t = ui.global::<KitText>();
            let before = checks.get();
            click(ui.window(), &t.get_command_field_label());
            type_text(ui.window(), &t.get_check_for_updates());
            // Row 0 in ViewerWindow is "Find in document: <query>", so step down to "Check for updates".
            key(ui.window(), Key::DownArrow);
            key(ui.window(), Key::Return);
            assert_eq!(
                checks.get(),
                before + 1,
                "viewer palette check-for-updates command should fire (rtl={rtl})"
            );
        }

        // Keyboard banner access in ViewerWindow: F6 focuses banner, Escape restores focus to viewer.
        ui.set_rtl(false);
        ui.set_update_phase(UpdatePhase::Available);
        ui.set_update_version("0.2.0".into());
        ui.set_update_message("Nosos 0.2.0 is available.".into());
        assert!(ui.get_viewer_has_focus());
        key(ui.window(), Key::F6);
        assert!(ui.get_update_banner_has_focus());
        assert!(!ui.get_viewer_has_focus());
        key(ui.window(), Key::Escape);
        assert!(ui.get_viewer_has_focus());
        assert!(!ui.get_update_banner_has_focus());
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

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| {
                if let Some(tx) = entered_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                release_rx.lock().unwrap().recv().unwrap()
            },
        );

        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();

        // 1. Trigger manual check from the palette and wait for Available.
        let t = ui.global::<KitText>();
        click(ui.window(), &t.get_command_field_label());
        type_text(ui.window(), &t.get_check_for_updates());
        key(ui.window(), Key::Return);
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });
        assert_eq!(backend.check_calls.load(Ordering::SeqCst), 1);

        // 2. Click "Update now" on clean document -> enters Closing & freezes editor.
        click(ui.window(), &t.get_update_now());
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("handoff worker should start");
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
        wait_until(Duration::from_secs(5), || !ui.window().is_visible());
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

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| {
                if let Some(tx) = entered_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                release_rx.lock().unwrap().recv().unwrap()
            },
        );

        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });

        ui.invoke_install_update();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(ui.get_update_installing());
        assert_eq!(ui.get_update_phase(), UpdatePhase::Closing);

        // Fail handoff -> must unfreeze editor, keep window open, and surface RelaunchFailed.
        release_tx
            .send(Err(UpdateError::LaunchFailed("spawn failed".into())))
            .unwrap();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::RelaunchFailed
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
fn handoff_pre_exit_revalidation_aborts_exit_when_dirty() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("revalidation-abort");
        let cfg = test_config(&dir);

        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (release_tx, release_rx) = mpsc::channel::<Result<(), UpdateError>>();
        let release_rx = Mutex::new(release_rx);
        let entered_tx = Mutex::new(Some(entered_tx));

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| {
                if let Some(tx) = entered_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                release_rx.lock().unwrap().recv().unwrap()
            },
        );

        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });

        ui.invoke_install_update();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(ui.get_update_installing());

        // Simulate an unexpected dirty state right before handoff completes.
        let mut state = ui.get_state();
        state.dirty = true;
        ui.set_state(state);

        release_tx.send(Ok(())).unwrap();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Blocked
        });
        assert!(
            ui.window().is_visible(),
            "window must NOT close when pre-exit revalidation sees unsaved edits"
        );
        assert!(!ui.get_update_installing());
        assert!(!ui.get_update_busy());

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn dirty_blocked_then_save_then_palette_check_stays_available_without_handoff() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("dirty-save-palette");
        let cfg = test_config(&dir);
        let doc_path = dir.join("saved.docx");

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| Ok(()),
        );

        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();

        // 1. Stage an available update.
        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });

        // 2. Make an unsaved edit and click "Update now" -> must block safely.
        type_text(ui.window(), "unsaved draft");
        assert!(ui.get_state().dirty);
        let t = ui.global::<KitText>();
        click(ui.window(), &t.get_update_now());
        assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);

        // 3. Save the document cleanly.
        ui.set_dialog("save".into());
        ui.invoke_dispatch("write".into(), doc_path.to_string_lossy().as_ref().into());
        assert!(!ui.get_state().dirty);
        assert!(doc_path.is_file());

        // 4. Select "Check for updates" from the command palette: MUST NOT auto-install/exit!
        click(ui.window(), &t.get_command_field_label());
        type_text(ui.window(), &t.get_check_for_updates());
        key(ui.window(), Key::Return);
        pump();

        assert_eq!(
            ui.get_update_phase(),
            UpdatePhase::Available,
            "palette Check for updates after saving must restore Available, never auto-install"
        );
        assert_eq!(ui.get_update_version(), "0.2.0");
        assert_eq!(
            backend.handoff_calls.load(Ordering::SeqCst),
            0,
            "palette Check for updates must NOT invoke installer handoff"
        );
        assert!(ui.window().is_visible());

        // 5. Explicit "Update now" click now proceeds cleanly.
        click(ui.window(), &t.get_update_now());
        wait_until(Duration::from_secs(5), || !ui.window().is_visible());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);

        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn active_ime_composition_flushes_and_blocks_handoff_without_data_loss() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("ime-flush-block");
        let cfg = test_config(&dir);

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| Ok(()),
        );

        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();

        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });

        // Document is clean until uncommitted IME composition is flushed.
        assert!(!ui.get_state().dirty);
        send_ime(ui.window(), "漢", "");
        assert!(ui.get_has_composition());

        let t = ui.global::<KitText>();
        click(ui.window(), &t.get_update_now());

        // Composition must have been flushed into the document, marking it dirty and blocking handoff.
        assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
        assert_eq!(editor.borrow().session().full_text(), "漢");
        assert!(ui.get_state().dirty);
        assert!(ui.window().is_visible());

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn cooperative_cancellation_cleans_up_without_error_banner_and_cancels_on_close() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("coop-cancel");
        let cfg = test_config(&dir);

        let entered = Arc::new(AtomicUsize::new(0));
        let cancelled_observed = Arc::new(AtomicUsize::new(0));
        let entered_c = entered.clone();
        let cancelled_c = cancelled_observed.clone();

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, cancelled| {
                entered_c.fetch_add(1, Ordering::SeqCst);
                let started = Instant::now();
                while !cancelled.load(Ordering::SeqCst) {
                    assert!(
                        started.elapsed() < Duration::from_secs(5),
                        "expected cooperative cancellation flag to be set"
                    );
                    std::thread::sleep(Duration::from_millis(5));
                }
                cancelled_c.fetch_add(1, Ordering::SeqCst);
                Err(TransferError {
                    error: UpdateError::Cancelled,
                    cause: TransferCause::Stalled,
                })
            },
            move |_cfg, _staged, _lang| Ok(()),
        );

        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.invoke_focus_editor();

        // 1. User starts a manual check and cancels cooperatively via F6 -> Escape on the banner.
        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            entered.load(Ordering::SeqCst) == 1 && ui.get_update_phase() == UpdatePhase::Checking
        });
        key(ui.window(), Key::F6);
        assert!(ui.get_update_banner_has_focus());
        key(ui.window(), Key::Escape);
        assert!(ui.get_editor_has_focus());

        wait_until(Duration::from_secs(5), || {
            cancelled_observed.load(Ordering::SeqCst) == 1
                && ui.get_update_phase() == UpdatePhase::Idle
        });
        assert!(!ui.get_update_busy());
        assert!(
            ui.get_update_message().is_empty(),
            "cooperative cancellation must not show a spurious error banner"
        );

        // 2. Starting a second check and closing the editor also signals cooperative cancellation.
        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            entered.load(Ordering::SeqCst) == 2 && ui.get_update_phase() == UpdatePhase::Checking
        });
        editor.borrow_mut().closed();
        wait_until(Duration::from_secs(5), || {
            cancelled_observed.load(Ordering::SeqCst) == 2
        });

        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn keyboard_banner_access_moves_focus_and_restores_without_breaking_editor_tab() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("keyboard-banner");
        let cfg = test_config(&dir);

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| Ok(()),
        );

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

        // Stage a real Available update through the production controller.
        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });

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
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });
        key(ui.window(), Key::F6);
        assert!(ui.get_update_banner_has_focus());
        key(ui.window(), Key::Tab);
        key(ui.window(), Key::Return);
        wait_until(Duration::from_secs(5), || !ui.window().is_visible());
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
fn install_dir_save_refused_and_open_install_dir_doc_blocks_handoff_until_saved_elsewhere() {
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

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| Ok(()),
        );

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
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });

        // 2. Even while clean, handoff MUST block because the open document is inside install_dir.
        assert!(!ui.get_state().dirty);
        let t = ui.global::<KitText>();
        click(ui.window(), &t.get_update_now());
        assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
        assert!(
            ui.get_update_message().contains("installation folder"),
            "expected EN install-dir block notice, got: {}",
            ui.get_update_message()
        );
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
        assert!(ui.window().is_visible());

        // Switching to Arabic localizes the install-dir blocked banner notice.
        ui.invoke_dispatch("language".into(), "".into());
        assert!(ui.get_ui_rtl());
        assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
        assert!(
            ui.get_update_message().contains("مجلد تثبيت «نصوص»"),
            "expected AR install-dir block notice, got: {}",
            ui.get_update_message()
        );
        ui.invoke_dispatch("language".into(), "".into());
        assert!(!ui.get_ui_rtl());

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

        // 5. Save As outside install_dir succeeds and clears dirty, but handoff MUST
        //    remain blocked while `existing.docx` is still inside install_dir.
        let safe_doc = dir.join("saved-safely.docx");
        ui.set_dialog("save".into());
        ui.invoke_dispatch("write".into(), safe_doc.to_string_lossy().as_ref().into());
        assert!(!ui.get_state().dirty);
        assert!(safe_doc.is_file());

        ui.invoke_retry_update();
        pump();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
        assert!(
            ui.get_update_message()
                .contains("User documents were found"),
            "expected install-dir scan block notice while existing.docx remains, got: {}",
            ui.get_update_message()
        );
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
        assert!(ui.window().is_visible());

        // 6. Once the pre-existing file is moved out of install_dir, Retry proceeds cleanly.
        std::fs::remove_file(&install_doc).unwrap();
        ui.invoke_retry_update();
        wait_until(Duration::from_secs(5), || !ui.window().is_visible());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);

        let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
        assert!(
            log_text.contains("handoff_blocked_install_dir"),
            "log: {log_text}"
        );
        assert!(
            log_text.contains("handoff_blocked_install_dir_docs"),
            "log: {log_text}"
        );

        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn viewer_close_blocked_during_delayed_handoff_and_allowed_after_failure() {
    run_on_ui_thread(|| {
        // Part 1: delayed FAILED handoff keeps ViewerWindow open on CloseRequested while
        // installing, then allows CloseRequested cleanly once failure unfreezes it.
        let dir1 = unique_test_dir("viewer-close-fail");
        let cfg1 = test_config(&dir1);
        let (entered1_tx, entered1_rx) = mpsc::channel::<()>();
        let (release1_tx, release1_rx) = mpsc::channel::<Result<(), UpdateError>>();
        let entered1_tx = Mutex::new(Some(entered1_tx));
        let release1_rx = Mutex::new(release1_rx);

        let backend1 = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| {
                if let Some(tx) = entered1_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                release1_rx.lock().unwrap().recv().unwrap()
            },
        );

        let ui1 = ViewerWindow::new().unwrap();
        nosos_slint::attach_chrome(&ui1);
        nosos_slint::update::attach_viewer_with_backend(&ui1, cfg1, false, None, backend1.clone());
        ui1.show().unwrap();
        ui1.window().set_size(LogicalSize::new(990., 780.));

        ui1.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui1.get_update_phase() == UpdatePhase::Available
        });

        ui1.invoke_install_update();
        entered1_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("viewer handoff worker should start");
        assert!(ui1.get_update_installing());
        assert_eq!(ui1.get_update_phase(), UpdatePhase::Closing);

        // CloseRequested during delayed handoff MUST keep the viewer window shown.
        ui1.window().dispatch_event(WindowEvent::CloseRequested);
        pump();
        assert!(
            ui1.window().is_visible(),
            "ViewerWindow must stay shown when CloseRequested arrives during handoff"
        );
        assert!(ui1.get_update_installing());
        assert_eq!(ui1.get_update_phase(), UpdatePhase::Closing);

        // Fail handoff -> unfreezes viewer and surfaces RelaunchFailed.
        release1_tx
            .send(Err(UpdateError::LaunchFailed("spawn failed".into())))
            .unwrap();
        wait_until(Duration::from_secs(5), || {
            ui1.get_update_phase() == UpdatePhase::RelaunchFailed
        });
        assert!(!ui1.get_update_installing());
        assert!(ui1.window().is_visible());

        // Now CloseRequested closes cleanly after failure unfreezes the viewer.
        ui1.window().dispatch_event(WindowEvent::CloseRequested);
        pump();
        assert!(
            !ui1.window().is_visible(),
            "ViewerWindow should close cleanly after failed handoff unfreezes"
        );
        assert_eq!(backend1.handoff_calls.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir1);

        // Part 2: delayed SUCCESSFUL handoff also blocks CloseRequested while installing,
        // and does not prematurely shut down the handoff before it completes cleanly.
        let dir2 = unique_test_dir("viewer-close-ok");
        let cfg2 = test_config(&dir2);
        let (entered2_tx, entered2_rx) = mpsc::channel::<()>();
        let (release2_tx, release2_rx) = mpsc::channel::<Result<(), UpdateError>>();
        let entered2_tx = Mutex::new(Some(entered2_tx));
        let release2_rx = Mutex::new(release2_rx);

        let backend2 = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| {
                if let Some(tx) = entered2_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                release2_rx.lock().unwrap().recv().unwrap()
            },
        );

        let ui2 = ViewerWindow::new().unwrap();
        nosos_slint::attach_chrome(&ui2);
        nosos_slint::update::attach_viewer_with_backend(&ui2, cfg2, false, None, backend2.clone());
        ui2.show().unwrap();
        ui2.window().set_size(LogicalSize::new(990., 780.));

        ui2.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui2.get_update_phase() == UpdatePhase::Available
        });

        ui2.invoke_install_update();
        entered2_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("second viewer handoff worker should start");
        assert!(ui2.get_update_installing());

        ui2.window().dispatch_event(WindowEvent::CloseRequested);
        pump();
        assert!(
            ui2.window().is_visible(),
            "ViewerWindow must stay shown while successful handoff is still in progress"
        );
        assert!(ui2.get_update_installing());

        release2_tx.send(Ok(())).unwrap();
        wait_until(Duration::from_secs(5), || !ui2.window().is_visible());
        assert_eq!(backend2.handoff_calls.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir2);
    });
}

#[test]
fn dismiss_invalidates_queued_successful_check_completion() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("dismiss-race");
        let cfg = test_config(&dir);
        let log_file = cfg.log_file.clone().unwrap();

        let (returning_tx, returning_rx) = mpsc::channel::<()>();
        let returning_tx = Mutex::new(Some(returning_tx));

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| {
                if let Some(tx) = returning_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                Ok(Some(sample_staged("0.2.0")))
            },
            move |_cfg, _staged, _lang| Ok(()),
        );

        let ui = EditorWindow::new().unwrap();
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        // 1. Start a manual check; worker returns Ok(Some(staged)) and queues its
        //    event-loop completion immediately, BEFORE we pump the event loop.
        ui.invoke_check_updates();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Checking);
        returning_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("check worker should finish and queue completion");
        // Let the worker thread finish calling `upgrade_in_event_loop` while the UI
        // thread still holds the event loop un-pumped.
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(
            ui.get_update_phase(),
            UpdatePhase::Checking,
            "queued completion must not have executed yet before pump()"
        );

        // 2. Dismiss right after the successful completion was queued on the event loop.
        ui.invoke_dismiss_update();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
        assert!(!ui.get_update_busy());

        // 3. Pump the event loop so the already-queued Ok(Some(staged)) callback executes.
        wait_until(Duration::from_secs(5), || {
            std::fs::read_to_string(&log_file)
                .unwrap_or_default()
                .contains("check_stale_discarded")
        });
        for _ in 0..5 {
            pump();
        }

        // Banner MUST stay dismissed and never be restored by the stale completion.
        assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
        assert!(!ui.get_update_busy());
        assert!(ui.get_update_message().is_empty());
        assert!(ui.get_update_version().is_empty());

        let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
        assert!(
            log_text.contains("check_stale_discarded"),
            "log: {log_text}"
        );
        assert!(
            !log_text.contains("check_staged"),
            "stale completion should never be logged or applied as staged; log: {log_text}"
        );

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn pre_existing_nested_install_dir_docs_block_handoff_even_for_outside_doc() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("nested-preexisting-docs");
        let cfg = test_config(&dir);
        let install_dir = cfg.install_dir.clone();
        let nested_dir = install_dir.join("projects").join("2026");
        std::fs::create_dir_all(&nested_dir).unwrap();
        let nested_doc = nested_dir.join("report.txt");
        std::fs::write(&nested_doc, b"important user notes").unwrap();

        let outside_doc = dir.join("outside.docx");
        let bytes =
            nosos_core::write::write_docx(EditSession::new_blank(false).document()).unwrap();
        std::fs::write(&outside_doc, &bytes).unwrap();

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| Ok(()),
        );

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
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });

        // Active doc is outside install_dir and clean, yet pre-existing nested .txt inside
        // install_dir MUST block handoff with bilingual message.
        ui.invoke_install_update();
        pump();
        assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
        assert!(ui
            .get_update_message()
            .contains("User documents were found"));
        assert!(!ui.get_update_installing());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
        assert!(ui.window().is_visible());

        ui.invoke_dispatch("language".into(), "".into());
        assert!(ui.get_ui_rtl());
        assert!(ui.get_update_message().contains("عُثر على مستندات مستخدم"));

        // Moving the nested doc out of install_dir unblocks Retry cleanly.
        std::fs::remove_file(&nested_doc).unwrap();
        ui.invoke_retry_update();
        wait_until(Duration::from_secs(5), || !ui.window().is_visible());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);

        editor.borrow_mut().closed();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn pre_replacement_boundary_check_aborts_and_unfreezes_when_doc_appears_mid_handoff() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("pre-replacement-guard");
        let cfg = test_config(&dir);
        let install_dir = cfg.install_dir.clone();
        let log_file = cfg.log_file.clone().unwrap();
        std::fs::create_dir_all(&install_dir).unwrap();

        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (proceed_tx, proceed_rx) = mpsc::channel::<()>();
        let entered_tx = Mutex::new(Some(entered_tx));
        let proceed_rx = Mutex::new(proceed_rx);
        let replacement_calls = Arc::new(AtomicUsize::new(0));
        let replacement_calls_c = replacement_calls.clone();

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |cfg, _staged, _lang| {
                if let Some(tx) = entered_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let _ = proceed_rx.lock().unwrap().recv();
                // Runs the exact production pre-replacement boundary guard before replacement.
                nosos_slint::update::guard_install_dir_before_replacement(&cfg.install_dir)?;
                replacement_calls_c.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        );

        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });

        // Install dir is clean at click time -> handoff starts and freezes editor.
        ui.invoke_install_update();
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("handoff worker should enter verification phase");
        assert!(ui.get_update_installing());
        assert_eq!(ui.get_update_phase(), UpdatePhase::Closing);

        // A user document appears inside install_dir right before the replacement boundary!
        let late_doc = install_dir.join("appeared-during-verify.docx");
        std::fs::write(&late_doc, b"late doc").unwrap();
        proceed_tx.send(()).unwrap();

        // Pre-replacement guard MUST abort before replacement, map back to Blocked,
        // unfreeze the editor, and keep the window visible.
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Blocked
        });
        assert_eq!(
            replacement_calls.load(Ordering::SeqCst),
            0,
            "platform replacement must NOT run when pre-replacement guard detects user docs"
        );
        assert!(!ui.get_update_installing());
        assert!(!ui.get_update_busy());
        assert!(ui.window().is_visible());
        assert!(ui
            .get_update_message()
            .contains("User documents were found"));
        assert!(late_doc.is_file());

        let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
        assert!(
            log_text.contains("handoff_blocked_before_replacement"),
            "log: {log_text}"
        );

        editor.borrow_mut().closed();
        let _ = ui.hide();
        let _ = std::fs::remove_dir_all(&dir);
    });
}

#[test]
fn viewer_opened_on_install_dir_document_blocks_handoff() {
    run_on_ui_thread(|| {
        // Part 1: Viewer opened directly with a document path inside install_dir
        // (even when install_dir has no files on disk yet, proving open_document_path itself blocks).
        let dir1 = unique_test_dir("viewer-install-doc-direct");
        let cfg1 = test_config(&dir1);
        let install_doc1 = cfg1.install_dir.join("opened-in-viewer.docx");

        let backend1 = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| Ok(()),
        );

        let ui1 = ViewerWindow::new().unwrap();
        ui1.set_rtl(false);
        nosos_slint::attach_chrome(&ui1);
        nosos_slint::update::attach_viewer_with_backend(
            &ui1,
            cfg1,
            false,
            Some(install_doc1),
            backend1.clone(),
        );
        ui1.show().unwrap();
        ui1.window().set_size(LogicalSize::new(990., 780.));

        ui1.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui1.get_update_phase() == UpdatePhase::Available
        });

        ui1.invoke_install_update();
        pump();
        assert_eq!(ui1.get_update_phase(), UpdatePhase::Blocked);
        assert!(
            ui1.get_update_message().contains("installation folder"),
            "expected EN viewer install-dir block notice, got: {}",
            ui1.get_update_message()
        );
        assert!(!ui1.get_update_installing());
        assert_eq!(backend1.handoff_calls.load(Ordering::SeqCst), 0);
        assert!(ui1.window().is_visible());

        let _ = ui1.hide();
        let _ = std::fs::remove_dir_all(&dir1);

        // Part 2: Viewer starts on Welcome state (`None`), stages an update, then opens
        // a document inside install_dir via `show_with_path` -> handoff MUST block.
        let dir2 = unique_test_dir("viewer-install-doc-welcome");
        let cfg2 = test_config(&dir2);
        let install_doc2 = cfg2.install_dir.join("opened-from-welcome.docx");

        let backend2 = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| Ok(()),
        );

        let ui2 = ViewerWindow::new().unwrap();
        ui2.set_rtl(false);
        nosos_slint::attach_chrome(&ui2);
        nosos_slint::update::attach_viewer_with_backend(&ui2, cfg2, false, None, backend2.clone());
        ui2.show().unwrap();
        ui2.window().set_size(LogicalSize::new(990., 780.));

        ui2.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui2.get_update_phase() == UpdatePhase::Available
        });

        // Simulate opening a document from the Welcome screen on an upgraded Weak handle.
        let session =
            nosos_slint::Session::from_edit_session(&EditSession::new_blank(false)).unwrap();
        let upgraded = ui2.as_weak().upgrade().unwrap();
        nosos_slint::show_with_path(&upgraded, session, install_doc2);

        ui2.invoke_install_update();
        pump();
        assert_eq!(ui2.get_update_phase(), UpdatePhase::Blocked);
        assert!(ui2.get_update_message().contains("installation folder"));
        assert!(!ui2.get_update_installing());
        assert_eq!(backend2.handoff_calls.load(Ordering::SeqCst), 0);
        assert!(ui2.window().is_visible());

        let _ = ui2.hide();
        let _ = std::fs::remove_dir_all(&dir2);
    });
}

#[test]
fn pre_exit_revalidation_aborts_when_user_doc_appears_before_exit() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("pre-exit-revalidation-docs");
        let cfg = test_config(&dir);
        let install_dir = cfg.install_dir.clone();
        let log_file = cfg.log_file.clone().unwrap();
        std::fs::create_dir_all(&install_dir).unwrap();

        let (entered_tx, entered_rx) = mpsc::channel::<()>();
        let (proceed_tx, proceed_rx) = mpsc::channel::<()>();
        let entered_tx = Mutex::new(Some(entered_tx));
        let proceed_rx = Mutex::new(proceed_rx);

        let backend = ScriptedBackend::new(
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| {
                if let Some(tx) = entered_tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                let _ = proceed_rx.lock().unwrap().recv();
                Ok(())
            },
        );

        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });

        ui.invoke_install_update();
        entered_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("handoff worker should enter");
        assert!(ui.get_update_installing());

        // Drop a user document into install_dir while handoff is returning Ok(()).
        let late_doc = install_dir.join("dropped-before-exit.docx");
        std::fs::write(&late_doc, b"precious").unwrap();
        proceed_tx.send(()).unwrap();

        // Pre-exit revalidation MUST abort exit, unfreeze editor, and show Blocked.
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Blocked
        });
        assert!(!ui.get_update_installing());
        assert!(!ui.get_update_busy());
        assert!(ui.window().is_visible());
        assert!(ui
            .get_update_message()
            .contains("User documents were found"));
        assert!(late_doc.is_file());

        let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
        assert!(
            log_text.contains("handoff_aborted_install_dir_docs"),
            "log: {log_text}"
        );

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

        let backend = ScriptedBackend::with_in_place(
            true,
            move |_cfg, _asked, _cancelled| Ok(Some(sample_staged("0.2.0"))),
            move |_cfg, _staged, _lang| Err(UpdateError::LaunchFailed("exec failed".into())),
        );

        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(false);
        let editor = EditorController::new(EditSession::new_blank(false), None)
            .unwrap()
            .attach_with_updater(&ui, cfg, false, backend.clone());
        ui.show().unwrap();
        ui.window().set_size(LogicalSize::new(1360., 840.));

        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });

        ui.invoke_install_update();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Latest
        });
        assert!(!ui.get_update_installing());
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

#[test]
fn reopen_after_update() {
    run_on_ui_thread(|| {
        let dir = unique_test_dir("restart");
        let mut cfg = test_config(&dir);
        let path = dir.join("ملف جديد.docx");
        let mut session = EditSession::new_blank(false);
        session
            .insert_text(nosos_core::edit::DocPos::new(0, 0), "Example", None, false)
            .unwrap();
        nosos_core::write::save_docx_atomic(session.document(), &path, None, false).unwrap();
        let backend = ScriptedBackend::new(
            |_, _, _| Ok(Some(sample_staged("0.2.0"))),
            |cfg, _, _| {
                assert_eq!(
                    cfg.staging_dir
                        .join("reopen")
                        .read_dir()
                        .unwrap()
                        .flatten()
                        .filter(|e| e.path().extension().is_some_and(|ext| ext == "json"))
                        .count(),
                    2
                );
                Ok(())
            },
        );
        let ui = EditorWindow::new().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _editor = EditorController::for_file(
            EditSession::open(&bytes).unwrap(),
            path.clone(),
            &bytes,
            false,
        )
        .unwrap()
        .attach_with_updater(&ui, cfg.clone(), false, backend.clone());
        let second = EditorWindow::new().unwrap();
        let second_editor = EditorController::for_file(
            EditSession::open(&bytes).unwrap(),
            path.clone(),
            &bytes,
            false,
        )
        .unwrap()
        .attach_with_updater(&second, cfg.clone(), false, backend);
        second.invoke_select_offsets(2, 4);
        ui.invoke_select_offsets(1, 5);
        ui.set_dark(true);
        ui.global::<nosos_slint::PageView>().set_choice(2);
        ui.invoke_command("zoom".into(), "10".into());
        assert_eq!(ui.get_state().zoom, 110);
        ui.window().set_size(LogicalSize::new(800., 400.));
        ui.invoke_check_updates();
        wait_until(Duration::from_secs(5), || {
            ui.get_update_phase() == UpdatePhase::Available
        });
        ui.invoke_restore_reading(0., -110.);
        let before = ui.invoke_restart_view();
        assert!(before.contains(",0,1,0,5,"));
        assert_eq!(ui.get_reading_y(), -110.);
        ui.invoke_install_update();
        wait_until(Duration::from_secs(5), || {
            std::fs::read_to_string(cfg.log_file.as_ref().unwrap())
                .is_ok_and(|log| log.contains("handoff_succeeded"))
        });
        cfg.current_version = "0.2.0".into();
        drop(second_editor);
        drop(second);
        let records = maktab_kit::update::reopen::take(
            &cfg.staging_dir.join("reopen"),
            &cfg.app_name,
            &cfg.current_version,
            false,
        );
        assert_eq!(records.len(), 2);
        assert!(records
            .iter()
            .any(|(p, v)| p == &path && v.contains(",0,2,0,4,")));
        let (restored, view) = records
            .into_iter()
            .find(|(_, v)| v.contains(",0,1,0,5,"))
            .unwrap();
        assert_eq!(restored, path);
        let bytes = std::fs::read(restored).unwrap();
        let next = EditorWindow::new().unwrap();
        let editor =
            EditorController::for_file(EditSession::open(&bytes).unwrap(), path, &bytes, false)
                .unwrap()
                .attach(&next);
        let Some(nosos_slint::update::RestartView::Editor {
            dark, choice, data, ..
        }) = nosos_slint::update::RestartView::decode(&view)
        else {
            panic!("expected an editor")
        };
        next.set_dark(dark);
        next.global::<nosos_slint::PageView>().set_choice(choice);
        next.window().set_size(LogicalSize::new(800., 400.));
        editor.borrow_mut().resume_view(&next, &data);
        pump();
        assert_eq!(next.get_reading_y(), -110.);
        assert_eq!(next.invoke_restart_view(), before);
        assert!(next.get_dark());
        assert_eq!(next.global::<nosos_slint::PageView>().get_choice(), 2);
        assert_eq!(next.get_state().zoom, 110);
        assert!(maktab_kit::update::reopen::startup(&cfg, false).is_none());
    });
}

#[test]
fn bounded_restart_view() {
    assert!(nosos_slint::update::RestartView::decode("").is_some());
    assert!(nosos_slint::update::RestartView::decode(r#"["editor",true,1,"[false]"]"#).is_none());
    use nosos_slint::update::RestartView;
    for (input, expected) in [(-2, -2), (0, -1), (4, -1), (i32::MIN, -1), (3, 3)] {
        let encoded = serde_json::to_string(&("viewer", true, input, "[1e40,-1e40]")).unwrap();
        let Some(RestartView::Viewer {
            choice, zoom, y, ..
        }) = RestartView::decode(&encoded)
        else {
            panic!("viewer")
        };
        assert_eq!(choice, expected);
        assert_eq!((zoom, y), (0., 0.));
    }
}

// SPDX-License-Identifier: MPL-2.0
//! Signed in-app self-update controller for Nosos, built on `maktab_kit::update`.
//!
//! Connects `EditorWindow` to:
//! - Manual "Check for updates" from the command palette and banner retry button
//! - Quiet background scheduled checks respecting `maktab_kit::update::schedule`
//! - "Update now", which asks every open window through the Kit, saves where they
//!   are, and lets the new version open their documents again

use crate::{EditorWindow, UpdatePhase};

use maktab_kit::update::{
    decode_hex, peers::Answer, reopen, verifying_key_from_bytes, AuthenticodePolicy, InstallMode,
    Lang, StatusState, UpdateConfig, UpdateController, UpdateError, UpdateHost,
    UpdatePhase as Phase, UpdateView,
};
pub use maktab_kit::update::{
    path_is_inside_dir, scan_install_dir_safety, InstallDirSafety, MAX_INSTALL_SCAN_DEPTH,
    MAX_INSTALL_SCAN_ENTRIES,
};
use slint::ComponentHandle;
use std::{
    cell::{Cell, RefCell},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Committed Ed25519 public verification key for `Hamza-Labs-Core/Nosos` releases.
pub const RELEASE_PUB_HEX: &str = include_str!("../../packaging/release.pub");

/// GitHub repository slug hosting signed `release.json` feeds and installers.
pub const GITHUB_REPO: &str = "Hamza-Labs-Core/Nosos";

fn log_update_event(log_file: Option<&Path>, level: &str, event: &str, detail: &str) {
    match level {
        "ERROR" => tracing::error!(event, detail, "nosos::update"),
        "WARN" => tracing::warn!(event, detail, "nosos::update"),
        "DEBUG" => tracing::debug!(event, detail, "nosos::update"),
        _ => tracing::info!(event, detail, "nosos::update"),
    }
    append_event(log_file, level, event, detail);
}

pub(crate) fn append_event(log_file: Option<&Path>, level: &str, event: &str, detail: &str) {
    if let Some(path) = log_file {
        write_event(path, level, event, detail);
    }
}

pub(crate) fn write_event(path: &Path, level: &str, event: &str, detail: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let clean_detail: String = detail
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(512)
        .collect();
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    if let Ok(mut file) = opts.open(path) {
        let _ = writeln!(file, "{ts} [{level}] nosos.{event}: {clean_detail}");
    }
}

fn protected_install_dirs_for(config_install_dir: &Path, managed_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs = Vec::with_capacity(managed_dirs.len() + 1);
    dirs.push(config_install_dir.to_path_buf());
    for dir in managed_dirs {
        if !dirs.iter().any(|existing| existing == dir) {
            dirs.push(dir.clone());
        }
    }
    dirs
}

// Setup carries unowned entries over without following nested links.
fn unsafe_install_root(dir: &std::path::Path) -> bool {
    use maktab_kit::update::owned_tree::{is_symlink_or_reparse, normalize_root_path};
    match std::fs::symlink_metadata(normalize_root_path(dir)) {
        Ok(meta) => !meta.is_dir() || is_symlink_or_reparse(&meta),
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    }
}

/// The last look at the installation folders before one is replaced. Setup and
/// the archive both keep the user's own files, so those block nothing.
fn guard_install_dirs_before_replacement(dirs: &[PathBuf]) -> Result<(), UpdateError> {
    if dirs.iter().any(|dir| unsafe_install_root(dir)) {
        return Err(UpdateError::UnsafePath(
            "invalid installation folder".to_owned(),
        ));
    }
    Ok(())
}

fn format_manual_reopen_after_update(lang: Lang) -> String {
    match lang {
        Lang::Ar => {
            "ثُبّت التحديث، لكن تعذّرت إعادة فتح التطبيق تلقائيًا. أغلقه وأعد فتحه لاستخدام الإصدار الجديد."
                .to_owned()
        }
        Lang::En => {
            "The update was installed, but Nosos could not reopen automatically. Close and reopen Nosos to use the new version."
                .to_owned()
        }
    }
}

/// Decodes and validates the 64-hex Ed25519 release public key.
pub fn parse_release_public_key(hex: &str) -> Result<[u8; 32], UpdateError> {
    let bytes = decode_hex::<32>(hex.trim())?;
    let _ = verifying_key_from_bytes(&bytes)?;
    Ok(bytes)
}

/// Builds the production [`UpdateConfig`] for Nosos with the embedded Ed25519
/// public key and strict Windows Authenticode verification.
pub fn default_update_config() -> Result<UpdateConfig, UpdateError> {
    build_update_config(env!("CARGO_PKG_VERSION"), RELEASE_PUB_HEX)
}

/// Builds an [`UpdateConfig`] for Nosos from an explicit version and hex public key.
pub fn build_update_config(
    current_version: &str,
    release_pub_hex: &str,
) -> Result<UpdateConfig, UpdateError> {
    let verifying_key = parse_release_public_key(release_pub_hex)?;
    let mut config = UpdateConfig::for_github_repo(
        "Nosos",
        "نصوص",
        current_version,
        GITHUB_REPO,
        verifying_key,
    )?;
    config.authenticode_policy = AuthenticodePolicy::RequireValid;
    Ok(config)
}

/// Returns whether `path` equals or resides inside `dir`, delegating
/// directly to [`maktab_kit::update::path_is_inside_dir`].
pub fn is_path_inside_dir(path: &Path, dir: &Path) -> bool {
    path_is_inside_dir(path, dir)
}

fn dir_has_install_marker(dir: &Path) -> bool {
    let has_marker = dir.join(maktab_kit::update::INSTALL_MARKER).is_file();
    #[cfg(windows)]
    {
        has_marker || dir.join("uninstall.exe").is_file() || dir.join("Uninstall.exe").is_file()
    }
    #[cfg(not(windows))]
    {
        has_marker
    }
}

fn managed_install_dirs_for(
    default_install: Option<&Path>,
    current_exe: Option<&Path>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = default_install {
        dirs.push(dir.to_path_buf());
    }
    if let Some(exe_dir) = current_exe.and_then(Path::parent) {
        let mut installed_root: Option<&Path> = None;
        if default_install.is_some_and(|dir| path_is_inside_dir(exe_dir, dir))
            || dir_has_install_marker(exe_dir)
        {
            installed_root = Some(exe_dir);
        } else if exe_dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("current"))
        {
            if let Some(parent) = exe_dir.parent() {
                if dir_has_install_marker(parent) {
                    installed_root = Some(parent);
                }
            }
        }
        if let Some(root) = installed_root {
            let root_is_symlink =
                fs::symlink_metadata(root).is_ok_and(|meta| meta.file_type().is_symlink());
            if root_is_symlink || !dirs.iter().any(|d| path_is_inside_dir(root, d)) {
                dirs.push(root.to_path_buf());
            }
        }
    }
    dirs
}

/// Returns the managed installation directories that Maktab-Kit updates may
/// replace (default per-user install folder and the running executable's
/// folder when running from an installed location).
pub fn managed_install_dirs() -> Vec<PathBuf> {
    let default_dir = maktab_kit::update::default_install_dir("Nosos").ok();
    let exe = std::env::current_exe().ok();
    managed_install_dirs_for(default_dir.as_deref(), exe.as_deref())
}

/// Returns whether `path` resides inside Nosos's managed installation
/// directory (`maktab_kit::update::default_install_dir("Nosos")` or the
/// running executable's directory when running from an installed location).
pub fn is_inside_managed_install_dir(path: &Path) -> bool {
    managed_install_dirs()
        .iter()
        .any(|dir| path_is_inside_dir(path, dir))
}

/// Returns whether `exe` resides inside `install_dir` (case-insensitive on Windows).
pub fn is_installed_executable(exe: &Path, install_dir: &Path) -> bool {
    path_is_inside_dir(exe, install_dir)
}

fn current_exe_is_installed(install_dir: &Path) -> bool {
    std::env::current_exe()
        .ok()
        .is_some_and(|exe| is_installed_executable(&exe, install_dir))
}

fn slint_phase(phase: Phase) -> UpdatePhase {
    match phase {
        Phase::Idle => UpdatePhase::Idle,
        Phase::Checking => UpdatePhase::Checking,
        Phase::Downloading => UpdatePhase::Downloading,
        Phase::Latest => UpdatePhase::Latest,
        Phase::Available => UpdatePhase::Available,
        Phase::Paused => UpdatePhase::Paused,
        Phase::Blocked => UpdatePhase::Blocked,
        Phase::Waiting => UpdatePhase::Waiting,
        Phase::Closing => UpdatePhase::Closing,
        Phase::RelaunchFailed => UpdatePhase::RelaunchFailed,
        Phase::Failed => UpdatePhase::Failed,
    }
}

/// Bring the window with a question in front of the others of the app.
pub(crate) fn raise(ui: &impl ComponentHandle) {
    use slint::winit_030::{winit::window::UserAttentionType, WinitWindowAccessor};
    ui.window().with_winit_window(|window| {
        window.set_minimized(false);
        window.focus_window();
        window.request_user_attention(Some(UserAttentionType::Informational));
    });
}

impl EditorWindow {
    fn has_open_dialog(&self) -> bool {
        !self.get_dialog().is_empty()
    }
    fn show_save_question(&self) {
        self.set_asking_update(true);
        self.invoke_ask_unsaved();
        // The user is in another window of the app.
        raise(self);
    }
    fn hide_save_question(&self) {
        if self.get_asking_update() {
            self.set_asking_update(false);
            // A name the user is typing for a new file stays.
            if self.get_dialog() == "close" {
                self.set_dialog("".into());
            }
        }
    }
    fn flush_before_update(&self) -> bool {
        crate::print::dismiss(self);
        // No menu may cover the question.
        maktab_kit::window::close_popups(self.window());
        self.invoke_flush_composition()
    }
}
/// What the updater needs to know about the document of a window.
pub(crate) struct HostGuards {
    /// The file of the document and where the user is in it.
    pub(crate) document: Box<dyn Fn() -> Option<(PathBuf, String)>>,
    pub(crate) has_unsaved_changes: Box<dyn Fn() -> bool>,
    /// What a dialog or a field has joins the document. `false` when it can not.
    pub(crate) settle: Box<dyn Fn() -> bool>,
    /// The editor is in the middle of something, such as the file picker of
    /// the system.
    pub(crate) is_busy: Box<dyn Fn() -> bool>,
    /// The window agreed to close: the user needs no recovery copy.
    pub(crate) agreed: Box<dyn Fn()>,
}

/// An update waits for this window's answer.
struct Asked {
    answer: Answer,
    /// The user has been asked about unsaved changes.
    question: bool,
}

struct EditorState {
    window: slint::Weak<EditorWindow>,
    guards: HostGuards,
    config: UpdateConfig,
    installing_flag: Arc<AtomicBool>,
    initiating: Cell<bool>,
    asked: RefCell<Option<Asked>>,
    asked_timer: slint::Timer,
    rtl: Cell<bool>,
}

impl EditorState {
    fn log(&self, event: &str) {
        log_update_event(self.config.log_file.as_deref(), "INFO", event, "");
    }
    /// Answer the update as soon as the document is saved or the user decided.
    fn consider(&self) {
        let Some(ui) = self.window.upgrade() else {
            return;
        };
        let Some(asked_before) = self.asked.borrow().as_ref().map(|a| a.question) else {
            self.asked_timer.stop();
            return;
        };
        let waiting = asked_before && ui.has_open_dialog();
        if waiting || (self.guards.is_busy)() {
            return;
        }
        // Half-typed text joins the document first.
        let flushed = ui.flush_before_update();
        if flushed && !(self.guards.settle)() {
            // The dialog says why. The user is in another window of the app.
            self.refuse_update();
            raise(&ui);
            return;
        }
        if flushed && !(self.guards.has_unsaved_changes)() {
            self.agree_to_update();
        } else if asked_before {
            self.refuse_update();
        } else {
            if let Some(asked) = self.asked.borrow_mut().as_mut() {
                asked.question = true;
            }
            ui.show_save_question();
        }
    }

    /// The window may close. Its document comes back as it is on disk.
    fn agree_to_update(&self) {
        let Some(ui) = self.window.upgrade() else {
            return;
        };
        if let Some(asked) = self.asked.take() {
            self.asked_timer.stop();
            ui.hide_save_question();
            // Kit rechecks the replacement root immediately before swapping.
            // Validate all managed roots again after asynchronous saves.
            if self.initiating.get() && !self.safe_roots() {
                asked.answer.refuse();
                return;
            }
            self.installing_flag.store(true, Ordering::SeqCst);
            ui.set_update_installing(true);
            (self.guards.agreed)();
            asked.answer.ready((self.guards.document)());
        }
    }

    /// The user cancelled, or the update ended while the question was open.
    fn refuse_update(&self) {
        self.asked_timer.stop();
        if let Some(asked) = self.asked.take() {
            asked.answer.refuse();
            if let Some(ui) = self.window.upgrade() {
                ui.hide_save_question();
            }
        }
    }

    fn safe_roots(&self) -> bool {
        let dirs = protected_install_dirs_for(&self.config.install_dir, &managed_install_dirs());
        if let Err(error) = guard_install_dirs_before_replacement(&dirs) {
            tracing::warn!(%error, "unsafe Nosos installation folder");
            return false;
        }
        true
    }
}

#[doc(hidden)]
#[derive(Clone)]
pub struct EditorHost(Rc<EditorState>);

impl UpdateHost for EditorHost {
    fn language(&self) -> Lang {
        Lang::from_rtl(self.0.window.upgrade().is_some_and(|ui| ui.get_ui_rtl()))
    }
    fn dark(&self) -> bool {
        self.0.window.upgrade().is_some_and(|ui| ui.get_dark())
    }
    fn render(&self, mut view: UpdateView) {
        let state = &self.0;
        let Some(ui) = state.window.upgrade() else {
            return;
        };
        let stopped = !view.installing && state.initiating.replace(false);
        if stopped {
            log_update_event(
                state.config.log_file.as_deref(),
                "WARN",
                "handoff_stopped",
                &format!("{:?}", view.phase),
            );
        }
        let lang = self.language();
        let mut phase = slint_phase(view.phase);
        // Unix already swapped the application. Only offer dismissal.
        if view.phase == Phase::RelaunchFailed {
            phase = UpdatePhase::Latest;
            view.message = format_manual_reopen_after_update(lang);
            view.busy = false;
        } else if view.phase == Phase::Failed {
            if view.message == UpdateError::LaunchFailed(String::new()).message(lang) {
                phase = UpdatePhase::RelaunchFailed;
            } else {
                view.message = state
                    .config
                    .format_status(&StatusState::Failed(view.message), lang);
            }
        }
        if phase == UpdatePhase::Idle {
            view.busy = false;
        }
        if phase != UpdatePhase::Available {
            view.version.clear();
        }
        if phase != ui.get_update_phase() {
            tracing::info!(?phase, "nosos::update");
            let log = state.config.log_file.as_deref();
            match phase {
                UpdatePhase::Checking => state.log("check_started"),
                UpdatePhase::Available => log_update_event(
                    log,
                    "INFO",
                    "check_staged",
                    &format!("version={}", view.version),
                ),
                UpdatePhase::Latest if view.phase == Phase::Latest => state.log("check_latest"),
                UpdatePhase::Failed if !stopped => {
                    log_update_event(log, "WARN", "check_failed", "see Kit update log")
                }
                _ => {}
            }
        }
        ui.set_update_phase(phase);
        ui.set_update_message(view.message.into());
        ui.set_update_version(view.version.into());
        ui.set_update_busy(view.busy);
    }
    fn prepare(&self, answer: Answer) {
        let state = &self.0;
        *state.asked.borrow_mut() = Some(Asked {
            answer,
            question: false,
        });
        state.consider();
        if state.asked.borrow().is_some() {
            let weak = Rc::downgrade(state);
            state.asked_timer.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(100),
                move || {
                    if let Some(state) = weak.upgrade() {
                        state.consider();
                    }
                },
            );
        }
    }
    fn release(&self) {
        let state = &self.0;
        state.refuse_update();
        if state.installing_flag.swap(false, Ordering::SeqCst) {
            if let Some(ui) = state.window.upgrade() {
                ui.set_update_installing(false);
                if !ui.has_open_dialog() {
                    ui.invoke_focus_editor();
                }
            }
        }
    }
    fn exit(&self) {
        self.0.log("handoff_succeeded");
        if let Some(ui) = self.0.window.upgrade() {
            let _ = ui.hide();
        }
        let _ = slint::quit_event_loop();
    }
}

#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum Action {
    Check,
    Install,
    Dismiss,
    Refresh,
}

#[doc(hidden)]
pub type Driver = Rc<dyn Fn(Action)>;

pub(crate) struct UpdateHandle {
    state: Rc<EditorState>,
    driver: RefCell<Option<Driver>>,
}

impl UpdateHandle {
    pub(crate) fn install_dir(&self) -> &Path {
        &self.state.config.install_dir
    }
    pub(crate) fn refresh_language(&self, rtl: bool) {
        if self.state.rtl.replace(rtl) != rtl {
            if let Some(driver) = self.driver.borrow().as_ref() {
                driver(Action::Refresh);
            }
        }
    }
    pub(crate) fn shutdown(&self) {
        if self.driver.take().is_some() {
            self.state.refuse_update();
            self.state.log("shutdown");
        }
    }
    pub(crate) fn may_close(&self) -> bool {
        self.state.refuse_update();
        !self.is_frozen()
            || !self.state.initiating.get() && !(self.state.guards.has_unsaved_changes)()
    }
    pub(crate) fn is_frozen(&self) -> bool {
        self.state.installing_flag.load(Ordering::SeqCst)
    }
    pub(crate) fn discard_for_update(&self) {
        self.state.agree_to_update();
    }
    pub(crate) fn opened(&self, file: &Path) {
        reopen::opened(&self.state.config, file);
    }
}

#[doc(hidden)]
pub fn kit_driver(
    config: UpdateConfig,
    installed: bool,
    host: EditorHost,
) -> Result<Driver, UpdateError> {
    let controller = UpdateController::new(
        config,
        installed,
        InstallMode::Platform("nosos".into()),
        host,
    )?;
    let timer = controller.start_slint();
    Ok(Rc::new(move |action| {
        let _keep_alive = &timer;
        match action {
            Action::Check => controller.check(),
            Action::Install => controller.install(),
            Action::Dismiss => controller.dismiss(),
            Action::Refresh => controller.refresh(),
        }
    }))
}

pub(crate) fn attach_editor(
    ui: &EditorWindow,
    installing_flag: Arc<AtomicBool>,
    guards: HostGuards,
) -> Option<UpdateHandle> {
    let config = default_update_config()
        .map_err(|error| tracing::warn!(%error, "could not initialize in-app updater config"))
        .ok()?;
    let installed = current_exe_is_installed(&config.install_dir);
    attach_editor_with_driver(ui, config, installed, installing_flag, guards, kit_driver)
}

pub(crate) fn attach_editor_with_driver(
    ui: &EditorWindow,
    config: UpdateConfig,
    installed: bool,
    installing_flag: Arc<AtomicBool>,
    guards: HostGuards,
    make: impl FnOnce(UpdateConfig, bool, EditorHost) -> Result<Driver, UpdateError>,
) -> Option<UpdateHandle> {
    let state = Rc::new(EditorState {
        window: ui.as_weak(),
        guards,
        config: config.clone(),
        installing_flag,
        initiating: Cell::new(false),
        asked: RefCell::default(),
        asked_timer: slint::Timer::default(),
        rtl: Cell::new(ui.get_ui_rtl()),
    });
    let driver = make(config, installed, EditorHost(state.clone()))
        .map_err(|error| tracing::warn!(%error, "could not start Nosos updater"))
        .ok()?;
    let weak = Rc::downgrade(&driver);
    let host = Rc::downgrade(&state);
    let dispatch = move |action: Action| {
        let (Some(driver), Some(state)) = (weak.upgrade(), host.upgrade()) else {
            return;
        };
        let Some(ui) = state.window.upgrade() else {
            return;
        };
        match action {
            Action::Install => {
                if state.initiating.get()
                    || state.asked.borrow().is_some()
                    || ui.get_update_installing()
                    || !matches!(
                        ui.get_update_phase(),
                        UpdatePhase::Available | UpdatePhase::Blocked
                    )
                {
                    return;
                }
                if !state.safe_roots() {
                    ui.set_update_phase(UpdatePhase::Failed);
                    ui.set_update_message(
                        UpdateError::UnsafePath(String::new())
                            .message(Lang::from_rtl(ui.get_ui_rtl()))
                            .into(),
                    );
                    return;
                }
                state.initiating.set(true);
                state.log("handoff_started");
            }
            Action::Check if state.initiating.get() || ui.get_update_installing() => {
                state.log("manual_check_rejected");
                return;
            }
            Action::Check if ui.get_update_phase() == UpdatePhase::Blocked => {
                state.log("manual_check_restored_available")
            }
            Action::Check => state.log("manual_check"),
            Action::Dismiss
                if matches!(
                    ui.get_update_phase(),
                    UpdatePhase::Checking | UpdatePhase::Downloading
                ) =>
            {
                state.log("user_cancelled_check")
            }
            Action::Dismiss => state.log("dismiss"),
            Action::Refresh => {}
        }
        driver(action);
    };
    let check = dispatch.clone();
    ui.on_check_updates(move || check(Action::Check));
    let retry = dispatch.clone();
    let window = ui.as_weak();
    ui.on_retry_update(move || {
        if window
            .upgrade()
            .is_some_and(|ui| ui.get_update_phase() == UpdatePhase::Blocked)
        {
            retry(Action::Install);
        } else {
            retry(Action::Check);
        }
    });
    let install = dispatch.clone();
    ui.on_install_update(move || install(Action::Install));
    ui.on_dismiss_update(move || dispatch(Action::Dismiss));
    Some(UpdateHandle {
        state,
        driver: RefCell::new(Some(driver)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_waits_for_a_print_job_and_closes_an_idle_print_window() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = EditorWindow::new().unwrap();
        let state = ui.global::<crate::PrintState>();
        let weak = ui.as_weak();
        state.on_close(move || weak.unwrap().global::<crate::PrintState>().set_open(false));
        state.set_open(true);
        state.set_printing(true);
        assert!(crate::print::busy(&ui));
        ui.flush_before_update();
        assert!(state.get_open(), "a running job lost its window");
        state.set_printing(false);
        state.set_saving(true);
        assert!(crate::print::busy(&ui));
        state.set_saving(false);
        assert!(!crate::print::busy(&ui));
        assert!(ui.flush_before_update());
        assert!(!state.get_open(), "the question would be under it");
    }

    #[test]
    fn release_pub_decodes_to_valid_ed25519_key_and_builds_require_valid_config() {
        assert_eq!(RELEASE_PUB_HEX.trim().len(), 64);
        let key_bytes = parse_release_public_key(RELEASE_PUB_HEX)
            .expect("packaging/release.pub must decode to a valid 32-byte Ed25519 key");
        let verifying_key = verifying_key_from_bytes(&key_bytes)
            .expect("decoded bytes must form a valid Ed25519 VerifyingKey");
        assert_eq!(verifying_key.as_bytes(), &key_bytes);

        let cfg = build_update_config("0.1.6", RELEASE_PUB_HEX)
            .expect("UpdateConfig::for_github_repo must succeed");
        assert_eq!(cfg.app_name, "Nosos");
        assert_eq!(cfg.app_name_ar, "نصوص");
        assert_eq!(cfg.verifying_key, key_bytes);
        assert_eq!(cfg.authenticode_policy, AuthenticodePolicy::RequireValid);
        assert_eq!(
            cfg.feed_url,
            "https://github.com/Hamza-Labs-Core/Nosos/releases/latest/download/release.json"
        );
    }

    #[test]
    fn windows_in_app_handoff_args_include_quiet_wait_pid_and_relaunch() {
        use maktab_kit::update::{build_windows_setup_args_for_options, WindowsHandoffOptions};
        let opts =
            WindowsHandoffOptions::for_in_app_update(Lang::En, AuthenticodePolicy::RequireValid);
        let args = build_windows_setup_args_for_options(opts);
        assert!(args.iter().any(|a| a == "--quiet"));
        assert!(args.iter().any(|a| a == "--lang=en"));
        assert!(args.iter().any(|a| a == "--wait-pid"));
        assert!(args.iter().any(|a| a == "--relaunch"));
        assert_eq!(opts.wait_pid, Some(std::process::id()));
        assert!(!opts.wait_for_exit);
    }

    #[test]
    fn path_containment_handles_nonexistent_descendants_parent_segments_and_case() {
        let root =
            std::env::temp_dir().join(format!("nosos-install-dir-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let install = root.join("Nosos");
        let sibling = root.join("Nosos-other");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&sibling).unwrap();

        // Direct, nested nonexistent, and normalized `..` paths inside install_dir.
        assert!(is_path_inside_dir(&install, &install));
        assert!(is_path_inside_dir(&install.join("report.docx"), &install));
        assert!(is_path_inside_dir(
            &install.join("deep/nonexistent/report.docx"),
            &install
        ));
        assert!(is_path_inside_dir(
            &install.join("deep/nonexistent/../../report.docx"),
            &install
        ));
        assert!(is_path_inside_dir(
            &sibling.join("../Nosos/doc.docx"),
            &install
        ));

        // Escaping or sibling prefix paths must NOT match.
        assert!(!is_path_inside_dir(&sibling.join("doc.docx"), &install));
        assert!(!is_path_inside_dir(
            &install.join("deep/../../Nosos-other/doc.docx"),
            &install
        ));

        #[cfg(windows)]
        {
            let upper = PathBuf::from(install.to_string_lossy().to_uppercase()).join("DOC.DOCX");
            assert!(is_path_inside_dir(&upper, &install));
        }

        // managed_install_dirs_for includes default_install_dir and marked exe dirs,
        // but excludes ordinary unmarked executable directories (e.g. build/target dirs).
        let custom_installed = root.join("CustomInstalled");
        let unmarked_exe_dir = root.join("PortableDir");
        fs::create_dir_all(&custom_installed).unwrap();
        fs::create_dir_all(&unmarked_exe_dir).unwrap();
        fs::write(
            custom_installed.join(maktab_kit::update::INSTALL_MARKER),
            "app=Nosos\n",
        )
        .unwrap();

        let with_marked =
            managed_install_dirs_for(Some(&install), Some(&custom_installed.join("nosos.exe")));
        assert!(with_marked.iter().any(|d| is_path_inside_dir(&install, d)));
        assert!(with_marked
            .iter()
            .any(|d| is_path_inside_dir(&custom_installed.join("a.docx"), d)));

        let with_unmarked =
            managed_install_dirs_for(Some(&install), Some(&unmarked_exe_dir.join("nosos.exe")));
        assert!(with_unmarked
            .iter()
            .any(|d| is_path_inside_dir(&install, d)));
        assert!(!with_unmarked
            .iter()
            .any(|d| is_path_inside_dir(&unmarked_exe_dir.join("a.docx"), d)));

        if let Ok(default_dir) = maktab_kit::update::default_install_dir("Nosos") {
            assert!(is_inside_managed_install_dir(
                &default_dir.join("nested/user-doc.docx")
            ));
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    fn create_windows_junction(target: &Path, link: &Path) {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let output = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .expect("invoke cmd mklink /J");
        assert!(
            output.status.success(),
            "mklink /J failed: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn write_windows_install(dir: &Path, released: bool) {
        use maktab_kit::update::owned_tree::{write_manifest, DEFAULT_MAX_MANIFEST_BYTES};

        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("Nosos.exe"), b"bin").unwrap();
        fs::write(dir.join("Nosos.ico"), b"icon").unwrap();
        fs::write(dir.join("uninstall.exe"), b"uninst").unwrap();
        if released {
            // Freeze the v0.1.14 setup (Kit v0.9.4) format independently of today's writer.
            fs::write(
                dir.join(".maktab-manifest"),
                concat!(
                    "maktab-manifest-v1\n",
                    "51a1f05af85e342e3c849b47d387086476282d5f50dc240c19216d6edfb1eb5a Nosos.exe\n",
                    "c2d4b446a44ce54fab8e01150e24dd24f3d850c7c14dcfe31f6321341dd86874 Nosos.ico\n",
                    "3f562cab81de064c9430011f8541281004bf2677662b4256249ffd139ee4c509 uninstall.exe\n",
                ),
            )
            .unwrap();
        } else {
            fs::write(dir.join(".maktab-version"), b"0.1.15\n").unwrap();
            write_manifest(dir, DEFAULT_MAX_MANIFEST_BYTES).unwrap();
        }
    }

    #[test]
    fn released_and_current_installs_allow_setup_to_preserve_personal_files() {
        let root = std::env::temp_dir().join(format!("nosos-layout-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for released in [true, false] {
            let install = root.join(if released { "released" } else { "current" });
            write_windows_install(&install, released);
            assert_eq!(scan_install_dir_safety(&install), InstallDirSafety::Clean);
            let dirs = std::slice::from_ref(&install);
            guard_install_dirs_before_replacement(dirs).unwrap();
            for change in ["clean", "personal", "modified"] {
                if change == "personal" {
                    fs::write(install.join("memo.docx"), b"personal").unwrap();
                } else if change == "modified" {
                    fs::write(install.join("Nosos.exe"), b"changed").unwrap();
                }
                guard_install_dirs_before_replacement(dirs).unwrap();
            }
            assert!(
                matches!(scan_install_dir_safety(&install), InstallDirSafety::ContainsUserFiles(files) if files.len() == 2)
            );
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn scan_install_dir_detects_nested_user_docs_and_ignores_install_metadata() {
        let root =
            std::env::temp_dir().join(format!("nosos-scan-docs-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let install = root.join("install");

        // Nonexistent install dir scans cleanly.
        assert_eq!(scan_install_dir_safety(&install), InstallDirSafety::Clean);

        write_windows_install(&install, false);
        assert_eq!(scan_install_dir_safety(&install), InstallDirSafety::Clean);

        // Nested user documents across case-insensitive extensions are detected.
        let nested = install.join("sub").join("deep");
        fs::create_dir_all(&nested).unwrap();
        let doc1 = nested.join("contract.DOCX");
        let doc2 = install.join("notes.rtf");
        let doc3 = install.join("sub").join("draft.txt");
        let doc4 = nested.join("export.HTML");
        fs::write(&doc1, b"x").unwrap();
        fs::write(&doc2, b"x").unwrap();
        fs::write(&doc3, b"x").unwrap();
        fs::write(&doc4, b"x").unwrap();

        match scan_install_dir_safety(&install) {
            InstallDirSafety::ContainsUserFiles(found) => {
                assert_eq!(found.len(), 4);
                assert!(found.contains(&doc1));
                assert!(found.contains(&doc2));
                assert!(found.contains(&doc3));
                assert!(found.contains(&doc4));
            }
            other => panic!("expected ContainsUserFiles, got {other:?}"),
        }

        // Non-UTF-8 stem with .docx extension is detected, and non-UTF-8 extension fails closed.
        #[cfg(target_os = "linux")]
        {
            use std::ffi::OsStr;
            use std::os::unix::ffi::OsStrExt;
            let non_utf8_doc_dir = root.join("non-utf8-doc");
            fs::create_dir_all(&non_utf8_doc_dir).unwrap();
            let non_utf8_doc = non_utf8_doc_dir.join(OsStr::from_bytes(b"\xff\xfe-report.docx"));
            fs::write(&non_utf8_doc, b"doc").unwrap();
            assert_eq!(
                scan_install_dir_safety(&non_utf8_doc_dir),
                InstallDirSafety::ContainsUserFiles(vec![non_utf8_doc])
            );

            let non_utf8_ext_dir = root.join("non-utf8-ext");
            fs::create_dir_all(&non_utf8_ext_dir).unwrap();
            let non_utf8_ext = non_utf8_ext_dir.join(OsStr::from_bytes(b"notes.\xff\xfe"));
            fs::write(&non_utf8_ext, b"data").unwrap();
            assert!(matches!(
                scan_install_dir_safety(&non_utf8_ext_dir),
                InstallDirSafety::Incomplete(_)
            ));
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_install_dir_fails_closed_on_depth_symlinks_and_multi_dir_checks() {
        let root =
            std::env::temp_dir().join(format!("nosos-scan-limits-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        // 1. Non-directory install path fails closed with Incomplete (never Clean).
        let not_a_dir = root.join("file-instead-of-dir");
        fs::write(&not_a_dir, b"not a directory").unwrap();
        assert!(matches!(
            scan_install_dir_safety(&not_a_dir),
            InstallDirSafety::Incomplete(_)
        ));

        // 2. Depth limit exceeded (> MAX_INSTALL_SCAN_DEPTH) fails closed with Incomplete.
        let very_deep_root = root.join("very-deep-install");
        let mut deep_cur = very_deep_root.clone();
        for level in 0..=MAX_INSTALL_SCAN_DEPTH {
            deep_cur = deep_cur.join(format!("d{level}"));
        }
        fs::create_dir_all(&deep_cur).unwrap();
        assert!(matches!(
            scan_install_dir_safety(&very_deep_root),
            InstallDirSafety::Incomplete(ref msg) if msg.contains("depth")
        ));

        // 3. Root symlinks/junctions (including trailing separator and `/.` or `\.`) AND
        //    nested symlinks/junctions all fail closed with Incomplete.
        let clean_target = root.join("clean-target");
        let outside_dir = root.join("outside-target");
        fs::create_dir_all(&clean_target).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();
        write_windows_install(&clean_target, true);
        let outside_bin = outside_dir.join("shared.bin");
        fs::write(&outside_bin, b"shared").unwrap();

        #[cfg(unix)]
        {
            let root_link = root.join("root-symlink");
            std::os::unix::fs::symlink(&clean_target, &root_link).unwrap();
            for variant in [
                root_link.clone(),
                PathBuf::from(format!("{}/", root_link.display())),
                PathBuf::from(format!("{}/.", root_link.display())),
            ] {
                assert!(
                    matches!(
                        scan_install_dir_safety(&variant),
                        InstallDirSafety::Incomplete(_)
                    ),
                    "root symlink variant must fail closed: {}",
                    variant.display()
                );
            }

            let nested_sym_dir = root.join("nested-symlink-dir");
            fs::create_dir_all(&nested_sym_dir).unwrap();
            std::os::unix::fs::symlink(&outside_bin, nested_sym_dir.join("link.bin")).unwrap();
            assert!(matches!(
                scan_install_dir_safety(&nested_sym_dir),
                InstallDirSafety::Incomplete(_)
            ));

            // Unreadable subdirectory also fails closed with Incomplete (when non-root).
            use std::os::unix::fs::PermissionsExt;
            let locked_root = root.join("locked-install");
            let locked_sub = locked_root.join("unreadable");
            fs::create_dir_all(&locked_sub).unwrap();
            fs::set_permissions(&locked_sub, fs::Permissions::from_mode(0o000)).unwrap();
            let readable_while_locked = fs::read_dir(&locked_sub).is_ok();
            let scan = scan_install_dir_safety(&locked_root);
            let _ = fs::set_permissions(&locked_sub, fs::Permissions::from_mode(0o700));
            if !readable_while_locked {
                assert!(matches!(scan, InstallDirSafety::Incomplete(_)));
            }
        }

        #[cfg(windows)]
        {
            let root_junc = root.join("root-junction");
            create_windows_junction(&clean_target, &root_junc);
            for variant in [
                root_junc.clone(),
                PathBuf::from(format!("{}\\", root_junc.display())),
                PathBuf::from(format!("{}\\.", root_junc.display())),
            ] {
                assert!(
                    matches!(
                        scan_install_dir_safety(&variant),
                        InstallDirSafety::Incomplete(_)
                    ),
                    "root junction variant must fail closed: {}",
                    variant.display()
                );
            }

            let nested_junc_dir = root.join("nested-junction-dir");
            fs::create_dir_all(&nested_junc_dir).unwrap();
            create_windows_junction(&outside_dir, &nested_junc_dir.join("linked-sub"));
            assert!(matches!(
                scan_install_dir_safety(&nested_junc_dir),
                InstallDirSafety::Incomplete(_)
            ));

            let nested_file_sym_dir = root.join("nested-file-symlink-dir");
            fs::create_dir_all(&nested_file_sym_dir).unwrap();
            match std::os::windows::fs::symlink_file(
                &outside_bin,
                nested_file_sym_dir.join("link.bin"),
            ) {
                Ok(()) => {
                    assert!(matches!(
                        scan_install_dir_safety(&nested_file_sym_dir),
                        InstallDirSafety::Incomplete(_)
                    ));
                }
                Err(err)
                    if err.kind() == std::io::ErrorKind::PermissionDenied
                        || err.raw_os_error() == Some(1314) => {}
                Err(err) => panic!("unexpected symlink_file error: {err}"),
            }
        }

        // A second managed folder with a personal document does not block setup.
        let second_with_doc = root.join("second-managed");
        fs::create_dir_all(&second_with_doc).unwrap();
        let second_doc = second_with_doc.join("memo.docx");
        fs::write(&second_doc, b"memo").unwrap();
        let protected =
            protected_install_dirs_for(&clean_target, std::slice::from_ref(&second_with_doc));
        assert_eq!(
            scan_install_dir_safety(&second_with_doc),
            InstallDirSafety::ContainsUserFiles(vec![second_doc])
        );
        guard_install_dirs_before_replacement(&protected).unwrap();

        let protected_incomplete =
            protected_install_dirs_for(&clean_target, std::slice::from_ref(&not_a_dir));
        assert!(guard_install_dirs_before_replacement(&protected_incomplete).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn path_containment_handles_symlinks_for_both_parent_dir_and_target() {
        let root = std::env::temp_dir().join(format!(
            "nosos-symlink-containment-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let install = root.join("install");
        let install_sub = install.join("sub");
        let outside = root.join("outside");
        let outside_sub = outside.join("sub");
        fs::create_dir_all(&install_sub).unwrap();
        fs::create_dir_all(&outside_sub).unwrap();

        let outside_file = outside.join("real.docx");
        let inside_file = install.join("inside.docx");
        fs::write(&outside_file, b"outside").unwrap();
        fs::write(&inside_file, b"inside").unwrap();

        // Non-symlink baseline checks.
        assert!(!is_path_inside_dir(&outside_file, &install));
        assert!(is_path_inside_dir(&inside_file, &install));

        #[cfg(unix)]
        {
            // 1. File symlink INSIDE install_dir pointing to OUTSIDE file MUST return true!
            let inside_link_to_outside = install.join("link-to-outside.docx");
            std::os::unix::fs::symlink(&outside_file, &inside_link_to_outside).unwrap();
            assert!(is_path_inside_dir(&inside_link_to_outside, &install));
            let via_parent = install.join("sub").join("..").join("link-to-outside.docx");
            assert!(is_path_inside_dir(&via_parent, &install));

            // 2. File symlink OUTSIDE install_dir pointing to INSIDE file MUST return true!
            let outside_link_to_inside = outside.join("link-to-inside.docx");
            std::os::unix::fs::symlink(&inside_file, &outside_link_to_inside).unwrap();
            assert!(is_path_inside_dir(&outside_link_to_inside, &install));

            // 3. Symlink + `..` containment: outside/alias -> install/sub, then `../link.docx` -> inside!
            //    Conversely, install/dir-link-out -> outside/sub, then `../escaped.docx` -> outside!
            let alias = outside.join("alias");
            std::os::unix::fs::symlink(&install_sub, &alias).unwrap();
            assert!(is_path_inside_dir(&alias.join("../link.docx"), &install));

            let dir_link_out = install.join("dir-link-out");
            std::os::unix::fs::symlink(&outside_sub, &dir_link_out).unwrap();
            assert!(!is_path_inside_dir(
                &dir_link_out.join("../escaped.docx"),
                &install
            ));

            // 4. Chained dangling symlinks: outside/hop1 -> outside/hop2 -> install/new.docx -> inside!
            let hop2 = outside.join("hop2");
            let hop1 = outside.join("hop1");
            std::os::unix::fs::symlink(install.join("new.docx"), &hop2).unwrap();
            std::os::unix::fs::symlink(&hop2, &hop1).unwrap();
            assert!(is_path_inside_dir(&hop1, &install));
        }

        #[cfg(windows)]
        {
            // 1. Junction outside pointing into install_dir -> paths beneath it return true.
            let junc_in = outside.join("junc-in");
            create_windows_junction(&install, &junc_in);
            assert!(is_path_inside_dir(&junc_in.join("new.docx"), &install));

            // 2. Chained junctions with `..`: outside/junc_a -> outside/junc_b -> install/sub,
            //    path outside/junc_a\..\new.docx -> true!
            let junc_b = outside.join("junc-b");
            let junc_a = outside.join("junc-a");
            create_windows_junction(&install_sub, &junc_b);
            create_windows_junction(&junc_b, &junc_a);
            assert!(is_path_inside_dir(&junc_a.join("..\\new.docx"), &install));

            // 3. Win32 lexical `..`-collapse containment: Install\junc_out\..\sibling.docx -> true!
            let junc_out = install.join("junc_out");
            create_windows_junction(&outside_sub, &junc_out);
            assert!(is_path_inside_dir(&junc_out, &install));
            assert!(is_path_inside_dir(
                &junc_out.join("..\\sibling.docx"),
                &install
            ));

            // 3. File symlinks when SeCreateSymbolicLinkPrivilege is available.
            let inside_link_to_outside = install.join("link-to-outside.docx");
            match std::os::windows::fs::symlink_file(&outside_file, &inside_link_to_outside) {
                Ok(()) => {
                    assert!(is_path_inside_dir(&inside_link_to_outside, &install));
                    let outside_link_to_inside = outside.join("link-to-inside.docx");
                    std::os::windows::fs::symlink_file(&inside_file, &outside_link_to_inside)
                        .unwrap();
                    assert!(is_path_inside_dir(&outside_link_to_inside, &install));
                }
                Err(err)
                    if err.kind() == std::io::ErrorKind::PermissionDenied
                        || err.raw_os_error() == Some(1314) => {}
                Err(err) => panic!("unexpected symlink_file error: {err}"),
            }
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn install_dir_safety_blocks_v092_office_and_odf_template_extensions() {
        let root = std::env::temp_dir().join(format!("nosos-v092-exts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let install = root.join("install");
        fs::create_dir_all(&install).unwrap();

        for ext in ["dotm", "dot", "ott", "xltx", "ppsx"] {
            let file = install.join(format!("user-template.{ext}"));
            fs::write(&file, b"template").unwrap();
            match scan_install_dir_safety(&install) {
                InstallDirSafety::ContainsUserFiles(found) => {
                    assert!(
                        found.iter().any(|p| p == &file),
                        "expected {file:?} in ContainsUserFiles, got {found:?}"
                    );
                }
                other => {
                    panic!(
                        "expected ContainsUserFiles for .{ext} file in install_dir, got {other:?}"
                    );
                }
            }
            fs::remove_file(&file).unwrap();
        }

        assert_eq!(scan_install_dir_safety(&install), InstallDirSafety::Clean);
        let _ = fs::remove_dir_all(&root);
    }
}

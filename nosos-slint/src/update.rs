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
    awake, clock, decode_hex,
    peers::{self, Answer, Handoff, Initiator, Progress, Request, Stopped},
    random_sample, recover_interrupted_install, reopen, verifying_key_from_bytes,
    AuthenticodePolicy, Gate, Lang, Recheck, StagedUpdate, StatusState, TransferCause,
    TransferError, UpdateConfig, UpdateError, Updater, RECHECK_TICK,
};
pub use maktab_kit::update::{
    path_is_inside_dir, scan_install_dir_safety, InstallDirSafety, MAX_INSTALL_SCAN_DEPTH,
    MAX_INSTALL_SCAN_ENTRIES,
};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Committed Ed25519 public verification key for `Hamza-Labs-Core/Nosos` releases.
pub const RELEASE_PUB_HEX: &str = include_str!("../../packaging/release.pub");

/// GitHub repository slug hosting signed `release.json` feeds and installers.
pub const GITHUB_REPO: &str = "Hamza-Labs-Core/Nosos";

/// Whether an update check was requested explicitly by the user or triggered
/// quietly by the background scheduler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckKind {
    Manual,
    Background,
}

/// Action to take after a manual check request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManualCheckAction {
    /// Start a new background worker thread for a manual check.
    StartWorker,
    /// An existing quiet background check was promoted to manual; signal its
    /// `asked` flag without spawning a duplicate worker or download.
    PromotedExisting,
    /// A manual check is already in flight; ignore duplicate trigger.
    AlreadyInFlight,
    /// A staged update did not get to install; restored
    /// `Available` without auto-installing or starting a new worker.
    RestoredAvailable,
    /// An installation handoff is currently in progress; reject check.
    BlockedInstalling,
}

/// Injectable backend for update feed checks, downloads, and installer handoff.
///
/// Production code uses [`ProductionUpdateBackend`] backed by `maktab_kit::update::Updater`;
/// integration tests can inject deterministic, delayed, failing, or cancellable fakes
/// while still exercising every production UI/controller callback.
pub trait UpdateBackend: Send + Sync + 'static {
    /// Checks the signed feed and downloads/verifies any newer release into staging,
    /// observing `asked` (manual promotion) and `cancelled` cooperatively.
    fn check_and_stage(
        &self,
        config: &UpdateConfig,
        asked: &AtomicBool,
        cancelled: &AtomicBool,
    ) -> Result<Option<StagedUpdate>, TransferError>;

    /// Asks every window through `initiator`, then installs `staged`. Tests
    /// call [`Initiator::update`] here with an installer of their own.
    fn install(
        &self,
        initiator: &Initiator,
        staged: &StagedUpdate,
        lang: Lang,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
        check: &dyn Fn() -> Result<(), UpdateError>,
    ) -> Result<Handoff<()>, Stopped> {
        initiator.install(staged, lang, Path::new("nosos"), cancel, progress, check)
    }

    /// Whether [`Self::install`] replaces the installation folder before it
    /// starts the new version (macOS and Linux), or leaves that to a setup
    /// that waits for this process to end (Windows).
    fn handoff_replaces_in_place(&self) -> bool {
        false
    }
}

struct ProductionUpdateBackend;

impl UpdateBackend for ProductionUpdateBackend {
    fn check_and_stage(
        &self,
        config: &UpdateConfig,
        asked: &AtomicBool,
        cancelled: &AtomicBool,
    ) -> Result<Option<StagedUpdate>, TransferError> {
        let updater = Updater::new(config.clone());
        updater.check_and_stage_with_cancel(asked, cancelled)
    }

    fn handoff_replaces_in_place(&self) -> bool {
        cfg!(not(windows))
    }
}

fn log_update_event(log_file: Option<&Path>, level: &str, event: &str, detail: &str) {
    match level {
        "ERROR" => tracing::error!(event, detail, "nosos::update"),
        "WARN" => tracing::warn!(event, detail, "nosos::update"),
        "DEBUG" => tracing::debug!(event, detail, "nosos::update"),
        _ => tracing::info!(event, detail, "nosos::update"),
    }
    let Some(path) = log_file else {
        return;
    };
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

/// Outcome of requesting an install handoff for the currently staged update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoffDecision {
    /// Ask every window, then install this update.
    Proceed(StagedUpdate),
    /// A check or install handoff is already in progress.
    Busy,
    /// No verified staged update is currently available.
    NoStagedUpdate,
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

/// Pure UI projection applied to `UpdateBanner` on `EditorWindow`.
#[derive(Clone, Debug, PartialEq)]
pub struct BannerView {
    pub phase: UpdatePhase,
    pub message: String,
    pub version: String,
    pub busy: bool,
}

impl BannerView {
    fn hidden() -> Self {
        Self {
            phase: UpdatePhase::Idle,
            message: String::new(),
            version: String::new(),
            busy: false,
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

/// Maps `maktab_kit::update::StatusState` to the Slint `UpdatePhase` enum.
pub fn status_to_phase(status: &StatusState) -> UpdatePhase {
    match status {
        StatusState::Idle => UpdatePhase::Idle,
        StatusState::Checking => UpdatePhase::Checking,
        StatusState::Downloading => UpdatePhase::Downloading,
        StatusState::Latest => UpdatePhase::Latest,
        StatusState::Available(_) => UpdatePhase::Available,
        StatusState::Paused => UpdatePhase::Paused,
        StatusState::Blocked => UpdatePhase::Blocked,
        StatusState::Waiting(_) => UpdatePhase::Waiting,
        StatusState::Closing => UpdatePhase::Closing,
        StatusState::RelaunchFailed => UpdatePhase::RelaunchFailed,
        StatusState::Failed(_) => UpdatePhase::Failed,
    }
}

/// Pure, deterministic state machine for in-app update checks, background
/// scheduling, the update of every window, and bilingual banner formatting.
#[derive(Debug)]
pub struct UpdateModel {
    config: UpdateConfig,
    recheck: Recheck,
    status: StatusState,
    /// What "Update now" waits for in this window.
    step: Option<Progress>,
    /// Why the last "Update now" in this window did not happen.
    stopped: Option<Stopped>,
    /// Another window updates the app and this one agreed to close.
    leaving: bool,
    staged: Option<StagedUpdate>,
    in_flight: Option<CheckKind>,
    check_generation: u64,
    downloading: bool,
    installing: bool,
    replaced_in_place: bool,
    dismissed: bool,
    dismissed_version: Option<String>,
    installed: bool,
    startup_check_pending: bool,
    lang: Lang,
    last_error: Option<UpdateError>,
}

impl UpdateModel {
    /// Creates a new [`UpdateModel`] in the idle state.
    pub fn new(config: UpdateConfig, installed: bool, lang: Lang) -> Self {
        Self {
            config,
            recheck: Recheck::new(),
            status: StatusState::Idle,
            step: None,
            stopped: None,
            leaving: false,
            staged: None,
            in_flight: None,
            check_generation: 0,
            downloading: false,
            installing: false,
            replaced_in_place: false,
            dismissed: false,
            dismissed_version: None,
            installed,
            startup_check_pending: installed,
            lang,
            last_error: None,
        }
    }

    /// Returns the active check generation token, bumped on every new check
    /// start and every dismissal so queued completions from prior checks are
    /// ignored safely.
    pub fn check_generation(&self) -> u64 {
        self.check_generation
    }

    /// Returns the active [`UpdateConfig`].
    pub fn config(&self) -> &UpdateConfig {
        &self.config
    }

    /// Returns the current [`StatusState`].
    pub fn status(&self) -> &StatusState {
        &self.status
    }

    /// Returns the currently staged verified update, if any.
    pub fn staged(&self) -> Option<&StagedUpdate> {
        self.staged.as_ref()
    }

    /// Returns whether an update check is currently in flight.
    pub fn in_flight(&self) -> Option<CheckKind> {
        self.in_flight
    }

    /// Returns whether an install handoff is currently in progress.
    pub fn is_installing(&self) -> bool {
        self.installing || self.status == StatusState::Closing
    }

    /// Returns whether "Update now" still waits for the windows. Once it
    /// replaces files it cannot be cancelled.
    pub fn can_cancel_install(&self) -> bool {
        self.installing && self.step != Some(Progress::Installing)
    }

    /// Returns whether this process's installation directory was already
    /// replaced in place (Unix/macOS archive swap), superseding this process.
    pub fn is_replaced_in_place(&self) -> bool {
        self.replaced_in_place
    }

    /// Returns whether the banner is blocked with a staged update ready.
    pub fn is_blocked_with_staged(&self) -> bool {
        self.status == StatusState::Blocked && self.staged.is_some()
    }

    /// Updates the display language and re-localizes any active error message.
    /// Returns `true` if the language changed.
    pub fn set_lang(&mut self, lang: Lang) -> bool {
        if self.lang == lang {
            return false;
        }
        self.lang = lang;
        if matches!(self.status, StatusState::Failed(_)) {
            if let Some(err) = &self.last_error {
                self.status = StatusState::Failed(err.message(lang));
            }
        }
        true
    }

    /// Projects the current state into `UpdateBanner` properties.
    pub fn banner_view(&self) -> BannerView {
        if self.leaving {
            return BannerView {
                phase: UpdatePhase::Closing,
                message: self.config.format_status(&StatusState::Closing, self.lang),
                version: String::new(),
                busy: true,
            };
        }
        if self.dismissed || self.status == StatusState::Idle {
            return BannerView::hidden();
        }
        if self.replaced_in_place && self.status == StatusState::RelaunchFailed {
            return BannerView {
                phase: UpdatePhase::Latest,
                message: format_manual_reopen_after_update(self.lang),
                version: String::new(),
                busy: false,
            };
        }
        let version = match &self.status {
            StatusState::Available(v) => v.clone(),
            _ => String::new(),
        };
        let busy = self.installing
            || self.in_flight == Some(CheckKind::Manual)
            || matches!(
                self.status,
                StatusState::Checking
                    | StatusState::Downloading
                    | StatusState::Waiting(_)
                    | StatusState::Closing
            );
        let message = match (&self.status, self.step, &self.stopped) {
            (StatusState::Closing, Some(step), _) => step.message(&self.config, self.lang),
            (StatusState::Blocked, _, Some(why)) => why.message(&self.config, self.lang),
            _ => self.config.format_status(&self.status, self.lang),
        };
        BannerView {
            phase: if self.can_cancel_install() {
                UpdatePhase::Waiting
            } else {
                status_to_phase(&self.status)
            },
            message,
            version,
            busy,
        }
    }

    /// Every installation folder an update may replace: the configured one and
    /// those found for this process.
    fn protected_install_dirs(&self) -> Vec<PathBuf> {
        protected_install_dirs_for(&self.config.install_dir, &managed_install_dirs())
    }

    /// Handles an explicit user request to check for updates (e.g. command palette).
    ///
    /// Never auto-installs a staged update and never starts a check while
    /// installation handoff is in progress.
    pub fn request_manual_check(&mut self, now: Duration) -> ManualCheckAction {
        if self.is_installing() || self.replaced_in_place {
            tracing::debug!(
                "ignoring manual update check while installation handoff is in progress or superseded"
            );
            return ManualCheckAction::BlockedInstalling;
        }
        if self.is_blocked_with_staged() {
            if let Some(staged) = &self.staged {
                tracing::info!(
                    version = %staged.version,
                    "restoring Available banner for already-staged update without auto-installing"
                );
                self.dismissed = false;
                self.dismissed_version = None;
                self.stopped = None;
                self.last_error = None;
                self.status = StatusState::Available(staged.version.clone());
                return ManualCheckAction::RestoredAvailable;
            }
        }
        self.dismissed = false;
        self.dismissed_version = None;
        self.stopped = None;
        self.startup_check_pending = false;
        self.recheck.record_manual(now);

        match self.in_flight {
            Some(CheckKind::Manual) => {
                tracing::debug!("ignoring duplicate manual update check while already in flight");
                ManualCheckAction::AlreadyInFlight
            }
            Some(CheckKind::Background) => {
                tracing::info!("promoting in-flight background update check to manual");
                self.in_flight = Some(CheckKind::Manual);
                self.last_error = None;
                self.status = if self.downloading {
                    StatusState::Downloading
                } else {
                    StatusState::Checking
                };
                ManualCheckAction::PromotedExisting
            }
            None => {
                self.check_generation = self.check_generation.wrapping_add(1);
                self.in_flight = Some(CheckKind::Manual);
                self.downloading = false;
                self.last_error = None;
                self.status = StatusState::Checking;
                ManualCheckAction::StartWorker
            }
        }
    }

    /// Evaluates whether a quiet background check is due and permitted at `(now, awake)`.
    pub fn request_background_check(&mut self, now: Duration, awake_now: Duration) -> bool {
        if self.is_installing() || self.replaced_in_place {
            return false;
        }
        let is_due = self.recheck.due(now, awake_now)
            || (self.startup_check_pending && self.recheck.next_check().is_none());
        if !is_due {
            return false;
        }
        let gate = Gate {
            installed: self.installed,
            staged: self.staged.is_some(),
            busy: self.in_flight.is_some() || self.is_installing(),
            blocked: matches!(
                self.status,
                StatusState::Blocked
                    | StatusState::Paused
                    | StatusState::RelaunchFailed
                    | StatusState::Failed(_)
            ),
        };
        match self.recheck.allow_background(now, gate) {
            Ok(()) => {
                self.check_generation = self.check_generation.wrapping_add(1);
                self.startup_check_pending = false;
                self.in_flight = Some(CheckKind::Background);
                self.downloading = false;
                true
            }
            Err(skip) => {
                tracing::debug!(?skip, "skipping background update check");
                false
            }
        }
    }

    /// Marks the active check as downloading a verified release payload.
    pub fn mark_downloading(&mut self) {
        if self.is_installing() || self.replaced_in_place {
            return;
        }
        self.downloading = true;
        if self.in_flight == Some(CheckKind::Manual) {
            self.status = StatusState::Downloading;
        }
    }

    /// Completes an in-flight check only if `generation` matches the active
    /// check generation and `cancelled` is `false`. Returns `true` when the
    /// result was applied, or `false` when it was stale/cancelled and dropped.
    pub fn finish_check_for_generation(
        &mut self,
        generation: u64,
        cancelled: bool,
        now: Duration,
        sample: u64,
        result: Result<Option<StagedUpdate>, TransferError>,
    ) -> bool {
        if generation != self.check_generation || cancelled {
            tracing::debug!(
                generation,
                current_generation = self.check_generation,
                cancelled,
                "discarding stale or cancelled update check completion"
            );
            return false;
        }
        self.finish_check(now, sample, result);
        true
    }

    /// Completes an in-flight check and schedules the next background recheck.
    pub fn finish_check(
        &mut self,
        now: Duration,
        sample: u64,
        result: Result<Option<StagedUpdate>, TransferError>,
    ) {
        let kind = self.in_flight.take().unwrap_or(CheckKind::Manual);
        self.downloading = false;
        self.startup_check_pending = false;
        if self.is_installing() || self.replaced_in_place {
            tracing::debug!(
                "discarding late check completion while installation is in progress or superseded"
            );
            return;
        }
        self.stopped = None;

        match result {
            Ok(Some(staged)) => {
                self.recheck.plan(now, TransferCause::Settled, sample);
                let version = staged.version.clone();
                let already_dismissed = kind == CheckKind::Background
                    && self.dismissed_version.as_deref() == Some(version.as_str());
                self.staged = Some(staged);
                self.last_error = None;
                self.status = StatusState::Available(version);
                self.dismissed = already_dismissed;
            }
            Ok(None) => {
                self.recheck.plan(now, TransferCause::Settled, sample);
                self.staged = None;
                self.last_error = None;
                self.dismissed_version = None;
                match kind {
                    CheckKind::Manual => {
                        self.dismissed = false;
                        self.status = StatusState::Latest;
                    }
                    CheckKind::Background => {
                        self.dismissed = false;
                        self.status = StatusState::Idle;
                    }
                }
            }
            Err(transfer_err) => {
                if transfer_err.error == UpdateError::Cancelled {
                    tracing::info!("update check cancelled cleanly");
                    self.last_error = None;
                    self.dismissed = false;
                    self.status = match &self.staged {
                        Some(staged) => StatusState::Available(staged.version.clone()),
                        None => StatusState::Idle,
                    };
                    return;
                }
                self.recheck.plan(now, transfer_err.cause, sample);
                if transfer_err.error == UpdateError::BackgroundPaused {
                    self.last_error = None;
                    self.dismissed = false;
                    self.status = StatusState::Paused;
                    return;
                }
                match kind {
                    CheckKind::Manual => {
                        self.dismissed = false;
                        self.status = StatusState::Failed(transfer_err.error.message(self.lang));
                        self.last_error = Some(transfer_err.error);
                    }
                    CheckKind::Background => {
                        // Stay completely silent when offline or unreachable on background checks.
                        self.last_error = None;
                        self.dismissed = false;
                        self.status = StatusState::Idle;
                    }
                }
            }
        }
    }

    /// Begins the update of every window with the staged release. Unsaved
    /// changes are no concern here: each window, this one included, is asked.
    pub fn begin_handoff(&mut self) -> HandoffDecision {
        if self.replaced_in_place {
            return HandoffDecision::NoStagedUpdate;
        }
        if self.in_flight.is_some() || self.is_installing() {
            return HandoffDecision::Busy;
        }
        let Some(staged) = self.staged.clone() else {
            return HandoffDecision::NoStagedUpdate;
        };
        self.installing = true;
        self.dismissed = false;
        self.step = None;
        self.stopped = None;
        self.last_error = None;
        self.status = StatusState::Closing;
        HandoffDecision::Proceed(staged)
    }

    /// Records what the running update waits for.
    pub fn handoff_progress(&mut self, step: Progress) {
        if self.installing {
            self.step = Some(step);
        }
    }

    /// Records why the update did not happen. The staged release is kept, so
    /// the user can try again, unless this process has been replaced.
    pub fn handoff_stopped(&mut self, why: Stopped, replaced_in_place: bool) {
        match why {
            Stopped::Failed(error) => {
                self.handoff_failed_with_replacement(error, replaced_in_place)
            }
            why => {
                self.installing = false;
                self.dismissed = false;
                self.last_error = None;
                self.stopped = Some(why);
                self.status = StatusState::Blocked;
            }
        }
    }

    /// Records a pre-replacement handoff failure without losing user state so
    /// the user can retry.
    pub fn handoff_failed(&mut self, error: UpdateError) {
        self.handoff_failed_with_replacement(error, false);
    }

    /// Records a handoff failure, distinguishing Unix post-replacement launch
    /// failure (`replaced_in_place == true`, which clears `staged` and disables
    /// further checks in the superseded process) from Windows pre-replacement
    /// failure (`replaced_in_place == false`, which preserves retry semantics).
    pub fn handoff_failed_with_replacement(&mut self, error: UpdateError, replaced_in_place: bool) {
        self.installing = false;
        self.dismissed = false;
        self.stopped = None;
        match error {
            UpdateError::LaunchFailed(_) => {
                if replaced_in_place {
                    // On Unix, LaunchFailed occurs only after the archive has
                    // already replaced the install directory; clear `staged`
                    // and disable further checks in this superseded process.
                    self.replaced_in_place = true;
                    self.staged = None;
                    self.check_generation = self.check_generation.wrapping_add(1);
                }
                self.last_error = None;
                self.status = StatusState::RelaunchFailed;
            }
            other => {
                self.status = StatusState::Failed(other.message(self.lang));
                self.last_error = Some(other);
            }
        }
    }

    /// Hides the banner cleanly when the user clicks Dismiss / Later,
    /// invalidating the active check generation so any completion already
    /// queued on the event loop cannot restore the dismissed banner.
    pub fn dismiss(&mut self) {
        if self.is_installing()
            || matches!(self.status, StatusState::Closing | StatusState::Waiting(_))
        {
            return;
        }
        self.check_generation = self.check_generation.wrapping_add(1);
        self.in_flight = None;
        self.downloading = false;
        self.stopped = None;
        self.dismissed = true;
        match &self.status {
            StatusState::Available(v) => {
                self.dismissed_version = Some(v.clone());
            }
            StatusState::Blocked => {
                if let Some(staged) = &self.staged {
                    self.dismissed_version = Some(staged.version.clone());
                }
                self.status = StatusState::Idle;
                self.last_error = None;
            }
            _ => {
                self.status = StatusState::Idle;
                self.last_error = None;
            }
        }
    }
}

trait UpdateHost: ComponentHandle + 'static {
    fn is_rtl(&self) -> bool;
    fn has_open_dialog(&self) -> bool;
    fn show_save_question(&self);
    fn hide_save_question(&self);
    fn flush_before_update(&self) -> bool;
    fn set_installing(&self, installing: bool);
    fn restore_focus(&self);
    fn apply_update_banner(&self, view: &BannerView);
    fn on_check_updates_action(&self, f: impl FnMut() + 'static);
    fn on_retry_update_action(&self, f: impl FnMut() + 'static);
    fn on_install_update_action(&self, f: impl FnMut() + 'static);
    fn on_dismiss_update_action(&self, f: impl FnMut() + 'static);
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

impl UpdateHost for EditorWindow {
    fn is_rtl(&self) -> bool {
        self.get_ui_rtl()
    }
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
    fn set_installing(&self, installing: bool) {
        self.set_update_installing(installing);
    }
    fn restore_focus(&self) {
        self.invoke_focus_editor();
    }
    fn apply_update_banner(&self, view: &BannerView) {
        self.set_update_phase(view.phase);
        self.set_update_message(view.message.as_str().into());
        self.set_update_version(view.version.as_str().into());
        self.set_update_busy(view.busy);
    }
    fn on_check_updates_action(&self, f: impl FnMut() + 'static) {
        self.on_check_updates(f);
    }
    fn on_retry_update_action(&self, f: impl FnMut() + 'static) {
        self.on_retry_update(f);
    }
    fn on_install_update_action(&self, f: impl FnMut() + 'static) {
        self.on_install_update(f);
    }
    fn on_dismiss_update_action(&self, f: impl FnMut() + 'static) {
        self.on_dismiss_update(f);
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

struct UpdateState {
    model: UpdateModel,
    active_asked: Option<Arc<AtomicBool>>,
    active_cancelled: Option<Arc<AtomicBool>>,
    shutdown: Arc<AtomicBool>,
    /// Ends the "Update now" of this window.
    cancel_install: Arc<AtomicBool>,
    /// This window agreed to close: no edits until the update lets it go.
    installing_flag: Arc<AtomicBool>,
    backend: Arc<dyn UpdateBackend>,
}

impl UpdateState {
    fn sync_ui<W: UpdateHost>(&mut self, ui: &W) {
        self.model.set_lang(Lang::from_rtl(ui.is_rtl()));
        ui.apply_update_banner(&self.model.banner_view());
        ui.set_installing(self.installing_flag.load(Ordering::SeqCst));
    }
}

struct UpdateRuntime<W: UpdateHost> {
    window: slint::Weak<W>,
    state: Arc<Mutex<UpdateState>>,
    guards: HostGuards,
    /// Keeps this window known to updates started in other windows.
    watch: RefCell<Option<peers::Watch>>,
    asked: RefCell<Option<Asked>>,
    asked_timer: slint::Timer,
    timer: RefCell<Option<slint::Timer>>,
}

impl<W: UpdateHost> UpdateRuntime<W> {
    fn shutdown(&self) {
        if let Ok(state) = self.state.lock() {
            state.shutdown.store(true, Ordering::SeqCst);
            if let Some(cancelled) = &state.active_cancelled {
                cancelled.store(true, Ordering::SeqCst);
            }
            state.cancel_install.store(true, Ordering::SeqCst);
            log_update_event(
                state.model.config().log_file.as_deref(),
                "INFO",
                "shutdown",
                "cancelling any active update worker on shutdown",
            );
        }
        *self.timer.borrow_mut() = None;
        self.asked_timer.stop();
        self.asked.take();
        self.watch.take();
    }

    /// Register this window for updates of the app, once.
    fn initiator(self: &Rc<Self>) -> Option<Initiator> {
        let mut watch = self.watch.borrow_mut();
        if watch.is_none() {
            let config = self.state.lock().ok()?.model.config().clone();
            let weak = Rc::downgrade(self);
            *watch = Some(peers::watch(&config, move |request| {
                if let Some(rt) = weak.upgrade() {
                    rt.answer_update(request);
                }
            }));
        }
        watch.as_ref().map(peers::Watch::initiator)
    }

    /// An update, started here or in another window, wants to close this one.
    fn answer_update(self: &Rc<Self>, request: Request) {
        match request {
            Request::Prepare(answer) => {
                *self.asked.borrow_mut() = Some(Asked {
                    answer,
                    question: false,
                });
                self.consider();
                if self.asked.borrow().is_some() {
                    let weak = Rc::downgrade(self);
                    let often = Duration::from_millis(100);
                    self.asked_timer
                        .start(slint::TimerMode::Repeated, often, move || {
                            if let Some(rt) = weak.upgrade() {
                                rt.consider();
                            }
                        });
                }
            }
            Request::Release => {
                self.refuse_update();
                self.freeze(false);
            }
            Request::Close => self.leave("closing for an update started in another window"),
        }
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
            self.freeze(true);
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

    fn freeze(&self, frozen: bool) {
        let Some(ui) = self.window.upgrade() else {
            return;
        };
        let was = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            let was = state.installing_flag.swap(frozen, Ordering::SeqCst);
            state.model.leaving = frozen && !state.model.is_installing();
            state.sync_ui(&ui);
            was
        };
        if was && !frozen && !ui.has_open_dialog() {
            ui.restore_focus();
        }
    }

    fn is_frozen(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|state| state.installing_flag.load(Ordering::SeqCst))
    }

    /// Close the window without asking anything.
    fn leave(&self, why: &str) {
        if let Ok(state) = self.state.lock() {
            let log_file = state.model.config().log_file.clone();
            log_update_event(log_file.as_deref(), "INFO", "handoff_succeeded", why);
            state.shutdown.store(true, Ordering::SeqCst);
        }
        if let Some(ui) = self.window.upgrade() {
            let _ = ui.hide();
        }
        let _ = slint::quit_event_loop();
    }

    fn spawn_check(&self, kind: CheckKind) {
        let (config, generation, asked, check_cancelled, shutdown, backend, weak_win, weak_state) = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            let generation = state.model.check_generation();
            let asked = Arc::new(AtomicBool::new(kind == CheckKind::Manual));
            let check_cancelled = Arc::new(AtomicBool::new(false));
            state.active_asked = Some(asked.clone());
            state.active_cancelled = Some(check_cancelled.clone());
            (
                state.model.config().clone(),
                generation,
                asked,
                check_cancelled,
                state.shutdown.clone(),
                state.backend.clone(),
                self.window.clone(),
                Arc::downgrade(&self.state),
            )
        };

        std::thread::spawn(move || {
            let _span = tracing::info_span!(
                "nosos_update_check",
                kind = ?kind,
                generation,
                version = %config.current_version
            )
            .entered();
            if shutdown.load(Ordering::SeqCst) {
                tracing::debug!("update check cancelled before start (shutdown)");
                return;
            }
            let result = if check_cancelled.load(Ordering::Acquire) {
                Err(TransferError {
                    error: UpdateError::Cancelled,
                    cause: TransferCause::Stalled,
                })
            } else {
                log_update_event(
                    config.log_file.as_deref(),
                    "INFO",
                    "check_started",
                    &format!(
                        "kind={kind:?} generation={generation} current_version={}",
                        config.current_version
                    ),
                );
                backend.check_and_stage(&config, &asked, &check_cancelled)
            };

            if shutdown.load(Ordering::SeqCst) {
                tracing::debug!("update check dropped after window shutdown");
                return;
            }

            let now = clock();
            let sample = random_sample();
            let _ = weak_win.upgrade_in_event_loop(move |ui| {
                if let Some(state_arc) = weak_state.upgrade() {
                    if let Ok(mut state) = state_arc.lock() {
                        if state.shutdown.load(Ordering::SeqCst) {
                            return;
                        }
                        if state
                            .active_asked
                            .as_ref()
                            .is_some_and(|a| Arc::ptr_eq(a, &asked))
                        {
                            state.active_asked = None;
                        }
                        if state
                            .active_cancelled
                            .as_ref()
                            .is_some_and(|c| Arc::ptr_eq(c, &check_cancelled))
                        {
                            state.active_cancelled = None;
                        }
                        let cancelled = check_cancelled.load(Ordering::Acquire);
                        let log_file = state.model.config().log_file.clone();
                        if generation != state.model.check_generation() || cancelled {
                            log_update_event(
                                log_file.as_deref(),
                                "INFO",
                                "check_stale_discarded",
                                &format!(
                                    "generation={generation} current={} cancelled={cancelled}",
                                    state.model.check_generation()
                                ),
                            );
                            return;
                        }
                        match &result {
                            Ok(Some(staged)) => {
                                log_update_event(
                                    log_file.as_deref(),
                                    "INFO",
                                    "check_staged",
                                    &format!("version={}", staged.version),
                                );
                            }
                            Ok(None) => {
                                log_update_event(
                                    log_file.as_deref(),
                                    "INFO",
                                    "check_latest",
                                    "up to date",
                                );
                            }
                            Err(err) if err.error == UpdateError::Cancelled => {
                                log_update_event(
                                    log_file.as_deref(),
                                    "INFO",
                                    "check_cancelled",
                                    "cooperative cancellation",
                                );
                            }
                            Err(err) => {
                                log_update_event(
                                    log_file.as_deref(),
                                    "WARN",
                                    "check_failed",
                                    &format!("error={} cause={:?}", err.error, err.cause),
                                );
                            }
                        }
                        if state
                            .model
                            .finish_check_for_generation(generation, cancelled, now, sample, result)
                        {
                            state.sync_ui(&ui);
                        }
                    }
                }
            });
        });
    }

    fn trigger_manual_check(&self) {
        let action = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            let action = state.model.request_manual_check(clock());
            let log_file = state.model.config().log_file.clone();
            match action {
                ManualCheckAction::BlockedInstalling => {
                    log_update_event(
                        log_file.as_deref(),
                        "INFO",
                        "manual_check_rejected",
                        "installation handoff in progress",
                    );
                    return;
                }
                ManualCheckAction::RestoredAvailable => {
                    log_update_event(
                        log_file.as_deref(),
                        "INFO",
                        "manual_check_restored_available",
                        "restored staged update banner without auto-installing",
                    );
                }
                ManualCheckAction::PromotedExisting => {
                    if let Some(asked) = &state.active_asked {
                        asked.store(true, Ordering::SeqCst);
                    }
                }
                ManualCheckAction::StartWorker | ManualCheckAction::AlreadyInFlight => {}
            }
            if let Some(ui) = self.window.upgrade() {
                state.sync_ui(&ui);
            }
            action
        };
        if action == ManualCheckAction::StartWorker {
            self.spawn_check(CheckKind::Manual);
        }
    }

    fn trigger_retry(self: &Rc<Self>) {
        let retry_install = {
            let Ok(state) = self.state.lock() else {
                return;
            };
            if state.model.is_installing() || state.model.is_replaced_in_place() {
                log_update_event(
                    state.model.config().log_file.as_deref(),
                    "INFO",
                    "banner_retry_rejected",
                    if state.model.is_replaced_in_place() {
                        "installation already replaced in place"
                    } else {
                        "installation handoff in progress"
                    },
                );
                return;
            }
            state.model.is_blocked_with_staged()
        };
        if retry_install {
            self.trigger_install();
        } else {
            self.trigger_manual_check();
        }
    }

    fn trigger_background_tick(&self) {
        let start = {
            let Ok(mut state) = self.state.try_lock() else {
                return;
            };
            if state.shutdown.load(Ordering::SeqCst) {
                return;
            }
            state.model.request_background_check(clock(), awake())
        };
        if start {
            self.spawn_check(CheckKind::Background);
        }
    }

    fn trigger_install(self: &Rc<Self>) {
        let Some(ui) = self.window.upgrade() else {
            return;
        };
        // Another window's update is already waiting for this one.
        if self.is_frozen() || self.asked.borrow().is_some() {
            return;
        }
        let Some(initiator) = self.initiator() else {
            return;
        };
        let lang = Lang::from_rtl(ui.is_rtl());
        let (staged, config, dirs, cancel, shutdown, backend) = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            state.model.set_lang(lang);
            let HandoffDecision::Proceed(staged) = state.model.begin_handoff() else {
                return;
            };
            state.cancel_install = Arc::new(AtomicBool::new(false));
            log_update_event(
                state.model.config().log_file.as_deref(),
                "INFO",
                "handoff_started",
                &format!("version={}", staged.version),
            );
            state.sync_ui(&ui);
            (
                staged,
                state.model.config().clone(),
                state.model.protected_install_dirs(),
                state.cancel_install.clone(),
                state.shutdown.clone(),
                state.backend.clone(),
            )
        };

        let weak_win = self.window.clone();
        let weak_state = Arc::downgrade(&self.state);
        let version = staged.version.clone();
        let spawn_result = std::thread::Builder::new()
            .name("nosos-update-handoff".into())
            .spawn(move || {
                let _span = tracing::info_span!(
                    "nosos_update_handoff",
                    version = %staged.version,
                    target = %staged.target
                )
                .entered();
                let mut progress = |step| {
                    let weak_state = weak_state.clone();
                    let _ = weak_win.upgrade_in_event_loop(move |ui| {
                        let Some(state) = weak_state.upgrade() else {
                            return;
                        };
                        if let Ok(mut state) = state.lock() {
                            state.model.handoff_progress(step);
                            state.sync_ui(&ui);
                        };
                    });
                };
                let result =
                    backend.install(&initiator, &staged, lang, &cancel, &mut progress, &|| {
                        guard_install_dirs_before_replacement(&dirs)
                    });
                match result {
                    Ok(handoff) => {
                        // Setup waits for this process and opens the new version.
                        handoff.accepted();
                        log_update_event(
                            config.log_file.as_deref(),
                            "INFO",
                            "handoff_succeeded",
                            &format!("version={} closing window cleanly", staged.version),
                        );
                        shutdown.store(true, Ordering::SeqCst);
                        let _ = weak_win.upgrade_in_event_loop(|ui| {
                            let _ = ui.hide();
                            let _ = slint::quit_event_loop();
                        });
                    }
                    Err(why) => {
                        log_update_event(
                            config.log_file.as_deref(),
                            "WARN",
                            "handoff_stopped",
                            &format!("version={} reason={why:?}", staged.version),
                        );
                        let in_place = backend.handoff_replaces_in_place();
                        let _ = weak_win.upgrade_in_event_loop(move |ui| {
                            let Some(state) = weak_state.upgrade() else {
                                return;
                            };
                            if let Ok(mut state) = state.lock() {
                                // Editing starts again when the update lets go
                                // of this window, which is `Request::Release`.
                                state.model.handoff_stopped(why, in_place);
                                state.sync_ui(&ui);
                            };
                        });
                    }
                }
            });
        if let (Err(err), Ok(mut state)) = (spawn_result, self.state.lock()) {
            log_update_event(
                state.model.config().log_file.as_deref(),
                "ERROR",
                "handoff_spawn_failed",
                &format!("version={version} error={err}"),
            );
            state
                .model
                .handoff_failed(UpdateError::LaunchFailed(err.to_string()));
            state.sync_ui(&ui);
        }
    }

    fn trigger_dismiss(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if state.model.can_cancel_install() {
            state.cancel_install.store(true, Ordering::SeqCst);
            return;
        }
        if state.model.is_installing() {
            return;
        }
        let had_in_flight = state.model.in_flight().is_some();
        if let Some(cancelled) = state.active_cancelled.take() {
            cancelled.store(true, Ordering::SeqCst);
        }
        state.active_asked = None;
        if had_in_flight {
            log_update_event(
                state.model.config().log_file.as_deref(),
                "INFO",
                "user_cancelled_check",
                "signalled cooperative cancellation and invalidated active check generation",
            );
        }
        tracing::info!("dismissing update banner");
        state.model.dismiss();
        if let Some(ui) = self.window.upgrade() {
            state.sync_ui(&ui);
        }
    }
}

impl<W: UpdateHost> Drop for UpdateRuntime<W> {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Non-owning handle held by `EditorController` to keep language in sync and
/// cancel background update checks on window close.
pub(crate) struct UpdateHandle {
    install_dir: PathBuf,
    refresh_lang: Box<dyn Fn(bool)>,
    shutdown: Box<dyn Fn()>,
    may_close: Box<dyn Fn() -> bool>,
    is_frozen: Box<dyn Fn() -> bool>,
    discard: Box<dyn Fn()>,
    opened: Box<dyn Fn(&Path)>,
}

impl UpdateHandle {
    pub(crate) fn install_dir(&self) -> &Path {
        &self.install_dir
    }

    pub(crate) fn refresh_language(&self, rtl: bool) {
        (self.refresh_lang)(rtl);
    }

    pub(crate) fn shutdown(&self) {
        (self.shutdown)();
    }

    /// The user closes the window. That also answers an update that waits for
    /// it. Only the window that runs the update has to stay until it is over.
    pub(crate) fn may_close(&self) -> bool {
        (self.may_close)()
    }

    /// The window agreed to close for an update and takes no edits.
    pub(crate) fn is_frozen(&self) -> bool {
        (self.is_frozen)()
    }

    /// The user lets the unsaved changes go for the update.
    pub(crate) fn discard_for_update(&self) {
        (self.discard)();
    }

    /// The user opened this file by hand: an earlier update must not open it
    /// a second time.
    pub(crate) fn opened(&self, file: &Path) {
        (self.opened)(file);
    }
}

fn attach_host_with_backend<W: UpdateHost>(
    ui: &W,
    config: UpdateConfig,
    installed: bool,
    installing_flag: Arc<AtomicBool>,
    guards: HostGuards,
    backend: Arc<dyn UpdateBackend>,
) -> UpdateHandle {
    let install_dir = config.install_dir.clone();
    let lang = Lang::from_rtl(ui.is_rtl());
    let shared = Rc::new(UpdateRuntime {
        window: ui.as_weak(),
        state: Arc::new(Mutex::new(UpdateState {
            model: UpdateModel::new(config, installed, lang),
            active_asked: None,
            active_cancelled: None,
            shutdown: Arc::new(AtomicBool::new(false)),
            cancel_install: Arc::new(AtomicBool::new(false)),
            installing_flag,
            backend,
        })),
        guards,
        watch: RefCell::new(None),
        asked: RefCell::new(None),
        asked_timer: slint::Timer::default(),
        timer: RefCell::new(None),
    });

    if installed {
        // Updates look only for windows started from the install folder.
        let _ = shared.initiator();
        let timer = slint::Timer::default();
        let weak_rt = Rc::downgrade(&shared);
        timer.start(slint::TimerMode::Repeated, RECHECK_TICK, move || {
            if let Some(rt) = weak_rt.upgrade() {
                rt.trigger_background_tick();
            }
        });
        *shared.timer.borrow_mut() = Some(timer);
    }

    let c = shared.clone();
    ui.on_check_updates_action(move || c.trigger_manual_check());
    let c = shared.clone();
    ui.on_retry_update_action(move || c.trigger_retry());
    let c = shared.clone();
    ui.on_install_update_action(move || c.trigger_install());
    let c = shared.clone();
    ui.on_dismiss_update_action(move || c.trigger_dismiss());

    let weak_lang = Rc::downgrade(&shared);
    let weak_stop = Rc::downgrade(&shared);
    UpdateHandle {
        install_dir,
        refresh_lang: Box::new(move |rtl| {
            if let Some(rt) = weak_lang.upgrade() {
                if let Ok(mut state) = rt.state.try_lock() {
                    let next = Lang::from_rtl(rtl);
                    if state.model.set_lang(next) {
                        if let Some(ui) = rt.window.upgrade() {
                            ui.apply_update_banner(&state.model.banner_view());
                        }
                    }
                }
            }
        }),
        may_close: {
            let weak = Rc::downgrade(&shared);
            Box::new(move || {
                let Some(rt) = weak.upgrade() else {
                    return true;
                };
                rt.refuse_update();
                !rt.is_frozen()
                    || rt.state.lock().is_ok_and(|s| !s.model.is_installing())
                        && !(rt.guards.has_unsaved_changes)()
            })
        },
        discard: {
            let weak = Rc::downgrade(&shared);
            Box::new(move || {
                if let Some(rt) = weak.upgrade() {
                    rt.agree_to_update();
                }
            })
        },
        opened: {
            let weak = Rc::downgrade(&shared);
            Box::new(move |file| {
                let Some(rt) = weak.upgrade() else {
                    return;
                };
                let config = rt.state.lock().map(|s| s.model.config().clone());
                if let Ok(config) = config {
                    reopen::opened(&config, file);
                }
            })
        },
        is_frozen: {
            let weak = Rc::downgrade(&shared);
            Box::new(move || weak.upgrade().is_some_and(|rt| rt.is_frozen()))
        },
        shutdown: Box::new(move || {
            if let Some(rt) = weak_stop.upgrade() {
                rt.shutdown();
            }
        }),
    }
}

fn attach_host<W: UpdateHost>(
    ui: &W,
    installing_flag: Arc<AtomicBool>,
    guards: HostGuards,
) -> Option<UpdateHandle> {
    let config = match default_update_config() {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::warn!(error = %err, "could not initialize in-app updater config");
            return None;
        }
    };
    if let Err(err) = recover_interrupted_install(&config.install_dir, &config.app_name) {
        tracing::warn!(error = %err, "failed to recover interrupted install backup");
    }
    let installed = current_exe_is_installed(&config.install_dir);
    Some(attach_host_with_backend(
        ui,
        config,
        installed,
        installing_flag,
        guards,
        Arc::new(ProductionUpdateBackend),
    ))
}

/// Attaches the signed in-app updater to an [`EditorWindow`] and returns a
/// handle for language refresh and clean shutdown on window close.
pub(crate) fn attach_editor(
    ui: &EditorWindow,
    installing_flag: Arc<AtomicBool>,
    guards: HostGuards,
) -> Option<UpdateHandle> {
    attach_host(ui, installing_flag, guards)
}

/// Attaches a custom [`UpdateBackend`] to an [`EditorWindow`] for integration testing.
pub(crate) fn attach_editor_with_backend(
    ui: &EditorWindow,
    config: UpdateConfig,
    installed: bool,
    installing_flag: Arc<AtomicBool>,
    guards: HostGuards,
    backend: Arc<dyn UpdateBackend>,
) -> UpdateHandle {
    attach_host_with_backend(ui, config, installed, installing_flag, guards, backend)
}

#[cfg(test)]
mod tests {
    use super::*;
    use maktab_kit::update::{ReleaseAsset, RECHECK_FLOOR};
    use std::path::PathBuf;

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

    fn test_config() -> UpdateConfig {
        let key = parse_release_public_key(RELEASE_PUB_HEX).unwrap();
        let mut cfg = UpdateConfig::with_dirs(
            "Nosos",
            "نصوص",
            "0.1.6",
            "https://github.com/Hamza-Labs-Core/Nosos/releases/latest/download/release.json",
            key,
            PathBuf::from("/tmp/nosos-install"),
            PathBuf::from("/tmp/nosos-staging"),
        );
        cfg.authenticode_policy = AuthenticodePolicy::RequireValid;
        cfg
    }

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
    fn manual_up_to_date_shows_bilingual_status_while_auto_stays_silent() {
        // Automatic background check up-to-date -> completely silent.
        let mut auto_model = UpdateModel::new(test_config(), true, Lang::En);
        assert!(
            auto_model.request_background_check(Duration::from_secs(60), Duration::from_secs(60))
        );
        assert_eq!(auto_model.banner_view().phase, UpdatePhase::Idle);
        auto_model.finish_check(Duration::from_secs(61), 0, Ok(None));
        assert_eq!(*auto_model.status(), StatusState::Idle);
        assert_eq!(auto_model.banner_view().phase, UpdatePhase::Idle);
        assert!(auto_model.banner_view().message.is_empty());

        // Manual check up-to-date -> clear bilingual status.
        let mut manual_model = UpdateModel::new(test_config(), false, Lang::En);
        assert_eq!(
            manual_model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::StartWorker
        );
        assert_eq!(manual_model.banner_view().phase, UpdatePhase::Checking);
        assert!(manual_model.banner_view().busy);
        manual_model.finish_check(Duration::from_secs(11), 0, Ok(None));
        assert_eq!(*manual_model.status(), StatusState::Latest);
        let en_view = manual_model.banner_view();
        assert_eq!(en_view.phase, UpdatePhase::Latest);
        assert_eq!(en_view.message, "You have the latest version.");
        assert!(!en_view.busy);

        manual_model.set_lang(Lang::Ar);
        let ar_view = manual_model.banner_view();
        assert_eq!(ar_view.phase, UpdatePhase::Latest);
        assert_eq!(ar_view.message, "لديك أحدث إصدار.");
    }

    #[test]
    fn auto_offline_error_is_silent_and_manual_error_can_retry() {
        // Background check offline -> silent, schedules retry.
        let mut bg = UpdateModel::new(test_config(), true, Lang::En);
        assert!(bg.request_background_check(Duration::from_secs(60), Duration::from_secs(60)));
        bg.finish_check(
            Duration::from_secs(61),
            0,
            Err(TransferError {
                error: UpdateError::Network("offline".into()),
                cause: TransferCause::Offline,
            }),
        );
        assert_eq!(bg.banner_view().phase, UpdatePhase::Idle);
        assert!(bg.banner_view().message.is_empty());

        // Manual check offline -> error banner shown -> retry starts a new check.
        let mut manual = UpdateModel::new(test_config(), false, Lang::En);
        assert_eq!(
            manual.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::StartWorker
        );
        manual.finish_check(
            Duration::from_secs(12),
            0,
            Err(TransferError {
                error: UpdateError::Network("offline".into()),
                cause: TransferCause::Offline,
            }),
        );
        let err_en = manual.banner_view();
        assert_eq!(err_en.phase, UpdatePhase::Failed);
        assert!(err_en
            .message
            .contains("Could not reach the update server."));
        assert!(!err_en.busy);

        // Switching language updates error message to Arabic.
        manual.set_lang(Lang::Ar);
        let err_ar = manual.banner_view();
        assert_eq!(err_ar.phase, UpdatePhase::Failed);
        assert!(err_ar.message.contains("تعذّر الوصول إلى خادم التحديثات."));

        // Retry triggers a fresh manual check.
        assert_eq!(
            manual.request_manual_check(Duration::from_secs(20)),
            ManualCheckAction::StartWorker
        );
        assert_eq!(manual.banner_view().phase, UpdatePhase::Checking);
        assert!(manual.banner_view().busy);
    }

    #[test]
    fn an_update_shows_its_steps_and_why_it_stopped() {
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        let staged = sample_staged("0.2.0");
        model.finish_check(Duration::from_secs(6), 0, Ok(Some(staged.clone())));

        let avail = model.banner_view();
        assert_eq!(avail.phase, UpdatePhase::Available);
        assert_eq!(avail.version, "0.2.0");
        assert_eq!(avail.message, "Nosos 0.2.0 is available.");

        // While the windows are asked, the banner says so and can be left.
        assert_eq!(
            model.begin_handoff(),
            HandoffDecision::Proceed(staged.clone())
        );
        assert_eq!(model.begin_handoff(), HandoffDecision::Busy);
        for step in [Progress::Asking, Progress::CloseOthers] {
            model.handoff_progress(step);
            assert!(model.can_cancel_install());
            for lang in [Lang::En, Lang::Ar] {
                model.set_lang(lang);
                let view = model.banner_view();
                assert_eq!(view.phase, UpdatePhase::Waiting);
                assert!(view.busy);
                assert_eq!(view.message, step.message(model.config(), lang));
            }
        }
        model.handoff_progress(Progress::Installing);
        assert!(!model.can_cancel_install());
        assert_eq!(model.banner_view().phase, UpdatePhase::Closing);

        // The reason it stopped is shown in both languages, and it can be
        // tried again.
        for why in [Stopped::Cancelled, Stopped::Refused, Stopped::NoAnswer] {
            let said = [Lang::En, Lang::Ar].map(|lang| why.message(model.config(), lang));
            model.handoff_stopped(why, false);
            assert!(model.is_blocked_with_staged());
            for (lang, said) in [Lang::En, Lang::Ar].into_iter().zip(said) {
                model.set_lang(lang);
                let view = model.banner_view();
                assert_eq!((view.phase, view.busy), (UpdatePhase::Blocked, false));
                assert_eq!(view.message, said);
            }
            assert_eq!(
                model.begin_handoff(),
                HandoffDecision::Proceed(staged.clone())
            );
        }

        // If the installer cannot start, the staged update is kept.
        model.handoff_failed(UpdateError::LaunchFailed("spawn failed".into()));
        assert_eq!(model.banner_view().phase, UpdatePhase::RelaunchFailed);
        assert!(!model.banner_view().busy);
        assert!(model.staged().is_some());
    }

    /// A window that agreed to an update started in another one.
    #[test]
    fn a_window_that_agreed_says_that_it_closes() {
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        model.leaving = true;
        for (lang, name) in [(Lang::En, "Nosos"), (Lang::Ar, "نصوص")] {
            model.set_lang(lang);
            let view = model.banner_view();
            assert_eq!((view.phase, view.busy), (UpdatePhase::Closing, true));
            assert!(view.message.contains(name), "{}", view.message);
        }
        model.leaving = false;
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);
    }

    #[test]
    fn dismiss_hides_banner_and_concurrent_background_check_promotes_cleanly() {
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        assert!(model.request_background_check(Duration::from_secs(60), Duration::from_secs(60)));
        model.mark_downloading();
        // Still silent while background check is running.
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);

        // User triggers manual check while background download is in flight -> promotes cleanly.
        assert_eq!(
            model.request_manual_check(Duration::from_secs(65)),
            ManualCheckAction::PromotedExisting
        );
        assert_eq!(model.banner_view().phase, UpdatePhase::Downloading);
        assert!(model.banner_view().busy);

        // Second manual check while already in flight is ignored (no duplicate download).
        assert_eq!(
            model.request_manual_check(Duration::from_secs(66)),
            ManualCheckAction::AlreadyInFlight
        );

        // Finish with available update and dismiss it.
        model.finish_check(Duration::from_secs(70), 0, Ok(Some(sample_staged("0.2.0"))));
        assert_eq!(model.banner_view().phase, UpdatePhase::Available);
        model.dismiss();
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);
        assert!(model.banner_view().message.is_empty());

        // Background check won't re-run while a staged update is already held.
        let later = Duration::from_secs(70) + RECHECK_FLOOR + Duration::from_secs(10);
        assert!(!model.request_background_check(later, later));
    }

    #[test]
    fn not_installed_skips_background_checks() {
        let mut model = UpdateModel::new(test_config(), false, Lang::En);
        assert!(!model.request_background_check(Duration::from_secs(120), Duration::from_secs(120)));
        assert_eq!(model.in_flight(), None);
    }

    #[test]
    fn blocked_manual_check_restores_available_without_installing() {
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        let staged = sample_staged("0.2.0");
        model.finish_check(Duration::from_secs(6), 0, Ok(Some(staged.clone())));
        assert!(matches!(model.begin_handoff(), HandoffDecision::Proceed(_)));
        model.handoff_stopped(Stopped::Refused, false);
        assert!(model.is_blocked_with_staged());

        // Palette "Check for updates" must restore Available without installing or starting a worker.
        assert_eq!(
            model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::RestoredAvailable
        );
        assert_eq!(*model.status(), StatusState::Available("0.2.0".to_owned()));
        assert!(!model.is_installing());
        assert_eq!(model.in_flight(), None);
        assert_eq!(model.staged(), Some(&staged));
    }

    #[test]
    fn manual_and_background_checks_rejected_during_installation() {
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        let staged = sample_staged("0.2.0");
        model.finish_check(Duration::from_secs(6), 0, Ok(Some(staged.clone())));
        assert_eq!(model.begin_handoff(), HandoffDecision::Proceed(staged));
        assert!(model.is_installing());
        assert_eq!(*model.status(), StatusState::Closing);

        // Palette check during installation must be rejected and leave Closing intact.
        assert_eq!(
            model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::BlockedInstalling
        );
        assert_eq!(*model.status(), StatusState::Closing);
        assert_eq!(model.in_flight(), None);

        // Background check during installation must also be rejected.
        let later = Duration::from_secs(10) + RECHECK_FLOOR + Duration::from_secs(10);
        assert!(!model.request_background_check(later, later));
        assert_eq!(*model.status(), StatusState::Closing);

        // A cancelled update lets the window go.
        model.handoff_stopped(Stopped::Cancelled, false);
        assert!(!model.is_installing());
        assert_eq!(*model.status(), StatusState::Blocked);
    }

    #[test]
    fn cooperative_cancellation_clears_without_error_banner() {
        let mut model = UpdateModel::new(test_config(), false, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        assert_eq!(model.banner_view().phase, UpdatePhase::Checking);
        model.finish_check(
            Duration::from_secs(6),
            0,
            Err(TransferError {
                error: UpdateError::Cancelled,
                cause: TransferCause::Stalled,
            }),
        );
        assert_eq!(*model.status(), StatusState::Idle);
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);
        assert!(model.banner_view().message.is_empty());
        assert!(!model.banner_view().busy);
        assert_eq!(model.in_flight(), None);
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

    #[test]
    fn dismiss_invalidates_check_generation_and_blocks_stale_or_cancelled_completion() {
        let mut model = UpdateModel::new(test_config(), false, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        let gen1 = model.check_generation();
        assert_eq!(model.banner_view().phase, UpdatePhase::Checking);

        // User dismisses while check is still in flight -> generation advances & banner hides.
        model.dismiss();
        assert_ne!(model.check_generation(), gen1);
        assert_eq!(model.in_flight(), None);
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);

        // A successful completion from the dismissed generation MUST NOT restore the banner.
        assert!(!model.finish_check_for_generation(
            gen1,
            false,
            Duration::from_secs(6),
            0,
            Ok(Some(sample_staged("0.2.0"))),
        ));
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);
        assert!(model.staged().is_none());

        // Starting a fresh check gets a new generation; cancelled flag alone ALSO blocks apply.
        assert_eq!(
            model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::StartWorker
        );
        let gen2 = model.check_generation();
        assert!(!model.finish_check_for_generation(
            gen2,
            true,
            Duration::from_secs(11),
            0,
            Ok(Some(sample_staged("0.2.0"))),
        ));
        assert_eq!(model.banner_view().phase, UpdatePhase::Checking);
        assert!(model.staged().is_none());

        // Matching generation with cancelled = false applies normally.
        assert!(model.finish_check_for_generation(
            gen2,
            false,
            Duration::from_secs(12),
            0,
            Ok(Some(sample_staged("0.2.0"))),
        ));
        assert_eq!(model.banner_view().phase, UpdatePhase::Available);
        assert_eq!(model.banner_view().version, "0.2.0");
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
    fn a_replaced_process_stops_updating_and_a_failed_setup_can_be_retried() {
        let staged = sample_staged("0.9.1");

        // Unix LaunchFailed (post-replacement) clears staged and disables further checks.
        let mut unix_model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            unix_model.request_manual_check(Duration::from_secs(20)),
            ManualCheckAction::StartWorker
        );
        unix_model.finish_check(Duration::from_secs(21), 0, Ok(Some(staged.clone())));
        assert!(matches!(
            unix_model.begin_handoff(),
            HandoffDecision::Proceed(_)
        ));
        unix_model.handoff_failed_with_replacement(
            UpdateError::LaunchFailed("exec failed".to_owned()),
            true,
        );
        assert!(!unix_model.is_blocked_with_staged());
        assert_eq!(unix_model.begin_handoff(), HandoffDecision::NoStagedUpdate);
        assert_eq!(
            unix_model.request_manual_check(Duration::from_secs(100)),
            ManualCheckAction::BlockedInstalling
        );
        assert!(!unix_model
            .request_background_check(Duration::from_secs(100_000), Duration::from_secs(100_000)));
        // Still off once the notice is dismissed and the status is idle again.
        unix_model.dismiss();
        assert_eq!(unix_model.banner_view().phase, UpdatePhase::Idle);
        assert!(!unix_model
            .request_background_check(Duration::from_secs(200_000), Duration::from_secs(200_000)));

        // Windows LaunchFailed (pre-replacement) preserves staged & allows retry.
        let mut win_model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            win_model.request_manual_check(Duration::from_secs(20)),
            ManualCheckAction::StartWorker
        );
        win_model.finish_check(Duration::from_secs(21), 0, Ok(Some(staged)));
        assert!(matches!(
            win_model.begin_handoff(),
            HandoffDecision::Proceed(_)
        ));
        win_model.handoff_failed_with_replacement(
            UpdateError::LaunchFailed("CreateProcess failed".to_owned()),
            false,
        );
        assert!(win_model.staged().is_some());
        assert!(matches!(
            win_model.begin_handoff(),
            HandoffDecision::Proceed(_)
        ));
    }

    #[test]
    fn unix_post_replacement_relaunch_failed_shows_bilingual_dismiss_only_notice_while_pre_replacement_keeps_retry(
    ) {
        let staged = sample_staged("0.2.0");

        // 1. Unix post-replacement LaunchFailed -> dismiss-only notice (UpdatePhase::Latest)
        //    in EN and AR, keeping the localized message across language changes.
        let mut unix_model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            unix_model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::StartWorker
        );
        unix_model.finish_check(Duration::from_secs(11), 0, Ok(Some(staged.clone())));
        assert!(matches!(
            unix_model.begin_handoff(),
            HandoffDecision::Proceed(_)
        ));
        unix_model.handoff_failed_with_replacement(
            UpdateError::LaunchFailed("exec failed".to_owned()),
            true,
        );

        let en_view = unix_model.banner_view();
        assert_eq!(en_view.phase, UpdatePhase::Latest);
        assert!(!en_view.busy);
        assert!(en_view.version.is_empty());
        assert!(
            en_view.message.contains("Close and reopen Nosos"),
            "expected EN manual-reopen notice, got: {}",
            en_view.message
        );

        assert!(unix_model.set_lang(Lang::Ar));
        let ar_view = unix_model.banner_view();
        assert_eq!(ar_view.phase, UpdatePhase::Latest);
        assert!(
            ar_view.message.contains("أغلقه وأعد فتحه"),
            "expected AR manual-reopen notice, got: {}",
            ar_view.message
        );

        assert!(unix_model.set_lang(Lang::En));
        let en_again = unix_model.banner_view();
        assert_eq!(en_again.phase, UpdatePhase::Latest);
        assert!(en_again.message.contains("Close and reopen Nosos"));

        // Dismissible cleanly while remaining superseded.
        unix_model.dismiss();
        assert_eq!(unix_model.banner_view().phase, UpdatePhase::Idle);
        assert_eq!(
            unix_model.request_manual_check(Duration::from_secs(100)),
            ManualCheckAction::BlockedInstalling
        );

        // 2. Unix pre-replacement failure (non-LaunchFailed) still offers Retry.
        let mut unix_pre_err = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            unix_pre_err.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::StartWorker
        );
        unix_pre_err.finish_check(Duration::from_secs(11), 0, Ok(Some(staged.clone())));
        assert!(matches!(
            unix_pre_err.begin_handoff(),
            HandoffDecision::Proceed(_)
        ));
        unix_pre_err
            .handoff_failed_with_replacement(UpdateError::Io("extract failed".to_owned()), true);
        assert_eq!(unix_pre_err.banner_view().phase, UpdatePhase::Failed);
        assert!(unix_pre_err.staged().is_some());

        // 3. Windows LaunchFailed (pre-replacement) still offers Retry (RelaunchFailed).
        let mut win_model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            win_model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::StartWorker
        );
        win_model.finish_check(Duration::from_secs(11), 0, Ok(Some(staged)));
        assert!(matches!(
            win_model.begin_handoff(),
            HandoffDecision::Proceed(_)
        ));
        win_model.handoff_failed_with_replacement(
            UpdateError::LaunchFailed("spawn failed".to_owned()),
            false,
        );
        assert_eq!(win_model.banner_view().phase, UpdatePhase::RelaunchFailed);
        assert!(win_model.staged().is_some());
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

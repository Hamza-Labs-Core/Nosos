// SPDX-License-Identifier: MPL-2.0
//! Signed in-app self-update controller for Nosos, built on `maktab_kit::update`.
//!
//! Connects both `ViewerWindow` and `EditorWindow` to:
//! - Manual "Check for updates" from the command palette and banner retry button
//! - Quiet background scheduled checks respecting `maktab_kit::update::schedule`
//! - Safe install handoff that blocks when the active editor document has unsaved edits

use crate::{EditorWindow, UpdatePhase, ViewerWindow};
use maktab_kit::update::{
    awake, clock, decode_hex, random_sample, recover_interrupted_install, verifying_key_from_bytes,
    AuthenticodePolicy, Gate, Lang, Recheck, StagedUpdate, StatusState, TransferCause,
    TransferError, UpdateConfig, UpdateError, Updater, RECHECK_TICK,
};
use slint::{CloseRequestResponse, ComponentHandle};
use std::{
    cell::RefCell,
    fs::{self, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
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
    /// A staged update was previously blocked by unsaved edits; restored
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

    /// Executes the platform installer handoff for `staged`.
    fn handoff(
        &self,
        config: &UpdateConfig,
        staged: &StagedUpdate,
        lang: Lang,
    ) -> Result<(), UpdateError>;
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

    fn handoff(
        &self,
        config: &UpdateConfig,
        staged: &StagedUpdate,
        lang: Lang,
    ) -> Result<(), UpdateError> {
        let updater = Updater::new(config.clone());
        run_platform_handoff(&updater, staged, lang)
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
    /// Safe to hand off the staged update to the platform installer.
    Proceed(StagedUpdate),
    /// The active document has unsaved changes; handoff is refused safely.
    BlockedDirty,
    /// The active document resides inside the managed installation directory
    /// that an update replaces; handoff is refused until saved elsewhere.
    BlockedInstallDir,
    /// One or more pre-existing user documents were found inside the managed
    /// installation directory; handoff is refused until they are moved out.
    BlockedInstallDirDocs(Vec<PathBuf>),
    /// The managed installation directory could not be scanned exhaustively;
    /// handoff fails closed until the directory can be verified safely.
    BlockedInstallDirScanIncomplete(String),
    /// A check or install handoff is already in progress.
    Busy,
    /// No verified staged update is currently available.
    NoStagedUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockReason {
    Dirty,
    InstallDir,
    InstallDirContainsDocs,
    InstallDirScanIncomplete,
}

/// Default maximum directory nesting depth for [`scan_install_dir_for_user_docs`].
pub const MAX_INSTALL_DIR_SCAN_DEPTH: usize = 32;

/// Default maximum directory entries inspected by [`scan_install_dir_for_user_docs`].
pub const MAX_INSTALL_DIR_SCAN_ENTRIES: usize = 4096;

/// Result of recursively scanning a managed installation directory for user
/// documents that an update replacement would delete.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallDirScan {
    /// Scan completed exhaustively with no user documents found (or the
    /// directory does not exist yet).
    Clean,
    /// One or more user document files were detected inside the directory.
    ContainsDocs(Vec<PathBuf>),
    /// Scan could not complete exhaustively (filesystem/metadata error,
    /// depth limit, or entry limit); callers must fail closed.
    Incomplete(String),
}

const EXPECTED_INSTALL_METADATA_FILES: &[&str] = &[
    maktab_kit::update::INSTALL_MARKER,
    ".nosos-version",
    ".maktab-kit-managed",
];

const USER_DOCUMENT_EXTENSIONS: &[&str] = &[
    "docx", "docm", "doc", "rtf", "txt", "odt", "pdf", "md", "html", "htm",
];

const INSTALL_DIR_DOCS_ERR_PREFIX: &str = "nosos-install-dir-contains-docs:";
const INSTALL_DIR_SCAN_INCOMPLETE_ERR_PREFIX: &str = "nosos-install-dir-scan-incomplete:";

fn is_user_document_path(path: &Path) -> bool {
    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if EXPECTED_INSTALL_METADATA_FILES
        .iter()
        .any(|expected| file_name.eq_ignore_ascii_case(expected))
    {
        return false;
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    USER_DOCUMENT_EXTENSIONS
        .iter()
        .any(|doc_ext| ext.eq_ignore_ascii_case(doc_ext))
}

/// Recursively scans `dir` for pre-existing user documents, failing closed with
/// [`InstallDirScan::Incomplete`] on any filesystem/metadata error or traversal
/// limit so an update never deletes user files silently.
pub fn scan_install_dir_for_user_docs(dir: &Path) -> InstallDirScan {
    scan_install_dir_for_user_docs_with_limits(
        dir,
        MAX_INSTALL_DIR_SCAN_DEPTH,
        MAX_INSTALL_DIR_SCAN_ENTRIES,
    )
}

/// Fail-closed recursive install-directory scan with explicit depth and entry
/// caps (primarily exposed for deterministic limit testing).
pub fn scan_install_dir_for_user_docs_with_limits(
    dir: &Path,
    max_depth: usize,
    max_entries: usize,
) -> InstallDirScan {
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return InstallDirScan::Clean,
        Err(err) => {
            return InstallDirScan::Incomplete(format!(
                "failed to inspect install directory {}: {err}",
                dir.display()
            ));
        }
    };
    if meta.file_type().is_symlink() {
        match fs::metadata(dir) {
            Ok(target_meta) if target_meta.is_dir() => {}
            Ok(_) => {
                return InstallDirScan::Incomplete(format!(
                    "install path symlink target is not a directory: {}",
                    dir.display()
                ));
            }
            Err(err) => {
                return InstallDirScan::Incomplete(format!(
                    "failed to follow install directory symlink {}: {err}",
                    dir.display()
                ));
            }
        }
    } else if !meta.is_dir() {
        return InstallDirScan::Incomplete(format!(
            "install path is not a directory: {}",
            dir.display()
        ));
    }

    let mut stack: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 0)];
    let mut entries_seen: usize = 0;
    let mut docs: Vec<PathBuf> = Vec::new();

    while let Some((current_dir, depth)) = stack.pop() {
        let read_dir = match fs::read_dir(&current_dir) {
            Ok(rd) => rd,
            Err(err) => {
                return InstallDirScan::Incomplete(format!(
                    "failed to read directory {}: {err}",
                    current_dir.display()
                ));
            }
        };
        for entry_res in read_dir {
            let entry = match entry_res {
                Ok(entry) => entry,
                Err(err) => {
                    return InstallDirScan::Incomplete(format!(
                        "failed to read entry in {}: {err}",
                        current_dir.display()
                    ));
                }
            };
            entries_seen += 1;
            if entries_seen > max_entries {
                return InstallDirScan::Incomplete(format!(
                    "install directory scan exceeded limit of {max_entries} entries"
                ));
            }
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(ft) => ft,
                Err(err) => {
                    return InstallDirScan::Incomplete(format!(
                        "failed to inspect entry {}: {err}",
                        path.display()
                    ));
                }
            };
            if file_type.is_symlink() {
                return InstallDirScan::Incomplete(format!(
                    "symlink found in install directory at {}",
                    path.display()
                ));
            }
            if file_type.is_dir() {
                if depth >= max_depth {
                    return InstallDirScan::Incomplete(format!(
                        "install directory scan exceeded maximum depth of {max_depth} at {}",
                        path.display()
                    ));
                }
                stack.push((path, depth + 1));
            } else if is_user_document_path(&path) {
                docs.push(path);
            }
        }
    }

    if docs.is_empty() {
        InstallDirScan::Clean
    } else {
        docs.sort();
        InstallDirScan::ContainsDocs(docs)
    }
}

/// Fail-closed pre-replacement guard run inside the production handoff backend
/// immediately before invoking platform installer replacement.
pub fn guard_install_dir_before_replacement(install_dir: &Path) -> Result<(), UpdateError> {
    match scan_install_dir_for_user_docs(install_dir) {
        InstallDirScan::Clean => Ok(()),
        InstallDirScan::ContainsDocs(docs) => {
            let sample: Vec<String> = docs
                .iter()
                .take(5)
                .map(|p| p.display().to_string())
                .collect();
            tracing::warn!(
                install_dir = %install_dir.display(),
                count = docs.len(),
                sample = %sample.join(", "),
                "aborting update replacement: user documents found inside install directory"
            );
            Err(UpdateError::UnsafePath(format!(
                "{INSTALL_DIR_DOCS_ERR_PREFIX} {} document(s): {}",
                docs.len(),
                sample.join(", ")
            )))
        }
        InstallDirScan::Incomplete(reason) => {
            tracing::warn!(
                install_dir = %install_dir.display(),
                reason = %reason,
                "aborting update replacement: install directory scan incomplete"
            );
            Err(UpdateError::UnsafePath(format!(
                "{INSTALL_DIR_SCAN_INCOMPLETE_ERR_PREFIX} {reason}"
            )))
        }
    }
}

fn is_install_dir_blocked_error(err: &UpdateError) -> Option<BlockReason> {
    match err {
        UpdateError::UnsafePath(detail) if detail.starts_with(INSTALL_DIR_DOCS_ERR_PREFIX) => {
            Some(BlockReason::InstallDirContainsDocs)
        }
        UpdateError::UnsafePath(detail)
            if detail.starts_with(INSTALL_DIR_SCAN_INCOMPLETE_ERR_PREFIX) =>
        {
            Some(BlockReason::InstallDirScanIncomplete)
        }
        _ => None,
    }
}

fn blocked_install_dir_message(lang: Lang) -> &'static str {
    match lang {
        Lang::En => {
            "This document is saved inside the Nosos installation folder and would be deleted by the update. Save a copy elsewhere before updating."
        }
        Lang::Ar => {
            "هذا المستند محفوظ داخل مجلد تثبيت نصوص وسيُحذف عند التحديث. احفظ نسخة منه في مجلد آخر قبل التحديث."
        }
    }
}

fn blocked_install_dir_docs_message(lang: Lang) -> &'static str {
    match lang {
        Lang::En => {
            "User documents were found inside the Nosos installation folder and would be deleted by the update. Move them to another folder before updating."
        }
        Lang::Ar => {
            "تم العثور على مستندات مستخدم داخل مجلد تثبيت نصوص وستُحذف عند التحديث. انقلها إلى مجلد آخر قبل التحديث."
        }
    }
}

fn blocked_install_dir_scan_incomplete_message(lang: Lang) -> &'static str {
    match lang {
        Lang::En => {
            "Could not verify that the Nosos installation folder is free of user documents. Check the folder and move any documents elsewhere before updating."
        }
        Lang::Ar => {
            "تعذّر التحقق من خلو مجلد تثبيت نصوص من مستندات المستخدم. افحص المجلد وانقل أي مستندات إلى مجلد آخر قبل التحديث."
        }
    }
}

/// Pure UI projection applied to `UpdateBanner` on `ViewerWindow` / `EditorWindow`.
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

/// Normalizes `path` for containment checks by making it absolute,
/// canonicalizing the deepest existing ancestor (resolving symlinks and
/// Windows short names), and resolving any remaining `.` / `..` segments.
fn normalize_path_for_containment(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut tail: Vec<Component<'_>> = Vec::new();
    let mut cur = abs.as_path();
    let mut base = loop {
        if let Ok(canon) = fs::canonicalize(cur) {
            break canon;
        }
        let Some(parent) = cur.parent() else {
            tail.clear();
            tail.extend(abs.components());
            tail.reverse();
            break PathBuf::new();
        };
        if parent == cur {
            tail.clear();
            tail.extend(abs.components());
            tail.reverse();
            break PathBuf::new();
        }
        if let Some(comp) = cur.components().next_back() {
            tail.push(comp);
        }
        cur = parent;
    };
    for comp in tail.into_iter().rev() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(base.components().next_back(), Some(Component::Normal(_))) {
                    base.pop();
                }
            }
            other => {
                base.push(other.as_os_str());
                if let Ok(canon) = fs::canonicalize(&base) {
                    base = canon;
                }
            }
        }
    }
    base
}

/// Lexically resolves `path` to an absolute path by collapsing `.` and `..`
/// segments without following symlinks.
fn normalize_lexical(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn path_starts_with_dir(candidate: &Path, dir: &Path) -> bool {
    #[cfg(windows)]
    {
        fn comparable_windows_path(p: &Path) -> String {
            let s = p.to_string_lossy();
            let stripped = if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
                format!(r"\\{unc}")
            } else if let Some(rest) = s.strip_prefix(r"\\?\") {
                rest.to_owned()
            } else {
                s.into_owned()
            };
            stripped.replace('/', "\\").to_lowercase()
        }
        let path_s = comparable_windows_path(candidate);
        let dir_s = comparable_windows_path(dir);
        let dir_trimmed = dir_s.trim_end_matches('\\');
        if dir_trimmed.is_empty() {
            return false;
        }
        if path_s == dir_trimmed {
            return true;
        }
        path_s
            .strip_prefix(dir_trimmed)
            .is_some_and(|rest| rest.starts_with('\\'))
    }
    #[cfg(not(windows))]
    {
        candidate.starts_with(dir)
    }
}

/// Returns whether `path` equals or resides inside `dir`, checking BOTH:
/// 1. the lexical path and canonicalized parent/ancestor directories (so a
///    symlink located inside `dir` pointing outside `dir` is still detected),
///    and
/// 2. the canonicalized target when it exists (so an outside symlink pointing
///    into `dir`, non-existent descendants, relative paths, `..` segments, and
///    Windows case/prefix differences are handled safely).
pub fn is_path_inside_dir(path: &Path, dir: &Path) -> bool {
    if path.as_os_str().is_empty() || dir.as_os_str().is_empty() {
        return false;
    }
    let norm_dir = normalize_path_for_containment(dir);
    let lex_dir = normalize_lexical(dir);

    // 1. Lexical containment (never follows symlinks).
    let lex_path = normalize_lexical(path);
    if path_starts_with_dir(&lex_path, &lex_dir) || path_starts_with_dir(&lex_path, &norm_dir) {
        return true;
    }

    // 2. Parent directory containment without following a final-component
    //    symlink (catches file symlinks located inside `dir` pointing outside).
    if let Some(parent) = lex_path.parent() {
        if !parent.as_os_str().is_empty() {
            let norm_parent = normalize_path_for_containment(parent);
            if path_starts_with_dir(&norm_parent, &norm_dir) {
                return true;
            }
        }
    }

    // Also check canonicalized existing ancestors of `lex_path` (handles
    // directory symlinks inside `dir` even when `dir` is reached via an alias
    // such as `/var` vs `/private/var` or Windows short names).
    for ancestor in lex_path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        if let Ok(canon) = fs::canonicalize(ancestor) {
            if path_starts_with_dir(&canon, &norm_dir) {
                return true;
            }
        }
    }

    // 3. Target containment (follows symlinks when the target exists, catching
    //    outside symlinks pointing into `dir`).
    let norm_target = normalize_path_for_containment(path);
    path_starts_with_dir(&norm_target, &norm_dir)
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
        if default_install.is_some_and(|dir| is_path_inside_dir(exe_dir, dir))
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
            if !dirs.iter().any(|d| is_path_inside_dir(root, d)) {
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
        .any(|dir| is_path_inside_dir(path, dir))
}

/// Returns whether `exe` resides inside `install_dir` (case-insensitive on Windows).
pub fn is_installed_executable(exe: &Path, install_dir: &Path) -> bool {
    is_path_inside_dir(exe, install_dir)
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
/// scheduling, dirty-document handoff guards, and bilingual banner formatting.
#[derive(Debug)]
pub struct UpdateModel {
    config: UpdateConfig,
    recheck: Recheck,
    status: StatusState,
    staged: Option<StagedUpdate>,
    in_flight: Option<CheckKind>,
    check_generation: u64,
    downloading: bool,
    installing: bool,
    dismissed: bool,
    dismissed_version: Option<String>,
    blocked_reason: Option<BlockReason>,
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
            staged: None,
            in_flight: None,
            check_generation: 0,
            downloading: false,
            installing: false,
            dismissed: false,
            dismissed_version: None,
            blocked_reason: None,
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

    /// Returns whether the banner is blocked on unsaved edits with a staged update ready.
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
        if self.dismissed || self.status == StatusState::Idle {
            return BannerView::hidden();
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
        let message = if self.status == StatusState::Blocked {
            match self.blocked_reason {
                Some(BlockReason::InstallDir) => blocked_install_dir_message(self.lang).to_owned(),
                Some(BlockReason::InstallDirContainsDocs) => {
                    blocked_install_dir_docs_message(self.lang).to_owned()
                }
                Some(BlockReason::InstallDirScanIncomplete) => {
                    blocked_install_dir_scan_incomplete_message(self.lang).to_owned()
                }
                Some(BlockReason::Dirty) | None => {
                    self.config.format_status(&self.status, self.lang)
                }
            }
        } else {
            self.config.format_status(&self.status, self.lang)
        };
        BannerView {
            phase: status_to_phase(&self.status),
            message,
            version,
            busy,
        }
    }

    /// Returns whether `path` resides inside either Nosos's managed
    /// installation directory or this model's configured `install_dir`.
    pub fn is_path_in_install_dir(&self, path: &Path) -> bool {
        is_inside_managed_install_dir(path) || is_path_inside_dir(path, &self.config.install_dir)
    }

    /// Handles an explicit user request to check for updates (e.g. command palette).
    ///
    /// Never auto-installs a staged update and never starts a check while
    /// installation handoff is in progress.
    pub fn request_manual_check(&mut self, now: Duration) -> ManualCheckAction {
        if self.is_installing() {
            tracing::debug!(
                "ignoring manual update check while installation handoff is in progress"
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
                self.blocked_reason = None;
                self.last_error = None;
                self.status = StatusState::Available(staged.version.clone());
                return ManualCheckAction::RestoredAvailable;
            }
        }
        self.dismissed = false;
        self.dismissed_version = None;
        self.blocked_reason = None;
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
        if self.is_installing() {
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
        if self.is_installing() {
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
        if self.is_installing() {
            tracing::debug!("discarding late check completion while installation is in progress");
            return;
        }
        self.blocked_reason = None;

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

    /// Attempts to begin install handoff for the staged update, refusing safely
    /// if the active document has unsaved edits.
    pub fn begin_handoff(&mut self, dirty: bool) -> HandoffDecision {
        self.begin_handoff_for_path(dirty, None)
    }

    /// Attempts to begin install handoff for the staged update, refusing safely
    /// if the active document resides inside the managed installation directory,
    /// if pre-existing user documents exist inside the installation directory
    /// (or the scan cannot complete exhaustively), or if there are unsaved edits.
    pub fn begin_handoff_for_path(
        &mut self,
        dirty: bool,
        document_path: Option<&Path>,
    ) -> HandoffDecision {
        if self.in_flight.is_some() || self.is_installing() {
            return HandoffDecision::Busy;
        }
        let Some(staged) = self.staged.clone() else {
            return HandoffDecision::NoStagedUpdate;
        };
        if document_path.is_some_and(|path| self.is_path_in_install_dir(path)) {
            self.dismissed = false;
            self.last_error = None;
            self.blocked_reason = Some(BlockReason::InstallDir);
            self.status = StatusState::Blocked;
            return HandoffDecision::BlockedInstallDir;
        }
        match scan_install_dir_for_user_docs(&self.config.install_dir) {
            InstallDirScan::Clean => {}
            InstallDirScan::ContainsDocs(docs) => {
                self.dismissed = false;
                self.last_error = None;
                self.blocked_reason = Some(BlockReason::InstallDirContainsDocs);
                self.status = StatusState::Blocked;
                return HandoffDecision::BlockedInstallDirDocs(docs);
            }
            InstallDirScan::Incomplete(reason) => {
                self.dismissed = false;
                self.last_error = None;
                self.blocked_reason = Some(BlockReason::InstallDirScanIncomplete);
                self.status = StatusState::Blocked;
                return HandoffDecision::BlockedInstallDirScanIncomplete(reason);
            }
        }
        if dirty {
            self.dismissed = false;
            self.last_error = None;
            self.blocked_reason = Some(BlockReason::Dirty);
            self.status = StatusState::Blocked;
            return HandoffDecision::BlockedDirty;
        }
        self.installing = true;
        self.dismissed = false;
        self.blocked_reason = None;
        self.last_error = None;
        self.status = StatusState::Closing;
        HandoffDecision::Proceed(staged)
    }

    /// Aborts an in-progress exit if final pre-exit revalidation detects unsaved
    /// changes or active IME composition, restoring editing safely.
    pub fn handoff_aborted_dirty(&mut self) {
        self.installing = false;
        self.dismissed = false;
        self.blocked_reason = Some(BlockReason::Dirty);
        self.last_error = None;
        self.status = StatusState::Blocked;
    }

    /// Aborts an in-progress exit if final pre-exit revalidation detects that
    /// the open document resides inside the managed installation directory.
    pub fn handoff_aborted_install_dir(&mut self) {
        self.installing = false;
        self.dismissed = false;
        self.blocked_reason = Some(BlockReason::InstallDir);
        self.last_error = None;
        self.status = StatusState::Blocked;
    }

    /// Records a handoff failure without losing user state so the user can retry.
    /// Pre-replacement install-dir protection errors map cleanly back to
    /// [`StatusState::Blocked`] with a localized explanation.
    pub fn handoff_failed(&mut self, error: UpdateError) {
        self.installing = false;
        self.dismissed = false;
        if let Some(reason) = is_install_dir_blocked_error(&error) {
            self.blocked_reason = Some(reason);
            self.last_error = None;
            self.status = StatusState::Blocked;
            return;
        }
        self.blocked_reason = None;
        match error {
            UpdateError::LaunchFailed(_) => {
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
        self.blocked_reason = None;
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
    fn is_dirty(&self) -> bool;
    fn is_composing(&self) -> bool;
    fn flush_before_update(&self) -> bool;
    fn set_installing(&self, installing: bool);
    fn apply_update_banner(&self, view: &BannerView);
    fn on_check_updates_action(&self, f: impl FnMut() + 'static);
    fn on_retry_update_action(&self, f: impl FnMut() + 'static);
    fn on_install_update_action(&self, f: impl FnMut() + 'static);
    fn on_dismiss_update_action(&self, f: impl FnMut() + 'static);
}

impl UpdateHost for ViewerWindow {
    fn is_rtl(&self) -> bool {
        self.get_rtl()
    }
    fn is_dirty(&self) -> bool {
        false
    }
    fn is_composing(&self) -> bool {
        false
    }
    fn flush_before_update(&self) -> bool {
        true
    }
    fn set_installing(&self, installing: bool) {
        self.set_update_installing(installing);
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

impl UpdateHost for EditorWindow {
    fn is_rtl(&self) -> bool {
        self.get_ui_rtl()
    }
    fn is_dirty(&self) -> bool {
        self.get_state().dirty
    }
    fn is_composing(&self) -> bool {
        self.get_has_composition()
    }
    fn flush_before_update(&self) -> bool {
        self.invoke_flush_composition()
    }
    fn set_installing(&self, installing: bool) {
        self.set_update_installing(installing);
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

struct UpdateState {
    model: UpdateModel,
    active_asked: Option<Arc<AtomicBool>>,
    active_cancelled: Option<Arc<AtomicBool>>,
    shutdown: Arc<AtomicBool>,
    installing_flag: Arc<AtomicBool>,
    open_document_path: Arc<Mutex<Option<PathBuf>>>,
    backend: Arc<dyn UpdateBackend>,
}

impl UpdateState {
    fn sync_ui<W: UpdateHost>(&mut self, ui: &W) {
        self.model.set_lang(Lang::from_rtl(ui.is_rtl()));
        ui.set_installing(self.model.is_installing());
        ui.apply_update_banner(&self.model.banner_view());
    }
}

struct UpdateRuntime<W: UpdateHost> {
    window: slint::Weak<W>,
    state: Arc<Mutex<UpdateState>>,
    timer: RefCell<Option<slint::Timer>>,
}

impl<W: UpdateHost> UpdateRuntime<W> {
    fn shutdown(&self) {
        if let Ok(state) = self.state.lock() {
            state.shutdown.store(true, Ordering::SeqCst);
            if let Some(cancelled) = &state.active_cancelled {
                cancelled.store(true, Ordering::SeqCst);
            }
            log_update_event(
                state.model.config().log_file.as_deref(),
                "INFO",
                "shutdown",
                "cancelling any active update worker on shutdown",
            );
        }
        *self.timer.borrow_mut() = None;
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

    fn trigger_retry(&self) {
        let retry_install = {
            let Ok(state) = self.state.lock() else {
                return;
            };
            if state.model.is_installing() {
                log_update_event(
                    state.model.config().log_file.as_deref(),
                    "INFO",
                    "banner_retry_rejected",
                    "installation handoff in progress",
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

    fn trigger_install(&self) {
        let Some(ui) = self.window.upgrade() else {
            return;
        };
        // Avoid flushing composition or touching editor state if already busy/installing.
        {
            let Ok(state) = self.state.lock() else {
                return;
            };
            if state.model.is_installing() || state.model.in_flight().is_some() {
                return;
            }
        }
        let flushed = ui.flush_before_update();
        let dirty = !flushed || ui.is_dirty() || ui.is_composing();
        let lang = Lang::from_rtl(ui.is_rtl());
        let decision = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            state.model.set_lang(lang);
            let open_doc = state
                .open_document_path
                .lock()
                .ok()
                .and_then(|guard| guard.clone());
            let decision = state
                .model
                .begin_handoff_for_path(dirty, open_doc.as_deref());
            let log_file = state.model.config().log_file.clone();
            match &decision {
                HandoffDecision::BlockedInstallDir => {
                    log_update_event(
                        log_file.as_deref(),
                        "WARN",
                        "handoff_blocked_install_dir",
                        "active document resides inside managed installation directory",
                    );
                }
                HandoffDecision::BlockedInstallDirDocs(docs) => {
                    let sample: Vec<String> = docs
                        .iter()
                        .take(5)
                        .map(|p| p.display().to_string())
                        .collect();
                    log_update_event(
                        log_file.as_deref(),
                        "WARN",
                        "handoff_blocked_install_dir_docs",
                        &format!(
                            "found {} user document(s) inside installation directory: {}",
                            docs.len(),
                            sample.join(", ")
                        ),
                    );
                }
                HandoffDecision::BlockedInstallDirScanIncomplete(reason) => {
                    log_update_event(
                        log_file.as_deref(),
                        "WARN",
                        "handoff_blocked_install_dir_scan_incomplete",
                        reason,
                    );
                }
                HandoffDecision::BlockedDirty => {
                    log_update_event(
                        log_file.as_deref(),
                        "WARN",
                        "handoff_blocked_dirty",
                        "active document has unsaved edits or active composition",
                    );
                }
                HandoffDecision::Proceed(staged) => {
                    state.installing_flag.store(true, Ordering::SeqCst);
                    log_update_event(
                        log_file.as_deref(),
                        "INFO",
                        "handoff_started",
                        &format!("version={} editor_frozen=true", staged.version),
                    );
                }
                HandoffDecision::Busy | HandoffDecision::NoStagedUpdate => {}
            }
            state.sync_ui(&ui);
            decision
        };

        let HandoffDecision::Proceed(staged) = decision else {
            return;
        };

        let (config, shutdown, backend, weak_win, weak_state) = {
            let Ok(state) = self.state.lock() else {
                return;
            };
            (
                state.model.config().clone(),
                state.shutdown.clone(),
                state.backend.clone(),
                self.window.clone(),
                Arc::downgrade(&self.state),
            )
        };

        std::thread::spawn(move || {
            let _span = tracing::info_span!(
                "nosos_update_handoff",
                version = %staged.version,
                target = %staged.target
            )
            .entered();
            if shutdown.load(Ordering::SeqCst) {
                return;
            }
            let outcome = backend.handoff(&config, &staged, lang);
            let _ = weak_win.upgrade_in_event_loop(move |ui| match outcome {
                Ok(()) => {
                    // Defense-in-depth: revalidate on the UI thread right before exiting
                    // so documents inside the install dir, unsaved edits, or active
                    // composition can never be lost.
                    if let Some(state_arc) = weak_state.upgrade() {
                        if let Ok(mut state) = state_arc.lock() {
                            let in_install_dir = state
                                .open_document_path
                                .lock()
                                .ok()
                                .and_then(|guard| guard.clone())
                                .is_some_and(|path| state.model.is_path_in_install_dir(&path));
                            if in_install_dir {
                                state.installing_flag.store(false, Ordering::SeqCst);
                                state.model.handoff_aborted_install_dir();
                                let log_file = state.model.config().log_file.clone();
                                log_update_event(
                                    log_file.as_deref(),
                                    "WARN",
                                    "handoff_aborted_install_dir",
                                    "open document resides inside install directory before exit; aborting close and unfreezing",
                                );
                                state.sync_ui(&ui);
                                return;
                            }
                        }
                    }
                    if ui.is_dirty() || ui.is_composing() {
                        if let Some(state_arc) = weak_state.upgrade() {
                            if let Ok(mut state) = state_arc.lock() {
                                state.installing_flag.store(false, Ordering::SeqCst);
                                state.model.handoff_aborted_dirty();
                                let log_file = state.model.config().log_file.clone();
                                log_update_event(
                                    log_file.as_deref(),
                                    "WARN",
                                    "handoff_aborted_dirty",
                                    "document mutated or composing before exit; aborting close and unfreezing",
                                );
                                state.sync_ui(&ui);
                            }
                        } else {
                            ui.set_installing(false);
                        }
                        return;
                    }
                    if let Some(state_arc) = weak_state.upgrade() {
                        if let Ok(state) = state_arc.lock() {
                            let log_file = state.model.config().log_file.clone();
                            log_update_event(
                                log_file.as_deref(),
                                "INFO",
                                "handoff_succeeded",
                                &format!("version={} closing window cleanly", staged.version),
                            );
                            state.shutdown.store(true, Ordering::SeqCst);
                        }
                    }
                    let _ = ui.hide();
                    let _ = slint::quit_event_loop();
                }
                Err(err) => {
                    if let Some(state_arc) = weak_state.upgrade() {
                        if let Ok(mut state) = state_arc.lock() {
                            state.installing_flag.store(false, Ordering::SeqCst);
                            let log_file = state.model.config().log_file.clone();
                            let event = if is_install_dir_blocked_error(&err).is_some() {
                                "handoff_blocked_before_replacement"
                            } else {
                                "handoff_failed"
                            };
                            log_update_event(
                                log_file.as_deref(),
                                "WARN",
                                event,
                                &format!("version={} error={err}; unfreezing editor", staged.version),
                            );
                            state.model.handoff_failed(err);
                            state.sync_ui(&ui);
                        }
                    } else {
                        ui.set_installing(false);
                    }
                }
            });
        });
    }

    fn trigger_dismiss(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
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

#[cfg(windows)]
fn run_platform_handoff(
    updater: &Updater,
    staged: &StagedUpdate,
    lang: Lang,
) -> Result<(), UpdateError> {
    guard_install_dir_before_replacement(&updater.config().install_dir)?;
    let result = updater.handoff_windows_in_app(staged, lang)?;
    tracing::info!(
        version = %staged.version,
        ?result,
        "launched Windows maktab-setup in-app installer"
    );
    Ok(())
}

#[cfg(not(windows))]
fn run_platform_handoff(
    updater: &Updater,
    staged: &StagedUpdate,
    lang: Lang,
) -> Result<(), UpdateError> {
    guard_install_dir_before_replacement(&updater.config().install_dir)?;
    let installed_dir = updater.handoff_unix_archive(staged, Some(Path::new("nosos")))?;
    let exe = installed_dir.join("nosos");
    tracing::info!(
        version = %staged.version,
        exe = %exe.display(),
        "installed Unix update archive; launching updated executable"
    );
    std::process::Command::new(&exe)
        .arg(lang.setup_flag())
        .spawn()
        .map_err(|e| UpdateError::LaunchFailed(e.to_string()))?;
    Ok(())
}

/// Non-owning handle held by `EditorController` to keep language in sync and
/// cancel background update checks on window close.
pub(crate) struct UpdateHandle {
    install_dir: PathBuf,
    refresh_lang: Box<dyn Fn(bool)>,
    shutdown: Box<dyn Fn()>,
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
}

fn attach_host_with_backend<W: UpdateHost>(
    ui: &W,
    config: UpdateConfig,
    installed: bool,
    installing_flag: Arc<AtomicBool>,
    open_document_path: Arc<Mutex<Option<PathBuf>>>,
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
            installing_flag,
            open_document_path,
            backend,
        })),
        timer: RefCell::new(None),
    });

    if installed {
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
    open_document_path: Arc<Mutex<Option<PathBuf>>>,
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
        open_document_path,
        Arc::new(ProductionUpdateBackend),
    ))
}

type OpenDocSlot = Arc<Mutex<Option<PathBuf>>>;

thread_local! {
    static VIEWER_DOC_PATHS: RefCell<Vec<(usize, OpenDocSlot)>> =
        const { RefCell::new(Vec::new()) };
}

fn viewer_window_key(ui: &ViewerWindow) -> usize {
    std::ptr::from_ref(ui.window()) as usize
}

fn register_viewer_doc_path(ui: &ViewerWindow, slot: OpenDocSlot) {
    let key = viewer_window_key(ui);
    VIEWER_DOC_PATHS.with(|table| {
        let mut entries = table.borrow_mut();
        entries.retain(|(k, _)| *k != key);
        entries.push((key, slot));
    });
}

fn unregister_viewer_doc_path(key: usize, slot: &OpenDocSlot) {
    VIEWER_DOC_PATHS.with(|table| {
        table
            .borrow_mut()
            .retain(|(k, s)| *k != key || !Arc::ptr_eq(s, slot));
    });
}

/// Updates the open document path tracked by an attached [`ViewerWindow`]
/// updater runtime (for example, when a document is opened from the welcome
/// state).
pub fn set_viewer_document_path(ui: &ViewerWindow, document_path: Option<PathBuf>) {
    let key = viewer_window_key(ui);
    let slot = VIEWER_DOC_PATHS.with(|table| {
        table
            .borrow()
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, s)| s.clone())
    });
    if let Some(slot) = slot {
        if let Ok(mut guard) = slot.lock() {
            *guard = document_path;
        }
    }
}

struct ViewerDocPathGuard {
    key: usize,
    slot: Arc<Mutex<Option<PathBuf>>>,
}

impl Drop for ViewerDocPathGuard {
    fn drop(&mut self) {
        unregister_viewer_doc_path(self.key, &self.slot);
    }
}

fn install_viewer_close_guard(
    ui: &ViewerWindow,
    installing_flag: Arc<AtomicBool>,
    open_document_path: Arc<Mutex<Option<PathBuf>>>,
    handle: UpdateHandle,
) {
    let weak = ui.as_weak();
    let key = viewer_window_key(ui);
    register_viewer_doc_path(ui, open_document_path.clone());
    let doc_guard = ViewerDocPathGuard {
        key,
        slot: open_document_path,
    };
    ui.window().on_close_requested(move || {
        if installing_flag.load(Ordering::SeqCst)
            || weak.upgrade().is_some_and(|ui| ui.get_update_installing())
        {
            tracing::debug!("blocked viewer close while update installation is in progress");
            return CloseRequestResponse::KeepWindowShown;
        }
        unregister_viewer_doc_path(doc_guard.key, &doc_guard.slot);
        handle.shutdown();
        CloseRequestResponse::HideWindow
    });
}

/// Attaches the signed in-app updater to a [`ViewerWindow`].
pub(crate) fn attach_viewer(ui: &ViewerWindow, document_path: Option<PathBuf>) {
    let installing_flag = Arc::new(AtomicBool::new(false));
    let open_document_path = Arc::new(Mutex::new(document_path));
    if let Some(handle) = attach_host(ui, installing_flag.clone(), open_document_path.clone()) {
        install_viewer_close_guard(ui, installing_flag, open_document_path, handle);
    }
}

/// Attaches a custom [`UpdateBackend`] to a [`ViewerWindow`] for integration testing.
pub fn attach_viewer_with_backend(
    ui: &ViewerWindow,
    config: UpdateConfig,
    installed: bool,
    document_path: Option<PathBuf>,
    backend: Arc<dyn UpdateBackend>,
) {
    let installing_flag = Arc::new(AtomicBool::new(false));
    let open_document_path = Arc::new(Mutex::new(document_path));
    let handle = attach_host_with_backend(
        ui,
        config,
        installed,
        installing_flag.clone(),
        open_document_path.clone(),
        backend,
    );
    install_viewer_close_guard(ui, installing_flag, open_document_path, handle);
}

/// Attaches the signed in-app updater to an [`EditorWindow`] and returns a
/// handle for language refresh and clean shutdown on window close.
pub(crate) fn attach_editor(
    ui: &EditorWindow,
    installing_flag: Arc<AtomicBool>,
    open_document_path: Arc<Mutex<Option<PathBuf>>>,
) -> Option<UpdateHandle> {
    attach_host(ui, installing_flag, open_document_path)
}

/// Attaches a custom [`UpdateBackend`] to an [`EditorWindow`] for integration testing.
pub(crate) fn attach_editor_with_backend(
    ui: &EditorWindow,
    config: UpdateConfig,
    installed: bool,
    installing_flag: Arc<AtomicBool>,
    open_document_path: Arc<Mutex<Option<PathBuf>>>,
    backend: Arc<dyn UpdateBackend>,
) -> UpdateHandle {
    attach_host_with_backend(
        ui,
        config,
        installed,
        installing_flag,
        open_document_path,
        backend,
    )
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
    fn available_handoff_is_blocked_when_dirty_and_proceeds_when_clean() {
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

        // Dirty document MUST refuse handoff safely.
        assert_eq!(model.begin_handoff(true), HandoffDecision::BlockedDirty);
        assert!(model.is_blocked_with_staged());
        let blocked = model.banner_view();
        assert_eq!(blocked.phase, UpdatePhase::Blocked);
        assert_eq!(blocked.message, "Finish saving before updating.");
        assert!(!blocked.busy);

        // Arabic localization of blocked notice.
        model.set_lang(Lang::Ar);
        assert_eq!(model.banner_view().message, "أكمل الحفظ قبل التحديث.");

        // Once saved (clean), handoff proceeds with the staged update.
        assert_eq!(model.begin_handoff(false), HandoffDecision::Proceed(staged));
        let closing = model.banner_view();
        assert_eq!(closing.phase, UpdatePhase::Closing);
        assert!(closing.busy);

        // If handoff fails, banner surfaces RelaunchFailed without losing staged update.
        model.handoff_failed(UpdateError::LaunchFailed("spawn failed".into()));
        assert_eq!(model.banner_view().phase, UpdatePhase::RelaunchFailed);
        assert!(!model.banner_view().busy);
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
        assert_eq!(model.begin_handoff(true), HandoffDecision::BlockedDirty);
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
        assert_eq!(model.begin_handoff(false), HandoffDecision::Proceed(staged));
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

        // Pre-exit dirty revalidation aborts exit and unfreezes cleanly.
        model.handoff_aborted_dirty();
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
    fn handoff_blocks_when_open_document_resides_inside_install_dir() {
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        let staged = sample_staged("0.2.0");
        model.finish_check(Duration::from_secs(6), 0, Ok(Some(staged.clone())));

        let inside_doc = model.config().install_dir.join("notes.docx");
        let outside_doc = PathBuf::from("/tmp/user-documents/notes.docx");

        // Even when clean (`dirty = false`), a document inside install_dir MUST block handoff.
        assert_eq!(
            model.begin_handoff_for_path(false, Some(&inside_doc)),
            HandoffDecision::BlockedInstallDir
        );
        assert!(model.is_blocked_with_staged());
        let en = model.banner_view();
        assert_eq!(en.phase, UpdatePhase::Blocked);
        assert!(!en.busy);
        assert!(
            en.message.contains("installation folder")
                && en.message.contains("Save a copy elsewhere"),
            "unexpected EN blocked message: {}",
            en.message
        );

        model.set_lang(Lang::Ar);
        let ar = model.banner_view();
        assert_eq!(ar.phase, UpdatePhase::Blocked);
        assert!(
            ar.message.contains("مجلد تثبيت نصوص") && ar.message.contains("مجلد آخر"),
            "unexpected AR blocked message: {}",
            ar.message
        );

        // Once saved elsewhere (outside install_dir) and clean, handoff proceeds.
        assert_eq!(
            model.begin_handoff_for_path(false, Some(&outside_doc)),
            HandoffDecision::Proceed(staged)
        );
        assert!(model.is_installing());

        // Pre-exit install-dir abort unfreezes and restores the install-dir blocked notice.
        model.handoff_aborted_install_dir();
        assert!(!model.is_installing());
        assert_eq!(model.banner_view().phase, UpdatePhase::Blocked);
        assert!(model.banner_view().message.contains("مجلد تثبيت نصوص"));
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

    #[test]
    fn scan_install_dir_detects_nested_user_docs_and_ignores_install_metadata() {
        let root =
            std::env::temp_dir().join(format!("nosos-scan-docs-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let install = root.join("install");

        // Nonexistent install dir scans cleanly.
        assert_eq!(
            scan_install_dir_for_user_docs(&install),
            InstallDirScan::Clean
        );

        // Expected binaries and installer metadata files scan cleanly.
        fs::create_dir_all(install.join("bin")).unwrap();
        fs::write(install.join("nosos.exe"), b"bin").unwrap();
        fs::write(install.join("uninstall.exe"), b"uninst").unwrap();
        fs::write(
            install.join(maktab_kit::update::INSTALL_MARKER),
            b"app=Nosos\n",
        )
        .unwrap();
        fs::write(install.join(".nosos-version"), b"0.1.6\n").unwrap();
        fs::write(install.join(".maktab-kit-managed"), b"1\n").unwrap();
        assert_eq!(
            scan_install_dir_for_user_docs(&install),
            InstallDirScan::Clean
        );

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

        match scan_install_dir_for_user_docs(&install) {
            InstallDirScan::ContainsDocs(found) => {
                assert_eq!(found.len(), 4);
                assert!(found.contains(&doc1));
                assert!(found.contains(&doc2));
                assert!(found.contains(&doc3));
                assert!(found.contains(&doc4));
            }
            other => panic!("expected ContainsDocs, got {other:?}"),
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_install_dir_fails_closed_on_depth_entry_and_error_limits() {
        let root =
            std::env::temp_dir().join(format!("nosos-scan-limits-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        // 1. Non-directory install path fails closed with Incomplete (never Clean).
        let not_a_dir = root.join("file-instead-of-dir");
        fs::write(&not_a_dir, b"not a directory").unwrap();
        assert!(matches!(
            scan_install_dir_for_user_docs(&not_a_dir),
            InstallDirScan::Incomplete(_)
        ));

        // 2. Depth limit exceeded fails closed with Incomplete (never Clean).
        let deep_root = root.join("deep-install");
        let mut cursor = deep_root.clone();
        for level in 0..5 {
            cursor = cursor.join(format!("lvl{level}"));
        }
        fs::create_dir_all(&cursor).unwrap();
        assert!(matches!(
            scan_install_dir_for_user_docs_with_limits(&deep_root, 2, 100),
            InstallDirScan::Incomplete(ref msg) if msg.contains("depth")
        ));
        // Default depth limit (32) fails closed when tree exceeds MAX_INSTALL_DIR_SCAN_DEPTH.
        let very_deep_root = root.join("very-deep-install");
        let mut deep_cur = very_deep_root.clone();
        for level in 0..=(MAX_INSTALL_DIR_SCAN_DEPTH + 1) {
            deep_cur = deep_cur.join(format!("d{level}"));
        }
        fs::create_dir_all(&deep_cur).unwrap();
        assert!(matches!(
            scan_install_dir_for_user_docs(&very_deep_root),
            InstallDirScan::Incomplete(_)
        ));

        // 3. Entry limit exceeded fails closed with Incomplete (never Clean).
        let many_root = root.join("many-install");
        fs::create_dir_all(&many_root).unwrap();
        for idx in 0..6 {
            fs::write(many_root.join(format!("asset-{idx}.bin")), b"0").unwrap();
        }
        assert!(matches!(
            scan_install_dir_for_user_docs_with_limits(&many_root, 8, 3),
            InstallDirScan::Incomplete(ref msg) if msg.contains("entries")
        ));

        // 4. On Unix, an unreadable subdirectory also fails closed with Incomplete.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked_root = root.join("locked-install");
            let locked_sub = locked_root.join("unreadable");
            fs::create_dir_all(&locked_sub).unwrap();
            fs::set_permissions(&locked_sub, fs::Permissions::from_mode(0o000)).unwrap();
            let scan = scan_install_dir_for_user_docs(&locked_root);
            let _ = fs::set_permissions(&locked_sub, fs::Permissions::from_mode(0o700));
            // Root user can bypass 0o000; only assert Incomplete when read_dir actually fails.
            if fs::read_dir(&locked_sub).is_ok() {
                assert!(matches!(
                    scan,
                    InstallDirScan::Incomplete(_) | InstallDirScan::Clean
                ));
            } else {
                assert!(matches!(scan, InstallDirScan::Incomplete(_)));
            }
        }

        // 5. UpdateModel fails closed to Blocked with bilingual message when install_dir is not scannable.
        let mut cfg = test_config();
        cfg.install_dir = not_a_dir.clone();
        let mut model = UpdateModel::new(cfg, true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        model.finish_check(Duration::from_secs(6), 0, Ok(Some(sample_staged("0.2.0"))));
        let outside_doc = root.join("outside.docx");
        assert!(matches!(
            model.begin_handoff_for_path(false, Some(&outside_doc)),
            HandoffDecision::BlockedInstallDirScanIncomplete(_)
        ));
        assert_eq!(model.banner_view().phase, UpdatePhase::Blocked);
        assert!(model.banner_view().message.contains("Could not verify"));
        model.set_lang(Lang::Ar);
        assert!(model.banner_view().message.contains("تعذّر التحقق"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn pre_existing_install_dir_docs_block_handoff_and_production_guard_aborts_before_replacement()
    {
        let root =
            std::env::temp_dir().join(format!("nosos-preexisting-doc-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let install = root.join("install");
        let outside_doc = root.join("documents").join("outside.docx");
        fs::create_dir_all(install.join("nested")).unwrap();
        fs::create_dir_all(outside_doc.parent().unwrap()).unwrap();
        let nested_doc = install.join("nested").join("letter.rtf");
        fs::write(&nested_doc, b"{\\rtf1 hello}").unwrap();

        let mut cfg = test_config();
        cfg.install_dir = install.clone();
        cfg.staging_dir = root.join("staging");

        // 1. UpdateModel blocks handoff even though active document is outside install_dir.
        let mut model = UpdateModel::new(cfg.clone(), true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        let staged = sample_staged("0.2.0");
        model.finish_check(Duration::from_secs(6), 0, Ok(Some(staged.clone())));

        assert_eq!(
            model.begin_handoff_for_path(false, Some(&outside_doc)),
            HandoffDecision::BlockedInstallDirDocs(vec![nested_doc.clone()])
        );
        assert!(model.is_blocked_with_staged());
        assert_eq!(model.banner_view().phase, UpdatePhase::Blocked);
        assert!(model
            .banner_view()
            .message
            .contains("User documents were found"));
        model.set_lang(Lang::Ar);
        assert!(model
            .banner_view()
            .message
            .contains("تم العثور على مستندات مستخدم"));

        // 2. ProductionUpdateBackend::handoff aborts at the pre-replacement boundary BEFORE
        // touching the staged installer (which doesn't even exist on disk here).
        let backend = ProductionUpdateBackend;
        let err = backend
            .handoff(&cfg, &staged, Lang::En)
            .expect_err("production handoff must abort before replacement when user docs exist");
        assert!(
            is_install_dir_blocked_error(&err) == Some(BlockReason::InstallDirContainsDocs),
            "expected pre-replacement install-dir blocked error, got: {err:?}"
        );

        // 3. Mapping that error back through UpdateModel::handoff_failed restores Blocked & unfreezes.
        fs::remove_file(&nested_doc).unwrap();
        assert_eq!(
            model.begin_handoff_for_path(false, Some(&outside_doc)),
            HandoffDecision::Proceed(staged.clone())
        );
        assert!(model.is_installing());
        model.handoff_failed(err);
        assert!(!model.is_installing());
        assert_eq!(model.banner_view().phase, UpdatePhase::Blocked);
        assert!(model
            .banner_view()
            .message
            .contains("تم العثور على مستندات مستخدم"));
        model.set_lang(Lang::En);
        assert!(model
            .banner_view()
            .message
            .contains("User documents were found"));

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
        let outside = root.join("outside");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let outside_file = outside.join("real.docx");
        let inside_file = install.join("inside.docx");
        fs::write(&outside_file, b"outside").unwrap();
        fs::write(&inside_file, b"inside").unwrap();

        // Non-symlink baseline checks.
        assert!(!is_path_inside_dir(&outside_file, &install));
        assert!(is_path_inside_dir(&inside_file, &install));

        // Helper for creating file and directory symlinks cross-platform.
        #[cfg(unix)]
        let make_file_link = |src: &Path, dst: &Path| std::os::unix::fs::symlink(src, dst);
        #[cfg(windows)]
        let make_file_link = |src: &Path, dst: &Path| std::os::windows::fs::symlink_file(src, dst);

        #[cfg(unix)]
        let make_dir_link = |src: &Path, dst: &Path| std::os::unix::fs::symlink(src, dst);
        #[cfg(windows)]
        let make_dir_link = |src: &Path, dst: &Path| std::os::windows::fs::symlink_dir(src, dst);

        let is_privilege_error = |err: &std::io::Error| -> bool {
            #[cfg(windows)]
            {
                err.kind() == std::io::ErrorKind::PermissionDenied
                    || err.raw_os_error() == Some(1314)
            }
            #[cfg(not(windows))]
            {
                let _ = err;
                false
            }
        };

        // 1. File symlink INSIDE install_dir pointing to OUTSIDE file MUST return true!
        let inside_link_to_outside = install.join("link-to-outside.docx");
        match make_file_link(&outside_file, &inside_link_to_outside) {
            Ok(()) => {
                assert!(
                    is_path_inside_dir(&inside_link_to_outside, &install),
                    "file symlink located inside install_dir pointing outside must be rejected"
                );
                // Also test with a `..` segment resolving to the symlink inside install_dir.
                let via_parent = install.join("sub").join("..").join("link-to-outside.docx");
                assert!(is_path_inside_dir(&via_parent, &install));

                // 2. File symlink OUTSIDE install_dir pointing to INSIDE file MUST return true!
                let outside_link_to_inside = outside.join("link-to-inside.docx");
                make_file_link(&inside_file, &outside_link_to_inside).expect(
                    "symlink creation should succeed once file symlink privilege is available",
                );
                assert!(
                    is_path_inside_dir(&outside_link_to_inside, &install),
                    "outside symlink pointing inside install_dir must be rejected"
                );

                // 3. Directory symlink INSIDE install_dir pointing OUTSIDE: paths beneath it
                // MUST return true!
                let inside_dir_link = install.join("linked-outside-dir");
                make_dir_link(&outside, &inside_dir_link)
                    .expect("dir symlink creation should succeed");
                assert!(
                    is_path_inside_dir(&inside_dir_link.join("real.docx"), &install),
                    "path through directory symlink inside install_dir must be rejected"
                );
                assert!(
                    is_path_inside_dir(&inside_dir_link.join("new.docx"), &install),
                    "nonexistent path through directory symlink inside install_dir must be rejected"
                );
            }
            Err(err) if is_privilege_error(&err) => {
                // On Windows without Developer Mode / SeCreateSymbolicLinkPrivilege,
                // verify lexical + parent-directory containment directly without failing on OS privilege.
                let nested_parent_path = install.join("sub").join("..").join("virtual-link.docx");
                assert!(is_path_inside_dir(&nested_parent_path, &install));
            }
            Err(err) => {
                panic!("unexpected error creating symlink for containment test: {err}");
            }
        }

        let _ = fs::remove_dir_all(&root);
    }
}

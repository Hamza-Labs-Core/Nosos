// SPDX-License-Identifier: MPL-2.0
//! Local diagnostic log. Record the static Rust call site only. Even the
//! formatted message of an event could contain document text or a path.
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};
use tracing::{
    span::{Attributes, Id, Record},
    Event, Metadata, Subscriber,
};

struct Log(PathBuf);

impl Subscriber for Log {
    fn enabled(&self, m: &Metadata<'_>) -> bool {
        m.is_event()
            && m.module_path()
                .is_some_and(|module| module.starts_with("nosos_"))
            && *m.level() != tracing::Level::TRACE
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let metadata = event.metadata();
        if !self.enabled(metadata) {
            return;
        }
        let Ok(mut file) = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&self.0)
        else {
            return;
        };
        if file.try_lock().is_err() {
            return;
        }
        if file.metadata().is_ok_and(|m| m.len() >= 1024 * 1024) && file.set_len(0).is_err() {
            return;
        }
        let seconds = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let _ = writeln!(
            file,
            "{seconds} {} {}:{}",
            metadata.level(),
            metadata.module_path().unwrap_or_default(),
            metadata.line().unwrap_or_default()
        );
    }
}

/// Keep the bounded log beside Nosos preferences, never in the shared folder.
pub fn start_logging(folder: &Path) {
    if fs::create_dir_all(folder).is_ok() {
        let _ = tracing::subscriber::set_global_default(Log(folder.join("nosos.log")));
    }
}

#[test]
fn log_excludes_event_text_values_and_paths() {
    let path = std::env::temp_dir().join(format!("nosos-log-{}.txt", std::process::id()));
    let _ = fs::remove_file(&path);
    tracing::subscriber::with_default(Log(path.clone()), || {
        tracing::warn!(author = "محرر", ?path, "unpublished title");
    });
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("nosos_slint::logging"));
    assert!(
        !text.contains("محرر") && !text.contains("unpublished") && !text.contains("nosos-log-")
    );
    fs::remove_file(path).unwrap();
}

// SPDX-License-Identifier: MPL-2.0
//! Native v1 exchanges after the launcher has authenticated its parent.
pub mod parent;
mod wire;

use crate::write::replace_file;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    process::ExitCode,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
pub use wire::{Action, Mode, Outcome, Request};

/// Handle one private exchange. The standalone host has no active account,
/// regional grant or OS bookmark authority. A valid request still receives a
/// correlated rejection. Selection returns no metadata.
pub fn run(mode: Mode, state: &Path, input: impl Read, output: impl Write) -> ExitCode {
    let result = exchange(mode, state, input, output);
    let accepted = matches!(result, Some(Outcome::Accepted(_)));
    let mode = match mode {
        Mode::Select => "hub.select",
        Mode::Request => "hub.request",
        Mode::Recent => "hub.recent",
    };
    if result.is_some() {
        tracing::info!(mode, accepted, "Hub reply");
        ExitCode::SUCCESS
    } else {
        tracing::warn!(mode, accepted, "Hub unavailable");
        ExitCode::FAILURE
    }
}

fn exchange(mode: Mode, state: &Path, input: impl Read, output: impl Write) -> Option<Outcome> {
    if matches!(mode, Mode::Select) {
        return None;
    }
    let request = Request::read(mode, input)?;
    reserve(state, &request)?;
    let outcome = Outcome::Rejected;
    request.write_reply(output, &outcome).ok()?;
    Some(outcome)
}

const CAPACITY: usize = 4096;
const RECORD: usize = 36 + 8;

// The lock has a stable name across atomic replacements. Never evict a live
// ID, reset an unreadable ledger, or return a reply before persistence.
fn reserve(state: &Path, request: &Request) -> Option<()> {
    let folder = state.join("hub");
    fs::create_dir_all(&folder).ok()?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("replay.lock"))
        .ok()?;
    lock.try_lock().ok()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    if request.expires <= now || request.expires - now > 60 {
        return None;
    }
    let path = folder.join("replay.v1");
    let mut previous = Vec::new();
    match File::open(&path) {
        Ok(file) => {
            file.take((CAPACITY * RECORD + 1) as u64)
                .read_to_end(&mut previous)
                .ok()?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    let (records, tail) = previous.as_chunks::<RECORD>();
    if !tail.is_empty() {
        return None;
    }
    let mut next = Vec::new();
    for record in records {
        let (id, expiry) = record.split_at(36);
        let expires = u64::from_be_bytes(expiry.try_into().ok()?);
        if !wire::uuid(std::str::from_utf8(id).ok()?) || expires == 0 {
            return None;
        }
        if expires > now {
            if id == request.id().as_bytes() {
                return None;
            }
            next.extend_from_slice(record);
        }
    }
    if next.len() >= CAPACITY * RECORD {
        return None;
    }
    next.extend_from_slice(request.id().as_bytes());
    next.extend_from_slice(&request.expires.to_be_bytes());
    replace_file(&next, &path, Duration::ZERO).ok()?;
    Some(())
}

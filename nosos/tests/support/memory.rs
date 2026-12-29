// SPDX-License-Identifier: MPL-2.0
//! Programs that this one starts and measures: how they ended, what they said,
//! and the most memory they had in use, as the system counted it. Every number
//! is in bytes, whatever unit the system has.
use std::{
    fs::File,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

pub const MIB: u64 = 1024 * 1024;

/// A program that has ended.
pub struct Ended {
    pub status: ExitStatus,
    pub peak: u64,
    /// What it wrote to both of its streams.
    pub said: String,
    /// It ran until it was told to end.
    pub told: bool,
    /// It took too long and was killed.
    pub late: bool,
}

/// Starts a program and waits for its end. `tell` is called again and again,
/// and can end it. Then it returns `true`.
pub fn run(
    command: &mut Command,
    folder: &Path,
    patience: Duration,
    mut tell: impl FnMut(&mut Child) -> bool,
) -> Ended {
    // In files, as a full pipe would hold the program up.
    let (out, errors) = (folder.join("said-1"), folder.join("said-2"));
    let mut child = command
        .stdin(Stdio::null())
        .stdout(File::create(&out).unwrap())
        .stderr(File::create(&errors).unwrap())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let (mut peak, mut told, mut late) = (0, false, false);
    let status = loop {
        if let Some(status) = ended(&mut child, &mut peak) {
            break status;
        }
        if start.elapsed() > patience && !late {
            late = true;
            let _ = child.kill();
        }
        told |= tell(&mut child);
        std::thread::sleep(Duration::from_millis(10));
    };
    let read = |file| String::from_utf8_lossy(&std::fs::read(file).unwrap()).into_owned();
    Ended {
        status,
        peak,
        said: read(out) + &read(errors),
        told,
        late,
    }
}

/// The parent collects the program, and gets its peak with the status. On
/// Linux that is never less than the peak of the parent, which is small.
#[cfg(unix)]
fn ended(child: &mut Child, peak: &mut u64) -> Option<ExitStatus> {
    use std::os::unix::process::ExitStatusExt;
    let own = child.id() as libc::pid_t;
    let mut status = 0;
    // SAFETY: numbers only, for which zero is a value.
    let mut used: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: a program that this one started and has not collected yet, and
    // room for what the system writes.
    let found = unsafe { libc::wait4(own, &mut status, libc::WNOHANG, &mut used) };
    assert!(found >= 0, "{}", std::io::Error::last_os_error());
    (found == own).then(|| {
        *peak = bytes(used.ru_maxrss as u64);
        ExitStatus::from_raw(status)
    })
}

/// macOS counts in bytes, Linux in KiB.
#[cfg(unix)]
fn bytes(ru_maxrss: u64) -> u64 {
    if cfg!(target_os = "macos") {
        ru_maxrss
    } else {
        ru_maxrss * 1024
    }
}

/// The handle still knows the peak of a program that has ended.
#[cfg(windows)]
fn ended(child: &mut Child, peak: &mut u64) -> Option<ExitStatus> {
    use std::os::windows::io::AsRawHandle;
    let status = child.try_wait().unwrap();
    *peak = working_set(child.as_raw_handle()).max(*peak);
    status
}

#[cfg(windows)]
fn working_set(process: windows_sys::Win32::Foundation::HANDLE) -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    // SAFETY: an open handle, and room for `size` bytes.
    let known = unsafe { GetProcessMemoryInfo(process, &mut counters, size) };
    assert!(known != 0, "{}", std::io::Error::last_os_error());
    counters.PeakWorkingSetSize as u64
}

/// The peak of this program until now.
#[cfg(windows)]
pub fn own_peak() -> u64 {
    // SAFETY: a handle for this program, which nobody has to close.
    working_set(unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() })
}

/// The peak of this program until now, without that of the program that
/// started it, which `getrusage` has on Linux.
#[cfg(target_os = "linux")]
pub fn own_peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let number = line.unwrap().trim().strip_suffix(" kB").unwrap();
    number.parse::<u64>().unwrap() * 1024
}

/// The peak of this program until now.
#[cfg(target_os = "macos")]
pub fn own_peak() -> u64 {
    // SAFETY: numbers only, for which zero is a value.
    let mut used: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: room for what the system writes.
    let done = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut used) };
    assert_eq!(done, 0, "{}", std::io::Error::last_os_error());
    bytes(used.ru_maxrss as u64)
}

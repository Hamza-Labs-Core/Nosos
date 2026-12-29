// SPDX-License-Identifier: MPL-2.0
//! The app as it is started. On Windows it is a GUI program, with no console
//! window of its own; the command line still writes to its streams, and an
//! error still reaches standard error and ends the app.
use std::{
    ffi::OsStr,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

const EXE: &str = env!("CARGO_BIN_EXE_nosos");

/// Runs the app with its three streams redirected, as a script does, and
/// waits for it to end. A window or a message box left open fails the test.
fn run<I, S>(args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut child = Command::new(EXE)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            panic!("the app did not end: it waits on a window or a message box");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().unwrap()
}

/// The app is a GUI program on Windows: started from the Start menu, it
/// opens no console window. The subsystem is a field of the PE header.
#[cfg(windows)]
#[test]
fn the_app_is_a_gui_program_on_windows() {
    let exe = std::fs::read(EXE).unwrap();
    let word = |at: usize| u16::from_le_bytes([exe[at], exe[at + 1]]);
    // The PE header is where the DOS header says, at 0x3c.
    let pe = u32::from_le_bytes(exe[0x3c..0x40].try_into().unwrap()) as usize;
    assert_eq!(&exe[pe..pe + 4], b"PE\0\0");
    // After the signature (4 bytes) and the COFF header (20), the optional
    // header holds the subsystem at 68: 2 is GUI, 3 is the console.
    assert_eq!(word(pe + 4 + 20 + 68), 2, "{EXE} opens a console window");
}

/// The window is built on the main thread. Windows gives that 1 MiB when the
/// program does not ask for more, and a debug build needs more: it ended with
/// a stack overflow at every start. Linux and macOS give 8 MiB.
#[cfg(windows)]
#[test]
fn the_main_thread_has_the_stack_of_the_other_systems() {
    let exe = std::fs::read(EXE).unwrap();
    let pe = u32::from_le_bytes(exe[0x3c..0x40].try_into().unwrap()) as usize;
    let header = pe + 4 + 20;
    // The optional header of a 64-bit program, with the stack to reserve at 72.
    assert_eq!(exe[header..header + 2], [0x0b, 0x02]);
    let stack = u64::from_le_bytes(exe[header + 72..header + 80].try_into().unwrap());
    assert_eq!(stack, 8 * 1024 * 1024);
}

#[test]
fn the_command_line_writes_to_its_streams() {
    // The help of the app, wherever it is asked for.
    let asks: [&[&str]; 3] = [&["--help"], &["--lang=ar", "--help"], &["edit", "-h"]];
    for args in asks {
        let help = run(args);
        assert!(help.status.success(), "{args:?}");
        assert!(String::from_utf8_lossy(&help.stdout).contains("usage: nosos"));
    }

    let dir = std::env::temp_dir().join(format!("nosos-launch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let docx = dir.join("arabic.docx");
    let _ = std::fs::remove_file(&docx);
    let made = run([OsStr::new("new"), OsStr::new("--rtl"), docx.as_os_str()]);
    assert!(made.status.success(), "{made:?}");
    // With no output file, the export is written to standard output.
    let html = run([
        OsStr::new("export"),
        OsStr::new("--format=html"),
        docx.as_os_str(),
    ]);
    assert!(html.status.success(), "{html:?}");
    assert!(String::from_utf8_lossy(&html.stdout).contains("dir=\"rtl\""));
    let _ = std::fs::remove_file(&docx);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn an_error_reaches_standard_error_and_ends_the_app() {
    // A command of the terminal.
    let commands: [&[&str]; 3] = [&["export"], &["export", "--help"], &["new", "--help"]];
    for command in commands {
        // A command keeps its own usage, also when asked for help.
        let usage = run(command);
        assert!(!usage.status.success());
        let said = String::from_utf8_lossy(&usage.stderr);
        assert!(
            said.contains(&format!("usage: nosos {}", command[0])),
            "{said}"
        );
    }
    // A start of the window: with standard error redirected there is no
    // message box to wait on.
    let missing = std::env::temp_dir().join(format!("nosos-none-{}.docx", std::process::id()));
    let _ = std::fs::remove_file(&missing);
    let failed = run([missing.as_os_str()]);
    assert!(!failed.status.success());
    assert!(!failed.stderr.is_empty());
    let twice = run(["a.docx", "b.docx"]);
    assert!(!twice.status.success());
    assert!(String::from_utf8_lossy(&twice.stderr).contains("expected one input document"));
}

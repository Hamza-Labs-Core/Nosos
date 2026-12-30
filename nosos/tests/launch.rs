// SPDX-License-Identifier: MPL-2.0
//! The app as it is started. On Windows it is a GUI program, with no console
//! window of its own; the command line still writes to its streams, and an
//! error still reaches standard error and ends the app.
use nosos_slint::nosos_core::{
    edit::{DocPos, EditSession},
    parse,
    rtf::rtf_losses,
    write::write_docx,
    Block,
};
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
    let asks: [&[&str]; 6] = [
        &["--help"],
        &["--lang=ar", "--help"],
        &["edit", "-h"],
        &["--hub-select", "--help"],
        &["--hub-request", "-h"],
        &["--hub-recent", "--help"],
    ];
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
    for flag in ["--hub-select", "--hub-request", "--hub-recent"] {
        let extra = run([flag, "extra.docx"]);
        assert!(!extra.status.success());
        assert!(String::from_utf8_lossy(&extra.stderr).contains("expected one input document"));
    }
    let twice = run(["a.docx", "b.docx"]);
    assert!(!twice.status.success());
    assert!(String::from_utf8_lossy(&twice.stderr).contains("expected one input document"));
}

#[test]
fn an_rtf_export_says_how_much_it_leaves_out() {
    let dir = std::env::temp_dir().join(format!("nosos-canary-rtf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "canary text", None, false)
        .unwrap();
    let simple = edit.document().clone();
    let mut rich = simple.clone();
    let Block::Paragraph(first) = &mut rich.blocks[0] else {
        panic!("expected a paragraph")
    };
    first.format.heading = 1;
    first.runs[0].format.caps = true;
    let word = dir.join("canary.docx");
    let rtf = dir.join("canary.rtf");
    let export = |force: bool| {
        let mut args = vec![OsStr::new("export")];
        if force {
            args.push(OsStr::new("--force"));
        }
        args.extend([word.as_os_str(), OsStr::new("-o"), rtf.as_os_str()]);
        run(args)
    };
    let bytes = write_docx(&rich).unwrap();
    let count = rtf_losses(&parse(&bytes).unwrap()).len();
    assert!(count >= 2);
    std::fs::write(&word, bytes).unwrap();
    for force in [false, true] {
        let done = export(force);
        assert!(done.status.success(), "{done:?}");
        assert!(done.stdout.is_empty(), "{done:?}");
        let said = String::from_utf8_lossy(&done.stderr);
        // One line, with the number alone: no name, place or text.
        assert_eq!(said.trim_end().lines().count(), 1, "{said}");
        assert!(said.contains(&count.to_string()), "{said}");
        assert!(said.contains(".docx") && !said.contains(".docm"), "{said}");
        assert!(!said.to_lowercase().contains("canary"), "{said}");
        assert!(std::fs::read(&rtf).unwrap().starts_with(b"{\\rtf1"));
    }
    // Nothing was written, so nothing was left out.
    let refused = export(false);
    assert!(!refused.status.success() && refused.stdout.is_empty());
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("already exists"), "{said}");
    assert!(!said.contains(".docx"), "{said}");
    // A simple document is all there.
    std::fs::write(&word, write_docx(&simple).unwrap()).unwrap();
    let done = export(true);
    assert!(done.status.success(), "{done:?}");
    assert!(done.stdout.is_empty() && done.stderr.is_empty(), "{done:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The steps of the CI workflow, each with its own lines.
fn ci_steps(workflow: &str) -> Vec<String> {
    let mut steps = vec![String::new()];
    for line in workflow.lines() {
        if line.starts_with("      - ") {
            steps.push(String::new());
        }
        let step = steps.last_mut().unwrap();
        step.push_str(line);
        step.push('\n');
    }
    steps
}

/// The lines of one job of the CI workflow.
fn ci_job(workflow: &str, name: &str) -> String {
    let start = format!("  {name}:");
    let lines: Vec<&str> = workflow
        .lines()
        .skip_while(|line| *line != start)
        .skip(1)
        .take_while(|line| !line.starts_with("  ") || line.starts_with("   ") || line.is_empty())
        .collect();
    assert!(!lines.is_empty(), "no job {name} in ci.yml");
    lines.join("\n")
}

const CI: &str = include_str!("../../.github/workflows/ci.yml");
const WORKSPACE: &str = include_str!("../../Cargo.toml");

/// A pull request reads the cache of main and saves none of its own: those
/// push the cache of main out of the space that GitHub gives.
#[test]
fn only_main_saves_the_ci_cache() {
    let caches: Vec<String> = ci_steps(CI)
        .into_iter()
        .filter(|step| step.contains("uses: Swatinem/rust-cache@"))
        .collect();
    assert!(!caches.is_empty());
    for step in caches {
        assert!(
            step.contains("save-if: ${{ github.ref == 'refs/heads/main' }}"),
            "{step}"
        );
    }
}

/// With one package alone, cargo chooses other features and compiles the
/// windows again for a single test.
#[test]
fn ci_runs_single_release_tests_with_the_features_of_the_workspace() {
    let single: Vec<&str> = CI
        .lines()
        .filter(|line| line.contains("cargo test --release") && line.contains(" --test "))
        .collect();
    assert!(!single.is_empty());
    for line in single {
        assert!(
            line.contains(" --workspace ") && !line.contains(" -p "),
            "{line}"
        );
    }
}

/// Libraries of others are optimized in debug builds. Our own code is not, and
/// nothing turns off its assertions and overflow checks.
#[test]
fn debug_builds_optimize_only_the_libraries_of_others() {
    let workspace = WORKSPACE.replace('\r', "");
    let (_, profile) = workspace
        .split_once("[profile.dev.package.\"*\"]\n")
        .expect("a profile for the libraries of others");
    let profile = profile.split("\n[").next().unwrap();
    assert!(
        profile.lines().any(|line| line == "opt-level = 2"),
        "{profile}"
    );
    assert!(!workspace.contains("[profile.dev]"));
    assert!(!workspace.contains("[profile.test"));
    assert!(!workspace.contains("debug-assertions"));
    assert!(!workspace.contains("overflow-checks"));
}

#[test]
fn ci_builds_are_quick_to_compile() {
    let release = ci_job(CI, "verify");
    for setting in [
        "CARGO_PROFILE_RELEASE_OPT_LEVEL: \"2\"",
        "CARGO_PROFILE_RELEASE_LTO: \"false\"",
        "CARGO_PROFILE_RELEASE_CODEGEN_UNITS: \"16\"",
    ] {
        assert!(release.contains(setting), "{setting}");
    }
    let debug = ci_job(CI, "debug");
    for setting in [
        "CARGO_PROFILE_DEV_DEBUG: \"0\"",
        "CARGO_PROFILE_TEST_DEBUG: \"0\"",
        "CARGO_INCREMENTAL: \"0\"",
    ] {
        assert!(debug.contains(setting), "{setting}");
    }
}

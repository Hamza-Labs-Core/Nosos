// SPDX-License-Identifier: MPL-2.0
// The application is built with the accessibility support of the toolkit, so
// the labels of the view reach screen readers. The tree a screen reader sees
// needs a desktop session and is not inspected here: this checks only that
// the support is compiled in.

/// The setup and the archives carry the licenses of the work of others.
#[test]
fn the_notices_are_shipped() {
    let release = include_str!("../../.github/workflows/release.yml").replace('\r', "");
    let (_, list) = release.split_once("extra-files: |\n").expect("extra-files");
    let files: Vec<_> = list
        .lines()
        .take_while(|line| line.starts_with("        "))
        .map(str::trim)
        .collect();
    assert_eq!(files, ["LICENSE", "THIRD-PARTY-NOTICES.txt"]);
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for file in files {
        assert!(root.join(file).is_file(), "{file}");
    }
}

#[test]
fn accessibility_is_compiled_in() {
    let manifest = include_str!("../Cargo.toml");
    let slint = manifest
        .lines()
        .find(|line| line.starts_with("slint="))
        .expect("no slint dependency");
    assert!(slint.contains("\"accessibility\""), "{slint}");
    let lock = include_str!("../../Cargo.lock").replace('\r', "");
    let winit = lock
        .split("\n\n")
        .find(|package| package.contains("name = \"i-slint-backend-winit\""))
        .expect("no winit backend in the lock file");
    assert!(
        winit.contains("\"accesskit_winit\"") && winit.contains("\"accesskit\""),
        "the window backend is locked without AccessKit:\n{winit}"
    );
}

// SPDX-License-Identifier: MPL-2.0
// The application is built with the accessibility support of the toolkit, so
// the labels of the view reach screen readers. The tree a screen reader sees
// needs a desktop session and is not inspected here: this checks only that
// the support is compiled in.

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

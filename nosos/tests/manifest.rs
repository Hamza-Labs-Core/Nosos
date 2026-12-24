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
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    // They all land in one folder.
    let mut names = std::collections::HashSet::new();
    for file in &files {
        assert!(root.join(file).is_file(), "{file}");
        assert!(names.insert(file.rsplit('/').next()), "two files: {file}");
    }
    for file in ["LICENSE", "THIRD-PARTY-NOTICES.txt"] {
        assert!(files.contains(&file), "{file}");
    }
    let inside = |folder: &str, end: &str| -> Vec<String> {
        std::fs::read_dir(root.join(folder))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(end))
            .collect()
    };
    // Every font has the license of its family in the list: Liberation has one
    // for its three families.
    let fonts = inside("nosos-text/fonts", ".ttf");
    assert!(!fonts.is_empty());
    for font in fonts {
        let family = font.trim_end_matches(".ttf").split('-').next().unwrap();
        let family = if family.starts_with("Liberation") {
            "Liberation"
        } else {
            family
        };
        let license = format!("nosos-text/fonts/{family}-OFL.txt");
        assert!(files.contains(&license.as_str()), "{font}: {license}");
    }
    // The interface font comes with the kit.
    assert!(files.contains(&"nosos-text/fonts/Alexandria-OFL.txt"));
    // On Linux the window frame of the toolkit brings Cantarell.
    if include_str!("../../Cargo.lock").contains("name = \"sctk-adwaita\"") {
        assert!(files.contains(&"packaging/Cantarell-OFL.txt"));
    }
    for text in inside("nosos-spell/words", ".txt") {
        let license = format!("nosos-spell/words/{text}");
        assert!(files.contains(&license.as_str()), "{license}");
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

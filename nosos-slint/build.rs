// SPDX-License-Identifier: MPL-2.0
//! Compiles the windows of Nosos. The Maktab chrome comes from the kit, whose
//! `ui` folder Cargo hands over as `DEP_MAKTAB_KIT_UI_DIR`; the `.slint` files
//! import it as `@maktab-kit/kit.slint`. The user guide is checked and embedded
//! for the help window.
fn main() {
    maktab_kit::guide::embed("../docs/guide");
    let kit = std::env::var_os("DEP_MAKTAB_KIT_UI_DIR").expect("maktab-kit is a dependency");
    // For the test that the license of its icons is shipped.
    println!(
        "cargo::rustc-env=MAKTAB_KIT_UI={}",
        std::path::Path::new(&kit).display()
    );
    let font_size = std::path::Path::new(&kit)
        .join("fonts/Alexandria-UI.ttf")
        .metadata()
        .unwrap()
        .len();
    let config = slint_build::CompilerConfiguration::new().with_library_paths(
        std::collections::HashMap::from([("maktab-kit".to_string(), kit.into())]),
    );
    slint_build::compile_with_config("ui/app.slint", config).expect("compile the UI");
    // Share the exact Slint resource with the document shaper. Two independent
    // include_bytes! calls can emit separate copies across codegen units.
    // Check the pinned Slint generator's output instead of assuming a resource ID.
    let file = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("app.rs");
    let source = std::fs::read_to_string(&file).unwrap();
    let resource = source
        .lines()
        .find(|line| line.contains("include_bytes") && line.contains("Alexandria-UI.ttf"))
        .expect("Slint must embed the kit's Alexandria font");
    let (declaration, bytes) = resource.split_once('=').expect("Slint font static");
    assert!(declaration.contains("static SLINT_EMBEDDED_RESOURCE_"));
    let mut source = source.replacen(resource, &format!("{declaration}= &crate::ALEXANDRIA;"), 1);
    // A slice static can be promoted separately by each codegen unit.
    // Store the array itself so both clients reference its single address.
    source.push_str(&format!(
        "\nstatic ALEXANDRIA: [u8; {font_size}] = *{bytes}\n"
    ));
    std::fs::write(file, source).unwrap();
}

// SPDX-License-Identifier: MPL-2.0
//! Compiles the windows of Nosos. The Maktab chrome comes from the kit, whose
//! `ui` folder Cargo hands over as `DEP_MAKTAB_KIT_UI_DIR`; the `.slint` files
//! import it as `@maktab-kit/kit.slint`.
fn main() {
    let kit = std::env::var_os("DEP_MAKTAB_KIT_UI_DIR").expect("maktab-kit is a dependency");
    let config = slint_build::CompilerConfiguration::new().with_library_paths(
        std::collections::HashMap::from([("maktab-kit".to_string(), kit.into())]),
    );
    slint_build::compile_with_config("ui/app.slint", config).expect("compile the UI");
}

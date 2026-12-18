// SPDX-License-Identifier: MPL-2.0
// Each integration test binary gets its own process-wide registry.
pub fn setup() {
    #[cfg(all(not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]
    {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let registry = nosos_text::FontRegistry::default();
            for (name, file) in [
                ("Carlito", "Carlito-Regular.ttf"),
                ("Noto Naskh Arabic", "NotoNaskhArabic.ttf"),
                ("Liberation Mono", "LiberationMono-Regular.ttf"),
            ] {
                let bytes = std::fs::read(format!("fonts/{file}")).unwrap();
                registry.register(name, 400, false, &bytes, 0).unwrap();
            }
        });
    }
}

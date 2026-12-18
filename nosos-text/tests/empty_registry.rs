// SPDX-License-Identifier: MPL-2.0
#![cfg(all(not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]

use nosos_text::{layout, Error, Font, Options};

#[test]
fn empty_registry_access_never_panics() {
    for font in [
        Font::resolve("Calibri", false, false),
        Font::resolve("Calibri", true, false),
        Font::resolve("Noto Naskh Arabic", true, false),
    ] {
        assert!(font.try_face().is_none());
        assert!(font.try_metrics(12.).is_none());
        let fallback = font.metrics(12.);
        assert_eq!(fallback.ascent, 0.);
        assert_eq!(fallback.descent, 0.);
        assert_eq!(fallback.baseline, 0.);
        assert_eq!(fallback.line_gap, 0.);
    }
    assert_eq!(
        layout("", &[], Options::default()).unwrap_err(),
        Error::Font
    );
    assert_eq!(
        layout("hello مرحبا", &[], Options::default()).unwrap_err(),
        Error::Font
    );
}

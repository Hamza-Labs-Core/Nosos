// SPDX-License-Identifier: MPL-2.0
#![cfg(all(not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]

use nosos_core::{
    edit::{DocPos, EditSession},
    layout, parse,
    write::write_docx,
    Format,
};
use nosos_text::{Font, FontRegistry, Options};
use std::sync::atomic::AtomicBool;

#[test]
fn docx_bytes_work_before_registering_fonts_and_render_afterwards() {
    let mut editor = EditSession::new_blank(true);
    let format = Format {
        bold: true,
        ..Default::default()
    };
    editor
        .insert_text(DocPos::new(0, 0), "العَرَبِيَّة A12 ٣٤", Some(&format), false)
        .unwrap();
    let doc = parse(&write_docx(editor.document()).unwrap()).unwrap();
    assert!(Font::resolve("Calibri", false, false).try_face().is_none());
    assert!(matches!(
        nosos_text::layout("", &[], Options::default()),
        Err(nosos_text::Error::Font)
    ));
    assert!(matches!(layout(&doc), Err("no fonts registered")));

    let registry = FontRegistry::default();
    let fonts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nosos-text/fonts");
    for (name, file) in [
        ("Carlito", "Carlito-Regular.ttf"),
        ("Noto Naskh Arabic", "NotoNaskhArabic.ttf"),
    ] {
        let bytes = std::fs::read(fonts.join(file)).unwrap();
        registry.register(name, 400, false, &bytes, 0).unwrap();
    }
    let pages = layout(&doc).unwrap();
    let cancel = AtomicBool::new(false);
    let original = nosos_render::render_checked(&pages[0], 1., &cancel).unwrap();
    // A late style must not change the outline face held by an older page.
    let regular = Font::resolve("Calibri", false, false);
    assert_eq!(Font::resolve("Calibri", true, false), regular);
    let bold_bytes = std::fs::read(fonts.join("Carlito-Bold.ttf")).unwrap();
    let bold = registry
        .register("Carlito", 700, false, &bold_bytes, 0)
        .unwrap();
    assert_ne!(bold, regular);
    assert_eq!(Font::resolve("Calibri", true, false), bold);
    assert_eq!(Font::resolve("Calibri", false, false), regular);

    let rendered = nosos_render::render_checked(&pages[0], 1., &cancel).unwrap();
    assert_eq!(original.pixmap.data(), rendered.pixmap.data());
    assert!(!rendered.partial);
    assert!(rendered.pixmap.data().iter().any(|&channel| channel != 255));
}

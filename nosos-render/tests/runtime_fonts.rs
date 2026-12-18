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
    let unresolved = Font::resolve("Calibri", false, false);
    assert!(unresolved.try_face().is_none());
    assert!(unresolved.try_metrics(12.).is_none());
    assert_eq!(unresolved.metrics(12.).ascent, 0.);
    assert!(matches!(
        nosos_text::layout("", &[], Options::default()),
        Err(nosos_text::Error::Font)
    ));
    assert!(matches!(layout(&doc), Err("no fonts registered")));

    let registry = FontRegistry::default();
    let fonts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../nosos-text/fonts");
    let regular = registry
        .register(
            "Carlito",
            400,
            false,
            &std::fs::read(fonts.join("Carlito-Regular.ttf")).unwrap(),
            0,
        )
        .unwrap();
    registry
        .register(
            "Noto Naskh Arabic",
            400,
            false,
            &std::fs::read(fonts.join("NotoNaskhArabic.ttf")).unwrap(),
            0,
        )
        .unwrap();
    let pages = layout(&doc).unwrap();
    let cancel = AtomicBool::new(false);
    let original = nosos_render::render_checked(&pages[0], 1., &cancel).unwrap();
    // A late style must not change the outline face held by an older page.
    assert!(std::ptr::eq(
        Font::resolve("Calibri", false, false).try_face().unwrap(),
        regular.try_face().unwrap(),
    ));
    assert!(std::ptr::eq(
        Font::resolve("Calibri", true, false).try_face().unwrap(),
        regular.try_face().unwrap(),
    ));
    let bold_bytes = std::fs::read(fonts.join("Carlito-Bold.ttf")).unwrap();
    let bold = registry
        .register("Carlito", 700, false, &bold_bytes, 0)
        .unwrap();
    assert_ne!(bold, regular);
    assert!(std::ptr::eq(
        Font::resolve("Calibri", true, false).try_face().unwrap(),
        bold.try_face().unwrap(),
    ));
    assert!(std::ptr::eq(
        Font::resolve("Calibri", false, false).try_face().unwrap(),
        regular.try_face().unwrap(),
    ));

    let rendered = nosos_render::render_checked(&pages[0], 1., &cancel).unwrap();
    assert_eq!(original.pixmap.data(), rendered.pixmap.data());
    assert!(!rendered.partial);
    assert!(rendered.pixmap.data().iter().any(|&channel| channel != 255));
}

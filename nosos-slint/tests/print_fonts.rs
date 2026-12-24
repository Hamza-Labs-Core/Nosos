// SPDX-License-Identifier: MPL-2.0
//! Letters that the screen draws in a way of its own are the same on paper:
//! the smaller ones of superscript, subscript and small capitals, and the bold
//! ones of a font of the computer that has no bold letters. The fonts are set
//! once in a run, so this is one test.
use maktab_kit::print::{preview::Preview, Cancel};
use nosos_core::{edit::EditSession, layout_for_editing, Block, Document, Format, Run};
use nosos_slint::print::to_pdf;
use nosos_text::Script;
use std::{
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};

/// A bundled font without its bold file, under another name.
fn computer_font() -> Vec<u8> {
    let file = "../nosos-text/fonts/LiberationMono-Regular.ttf";
    let mut data = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
    let wide = |s: &str| s.bytes().flat_map(|b| [0, b]).collect::<Vec<_>>();
    let (from, to) = ("Liberation Mono", "Liberation Nono");
    for (from, to) in [
        (from.as_bytes().to_vec(), to.as_bytes().to_vec()),
        (wide(from), wide(to)),
    ] {
        for at in 0..data.len() - from.len() {
            if data[at..].starts_with(&from) {
                data[at..at + from.len()].copy_from_slice(&to)
            }
        }
    }
    data
}

fn document(format: Format) -> Document {
    let mut document = EditSession::new_blank(false).document().clone();
    let Some(Block::Paragraph(p)) = document.blocks.first_mut() else {
        panic!("a new document has a paragraph")
    };
    p.runs = vec![Run {
        text: "mixed Letters and 123".into(),
        format,
        picture: None,
    }];
    document
}

/// How dark the page is on screen and on paper, in the same unit.
fn ink(document: &Document) -> [f64; 2] {
    const ZOOM: f32 = 2.;
    let (pages, _) = layout_for_editing(document).unwrap();
    let shown = nosos_render::render_checked(&pages[0], ZOOM, &AtomicBool::new(false))
        .unwrap()
        .pixmap;
    let job = to_pdf(document.clone(), "Letters").unwrap();
    let pdf = Preview::open(Arc::new(job.pdf)).unwrap();
    let printed = pdf.page(0, ZOOM, &Cancel::default()).unwrap();
    let dark = |rgba: &[u8]| {
        let green = rgba.iter().skip(1).step_by(4);
        green.map(|v| f64::from(255 - v)).sum()
    };
    [dark(shown.data()), dark(&printed.rgba)]
}

#[test]
fn letters_are_as_large_and_as_bold_as_on_screen() {
    assert!(nosos_text::use_fonts(vec![computer_font()]));
    let plain = Format {
        size: Some(40.),
        ..Format::default()
    };
    let own = Format {
        font: "Liberation Nono".into(),
        western_font: "Liberation Nono".into(),
        ..plain.clone()
    };
    let bold = Format {
        bold: true,
        ..own.clone()
    };
    let mut printed = vec![];
    for (name, format) in [
        ("plain", plain.clone()),
        (
            "superscript",
            Format {
                script: Script::Above,
                ..plain.clone()
            },
        ),
        (
            "small capitals",
            Format {
                small_caps: true,
                ..plain
            },
        ),
        ("a font of the computer", own),
        ("its bold", bold.clone()),
        (
            "its bold, leaned over",
            Format {
                italic: true,
                ..bold
            },
        ),
    ] {
        let [screen, paper] = ink(&document(format));
        assert!(screen > 0.);
        let off = (paper / screen - 1.).abs();
        assert!(off < 0.05, "{name}: {screen} on screen, {paper} on paper");
        printed.push(paper);
    }
    assert!(printed[1] < printed[0] * 0.8, "superscript is smaller");
    assert!(printed[4] > printed[3] * 1.1, "bold is heavier");
}

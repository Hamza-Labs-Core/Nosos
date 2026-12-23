// SPDX-License-Identifier: MPL-2.0
//! The box of a selection lies on the ink of the words it selects: on the
//! page as laid out, and in the window as drawn, near its lower edge.
use nosos_core::{edit::EditSession, Block, Document, Paragraph, Run};
use nosos_slint::{EditorController, EditorWindow};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PlatformError, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalSize, Rgb8Pixel,
};
use std::{ops::Range, rc::Rc, sync::atomic::AtomicBool};

const ARABIC: &str = "المطاعم تشمل المبيعات طلبات الفروع الثلاثة وما بيع فيها هذا الموسم من أطباق ومشروبات خلال أيام العمل المعتادة مساء";
const LATIN: &str = "Saturday workshops filled the weaving studio first and helped every branch reach more bookings than it had in the quarter before";

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn duration_since_start(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

/// One paragraph with a red word in blue text.
fn paragraph(text: &str, font: &str, align: &str, word: Range<usize>) -> Paragraph {
    let run = |range: Range<usize>, color| {
        let mut run = Run {
            text: text[range].into(),
            format: Default::default(),
            picture: None,
        };
        run.format.font = font.into();
        run.format.size = Some(11.);
        run.format.color = Some(color);
        run
    };
    let mut p = Paragraph {
        format: Default::default(),
        runs: vec![
            run(0..word.start, [0, 0, 255]),
            run(word.clone(), [255, 0, 0]),
            run(word.end..text.len(), [0, 0, 255]),
        ],
    };
    p.runs.retain(|r| !r.text.is_empty());
    p.format.rtl = !text.is_ascii();
    p.format.align = align.into();
    // Far down the page and across it, a drift between ink and boxes adds up.
    p.format.spacing[0] = Some(560.);
    p
}
/// The pixels a picture has of one colour channel over the opposite one,
/// red (0) or blue (2), as columns and rows.
fn ink(pixels: &[[u8; 3]], width: usize, channel: usize) -> Vec<(usize, usize)> {
    (0..pixels.len())
        .filter(|&i| pixels[i][channel] as i32 - pixels[i][2 - channel] as i32 > 40)
        .map(|i| (i % width, i / width))
        .collect()
}
/// Where the first pixel starts and the last one ends on one axis.
fn extent(at: impl Iterator<Item = usize>) -> [f32; 2] {
    let (a, b) = at.fold((usize::MAX, 0), |(a, b), v| (a.min(v), b.max(v + 1)));
    [a as f32, b as f32]
}

#[test]
fn a_selection_lies_on_its_words() {
    let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(surface.clone()))).unwrap();
    let ui = EditorWindow::new().unwrap();
    ui.show().unwrap();
    if ui.get_dark() {
        ui.invoke_dispatch("theme".into(), "".into());
    }
    // The editor brings Alexandria. Without it the first text would be laid out
    // in the fonts that take its place.
    EditorController::new(EditSession::new_blank(true), None).unwrap();
    for (text, font) in [
        (ARABIC, "Alexandria"),
        (ARABIC, "Noto Naskh Arabic"),
        (LATIN, "Alexandria"),
        (LATIN, "Carlito"),
    ] {
        for align in ["left", "right", "justify"] {
            let document = |word| {
                let mut doc: Document = EditSession::new_blank(false).document().clone();
                doc.blocks = vec![Block::Paragraph(Box::new(paragraph(
                    text, font, align, word,
                )))];
                doc
            };
            let first = text.find(' ').unwrap();
            let line = &nosos_core::layout(&document(0..first)).unwrap()[0].lines[0];
            let line = text[line.line.range.clone()].trim_end();
            let words: Vec<_> = line.match_indices(' ').map(|(at, _)| at + 1).collect();
            let middle = words[words.len() / 2];
            for (place, from) in [
                ("start", 0),
                ("middle", middle),
                ("end", line.rfind(' ').unwrap() + 1),
            ] {
                let word = from..line[from..].find(' ').map_or(line.len(), |n| from + n);
                one_word(
                    &ui,
                    &surface,
                    document(word.clone()),
                    word,
                    &format!("{font} {align} {place}"),
                );
            }
        }
    }
}

fn one_word(
    ui: &EditorWindow,
    surface: &MinimalSoftwareWindow,
    doc: Document,
    word: Range<usize>,
    name: &str,
) {
    let page = &nosos_core::layout(&doc).unwrap()[0];
    let marks = page.selection(word.clone());
    assert_eq!(marks.len(), 1, "{name}");
    let mark = marks[0];
    assert!(mark.y > 500., "{name}");
    // On the page itself.
    for scale in [1.24, 2.48] {
        let map = nosos_render::render_checked(page, scale, &AtomicBool::new(false))
            .unwrap()
            .pixmap;
        let pixels: Vec<_> = map
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| [p[0], p[1], p[2]])
            .collect();
        let x = [mark.x * scale, (mark.x + mark.w) * scale];
        let y = [mark.y * scale, (mark.y + mark.h) * scale];
        check(
            &pixels,
            map.width() as usize,
            x,
            y,
            &format!("{name}, page at {scale}"),
        );
    }
    // In the window. At 250% on a 2x screen the page is past the largest
    // raster and is stretched.
    let controller = EditorController::new(EditSession::from_document(doc), None)
        .unwrap()
        .attach(ui);
    for (dpr, zoom) in [(1., 100), (1.25, 100), (2., 100), (2., 250)] {
        let name = format!("{name}, window at {zoom}% on {dpr}x");
        // Wide enough for the whole page.
        let size = LogicalSize::new(if zoom > 100 { 2300. } else { 1100. }, 640.);
        surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: dpr });
        surface.set_size(size.to_physical(dpr));
        surface.dispatch_event(WindowEvent::Resized { size });
        ui.invoke_dispatch("zoom-to".into(), zoom.to_string().into());
        let width = surface.size().width as usize;
        let draw = |anchor: usize| {
            // The caret stays at the start of the word, so the page does not scroll.
            ui.invoke_select_offsets(anchor as i32, word.start as i32);
            slint::platform::update_timers_and_animations();
            let mut pixels = vec![Rgb8Pixel::default(); width * surface.size().height as usize];
            surface.request_redraw();
            surface.draw_if_needed(|r| {
                r.render(&mut pixels, width);
            });
            pixels.iter().map(|p| [p.r, p.g, p.b]).collect::<Vec<_>>()
        };
        let (plain, marked) = (draw(word.start), draw(word.end));
        // The box, on the white of the page.
        let mark: Vec<_> = (0..plain.len())
            .filter(|&i| {
                plain[i] == [255; 3] && (180..215).contains(&marked[i][0]) && marked[i][2] > 235
            })
            .map(|i| (i % width, i / width))
            .collect();
        let (x, y) = (
            extent(mark.iter().map(|p| p.0)),
            extent(mark.iter().map(|p| p.1)),
        );
        assert!(mark.len() > 100, "{name}: no box");
        // The rest of the window has red and blue too: only look around the word.
        let near: Vec<_> = (0..plain.len())
            .map(|i| {
                let row = (i / width) as f32;
                let page = plain[i][0].max(plain[i][2]) > 0 && row > y[0] - 12. && row < y[1] + 12.;
                let column = (i % width) as f32;
                if page && column > x[0] - 60. && column < x[1] + 60. {
                    plain[i]
                } else {
                    [255; 3]
                }
            })
            .collect();
        check(&near, width, x, y, &name);
    }
    drop(controller);
}

/// The word is inside its box, and what is beside it on the line outside, up
/// to the pixel an edge falls in.
fn check(pixels: &[[u8; 3]], width: usize, x: [f32; 2], y: [f32; 2], name: &str) {
    let own = ink(pixels, width, 0);
    assert!(!own.is_empty(), "{name}: no ink");
    let (ink_x, ink_y) = (
        extent(own.iter().map(|p| p.0)),
        extent(own.iter().map(|p| p.1)),
    );
    let detail = format!("{name}: ink {ink_x:?} {ink_y:?}, box {x:?} {y:?}");
    assert!(
        ink_x[0] >= x[0] - 1.25 && ink_x[1] <= x[1] + 1.25,
        "{detail}"
    );
    assert!(
        ink_y[0] >= y[0] - 1.25 && ink_y[1] <= y[1] + 1.25,
        "{detail}"
    );
    let beside = ink(pixels, width, 2)
        .into_iter()
        .filter(|&(column, row)| {
            let inside = |v: usize, edge: [f32; 2]| {
                v as f32 >= edge[0] + 1.25 && v as f32 + 1. <= edge[1] - 1.25
            };
            inside(column, x) && inside(row, y)
        })
        .count();
    assert_eq!(beside, 0, "{detail}");
}

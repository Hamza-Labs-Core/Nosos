// SPDX-License-Identifier: MPL-2.0
//! Printing and "Save as PDF" from the editor. The printers only take notes.
use maktab_kit::files::{self, Answer};
use maktab_kit::print::{
    preview::Preview,
    session::Printers,
    setup::{Margins, Orientation},
    system::{JobOptions, Printer},
    Cancel, Error, Printout, Result, Setup, Source,
};
use nosos_core::{
    edit::EditSession, layout_for_editing, Block, Document, Format, Item, PageField, Paragraph, Run,
};
use nosos_slint::{
    print::{to_pdf, Paper},
    Desktop, EditorController, EditorWindow, PageView, PrintState,
};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, Model,
};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

const SAMPLES: [(&str, &[u8]); 2] = [
    ("arabic", include_bytes!("../../docs/دار الخزف.docx")),
    ("english", include_bytes!("../../docs/Loom Yard.docx")),
];

fn preview(job: &Printout) -> Preview {
    Preview::open(Arc::new(job.pdf.clone())).unwrap()
}

/// The PDF of a designed document looks as its pages do on screen, and holds
/// their text. With `NOSOS_PRINT_OUT` the files are kept for other readers.
#[test]
fn the_pages_are_those_on_screen() {
    for (name, bytes) in SAMPLES {
        let document = nosos_core::parse(bytes).unwrap();
        let job = to_pdf(document.clone(), name).unwrap();
        assert!(!job.partial, "{name}");
        let (pages, _) = layout_for_editing(&document).unwrap();
        assert_eq!(job.sheets.len(), pages.len());
        let pdf = preview(&job);
        for (i, page) in pages.iter().enumerate() {
            assert_eq!(job.sheets[i], (page.width, page.height));
            let printed = pdf.page(i, 1., &Cancel::default()).unwrap();
            let shown = nosos_render::render_checked(page, 1., &AtomicBool::new(false))
                .unwrap()
                .pixmap;
            let (w, h) = (
                printed.width.min(shown.width()),
                printed.height.min(shown.height()),
            );
            assert!(printed.width.abs_diff(shown.width()) <= 1);
            assert!(printed.height.abs_diff(shown.height()) <= 1);
            // Two renderers smooth edges differently; a letter or a picture
            // that moved or is missing changes whole pixels around it.
            let mut far = 0;
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let at = |x: u32, y: u32| {
                        let i = ((y * printed.width + x) * 4) as usize;
                        printed.rgba[i..i + 3]
                            .iter()
                            .map(|&v| i32::from(v))
                            .sum::<i32>()
                    };
                    let here = shown.pixel(x, y).unwrap();
                    let here =
                        i32::from(here.red()) + i32::from(here.green()) + i32::from(here.blue());
                    let near = (y - 1..=y + 1)
                        .flat_map(|y| (x - 1..=x + 1).map(move |x| (x, y)))
                        .map(|(x, y)| (at(x, y) - here).abs())
                        .min()
                        .unwrap();
                    far += u32::from(near > 200);
                }
            }
            assert!(far * 500 < w * h, "{name}, page {}: {far} pixels", i + 1);
        }
        if let Some(folder) = std::env::var_os("NOSOS_PRINT_OUT") {
            let folder = PathBuf::from(folder);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(name).with_extension("pdf"), &job.pdf).unwrap();
            let text: Vec<String> = pages
                .iter()
                .map(|page| {
                    let lines = page.lines.iter().map(|l| {
                        let end = l.start + l.line.range.len();
                        page.text[l.start..end].replace(['\u{fffc}', '\t'], " ")
                    });
                    lines.collect::<Vec<_>>().join("\n")
                })
                .collect();
            std::fs::write(
                folder.join(name).with_extension("txt"),
                text.join("\n\u{c}\n"),
            )
            .unwrap();
        }
    }
}

/// The lines under and through text are printed, in the color of the text.
#[test]
fn lines_of_text_are_printed() {
    let run = |underline, strike, double_strike| Run {
        text: "Loom Yard ".into(),
        format: Format {
            size: Some(24.),
            color: Some([200, 0, 0]),
            underline,
            strike,
            double_strike,
            ..Format::default()
        },
        picture: None,
    };
    let paragraph = Paragraph {
        runs: vec![
            run(true, false, false),
            run(false, true, false),
            run(false, false, true),
        ],
        ..Paragraph::default()
    };
    let document = Document {
        blocks: vec![Block::Paragraph(Box::new(paragraph))],
        ..Document::default()
    };
    let (pages, _) = layout_for_editing(&document).unwrap();
    let job = to_pdf(document, "Loom Yard").unwrap();
    let printed = preview(&job).page(0, 4., &Cancel::default()).unwrap();
    let mut lines = 0;
    for item in &pages[0].items {
        let Item::TextLine(a, b, _) = item else {
            continue;
        };
        lines += 1;
        for part in [0.1, 0.3, 0.5, 0.7, 0.9] {
            let x = ((a[0] + (b[0] - a[0]) * part) * 4.) as usize;
            let y = (a[1] * 4.) as usize;
            let at = (y * printed.width as usize + x) * 4;
            let [r, g, b] = [0, 1, 2].map(|i| printed.rgba[at + i]);
            assert!(r > 180 && g < 60 && b < 60, "{item:?}: {r} {g} {b}");
        }
    }
    assert_eq!(lines, 4);
}

/// "Page 1 of 9": the file keeps the count it had when it was saved. Printed
/// is the count of the pages that come out.
#[test]
fn the_number_of_pages_is_the_real_one() {
    let words = |text: &str, field| {
        let run = Run {
            text: text.into(),
            format: Format {
                size: Some(24.),
                field,
                ..Format::default()
            },
            picture: None,
        };
        Paragraph {
            runs: vec![run],
            ..Paragraph::default()
        }
    };
    let document = |total: &str, field| Document {
        blocks: vec![
            Block::Paragraph(Box::new(words("one", None))),
            Block::Break,
            Block::Paragraph(Box::new(words("two", None))),
            Block::Break,
            Block::Paragraph(Box::new(words("three", None))),
        ],
        footer: vec![words(total, field)],
        ..Document::default()
    };
    for margins in [Margins::Document, Margins::Wide] {
        let setup = Setup {
            margins,
            ..Setup::default()
        };
        let print = |total, field| {
            let paper = Paper::new(document(total, field), "Loom Yard".into());
            let job = paper.build(&setup, &Cancel::default()).unwrap();
            assert_eq!(job.sheets.len(), 3);
            preview(&job)
        };
        let stored = print("9", Some(PageField::NumPages));
        let (three, nine) = (print("3", None), print("9", None));
        for page in 0..3 {
            let look = |job: &Preview| job.page(page, 2., &Cancel::default()).unwrap().rgba;
            assert!(look(&stored) == look(&three), "{setup:?}, page {page}");
            assert!(look(&stored) != look(&nine), "{setup:?}, page {page}");
        }
    }
}

/// A file with this body.
fn file(body: &str) -> Document {
    use std::io::{Cursor, Write};
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "word/document.xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    write!(
        zip,
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    )
    .unwrap();
    nosos_core::parse(&zip.finish().unwrap().into_inner()).unwrap()
}

/// In the text itself too, in a paragraph and in a table, and in the digits
/// that were there. The file has other ones stored.
#[test]
fn a_page_number_in_the_text_is_the_real_one() {
    let text = |text: &str| format!("<w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r>");
    let body = |number: &dyn Fn(&str, &str, &str) -> String| {
        let next = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
        let first = format!("<w:p>{}{}</w:p>", text("page "), number("PAGE", "77", "1"));
        let second = format!(
            "<w:tbl><w:tr><w:tc><w:p>{}{}{}</w:p></w:tc></w:tr></w:tbl><w:p/>",
            text("page "),
            number("PAGE", "77", "2"),
            text(" of the book")
        );
        let third = format!(
            "<w:p>{}{}{}{}</w:p>",
            number("PAGE", "٧", "٣"),
            text(" of "),
            number("NUMPAGES", "1", "3"),
            text(" pages")
        );
        file(&format!("{first}{next}{second}{next}{third}"))
    };
    let stored = body(&|field, stored, _| {
        let run = text(stored);
        format!("<w:fldSimple w:instr=\" {field} \">{run}</w:fldSimple>")
    });
    let fields = |doc: &Document| {
        let found = doc.blocks.iter().map(|block| match block {
            Block::Paragraph(p) => p.runs.iter().filter(|r| r.format.field.is_some()).count(),
            Block::Table(rows) => {
                let runs = &rows[0][0].paragraphs[0].runs;
                runs.iter().filter(|r| r.format.field.is_some()).count()
            }
            Block::Break => 0,
        });
        found.sum::<usize>()
    };
    assert_eq!(fields(&stored), 4);
    let typed = body(&|_, _, real| text(real));
    assert_eq!(fields(&typed), 0);
    let print = |doc: &Document| {
        let job = to_pdf(doc.clone(), "Numbers").unwrap();
        assert_eq!(job.sheets.len(), 3);
        preview(&job)
    };
    let (printed, expected) = (print(&stored), print(&typed));
    for page in 0..3 {
        let look = |job: &Preview| job.page(page, 2., &Cancel::default()).unwrap().rgba;
        assert!(look(&printed) == look(&expected), "page {page}");
    }
    // The document itself keeps what the file says.
    assert_eq!(fields(&stored), 4);
}

/// The language is that of the text, as the file has it.
#[test]
fn a_pdf_says_the_language_of_its_text() {
    let paragraph = |text: &str, lang: &str| {
        format!("<w:p><w:r><w:rPr><w:rtl/>{lang}</w:rPr><w:t>{text}</w:t></w:r></w:p>")
    };
    let language = |body: &str| {
        let pdf = to_pdf(file(body), "Language").unwrap().pdf;
        let at = pdf.windows(5).position(|w| w == b"/Lang")?;
        let rest = String::from_utf8_lossy(&pdf[at + 5..(at + 60).min(pdf.len())]).into_owned();
        let tag = rest.trim_start().strip_prefix('(')?.split_once(')')?.0;
        Some(tag.to_owned())
    };
    let tag = |tag: &str| format!(r#"<w:lang w:val="en-US" w:bidi="{tag}"/>"#);
    let persian = paragraph("گزارش سالانه کتابخانه", &tag("fa-IR"));
    assert_eq!(language(&persian).as_deref(), Some("fa-IR"));
    let urdu = paragraph("سالانہ رپورٹ", &tag("ur-PK"));
    assert_eq!(language(&urdu).as_deref(), Some("ur-PK"));
    // The one of most of the text.
    let more = format!("{persian}{persian}{urdu}");
    assert_eq!(language(&more).as_deref(), Some("fa-IR"));
    // Nothing, or something that cannot be, is taken for Arabic.
    for unknown in [String::new(), tag("he-IL"), tag("not a tag")] {
        let body = paragraph("تقرير سنوي", &unknown);
        assert_eq!(language(&body).as_deref(), Some("ar"), "{unknown}");
    }
    let english = paragraph("Annual report", r#"<w:lang w:val="en-GB" w:bidi="ar-SA"/>"#);
    assert_eq!(language(&english).as_deref(), Some("en-GB"));
    assert_eq!(language(&paragraph("Annual report", "")), None);
}

/// What the document says it could not draw is said before printing too.
#[test]
fn a_part_that_is_not_drawn_is_told() {
    let document = Document {
        undrawn: true,
        ..nosos_core::parse(SAMPLES[1].1).unwrap()
    };
    assert!(to_pdf(document, "Loom Yard").unwrap().partial);
}

#[test]
fn margins_and_direction_lay_the_text_out_again() {
    let document = nosos_core::parse(SAMPLES[1].1).unwrap();
    let paper = Paper::new(document, "Loom Yard".into());
    let build = |setup: &Setup| paper.build(setup, &Cancel::default()).unwrap();
    let plain = build(&Setup::default());
    let turned = build(&Setup {
        orientation: Orientation::Landscape,
        ..Setup::default()
    });
    assert!(turned.sheets.iter().all(|(w, h)| w > h));
    assert!(turned.sheets.len() >= plain.sheets.len());
    let wide = build(&Setup {
        margins: Margins::Wide,
        ..Setup::default()
    });
    assert_eq!(wide.sheets[0], plain.sheets[0]);
    assert!(wide.pdf != plain.pdf);
    let cancel = Cancel::default();
    cancel.cancel();
    assert_eq!(
        paper.build(&Setup::default(), &cancel),
        Err(Error::Cancelled)
    );
}

static JOBS: Mutex<Vec<(usize, JobOptions)>> = Mutex::new(vec![]);
struct Notes;
impl Printers for Notes {
    fn list(&self) -> Result<Vec<Printer>> {
        Ok(vec![Printer {
            name: "Office".into(),
            title: "Office".into(),
            default: true,
            duplex: true,
            color: true,
        }])
    }
    fn print(&self, job: &Printout, options: &JobOptions, _: &Cancel) -> Result<()> {
        JOBS.lock()
            .unwrap()
            .push((job.sheets.len(), options.clone()));
        Ok(())
    }
}

fn saved_to() -> PathBuf {
    std::env::temp_dir().join(format!("nosos-print-{}.pdf", std::process::id()))
}

fn ctrl_p(ui: &EditorWindow) {
    let send = |event| ui.window().dispatch_event(event);
    send(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    send(WindowEvent::KeyPressed { text: "p".into() });
    send(WindowEvent::KeyReleased { text: "p".into() });
    send(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
}

fn wait(ui: &EditorWindow, ready: impl Fn(&PrintState<'_>) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    let state = ui.global::<PrintState>();
    loop {
        // The panel comes with the next turn of the event loop.
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(5));
        state.invoke_refresh();
        if ready(&state) {
            return;
        }
        assert!(Instant::now() < end, "never ready");
        std::thread::sleep(Duration::from_millis(5));
    }
}

// A literal copy of the mark sits beside the real one in both files.
fn annotated(word: bool, include: bool) -> Document {
    use std::io::{Cursor, Write};
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut part = |name: &str, xml: &str| {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    };
    if word {
        let ns = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let mark = if include {
            part(
                "word/comments.xml",
                &format!(
                    r#"<w:comments xmlns:w="{ns}"><w:comment w:id="1"><w:p><w:r><w:t>Private note</w:t></w:r></w:p></w:comment></w:comments>"#
                ),
            );
            r#"<w:commentReference w:id="1"/>"#
        } else {
            ""
        };
        part(
            "word/document.xml",
            &format!(
                r#"<w:document xmlns:w="{ns}"><w:body><w:p><w:r><w:t>Keep [1]</w:t>{mark}<w:t> here</w:t></w:r></w:p></w:body></w:document>"#
            ),
        );
    } else {
        let mark = if include {
            "<office:annotation><text:p>Private note</text:p></office:annotation>"
        } else {
            ""
        };
        part(
            "content.xml",
            &format!(
                r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:text><text:p>Keep [*]{mark} here</text:p></office:text></office:body></office:document-content>"#
            ),
        );
    }
    nosos_core::parse(&zip.finish().unwrap().into_inner()).unwrap()
}

#[test]
fn only_comment_marks_and_the_comment_list_leave_the_pdf() {
    for word in [true, false] {
        let doc = annotated(word, true);
        let Block::Paragraph(p) = &doc.blocks[0] else {
            panic!()
        };
        assert_eq!(
            p.runs.iter().filter(|r| r.format.comment_reference).count(),
            1
        );
        assert_eq!(doc.comments.len(), 1);
        let paper = Paper::new(doc, "Review".into());
        let cancel = Cancel::default();
        let pixels = |paper: &Paper, setup: &Setup| {
            let job = paper.build(setup, &cancel).unwrap();
            assert_eq!(job.sheets.len(), 1);
            preview(&job).page(0, 1., &cancel).unwrap().rgba
        };
        let mut setup = Setup::default();
        let original = pixels(&paper, &setup);
        let clean = pixels(&Paper::new(annotated(word, false), "Review".into()), &setup);
        assert!(original != clean);
        setup.options.insert("comments", 0);
        assert!(pixels(&paper, &setup) == clean);
        setup.options.insert("comments", 1);
        assert!(pixels(&paper, &setup) == original);
    }
}

#[test]
fn print_comments_starts_checked_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let edit = EditSession::from_document(annotated(true, true));
    let controller = EditorController::new(edit, None)
        .unwrap()
        .with_desktop(Desktop {
            printers: || Arc::new(Notes),
            ..Desktop::default()
        })
        .attach(&ui);
    ui.show().unwrap();
    let state = ui.global::<PrintState>();
    let row = || {
        state
            .get_rows()
            .iter()
            .find(|r| r.id == "comments")
            .unwrap()
    };
    for (rtl, label) in [(false, "Print comments"), (true, "طباعة التعليقات")] {
        ui.set_ui_rtl(rtl);
        ui.invoke_focus_editor();
        ctrl_p(&ui);
        wait(&ui, |s| s.get_can_save() && !s.get_busy());
        assert_eq!(row().label, label);
        assert!(row().shown && row().checked);
        state.invoke_switch("comments".into(), false);
        wait(&ui, |s| !s.get_busy() && !row().checked);
        state.invoke_close();
        wait(&ui, |s| !s.get_open());
    }
    assert!(!controller.borrow().session().is_dirty());
}

#[test]
fn ctrl_p_prints_and_saves() {
    i_slint_backend_testing::init_no_event_loop();
    files::stand_in_save(|save| {
        assert_eq!(save.name, "Loom Yard.pdf");
        assert_eq!(save.title, "Save as PDF");
        Answer::Files(vec![saved_to()])
    });
    let ui = EditorWindow::new().unwrap();
    let edit = EditSession::open(SAMPLES[1].1).unwrap();
    let controller = EditorController::new(edit, Some(Path::new("Loom Yard.docx").into()))
        .unwrap()
        .with_desktop(Desktop {
            printers: || Arc::new(Notes),
            ..Desktop::default()
        })
        .attach(&ui);
    ui.set_ui_rtl(false);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    let state = ui.global::<PrintState>();
    assert!(!state.get_open());
    // The dark page is only for the screen.
    ui.global::<PageView>().set_choice(1);
    ctrl_p(&ui);
    assert!(state.get_open());
    wait(&ui, |s| {
        !s.get_busy() && s.get_can_print() && s.get_preview().size().width > 0
    });
    assert!(!state.get_rows().iter().any(|row| row.id == "comments"));
    let corner = state.get_preview().to_rgba8().unwrap().as_slice()[0];
    assert_eq!((corner.r, corner.g, corner.b), (255, 255, 255));
    // Typing goes to the window and not into the document, and a file that is
    // dropped there does nothing: this one is not even looked for.
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "x".into() });
    let before = ui.get_notice();
    ui.invoke_dispatch("drop".into(), "nowhere.png".into());
    assert!(!controller.borrow().session().is_dirty());
    assert_eq!(ui.get_notice(), before);
    state.invoke_write("copies".into(), "2".into());
    state.invoke_print();
    wait(&ui, |s| !s.get_open());
    assert_eq!(ui.get_notice(), "Sent to the printer.");
    let jobs = JOBS.lock().unwrap();
    assert_eq!((jobs.len(), jobs[0].1.copies), (1, 2));
    assert_eq!(jobs[0].1.title, "Loom Yard");
    drop(jobs);
    // The keyboard is in the document again.
    assert!(ui.get_editor_has_focus());

    ctrl_p(&ui);
    wait(&ui, |s| s.get_can_save());
    state.invoke_save();
    wait(&ui, |s| !s.get_open());
    let pdf = std::fs::read(saved_to()).unwrap();
    std::fs::remove_file(saved_to()).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(ui.get_notice().starts_with("Saved as "));
    assert!(!controller.borrow().session().is_dirty());

    ctrl_p(&ui);
    wait(&ui, |s| s.get_can_save());
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    assert!(!state.get_open());

    // With a header open the document is printed, not the header alone.
    ui.invoke_command("header".into(), "".into());
    assert!(ui.get_margin().shown);
    ui.invoke_command("print".into(), "".into());
    assert!(state.get_open() && !ui.get_margin().shown);
    state.invoke_close();
    assert!(!state.get_open());

    // Closing with unsaved changes asks where the question can be seen.
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: "x".into() });
    assert!(controller.borrow().session().is_dirty());
    ctrl_p(&ui);
    assert!(state.get_open());
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(!state.get_open() && ui.get_dialog() == "close");
}

static SLOW_JOBS: AtomicUsize = AtomicUsize::new(0);
static STOPPED: AtomicBool = AtomicBool::new(false);
static GO: AtomicBool = AtomicBool::new(false);
/// A printer that takes its time.
struct Slow;
impl Printers for Slow {
    fn list(&self) -> Result<Vec<Printer>> {
        Notes.list()
    }
    fn print(&self, _: &Printout, _: &JobOptions, cancel: &Cancel) -> Result<()> {
        SLOW_JOBS.fetch_add(1, Ordering::SeqCst);
        while !GO.load(Ordering::SeqCst) {
            if let Err(e) = cancel.check() {
                STOPPED.store(true, Ordering::SeqCst);
                return Err(e);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

/// The document behind the print window keeps its text, whatever is pressed,
/// and "Print" does not start again over a job that is running.
#[test]
fn the_document_rests_behind_the_print_window() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let edit = EditSession::open(SAMPLES[1].1).unwrap();
    let controller = EditorController::new(edit, Some(Path::new("Loom Yard.docx").into()))
        .unwrap()
        .with_desktop(Desktop {
            printers: || Arc::new(Slow),
            ..Desktop::default()
        })
        .attach(&ui);
    ui.set_ui_rtl(false);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    ui.invoke_command("all".into(), "".into());
    let state = ui.global::<PrintState>();
    ctrl_p(&ui);
    wait(&ui, |s| !s.get_busy() && s.get_can_print());
    // Save in the title bar, commands of its menu, and what they give the
    // keyboard back to.
    let press = |text: slint::SharedString| {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    };
    for name in ["save", "save-as", "export", "bold", "all"] {
        ui.invoke_dispatch(name.into(), "".into());
        ui.invoke_focus_editor();
        assert_eq!(ui.get_dialog(), "", "{name}");
    }
    assert!(!ui.get_editor_has_focus());
    press("x".into());
    press(Key::Return.into());
    assert!(!controller.borrow().session().is_dirty());
    if !state.get_printing() {
        state.invoke_print();
    }
    wait(&ui, |s| {
        s.get_printing() && SLOW_JOBS.load(Ordering::SeqCst) == 1
    });
    ui.invoke_command("print".into(), "".into());
    ui.invoke_dispatch("print".into(), "".into());
    ctrl_p(&ui);
    press(Key::Return.into());
    assert!(state.get_open() && state.get_printing());
    GO.store(true, Ordering::SeqCst);
    wait(&ui, |s| !s.get_open());
    assert_eq!(ui.get_notice(), "Sent to the printer.");
    assert_eq!(SLOW_JOBS.load(Ordering::SeqCst), 1);
    assert!(!STOPPED.load(Ordering::SeqCst));
    assert!(!controller.borrow().session().is_dirty());
    assert!(ui.get_editor_has_focus());
}

fn press(ui: &EditorWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
}

/// A document with a change that is not saved, and the print window over it.
fn changed_and_printing(
    printers: fn() -> Arc<dyn Printers>,
) -> (EditorWindow, Rc<RefCell<EditorController>>) {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    let edit = EditSession::open(SAMPLES[1].1).unwrap();
    let controller = EditorController::new(edit, Some(Path::new("Loom Yard.docx").into()))
        .unwrap()
        .with_desktop(Desktop {
            printers,
            ..Desktop::default()
        })
        .attach(&ui);
    ui.set_ui_rtl(false);
    ui.show().unwrap();
    ui.invoke_focus_editor();
    press(&ui, "x");
    assert!(controller.borrow().session().is_dirty());
    ctrl_p(&ui);
    wait(&ui, |s| s.get_open() && !s.get_busy() && s.get_can_print());
    (ui, controller)
}

fn close(ui: &EditorWindow) {
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    assert!(ui.window().is_visible());
}

#[test]
fn closing_over_an_idle_print_window_asks_about_the_changes() {
    let (ui, controller) = changed_and_printing(|| Arc::new(Notes));
    close(&ui);
    assert!(!ui.global::<PrintState>().get_open() && ui.get_unsaved_open());
    press(&ui, Key::Escape);
    assert!(!ui.get_unsaved_open() && ui.get_dialog() == "");
    // The keyboard is in the document again.
    assert!(ui.get_editor_has_focus());
    press(&ui, "y");
    assert!(controller.borrow().session().full_text().contains("xy"));
}

static LET_GO: AtomicBool = AtomicBool::new(false);
/// A printer that is not done before it is told.
struct Held;
impl Printers for Held {
    fn list(&self) -> Result<Vec<Printer>> {
        Notes.list()
    }
    fn print(&self, _: &Printout, _: &JobOptions, cancel: &Cancel) -> Result<()> {
        while !LET_GO.load(Ordering::SeqCst) {
            cancel.check()?;
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

#[test]
fn closing_during_a_job_asks_only_about_the_job() {
    let (ui, controller) = changed_and_printing(|| Arc::new(Held));
    let state = ui.global::<PrintState>();
    state.invoke_print();
    wait(&ui, |s| s.get_printing());
    for _ in 0..2 {
        close(&ui);
        assert!(state.get_open() && state.get_asking());
        assert!(!ui.get_unsaved_open() && ui.get_dialog() == "");
    }
    // Should the other question come all the same, it gives way for good.
    ui.invoke_ask_unsaved();
    for _ in 0..3 {
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    }
    assert!(!ui.get_unsaved_open() && ui.get_dialog() == "");
    assert!(state.get_open() && state.get_printing() && state.get_asking());
    LET_GO.store(true, Ordering::SeqCst);
    wait(&ui, |s| !s.get_open());
    assert_eq!(ui.get_notice(), "Sent to the printer.");
    assert!(!ui.get_unsaved_open() && ui.window().is_visible());
    assert!(controller.borrow().session().is_dirty());
    // Now it is about the changes.
    close(&ui);
    assert!(ui.get_unsaved_open());
}

/// The print window at twice the size, in both languages and appearances.
/// Alone in its process, for the renderer.
#[test]
#[ignore = "writes PNG files; set NOSOS_PRINT_OUT"]
fn print_window_captures() {
    use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
    let folder = PathBuf::from(std::env::var_os("NOSOS_PRINT_OUT").unwrap());
    std::fs::create_dir_all(&folder).unwrap();
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        mock_time: true,
        threading: false,
        renderer_name: Some("software".into()),
    })))
    .unwrap();
    let desktop = || Desktop {
        printers: || Arc::new(Notes),
        ..Default::default()
    };
    for arabic in [false, true] {
        let (name, bytes) = SAMPLES[usize::from(!arabic)];
        let ui = EditorWindow::new().unwrap();
        let _controller = EditorController::new(
            EditSession::open(bytes).unwrap(),
            Some(PathBuf::from(name).with_extension("docx")),
        )
        .unwrap()
        .with_desktop(desktop())
        .attach(&ui);
        ui.set_ui_rtl(arabic);
        ui.show().unwrap();
        let window = ui.window();
        let size = slint::PhysicalSize::new(2720, 1680);
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
        window.set_size(size);
        window.dispatch_event(WindowEvent::Resized {
            size: size.to_logical(2.),
        });
        ui.invoke_focus_editor();
        ctrl_p(&ui);
        for (look, dark) in [("dark", true), ("light", false)] {
            ui.set_dark(dark);
            wait(&ui, |s| {
                !s.get_busy() && s.get_can_print() && s.get_preview().size().width > 0
            });
            let shot = ui.window().take_snapshot().unwrap();
            assert_eq!((shot.width(), shot.height()), (2720, 1680));
            let name = format!("window-{}-{look}@2x.png", if arabic { "ar" } else { "en" });
            let file = folder.join(name);
            let file = std::io::BufWriter::new(std::fs::File::create(file).unwrap());
            let mut png = png::Encoder::new(file, shot.width(), shot.height());
            png.set_color(png::ColorType::Rgba);
            let mut png = png.write_header().unwrap();
            png.write_image_data(shot.as_bytes()).unwrap();
        }
        ui.hide().unwrap();
    }
}

#[test]
fn page_background_and_arabic_watermark_are_painted_on_paper() {
    let mut doc = EditSession::new_blank(true).document().clone();
    doc.design.paper = Some([255, 240, 220]);
    doc.design.border = Some([30, 40, 50]);
    doc.design.watermark = Some(nosos_core::Watermark::Text("مسودة".into()));
    let job = to_pdf(doc.clone(), "Proof").unwrap();
    let printed = preview(&job).page(0, 1., &Cancel::default()).unwrap();
    let pages = layout_for_editing(&doc).unwrap().0;
    let shown = nosos_render::render_checked(&pages[0], 1., &AtomicBool::new(false))
        .unwrap()
        .pixmap;
    for rgba in [&printed.rgba[..], shown.data()] {
        let near = |rgb: [u8; 3]| {
            rgba.as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[..3].iter().zip(rgb).all(|(a, b)| a.abs_diff(b) < 5))
                .count()
        };
        assert!(near([255, 240, 220]) > 10000);
        assert!(near([210; 3]) > 100);
    }
}

#[test]
fn repeated_table_fill_reaches_screen_and_print_on_every_page() {
    let mut edit = EditSession::new_blank(true);
    let block = edit.insert_table(0, 120, 2).unwrap();
    edit.set_cell_text(block, 0, 0, "عنوان").unwrap();
    edit.toggle_table_header(block, 0..2).unwrap();
    let mut doc = edit.document().clone();
    let Block::Table(rows) = &mut doc.blocks[block] else {
        panic!()
    };
    for cell in rows[..2].iter_mut().flatten() {
        cell.fill = Some([210, 40, 90]);
    }
    let (pages, _) = layout_for_editing(&doc).unwrap();
    let job = to_pdf(doc, "Table").unwrap();
    assert!(pages.len() >= 3);
    assert_eq!(job.sheets.len(), pages.len());
    let pdf = preview(&job);
    for (i, page) in pages.iter().enumerate() {
        let printed = pdf.page(i, 1., &Cancel::default()).unwrap();
        let shown = nosos_render::render_checked(page, 1., &AtomicBool::new(false))
            .unwrap()
            .pixmap;
        for rgba in [&printed.rgba[..], shown.data()] {
            assert!(
                rgba.as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[0] > 180 && p[1] < 65 && p[2] < 120)
                    .count()
                    > 500
            );
        }
    }
}

#[test]
fn embedded_svg_has_the_same_red_fill_on_screen_and_in_pdf() {
    let svg=br#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="red"/></svg>"#;
    let mut doc = Document::default();
    doc.blocks.push(Block::Paragraph(Box::new(Paragraph {
        format: Format::default(),
        runs: vec![Run {
            text: "\u{fffc}".into(),
            format: Format::default(),
            picture: Some(nosos_core::Picture {
                width: 64.,
                height: 64.,
                data: Some(Arc::from(&svg[..])),
                alt: "Red square".into(),
                ..Default::default()
            }),
        }],
    })));
    let (pages, _) = layout_for_editing(&doc).unwrap();
    let rendered = nosos_render::render_checked(&pages[0], 1., &AtomicBool::new(false)).unwrap();
    assert!(!rendered.partial);
    let shown = rendered.pixmap;
    assert!(shown
        .pixels()
        .iter()
        .any(|p| p.red() > 240 && p.green() < 10));
    let job = to_pdf(doc, "Vector").unwrap();
    assert!(!job.partial);
    let printed = preview(&job).page(0, 1., &Cancel::default()).unwrap();
    assert!(printed
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[0] > 240 && p[1] < 10));
}

#[test]
fn local_links_have_pdf_destinations() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(
        nosos_core::edit::DocPos::new(0, 0),
        "follow me",
        None,
        false,
    )
    .unwrap();
    edit.set_bookmark("Here", Some(((0, None), 7))).unwrap();
    edit.set_link(
        &[nosos_core::edit::TextMatch {
            at: (0, None),
            start: 0,
            end: 6,
        }],
        None,
        Some("#Here"),
        None,
    )
    .unwrap();
    let output = to_pdf(edit.document().clone(), "Links").unwrap();
    let text = String::from_utf8_lossy(&output.pdf);
    assert!(text.contains("/S /GoTo /D ["));
    assert!(!text.contains("NOSOS.INVALID"));
    let _ = preview(&output);
}

#[test]
fn chart_and_pen_export_without_a_raster_image() {
    use nosos_core::{
        artwork::{Artwork, Chart, Ink},
        edit::{DocPos, EditSession},
    };
    let mut s = EditSession::new_blank(true);
    let chart = Chart::read("column", "أ;ب\nشرق;7;4", true).unwrap();
    s.insert_picture(DocPos::new(0, 0), Artwork::Chart(chart).picture(220., 140.))
        .unwrap();
    let ink = Ink {
        points: vec![[1., 1.], [12., 6.], [45., 1.]],
        color: [140, 50, 10],
        width: 2.,
        highlighter: false,
    };
    s.insert_picture(DocPos::new(0, 3), Artwork::Ink(vec![ink]).picture(50., 12.))
        .unwrap();
    let pdf = to_pdf(s.document().clone(), "رسم").unwrap();
    assert!(!pdf.partial);
    assert!(!String::from_utf8_lossy(&pdf.pdf).contains("/Subtype /Image"));
    let page = preview(&pdf).page(0, 1., &Cancel::default()).unwrap();
    let (pixels, remainder) = page.rgba.as_chunks::<4>();
    assert!(remainder.is_empty());
    assert!(pixels.iter().any(|v| v[2] > 170 && v[0] < 80));
}

#[test]
fn exported_line_numbers_ink_the_section_margin_without_changing_body_text() {
    for rtl in [false, true] {
        let mut doc = Document::default();
        doc.section.rtl = Some(rtl);
        doc.section.line_numbers = Some(Default::default());
        doc.blocks.push(Block::Paragraph(Box::new(Paragraph {
            runs: vec![Run {
                text: "Word".into(),
                format: Format {
                    text_scale: Some(150),
                    ..Default::default()
                },
                picture: None,
            }],
            ..Default::default()
        })));
        let print = |d| {
            preview(&to_pdf(d, "Numbered").unwrap())
                .page(0, 2., &Cancel::default())
                .unwrap()
        };
        let on = print(doc.clone());
        doc.section.line_numbers = None;
        let off = print(doc);
        let mut changed = 0;
        for (i, (a, b)) in on
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(off.rgba.as_chunks::<4>().0)
            .enumerate()
        {
            if a != b {
                let x = i as u32 % on.width;
                assert!(if rtl { x > on.width - 108 } else { x < 108 });
                changed += 1;
            }
        }
        assert!(changed > 5);
    }
}

#[test]
fn decorated_arabic_uses_the_same_paths_on_paper() {
    use nosos_core::typography::{Effects, Warp};
    let paragraph = Paragraph {
        runs: vec![Run {
            text: "سلام".into(),
            picture: None,
            format: Format {
                art: Some(Warp::Wave),
                size: Some(32.),
                cs_size: Some(32.),
                effects: Some(Arc::new(Effects {
                    gradient: Some([[220, 0, 0], [0, 0, 220]]),
                    outline: Some(([30, 70, 160], 1.)),
                    shadow: Some(([150; 3], [2., 2.])),
                    reflection: Some(2.),
                    glow: Some(([40, 120, 210], 2.)),
                })),
                ..Default::default()
            },
        }],
        ..Default::default()
    };
    let doc = Document {
        blocks: vec![Block::Paragraph(Box::new(paragraph))],
        ..Default::default()
    };
    let job = to_pdf(doc, "Effects").unwrap();
    let pixels = preview(&job).page(0, 2., &Cancel::default()).unwrap();
    assert!(pixels
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .any(|p| p[2] > 140 && p[0] < 100));
}

/// A line of a table of contents has the page its heading is printed on, in a
/// paragraph and in a table.
#[test]
fn a_page_reference_is_printed_with_the_real_page() {
    let text = |text: &str| format!("<w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r>");
    let next = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
    let body = |number: &dyn Fn(&str, &str, &str) -> String| {
        let place = |id: usize, name: &str| {
            format!(
                r#"<w:p><w:bookmarkStart w:id="{id}" w:name="{name}"/>{}<w:bookmarkEnd w:id="{id}"/></w:p>"#,
                text(name)
            )
        };
        file(&format!(
            "<w:p>{}{}</w:p><w:tbl><w:tr><w:tc><w:p>{}{}</w:p></w:tc></w:tr></w:tbl>{next}{}{next}{}",
            text("One "),
            number("_Toc1", "7", "2"),
            text("Two "),
            number("_Toc2", "٧", "٣"),
            place(1, "_Toc1"),
            place(2, "_Toc2")
        ))
    };
    let stored = body(&|name, stored, _| {
        let run = text(stored);
        format!(r#"<w:fldSimple w:instr=" PAGEREF {name} \h ">{run}</w:fldSimple>"#)
    });
    let typed = body(&|_, _, real| text(real));
    let print = |doc: &Document| {
        let job = to_pdf(doc.clone(), "Contents").unwrap();
        assert_eq!(job.sheets.len(), 3);
        preview(&job)
    };
    let (printed, expected) = (print(&stored), print(&typed));
    let look = |job: &Preview| job.page(0, 2., &Cancel::default()).unwrap().rgba;
    assert!(look(&printed) == look(&expected));
}

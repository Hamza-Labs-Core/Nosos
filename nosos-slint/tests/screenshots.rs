// SPDX-License-Identifier: MPL-2.0
//! Screenshots of the editor and the viewer, drawn by the app's own software
//! renderer without opening a window:
//!
//! `NOSOS_SHOTS=<folder> cargo test -p nosos-slint --test screenshots -- --ignored`
//!
//! Arabic and English, dark and light, and a tooltip on a ribbon button.
use i_slint_core::{accessibility::AccessibleStringProperty, items::ItemRc, window::WindowInner};
use nosos_core::edit::EditSession;
use nosos_slint::{EditorController, EditorWindow, ViewerWindow};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PlatformError, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, PhysicalSize, Rgb8Pixel,
};
use std::{ops::ControlFlow, path::Path, rc::Rc, time::Duration};

const WIDTH: u32 = 1440;
const HEIGHT: u32 = 900;

thread_local! {
    static CLOCK: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn duration_since_start(&self) -> Duration {
        CLOCK.get()
    }

    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

fn save(window: &MinimalSoftwareWindow, path: &Path) {
    slint::platform::update_timers_and_animations();
    let size = window.size();
    let (width, height) = (size.width, size.height);
    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    let file = std::fs::File::create(path).expect("create screenshot");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(&bytes))
        .expect("write screenshot");
    println!("{}", path.display());
}

/// The middle of the first visible element whose accessible label starts
/// with `label`.
fn find(window: &slint::Window, label: &str) -> Option<(f32, f32)> {
    let inner = WindowInner::from_pub(window);
    ItemRc::new_root(inner.component()).visit_descendants(|item| {
        let named = item
            .accessible_string_property(AccessibleStringProperty::Label)
            .is_some_and(|s| s.starts_with(label));
        if named && item.is_visible() {
            let middle = item.map_to_native_window(item.geometry().center());
            ControlFlow::Break((middle.x, middle.y))
        } else {
            ControlFlow::Continue(())
        }
    })
}

/// Rest the pointer on the control for longer than the tooltip delay.
fn hover(window: &slint::Window, label: &str) {
    let (x, y) = find(window, label).unwrap_or_else(|| panic!("no control {label:?}"));
    window.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(x, y),
    });
    slint::platform::update_timers_and_animations();
    CLOCK.set(CLOCK.get() + Duration::from_millis(700));
    slint::platform::update_timers_and_animations();
}

fn away(window: &slint::Window) {
    window.dispatch_event(WindowEvent::PointerExited);
    slint::platform::update_timers_and_animations();
}

#[test]
#[ignore = "writes PNG files; set NOSOS_SHOTS"]
fn screenshots() {
    let Some(folder) = std::env::var_os("NOSOS_SHOTS") else {
        return;
    };
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder).unwrap();
    let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(surface.clone()))).unwrap();
    surface.set_size(PhysicalSize::new(WIDTH, HEIGHT));

    let editor = EditorWindow::new().unwrap();
    let controller = EditorController::new(EditSession::new_blank(true), None)
        .unwrap()
        .attach(&editor);
    let view = editor.global::<nosos_slint::PageView>();
    view.on_remember(|_| {});
    view.set_choice(-1);
    editor.show().unwrap();
    for text in [
        "مكتبة الواحة  |  تقرير الربع الأول",
        "Oasis Library   •   First quarter review",
        "شهدت فروع المكتبة زيادة في الإقبال بعد تمديد ساعات العمل مساءً.",
        "Visits rose across the network after evening hours were extended.",
        "القراءة في الحي  |  Community reading",
        "استضافت الفروع ثماني ورش للقراءة شارك فيها ٢٤٠ طالبًا.",
        "Eight workshops brought 240 students to their local branches.",
        "الإعارة  |  Circulation",
        "ارتفعت إعارة الكتب من ٣٢٠٠ كتاب في يناير إلى ٤١٠٠ في مارس.",
        "Loans climbed from 3,200 books in January to 4,100 in March.",
        "خطة الربع القادم  |  Next quarter",
        "تبدأ خدمة المكتبة المتنقلة في أبريل بزيارة ثلاث مدارس كل أسبوع.",
        "In April the mobile library will visit three schools each week.",
    ] {
        let rtl = !text.is_ascii() && !text.starts_with("Oasis");
        editor.invoke_dispatch(if rtl { "rtl" } else { "ltr" }.into(), "".into());
        let heading = if text.contains("  |  ") { "2" } else { "0" };
        editor.invoke_dispatch("heading".into(), heading.into());
        editor.invoke_dispatch("text".into(), text.into());
        editor.invoke_dispatch("enter".into(), "".into());
    }
    let outputs = || {
        use nosos_core::write::{export_text, write_docx, ExportFormat};
        let state = controller.borrow();
        let doc = state.session().document();
        (
            write_docx(doc).unwrap(),
            export_text(doc, ExportFormat::Html).unwrap(),
            state.session().full_text(),
        )
    };
    let original = outputs();
    for (name, rtl, dark) in [
        ("ar-dark", true, true),
        ("ar-light", true, false),
        ("en-dark", false, true),
        ("en-light", false, false),
    ] {
        if editor.get_ui_rtl() != rtl {
            editor.invoke_dispatch("language".into(), "".into());
        }
        if editor.get_dark() != dark {
            editor.invoke_dispatch("theme".into(), "".into());
        }
        slint::platform::update_timers_and_animations();
        CLOCK.set(CLOCK.get() + Duration::from_millis(250));
        let path = folder.join(format!("library-{name}.png"));
        save(&surface, &path);
        assert!(original == outputs());
        if dark {
            let state = editor.get_state();
            for id in 1..=3 {
                view.invoke_choose(id);
                slint::platform::update_timers_and_animations();
                assert_eq!(view.get_active(), id);
                let after = editor.get_state();
                assert_eq!(
                    (state.page, state.x, state.y),
                    (after.page, after.x, after.y)
                );
                assert!(original == outputs());
                view.invoke_choose(0);
                slint::platform::update_timers_and_animations();
                assert_eq!(view.get_active(), 0);
            }
        }
        if !dark {
            let tokens = editor.global::<nosos_slint::Tokens>();
            let actual = std::fs::read(&path).unwrap();
            tokens.set_document_chrome(false);
            save(&surface, &path);
            assert!(actual == std::fs::read(&path).unwrap());
            tokens.set_document_chrome(true);
        }
    }
    hover(editor.window(), "Bold");
    save(&surface, &folder.join("editor-en-light-tooltip.png"));
    away(editor.window());
    editor.invoke_dispatch("language".into(), "".into());
    editor.set_more_open(true);
    hover(editor.window(), "تراجع");
    save(&surface, &folder.join("editor-ar-light-tooltip.png"));
    away(editor.window());
    editor.hide().unwrap();
    reports(&surface, folder);
    samples(&surface, folder);

    let viewer = ViewerWindow::new().unwrap();
    viewer.set_dark(true);
    let embedded = viewer.global::<nosos_slint::PageView>();
    embedded.invoke_choose(2);
    assert!(!embedded.get_available());
    assert_eq!(embedded.get_active(), 0);
    nosos_slint::attach_chrome(&viewer);
    embedded.set_choice(-1);
    viewer.set_doc_title("تقرير.docx".into());
    viewer.set_pages(2);
    viewer.set_paper_width(595.);
    viewer.set_paper_height(842.);
    viewer.on_raster(|_, _, _, _| {
        let mut page = slint::SharedPixelBuffer::<Rgb8Pixel>::new(8, 8);
        page.make_mut_slice().fill(Rgb8Pixel::new(255, 255, 255));
        slint::Image::from_rgb8(page)
    });
    viewer.show().unwrap();
    for (name, rtl, dark) in [
        ("ar-dark", true, true),
        ("ar-light", true, false),
        ("en-dark", false, true),
        ("en-light", false, false),
    ] {
        viewer.set_rtl(rtl);
        viewer.set_dark(dark);
        save(&surface, &folder.join(format!("viewer-{name}.png")));
    }
    hover(viewer.window(), "Zoom in");
    save(&surface, &folder.join("viewer-en-light-tooltip.png"));
    viewer.hide().unwrap();
}

// The JPEG is an original, generated illustration for this fictional report.
fn samples(surface: &MinimalSoftwareWindow, folder: &Path) {
    use nosos_core::{Block, Cell, Format, Paragraph, Picture, Run};
    use slint::platform::{Key, PointerEventButton};
    let mut doc = EditSession::new_blank(false).document().clone();
    let para = |text: &str, format: Format| Paragraph {
        format: Format::default(),
        runs: vec![Run {
            text: text.into(),
            format,
            picture: None,
        }],
    };
    let heading = |text: &str, size, color| {
        Block::Paragraph(Box::new(para(
            text,
            Format {
                size: Some(size),
                color: Some(color),
                bold: true,
                ..Default::default()
            },
        )))
    };
    let rows = [
        ["Month   /   الشهر", "Loans   /   الإعارة"],
        ["January   /   يناير", "3,200"],
        ["February   /   فبراير", "3,650"],
        ["March   /   مارس", "4,100"],
    ];
    let table = rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            row.into_iter()
                .enumerate()
                .map(|(column, s)| Cell {
                    column,
                    span: 1,
                    rows: 1,
                    width: Some(210.),
                    border: Some([83, 121, 151]),
                    fill: Some(if i == 0 {
                        [177, 209, 232]
                    } else if i % 2 == 1 {
                        [219, 237, 246]
                    } else {
                        [234, 244, 241]
                    }),
                    paragraphs: vec![para(
                        s,
                        Format {
                            bold: i == 0,
                            ..Default::default()
                        },
                    )],
                    ..Default::default()
                })
                .collect()
        })
        .collect();
    let mut photo = para("￼", Format::default());
    photo.runs[0].picture = Some(Picture {
        data: Some(include_bytes!("library.jpg").as_slice().into()),
        width: 186.,
        height: 124.,
        anchor: None,
        source: "library.jpg".into(),
    });
    doc.blocks = vec![
        heading("مكتبة الواحة  |  Oasis Library", 22., [21, 58, 104]),
        heading(
            "تقرير الربع الأول  |  First quarter review",
            16.,
            [9, 98, 90],
        ),
        Block::Paragraph(Box::new(para(
            "Visits rose after evening hours were extended.",
            Format::default(),
        ))),
        Block::Paragraph(Box::new(photo)),
        heading("الإعارة  |  Books borrowed", 15., [34, 76, 152]),
        Block::Table(table),
        Block::Paragraph(Box::new(para(
            "Monthly loans grew by 28%.",
            Format {
                highlight: Some([255, 238, 110]),
                ..Default::default()
            },
        ))),
        Block::Paragraph(Box::new(para(
            "مواعيد الورش  |  Workshop calendar",
            Format {
                link: Some("https://example.org/library".into()),
                underline: true,
                color: Some([5, 62, 180]),
                ..Default::default()
            },
        ))),
    ];
    let ui = EditorWindow::new().unwrap();
    let ctrl = EditorController::new(EditSession::from_document(doc), None)
        .unwrap()
        .attach(&ui);
    let view = ui.global::<nosos_slint::PageView>();
    view.on_remember(|_| {});
    view.set_choice(-1);
    ui.show().unwrap();
    if !ui.get_dark() {
        ui.invoke_dispatch("theme".into(), "".into());
    }
    let original = || {
        let c = ctrl.borrow();
        let doc = c.session().document();
        let page = nosos_core::layout(doc).unwrap();
        nosos_render::render_checked(&page[0], 1., &std::sync::atomic::AtomicBool::new(false))
            .unwrap()
            .pixmap
            .data()
            .to_vec()
    };
    let baseline = original();
    let source = || {
        let c = ctrl.borrow();
        let doc = c.session().document();
        let Block::Paragraph(p) = &doc.blocks[3] else {
            unreachable!()
        };
        let photo = p.runs[0].picture.as_ref().unwrap();
        assert_eq!(
            photo.data.as_deref().unwrap(),
            include_bytes!("library.jpg").as_slice()
        );
        c.session().full_text()
    };
    let copied = source();
    for (lang, rtl) in [("en", false), ("ar", true)] {
        if ui.get_ui_rtl() != rtl {
            ui.invoke_dispatch("language".into(), "".into());
        }
        view.set_choice(-1);
        for (id, name) in [
            (-1, "white"),
            (1, "graphite"),
            (2, "slate"),
            (3, "warm-charcoal"),
        ] {
            view.set_choice(id);
            save(surface, &folder.join(format!("paper-{lang}-{name}.png")));
            assert!(original() == baseline);
            assert_eq!(source(), copied);
        }
        let (x, y) = find(
            ui.window(),
            if rtl {
                "عرض الصفحة"
            } else {
                "Page view"
            },
        )
        .unwrap();
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        ui.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        ui.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        save(surface, &folder.join(format!("paper-{lang}-menu.png")));
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Escape.into(),
        });
        ui.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Escape.into(),
        });
    }
    ui.hide().unwrap();
}

// Open the same files that readers can try, choosing Graphite only in dark captures.
fn reports(surface: &MinimalSoftwareWindow, folder: &Path) {
    for (lang, name, bytes) in [
        (
            "ar",
            "دار الخزف.docx",
            include_bytes!("../../docs/دار الخزف.docx").as_slice(),
        ),
        (
            "en",
            "Loom Yard.docx",
            include_bytes!("../../docs/Loom Yard.docx").as_slice(),
        ),
    ] {
        let session = EditSession::open(bytes).unwrap();
        let pages = nosos_core::layout(session.document()).unwrap();
        assert_eq!(pages.len(), 1, "{name}");
        let ui = EditorWindow::new().unwrap();
        let _controller = EditorController::new(session, Some(name.into()))
            .unwrap()
            .attach(&ui);
        let view = ui.global::<nosos_slint::PageView>();
        view.on_remember(|_| {});
        view.set_choice(-1);
        ui.show().unwrap();
        if ui.get_ui_rtl() != (lang == "ar") {
            ui.invoke_dispatch("language".into(), "".into());
        }
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            let mode = if dark { 1 } else { -1 };
            view.set_choice(mode);
            let size = slint::LogicalSize::new(1280., 800.);
            for (view_name, scale_factor) in [("editor", 1.), ("retina", 2.)] {
                surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
                let physical = size.to_physical(scale_factor);
                surface.set_size(physical);
                surface.dispatch_event(WindowEvent::Resized { size });
                ui.invoke_command("paper-preview".into(), "".into());
                save(
                    surface,
                    &folder.join(format!("{view_name}-{lang}-{theme}.png")),
                );
                assert_eq!(surface.size(), physical);
                // The renderer rounds the scale to the nearest 1/128.
                let scale = (1.24 * scale_factor * 128.).round() / 128.;
                assert_eq!(
                    ui.get_paper().size().width,
                    (pages[0].width * scale).ceil() as u32
                );
            }
            assert_eq!(view.get_active(), mode.max(0));
            let stop = std::sync::atomic::AtomicBool::new(false);
            let rendered = match maktab_kit::paper::theme(mode) {
                None => nosos_render::render_checked(&pages[0], 4., &stop),
                Some(p) => nosos_render::render_display(
                    &pages[0],
                    4.,
                    &stop,
                    p.page,
                    |c, marked| if marked { p.marked_ink(c) } else { p.ink(c) },
                    |c, marked| if marked { p.marker(c) } else { p.shading(c) },
                ),
            }
            .unwrap();
            assert!(!rendered.partial);
            let page = rendered.pixmap;
            assert_eq!((page.width(), page.height()), (2480, 2400));
            let file =
                std::fs::File::create(folder.join(format!("report-{lang}-{theme}.png"))).unwrap();
            let mut encoder =
                png::Encoder::new(std::io::BufWriter::new(file), page.width(), page.height());
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(page.data())
                .unwrap();
            // Fit this report in the short window with the editor's zoom commands.
            let compact = slint::LogicalSize::new(1024., 700.);
            surface.set_size(compact.to_physical(2.));
            surface.dispatch_event(WindowEvent::Resized { size: compact });
            for _ in 0..3 {
                ui.invoke_dispatch("zoom".into(), "-10".into());
            }
            assert_eq!(ui.get_state().zoom, 70);
            save(surface, &folder.join(format!("compact-{lang}-{theme}.png")));
            assert_eq!(surface.size(), PhysicalSize::new(2048, 1400));
            surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1. });
            for _ in 0..3 {
                ui.invoke_dispatch("zoom".into(), "10".into());
            }
            assert_eq!(ui.get_state().zoom, 100);
            surface.set_size(PhysicalSize::new(WIDTH, HEIGHT));
        }
        ui.hide().unwrap();
    }
}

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
    let mut pixels = vec![Rgb8Pixel::default(); (WIDTH * HEIGHT) as usize];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, WIDTH as usize);
    });
    let file = std::fs::File::create(path).expect("create screenshot");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), WIDTH, HEIGHT);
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
        let path = folder.join(format!("editor-{name}.png"));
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
    hover(editor.window(), "تراجع");
    save(&surface, &folder.join("editor-ar-light-tooltip.png"));
    away(editor.window());
    editor.hide().unwrap();

    let viewer = ViewerWindow::new().unwrap();
    nosos_slint::attach_chrome(&viewer);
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

// SPDX-License-Identifier: MPL-2.0
//! The question before a link opens shows all of the address, from its start,
//! in Arabic and English. Drawn by the app's own renderer without a window;
//! `NOSOS_SHOTS=<folder>` also keeps the pictures.
use i_slint_core::{accessibility::AccessibleStringProperty, items::ItemRc, window::WindowInner};
use nosos_core::{edit::EditSession, Block, Paragraph, Run};
use nosos_slint::{EditorController, EditorWindow};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PlatformError, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, PhysicalSize, Rgb8Pixel,
};
use std::{ops::ControlFlow, rc::Rc};

const WIDTH: u32 = 1200;
const HEIGHT: u32 = 800;

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

/// Left, top, width and height of the text on screen.
fn place(window: &slint::Window, text: &str) -> Option<[f32; 4]> {
    let root = ItemRc::new_root(WindowInner::from_pub(window).component());
    root.visit_descendants(|item| {
        let named = item
            .accessible_string_property(AccessibleStringProperty::Label)
            .is_some_and(|s| s == text);
        if named && item.is_visible() {
            let own = item.geometry();
            let at = item.map_to_native_window(own.origin);
            ControlFlow::Break([at.x, at.y, own.width(), own.height()])
        } else {
            ControlFlow::Continue(())
        }
    })
}

fn draw(surface: &MinimalSoftwareWindow, name: &str) {
    slint::platform::update_timers_and_animations();
    let mut pixels = vec![Rgb8Pixel::default(); (WIDTH * HEIGHT) as usize];
    surface.request_redraw();
    surface.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, WIDTH as usize);
    });
    let Some(folder) = std::env::var_os("NOSOS_SHOTS") else {
        return;
    };
    std::fs::create_dir_all(&folder).unwrap();
    let path = std::path::Path::new(&folder).join(format!("link-{name}.png"));
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, WIDTH, HEIGHT);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(&bytes))
        .unwrap();
}

#[test]
fn a_long_address_is_shown_whole_from_its_start() {
    let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(surface.clone()))).unwrap();
    surface.set_size(PhysicalSize::new(WIDTH, HEIGHT));
    let short = "https://example.org/".to_owned();
    let medium = format!("https://example.org.sign-in.test/{}", "a1".repeat(80));
    let long = format!("https://example.org.sign-in.test/{}", "a1".repeat(1000));
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks = [&short, &medium, &long]
        .map(|url| {
            let mut run = Run {
                text: "link".into(),
                format: Default::default(),
                picture: None,
            };
            run.format.link = Some(url.as_str().into());
            Block::Paragraph(Box::new(Paragraph {
                runs: vec![run],
                format: Default::default(),
            }))
        })
        .to_vec();
    let ui = EditorWindow::new().unwrap();
    let _editor = EditorController::new(EditSession::from_document(doc), None)
        .unwrap()
        .attach(&ui);
    ui.show().unwrap();
    let send = |command: &str, value: &str| ui.invoke_dispatch(command.into(), value.into());
    for rtl in [false, true] {
        if ui.get_ui_rtl() != rtl {
            send("language", "");
        }
        let language = if rtl { "ar" } else { "en" };
        let mut tops = vec![];
        let mut heights = vec![];
        for (i, (name, url)) in [("short", &short), ("medium", &medium), ("long", &long)]
            .into_iter()
            .enumerate()
        {
            send("block", &i.to_string());
            send("link", "");
            assert_eq!(ui.get_dialog(), "link");
            draw(&surface, &format!("{name}-{language}"));
            let [x, y, width, height] = place(ui.window(), url).expect("the address");
            // It begins at the left edge of the question in both languages.
            assert!(x > 340. && x + width < 860., "{language} {x} {width}");
            tops.push((x, y));
            heights.push(height);
            if name == "long" {
                // The rest is reached by scrolling, and the next question
                // starts at the beginning again.
                ui.window().dispatch_event(WindowEvent::PointerScrolled {
                    position: LogicalPosition::new(x + 20., y + 20.),
                    delta_x: 0.,
                    delta_y: -100_000.,
                });
                draw(&surface, &format!("end-{language}"));
                let end = place(ui.window(), url).expect("the address")[1] + height;
                assert!((y + 40. ..y + 92.).contains(&end), "{language} {y} {end}");
                send("cancel", "");
                draw(&surface, &format!("closed-{language}"));
                send("link", "");
                draw(&surface, &format!("again-{language}"));
                assert_eq!(place(ui.window(), url).unwrap()[1], y);
            }
            send("cancel", "");
        }
        assert!(tops.iter().all(|at| *at == tops[0]), "{tops:?}");
        // One line, then as many as it takes: nothing is cut.
        assert!(heights[1] >= heights[0] * 2.5, "{heights:?}");
        assert!(heights[2] >= heights[1] * 8., "{heights:?}");
    }
}

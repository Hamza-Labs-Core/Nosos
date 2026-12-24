// SPDX-License-Identifier: MPL-2.0
//! Pictures of Settings, help, the title bar and the question before help opens
//! the website, at 2x, drawn by the app's own renderer without a window:
//!
//! `NOSOS_SHOTS=<folder> cargo test -p nosos-slint --test settings_shots -- --ignored`
use maktab_kit::{
    settings,
    shared::{Choices, Language, Theme},
};
use nosos_core::edit::EditSession;
use nosos_slint::{
    EditorController, EditorWindow, HelpWindow, MaktabHelp, MaktabSettings, SettingsWindow,
};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PlatformError, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalSize, Rgb8Pixel,
};
use std::{cell::RefCell, path::PathBuf, rc::Rc};

/// Every window has a surface of its own, in the order they were made.
#[derive(Clone, Default)]
struct Headless(Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>);
impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        self.0.borrow_mut().push(window.clone());
        Ok(window)
    }
}
impl Headless {
    /// Draw a window at 2x, and keep the rows from the top that are asked for.
    fn draw(&self, window: usize, size: (f32, f32), rows: f32, file: PathBuf) {
        let window = self.0.borrow()[window].clone();
        let logical = LogicalSize::new(size.0, size.1);
        let scale_factor = 2.;
        window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
        window.set_size(logical.to_physical(scale_factor));
        window.dispatch_event(WindowEvent::Resized { size: logical });
        slint::platform::update_timers_and_animations();
        let size = window.size();
        let mut pixels = vec![Rgb8Pixel::default(); (size.width * size.height) as usize];
        // Twice: what follows from the first layout is on the second.
        for _ in 0..2 {
            slint::platform::update_timers_and_animations();
            window.request_redraw();
            window.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, size.width as usize);
            });
        }
        let height = size.height.min((rows * scale_factor) as u32);
        pixels.truncate((size.width * height) as usize);
        let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
        let output = std::io::BufWriter::new(std::fs::File::create(&file).unwrap());
        let mut encoder = png::Encoder::new(output, size.width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut w| w.write_image_data(&bytes))
            .unwrap();
        println!("{}", file.display());
    }
}

/// `settings-{settings,help,titlebar,question}-{ar,en}-{dark,light}.png`.
#[test]
#[ignore = "writes PNG files; set NOSOS_SHOTS"]
fn settings_and_help() {
    let Some(folder) = std::env::var_os("NOSOS_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&folder).unwrap();
    let windows = Headless::default();
    slint::platform::set_platform(Box::new(windows.clone())).unwrap();
    settings::start_in(None, Choices::default());
    let ui = EditorWindow::new().unwrap();
    let _editor = EditorController::new(EditSession::new_blank(false), None)
        .unwrap()
        .with_spelling(false)
        .attach(&ui);
    ui.show().unwrap();
    ui.global::<MaktabSettings>().invoke_open();
    ui.global::<MaktabHelp>().invoke_open("".into());
    let chosen = settings::window::<SettingsWindow>().unwrap();
    let help = settings::window::<HelpWindow>().unwrap();
    assert_eq!(windows.0.borrow().len(), 3);
    for (lang, language) in [("ar", Language::Arabic), ("en", Language::English)] {
        for (name, theme) in [("dark", Theme::Dark), ("light", Theme::Light)] {
            settings::change(Choices {
                language: Some(language),
                theme: Some(theme),
                ..Choices::default()
            });
            slint::platform::update_timers_and_animations();
            let file = |what: &str| folder.join(format!("settings-{what}-{lang}-{name}.png"));
            let editor = (1360., 840.);
            windows.draw(0, editor, 40., file("titlebar"));
            let height = chosen.global::<MaktabSettings>().get_needed();
            windows.draw(1, (580., height), height, file("settings"));
            // The page about these settings, as a reader finds it.
            ui.global::<MaktabHelp>()
                .invoke_open("settings-and-themes".into());
            windows.draw(2, (940., 660.), 660., file("help"));
            help.global::<MaktabHelp>().invoke_online();
            assert_eq!(ui.get_dialog(), "link");
            windows.draw(0, editor, editor.1, file("question"));
            ui.invoke_dispatch("cancel".into(), "".into());
        }
    }
}

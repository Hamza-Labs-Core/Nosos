// SPDX-License-Identifier: MPL-2.0
//! Exercise the real editor scene with the same software renderer as the desktop.
use maktab_kit::{
    settings,
    shared::{Choices, Language, Theme},
};
use nosos_slint::{
    nosos_core::edit::EditSession, EditorController, EditorWindow, PageView, Tokens,
};
use slint::{
    platform::{
        self,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
    ComponentHandle, PhysicalSize, Rgb8Pixel, SharedPixelBuffer,
};
use std::rc::Rc;

struct Headless(Rc<MinimalSoftwareWindow>);
impl platform::Platform for Headless {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

#[test]
fn mirrored_maktab_shell_and_live_paper() {
    // A start with no choice made before, and none of this test left behind.
    let settings = std::env::temp_dir().join(format!("nosos-shell-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&settings);
    for name in ["APPDATA", "XDG_CONFIG_HOME"] {
        std::env::set_var(name, &settings);
    }
    let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    platform::set_platform(Box::new(Headless(surface.clone()))).unwrap();
    settings::start_in(
        None,
        Choices {
            language: Some(Language::Arabic),
            theme: Some(Theme::Light),
            ..Choices::default()
        },
    );
    let ui = EditorWindow::new().unwrap();
    EditorController::new(EditSession::new_blank(true), None)
        .unwrap()
        .with_recent(&settings)
        .attach(&ui);
    ui.show().unwrap();
    ui.window().set_size(PhysicalSize::new(1360, 840));
    let draw = || {
        platform::update_timers_and_animations();
        ui.window().request_redraw();
        let mut frame = SharedPixelBuffer::<Rgb8Pixel>::new(1360, 840);
        assert!(surface.draw_if_needed(|renderer| {
            renderer.render(frame.make_mut_slice(), 1360);
        }));
        frame
    };
    let check = |frame: &SharedPixelBuffer<Rgb8Pixel>, x: usize, y: usize, rgb: u32| {
        let pixel = frame.as_slice()[1360 * y + x];
        let [_, r, g, b] = rgb.to_be_bytes();
        assert_eq!([pixel.r, pixel.g, pixel.b], [r, g, b], "at ({x}, {y})");
    };
    assert!(!ui.get_inspector_open());
    let compact = draw();
    // With the inspector closed the paper is centred in the wider workspace.
    check(&compact, 50, 500, 0xedf0f5);
    check(&compact, 250, 500, 0xffffff);
    ui.invoke_dispatch("inspector".into(), "".into());
    assert!(ui.get_inspector_open());
    let blank = draw();
    // The Maktab title bar, first without its cloth, and the ribbon under it.
    let bar = |cloth: &SharedPixelBuffer<Rgb8Pixel>, card: u32| {
        ui.global::<Tokens>().set_bar_graphics(false);
        let plain = draw();
        check(&plain, 700, 2, card);
        ui.global::<Tokens>().set_bar_graphics(true);
        let row = 1360 * 2 + 20..1360 * 3 - 20;
        let differs = row.filter(|&i| cloth.as_slice()[i] != plain.as_slice()[i]);
        assert!(differs.count() > 1200, "the title bar has no cloth");
    };
    bar(&blank, 0xffffff);
    check(&blank, 700, 39, 0xdce2ea);
    check(&blank, 700, 60, 0xe8ecf2);
    // The outline pane on the right, the stage and the sheet.
    check(&blank, 1340, 500, 0xffffff);
    check(&blank, 270, 500, 0xedf0f5);
    check(&blank, 650, 500, 0xffffff);
    // The first inspector field is pinned at the top, even on a tall window.
    check(&blank, 50, 145, 0xe8ecf2);
    check(&blank, 50, 500, 0xffffff);
    ui.invoke_dispatch("text".into(), "نصوص Nosos".into());
    assert!(ui.get_notice().is_empty(), "{}", ui.get_notice());
    assert!(ui.get_state().dirty);
    assert_eq!(ui.get_state().words, 2);
    let edited = draw();
    let changed = (190..280)
        .flat_map(|y| (350..990).map(move |x| y * 1360 + x))
        .filter(|&i| edited.as_slice()[i] != blank.as_slice()[i])
        .count();
    if changed <= 45 {
        let ink = (90..808)
            .flat_map(|y| (245..1087).map(move |x| (x, y)))
            .filter(|&(x, y)| edited.as_slice()[y * 1360 + x].r < 140)
            .collect::<Vec<_>>();
        let state = ui.get_state();
        panic!("Only {changed} pixels changed on the first line. Stage ink spans {:?} to {:?} ({} pixels), caret ({}, {}), paper {:?}",
            ink.first(),ink.last(),ink.len(),state.x,state.y,ui.get_paper().size());
    }
    ui.invoke_dispatch("theme".into(), "".into());
    ui.invoke_dispatch("language".into(), "".into());
    let dark = draw();
    // The whole chrome changes theme, title bar included.
    bar(&dark, 0x1b1e24);
    check(&dark, 700, 60, 0x21252d);
    check(&dark, 20, 500, 0x1b1e24);
    check(&dark, 234, 500, 0x191c22);
    // The sheet is dark too, until white is chosen.
    check(&dark, 650, 500, 0x393a3c);
    check(&dark, 1300, 500, 0x1c1f26);
    ui.global::<PageView>().invoke_choose(0);
    ui.invoke_command("paper-preview".into(), "".into());
    let white = draw();
    check(&white, 650, 500, 0xffffff);
    check(&white, 1300, 500, 0x1c1f26);
    ui.hide().unwrap();
    // The next window keeps the white sheet.
    let next = EditorWindow::new().unwrap();
    let _controller = EditorController::new(EditSession::new_blank(true), None)
        .unwrap()
        .with_recent(&settings)
        .attach(&next);
    assert!(next.global::<PageView>().get_choice() < 0);
    // The choice is with the shared settings, here in memory: the folder of the
    // app may not exist at all.
    let _ = std::fs::remove_dir_all(&settings);
}

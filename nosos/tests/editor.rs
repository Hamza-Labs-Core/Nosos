// SPDX-License-Identifier: MPL-2.0
//! Exercise the real editor scene with the same software renderer as the desktop.
use nosos_slint::{nosos_core::edit::EditSession, EditorController, EditorWindow};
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
    let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    platform::set_platform(Box::new(Headless(surface.clone()))).unwrap();
    let ui = EditorWindow::new().unwrap();
    ui.set_ui_rtl(true);
    EditorController::new(EditSession::new_blank(true), None)
        .unwrap()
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
    let check = |frame: &SharedPixelBuffer<Rgb8Pixel>, x: usize, y: usize, gray: u8| {
        let pixel = frame.as_slice()[1360 * y + x];
        assert_eq!([pixel.r, pixel.g, pixel.b], [gray; 3], "at ({x}, {y})");
    };
    let blank = draw();
    check(&blank, 1340, 500, 0);
    check(&blank, 250, 500, 245);
    check(&blank, 650, 500, 255);
    // The first inspector field is pinned at the top, even on a tall window.
    check(&blank, 50, 145, 250);
    check(&blank, 50, 500, 255);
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
    check(&dark, 20, 500, 0);
    check(&dark, 280, 500, 13);
    // Only the workspace changes theme. The sheet stays white, like the viewer.
    check(&dark, 650, 500, 255);
    check(&dark, 1300, 500, 20);
    ui.hide().unwrap();
}

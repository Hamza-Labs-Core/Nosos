// SPDX-License-Identifier: MPL-2.0
use nosos_slint::ViewerWindow;
use slint::{
    platform::{
        self,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
    },
    ComponentHandle, Image, PhysicalSize, Rgb8Pixel, SharedPixelBuffer,
};
use std::{cell::RefCell, rc::Rc};

struct Headless(Rc<MinimalSoftwareWindow>);
impl platform::Platform for Headless {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}
#[test]
fn visible_pages_are_lazy() {
    let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    platform::set_platform(Box::new(Headless(surface.clone()))).unwrap();
    let viewer = ViewerWindow::new().unwrap();
    viewer.set_paper_width(600.);
    viewer.set_paper_height(800.);
    viewer.set_pages(100);
    let requests = Rc::new(RefCell::new(vec![]));
    let seen = requests.clone();
    viewer.on_raster(move |i, k, _, _| {
        seen.borrow_mut().push((i, k));
        Image::from_rgb8(SharedPixelBuffer::<Rgb8Pixel>::new(2, 2))
    });
    viewer.show().unwrap();
    viewer.window().set_size(PhysicalSize::new(960, 720));
    viewer.window().request_redraw();
    let mut buffer = SharedPixelBuffer::<Rgb8Pixel>::new(960, 720);
    assert!(surface.draw_if_needed(|renderer| {
        renderer.render(buffer.make_mut_slice(), 960);
    }));
    let requested = requests.borrow();
    assert!(
        requested.iter().any(|&(i, k)| i == 0 && k > 0.5),
        "{requested:?}"
    );
    assert!(requested.iter().any(|&(_, k)| k < 0.25));
    assert!(requested.iter().all(|&(i, _)| i < 20), "{requested:?}");
    viewer.hide().unwrap();
}

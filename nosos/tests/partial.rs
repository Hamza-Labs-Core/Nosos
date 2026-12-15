// SPDX-License-Identifier: MPL-2.0
// The warning for a page shown with part of it left out, through the window
// the application opens and the software renderer. There is one test here:
// a process has one Slint platform.
use nosos_slint::{Session, PARTIAL_NOTICE};
use slint::{
    platform::{
        self,
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        WindowEvent,
    },
    ComponentHandle, LogicalPosition, PhysicalSize, Rgb8Pixel, SharedPixelBuffer,
};
use std::{
    rc::Rc,
    sync::{mpsc, Mutex},
    time::{Duration, Instant},
};

const WIDTH: u32 = 960;
const HEIGHT: u32 = 720;
/// The page rail, with a margin. It lies on the right in the Arabic layout.
const RAIL: u32 = 140;

type Task = Box<dyn FnOnce() + Send>;
/// What other threads ask the event loop to run. The test runs it by hand.
struct Proxy(Mutex<mpsc::Sender<Task>>);
impl platform::EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        Ok(())
    }
    fn invoke_from_event_loop(&self, event: Task) -> Result<(), slint::EventLoopError> {
        self.0
            .lock()
            .unwrap()
            .send(event)
            .map_err(|_| slint::EventLoopError::EventLoopTerminated)
    }
}
struct Headless {
    window: Rc<MinimalSoftwareWindow>,
    tasks: Mutex<mpsc::Sender<Task>>,
    start: Instant,
}
impl platform::Platform for Headless {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn new_event_loop_proxy(&self) -> Option<Box<dyn platform::EventLoopProxy>> {
        let sender = self.tasks.lock().unwrap().clone();
        Some(Box::new(Proxy(Mutex::new(sender))))
    }
    fn duration_since_start(&self) -> Duration {
        self.start.elapsed()
    }
}
/// The event loop of the test: queued calls, timers and change handlers, a frame.
struct Stage {
    window: Rc<MinimalSoftwareWindow>,
    tasks: mpsc::Receiver<Task>,
    frame: SharedPixelBuffer<Rgb8Pixel>,
}
impl Stage {
    fn turn(&mut self) {
        while let Ok(task) = self.tasks.try_recv() {
            task()
        }
        platform::update_timers_and_animations();
        let frame = &mut self.frame;
        let _drawn = self.window.draw_if_needed(|renderer| {
            renderer.render(frame.make_mut_slice(), WIDTH as usize);
        });
    }
    /// Run until `done`, then a little longer so the frame shows the result.
    fn until(&mut self, what: &str, done: impl Fn() -> bool) {
        let start = Instant::now();
        loop {
            self.turn();
            if done() {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        self.settle()
    }
    fn settle(&mut self) {
        for _ in 0..20 {
            self.turn();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    /// Whether the warning bar is drawn above the pages. The rail is left
    /// out: the small page there carries a mark of the same colour.
    fn bar(&self, rtl: bool) -> bool {
        let columns = if rtl {
            0..(WIDTH - RAIL) as usize
        } else {
            RAIL as usize..WIDTH as usize
        };
        self.frame
            .as_slice()
            .chunks(WIDTH as usize)
            .any(|row| {
                row[columns.clone()]
                    .iter()
                    .any(|p| (p.r, p.g, p.b) == (0xff, 0xf1, 0xc2))
            })
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            }
        }
    }
    !crc
}
/// An archive of stored entries.
fn zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = vec![];
    let mut directory = vec![];
    for (name, data) in parts {
        let offset = out.len() as u32;
        // The fields a local header and a directory entry share.
        let mut fields = vec![];
        fields.extend_from_slice(&20u16.to_le_bytes()); // version needed
        fields.extend_from_slice(&0u16.to_le_bytes()); // flags
        fields.extend_from_slice(&0u16.to_le_bytes()); // stored
        fields.extend_from_slice(&0u16.to_le_bytes()); // time
        fields.extend_from_slice(&0x21u16.to_le_bytes()); // 1 January 1980
        fields.extend_from_slice(&crc32(data).to_le_bytes());
        fields.extend_from_slice(&(data.len() as u32).to_le_bytes());
        fields.extend_from_slice(&(data.len() as u32).to_le_bytes());
        fields.extend_from_slice(&(name.len() as u16).to_le_bytes());
        fields.extend_from_slice(&0u16.to_le_bytes()); // extra field
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&fields);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(data);
        directory.extend_from_slice(b"PK\x01\x02");
        directory.extend_from_slice(&20u16.to_le_bytes()); // made by
        directory.extend_from_slice(&fields);
        directory.extend_from_slice(&0u16.to_le_bytes()); // comment
        directory.extend_from_slice(&0u16.to_le_bytes()); // disk
        directory.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        directory.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
    }
    let start = out.len() as u32;
    let count = parts.len() as u16;
    out.extend_from_slice(&directory);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes()); // this disk
    out.extend_from_slice(&0u16.to_le_bytes()); // directory disk
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&(directory.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment
    out
}
/// A sound PNG header for a picture of 5000 by 5000 pixels: larger than the
/// renderer decodes, so every raster of its page has it left out.
fn oversized_png() -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend_from_slice(&crc32(&body).to_be_bytes());
    }
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = vec![];
    header.extend_from_slice(&5000u32.to_be_bytes());
    header.extend_from_slice(&5000u32.to_be_bytes());
    // Eight bits of grey, deflate, adaptive filtering, no interlace.
    header.extend_from_slice(&[8, 0, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &header);
    chunk(&mut png, b"IDAT", &[]);
    chunk(&mut png, b"IEND", &[]);
    png
}
/// Six pages. The first holds the picture that cannot be shown.
fn document() -> Vec<u8> {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="urn:relationships" xmlns:a="urn:drawing" xmlns:wp="urn:wp""#;
    let mut body = String::from(
        r#"<w:p><w:r><w:t>first</w:t></w:r><w:r><w:drawing><wp:inline><wp:extent cx="1270000" cy="1270000"/><a:blip r:embed="i"/></wp:inline></w:drawing></w:r></w:p>"#,
    );
    for page in 2..=6 {
        body.push_str(&format!(
            r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p><w:r><w:t>page {page}</w:t></w:r></w:p>"#
        ));
    }
    let main = format!(
        r#"<w:document {ns}><w:body>{body}<w:sectPr><w:pgSz w:w="12240" w:h="15840"/></w:sectPr></w:body></w:document>"#
    );
    zip(&[
        ("word/document.xml", main.as_bytes()),
        (
            "word/_rels/document.xml.rels",
            br#"<Relationships><Relationship Id="i" Target="media/i.png"/></Relationships>"#,
        ),
        ("word/media/i.png", &oversized_png()),
    ])
}
#[allow(deprecated)]
fn wheel(window: &slint::Window, delta_y: f32) {
    window.dispatch_event(WindowEvent::PointerScrolled {
        position: LogicalPosition::new(300., 400.),
        delta_x: 0.,
        delta_y,
    });
}

#[test]
fn partial_page_warning_follows_what_is_on_screen() {
    let (sender, tasks) = mpsc::channel();
    let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    platform::set_platform(Box::new(Headless {
        window: surface.clone(),
        tasks: Mutex::new(sender),
        start: Instant::now(),
    }))
    .unwrap();
    let session = Session::open(&document()).unwrap();
    assert!(session.pages().len() >= 4, "{} pages", session.pages().len());
    let win = nosos_slint::window(session).unwrap();
    win.show().unwrap();
    win.window().set_size(PhysicalSize::new(WIDTH, HEIGHT));
    win.window().request_redraw();
    let mut stage = Stage {
        window: surface,
        tasks,
        frame: SharedPixelBuffer::new(WIDTH, HEIGHT),
    };
    let warned = || win.get_partial_notice();

    // The first page is in view and its picture is left out.
    assert!(!warned(), "a warning before anything was drawn");
    stage.until("the warning for the first page", warned);
    assert!(stage.bar(true), "the warning is set but not drawn");

    // The warning is in the language of the interface.
    assert_eq!(win.get_partial_text().as_str(), PARTIAL_NOTICE[1]);
    win.set_rtl(false);
    stage.settle();
    assert_eq!(win.get_partial_text().as_str(), PARTIAL_NOTICE[0]);
    assert!(warned() && stage.bar(false), "no warning in English");
    win.set_rtl(true);
    stage.settle();
    assert!(warned() && stage.bar(true), "no warning back in Arabic");

    // It stays while the page is in view, however far the page is scrolled
    // inside the view, and goes once the page is out of view.
    wheel(win.window(), -200.);
    stage.settle();
    assert!(
        warned() && stage.bar(true),
        "the warning scrolled away with the top of the page"
    );
    wheel(win.window(), -100_000.);
    stage.until("the warning to go with the page", || !warned());
    assert!(!stage.bar(true), "the warning is drawn over whole pages");
    wheel(win.window(), 100_000.);
    stage.until("the warning to come back with the page", warned);
    assert!(stage.bar(true));

    // A new zoom shows the old raster until the page is drawn again. The
    // warning belongs to the raster on screen, so it must not drop meanwhile.
    win.set_zoom(0.5);
    stage.turn();
    assert!(warned(), "the warning dropped while the old raster was shown");
    stage.settle();
    assert!(warned() && stage.bar(true));

    // Zoom, scroll away before the page is drawn, and come back: the render
    // that was dropped is asked for again and the page is not left blank.
    win.set_zoom(1.5);
    stage.turn();
    wheel(win.window(), -100_000.);
    stage.until("the warning to go at the new zoom", || !warned());
    wheel(win.window(), 100_000.);
    stage.until("the warning for the page that came back", warned);
    assert!(stage.bar(true));
    assert_eq!(win.get_error_text().as_str(), "");
    win.hide().unwrap();
}

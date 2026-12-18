// SPDX-License-Identifier: MPL-2.0
// The warning for a page shown with part of it left out, through the window
// the application opens and the software renderer. There is one test here:
// a process has one Slint platform.
use nosos_slint::{Probe, Session, Step, ViewerWindow, PARTIAL_NOTICE};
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
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

const WIDTH: u32 = 960;
const HEIGHT: u32 = 720;
/// A width at which the warning does not fit one line.
const NARROW: u32 = 200;
/// The page rail, with a margin. It lies on the right in the Arabic layout.
const RAIL: usize = 140;
/// A column through the middle of the pages, clear of their text.
const COLUMN: usize = 420;
/// The gap the view leaves between pages: half above each page, half under.
const GAP: usize = 18;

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
type Rgb = (u8, u8, u8);
const AMBER: Rgb = (0xff, 0xf1, 0xc2);
const WHITE: Rgb = (0xff, 0xff, 0xff);
/// The fill of the tip under the pointer.
const TIP: Rgb = (0x2b, 0x2f, 0x36);
/// The warning bar in a frame: the left, top, right and bottom of its fill.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bar {
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
}
impl Bar {
    fn height(&self) -> usize {
        self.bottom - self.top + 1
    }
}
/// The event loop of the test: queued calls, timers and change handlers, a frame.
struct Stage {
    window: Rc<MinimalSoftwareWindow>,
    tasks: mpsc::Receiver<Task>,
    frame: SharedPixelBuffer<Rgb8Pixel>,
    width: usize,
}
impl Stage {
    fn turn(&mut self) {
        while let Ok(task) = self.tasks.try_recv() {
            task()
        }
        platform::update_timers_and_animations();
        let (frame, width) = (&mut self.frame, self.width);
        let _drawn = self.window.draw_if_needed(|renderer| {
            renderer.render(frame.make_mut_slice(), width);
        });
    }
    /// Run until `done` says so of the stage.
    fn wait_for(&mut self, what: &str, done: impl Fn(&Stage) -> bool) {
        let start = Instant::now();
        loop {
            self.turn();
            if done(self) {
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
    /// Run until `done`, then a little longer so the frame shows the result.
    fn until(&mut self, what: &str, done: impl Fn() -> bool) {
        self.wait_for(what, |_| done())
    }
    fn settle(&mut self) {
        for _ in 0..20 {
            self.turn();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn resize(&mut self, win: &ViewerWindow, width: u32, height: u32) {
        self.frame = SharedPixelBuffer::new(width, height);
        self.width = width as usize;
        win.window().set_size(PhysicalSize::new(width, height));
        win.window().request_redraw();
        self.settle()
    }
    fn rows(&self) -> impl Iterator<Item = &[Rgb8Pixel]> {
        self.frame.as_slice().chunks(self.width)
    }
    fn pixel(&self, x: usize, y: usize) -> Rgb {
        let p = self.frame.as_slice()[y * self.width + x];
        (p.r, p.g, p.b)
    }
    /// The warning bar, if it is drawn. A row belongs to it when a quarter
    /// of the row has its fill: the mark on a small page is far narrower.
    fn bar(&self) -> Option<Bar> {
        let mut bar: Option<Bar> = None;
        for (y, row) in self.rows().enumerate() {
            let fill: Vec<usize> = (0..row.len())
                .filter(|&x| (row[x].r, row[x].g, row[x].b) == AMBER)
                .collect();
            if fill.len() * 4 > row.len() {
                let (left, right) = (fill[0], fill[fill.len() - 1]);
                bar = Some(match bar {
                    None => Bar {
                        left,
                        top: y,
                        right,
                        bottom: y,
                    },
                    Some(b) => Bar {
                        left: b.left.min(left),
                        right: b.right.max(right),
                        bottom: y,
                        ..b
                    },
                })
            }
        }
        bar
    }
    /// Pixels of the text inside the bar: darker than its fill and its border.
    fn ink(&self, bar: Bar) -> usize {
        (bar.top..=bar.bottom)
            .flat_map(|y| (bar.left..=bar.right).map(move |x| (x, y)))
            .filter(|&(x, y)| self.pixel(x, y).0 < 160)
            .count()
    }
    /// The lines of text in the bar: each a run of rows that hold text, as
    /// its first and last row.
    fn bands(&self, bar: Bar) -> Vec<(usize, usize)> {
        let mut bands: Vec<(usize, usize)> = vec![];
        for y in bar.top..=bar.bottom {
            if (bar.left..=bar.right).any(|x| self.pixel(x, y).0 < 160) {
                match bands.last_mut() {
                    Some(band) if band.1 + 1 == y => band.1 = y,
                    _ => bands.push((y, y)),
                }
            }
        }
        bands
    }
    /// The first and last column of the bar that hold text.
    fn ink_span(&self, bar: Bar) -> (usize, usize) {
        let columns: Vec<usize> = (bar.left..=bar.right)
            .filter(|&x| (bar.top..=bar.bottom).any(|y| self.pixel(x, y).0 < 160))
            .collect();
        (columns[0], columns[columns.len() - 1])
    }
    /// The first row under the bar with the fill of a mark.
    fn mark_top(&self, bar: Bar) -> usize {
        let height = self.frame.as_slice().len() / self.width;
        (bar.bottom + 3..height)
            .find(|&y| (0..self.width).any(|x| self.pixel(x, y) == AMBER))
            .expect("no mark")
    }
    /// How many pixels have the fill of the tip.
    fn tip(&self) -> usize {
        let p = self.frame.as_slice();
        p.iter().filter(|p| (p.r, p.g, p.b) == TIP).count()
    }
    /// The marks on the small pages: how many pixels of the fill lie under
    /// the bar, and the columns they span.
    fn marks(&self, bar: Bar) -> (usize, usize, usize) {
        let (mut count, mut left, mut right) = (0, usize::MAX, 0);
        for (y, row) in self.rows().enumerate().skip(bar.bottom + 3) {
            for x in 0..row.len() {
                if self.pixel(x, y) == AMBER {
                    count += 1;
                    left = left.min(x);
                    right = right.max(x);
                }
            }
        }
        (count, left, right)
    }
    /// The rows of a column under the bar where a page begins: white under
    /// something else. The toolbar above the bar has white of its own.
    fn page_tops(&self, bar: Bar) -> Vec<usize> {
        let height = self.frame.as_slice().len() / self.width;
        (bar.bottom + 1..height)
            .filter(|&y| self.pixel(COLUMN, y) == WHITE && self.pixel(COLUMN, y - 1) != WHITE)
            .collect()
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

/// The index of the first matching step at or after `from`.
fn step(log: &[(Step, usize, f32, bool)], from: usize, what: Step, scale: f32) -> Option<usize> {
    (from..log.len()).find(|&i| {
        let (kind, page, drawn, thumbnail) = log[i];
        kind == what && page == 0 && !thumbnail && (drawn - scale).abs() < 0.01
    })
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
    assert!(
        session.pages().len() >= 4,
        "{} pages",
        session.pages().len()
    );
    let probe = Arc::new(Probe::recording());
    let win = nosos_slint::window_probed(session, probe.clone()).unwrap();
    win.show().unwrap();
    win.window().set_size(PhysicalSize::new(WIDTH, HEIGHT));
    win.window().request_redraw();
    let mut stage = Stage {
        window: surface,
        tasks,
        frame: SharedPixelBuffer::new(WIDTH, HEIGHT),
        width: WIDTH as usize,
    };
    let warned = || win.get_partial_notice();
    let width = WIDTH as usize;

    // ---- The warning appears with the page, as a bar above the pages.
    assert!(!warned(), "a warning before anything was drawn");
    assert_eq!(stage.bar(), None);
    stage.until("the warning for the first page", warned);
    stage.wait_for("the bar to be drawn", |s| s.bar().is_some());
    let arabic = stage.bar().unwrap();
    assert!(
        arabic.left <= 16 && arabic.right >= width - 17,
        "the bar does not span the view: {arabic:?}"
    );
    assert!(
        (14..=60).contains(&arabic.height()) && arabic.top < 160,
        "the bar is not one line under the toolbar: {arabic:?}"
    );
    // The first page starts under the bar, and its small page is marked in
    // the rail, which is on the right in the Arabic layout.
    stage.wait_for("the first page under the bar", |s| {
        !s.page_tops(arabic).is_empty()
    });
    let book = stage.page_tops(arabic)[0];
    assert!(
        book - arabic.bottom < 24,
        "a gap between the bar and the pages"
    );
    stage.wait_for("the mark on the small page", |s| s.marks(arabic).0 >= 60);
    let (_, left, right) = stage.marks(arabic);
    assert!(
        left > width - RAIL && right < width,
        "the mark is not in the rail on the right: {left}..{right}"
    );
    assert_eq!(win.get_partial_text().as_str(), PARTIAL_NOTICE[1]);
    assert_eq!(
        win.invoke_incomplete_text(0).as_str(),
        "الصفحة 1 غير مكتملة"
    );

    // ---- In English: the words are drawn, and the rail and its mark move left.
    win.set_rtl(false);
    stage.settle();
    assert_eq!(win.get_partial_text().as_str(), PARTIAL_NOTICE[0]);
    assert_eq!(
        win.invoke_incomplete_text(2).as_str(),
        "Page 3 is incomplete"
    );
    assert!(warned(), "no warning in English");
    let english = stage.bar().expect("no bar in English");
    assert_eq!(
        (english.top, english.left, english.right),
        (arabic.top, arabic.left, arabic.right)
    );
    let ink = stage.ink(english);
    assert!(
        ink >= 40,
        "the bar has no text: {ink} dark pixels in {english:?}"
    );
    assert_eq!(
        stage.bands(english).len(),
        1,
        "the wide bar is not one line"
    );
    stage.wait_for("the mark on the left", |s| s.marks(english).0 >= 60);
    let (_, left, right) = stage.marks(english);
    assert!(
        right < RAIL,
        "the mark is not in the rail on the left: {left}..{right}"
    );
    // The pointer on the marked small page brings up the tip, and only then.
    let before = stage.tip();
    let on_page = LogicalPosition::new(left as f32 + 40., stage.mark_top(english) as f32 + 40.);
    win.window()
        .dispatch_event(WindowEvent::PointerMoved { position: on_page });
    stage.settle();
    let tip = stage.tip();
    assert!(
        tip >= before + 500,
        "no tip on the marked page: {before} then {tip}"
    );
    win.window().dispatch_event(WindowEvent::PointerExited);
    stage.settle();
    assert_eq!(stage.tip(), before, "the tip stayed after the pointer left");
    win.set_rtl(true);
    stage.settle();
    assert_eq!(
        stage.bar(),
        Some(arabic),
        "the bar changed after a round trip"
    );

    // ---- The pages do not move when the warning comes and goes. Scroll
    // until the second page begins under the first, then just far enough
    // that the first page leaves the view.
    let mut tops = vec![];
    for _ in 0..80 {
        wheel(win.window(), -40.);
        for _ in 0..3 {
            stage.settle();
            tops = stage.page_tops(arabic);
            if tops.len() >= 2 {
                break;
            }
        }
        if tops.len() >= 2 {
            break;
        }
    }
    assert_eq!(
        tops.len(),
        2,
        "the second page never came into view: {tops:?}"
    );
    // The first page is now cut by the top of the list, so its first row in
    // the frame is the top of the list: half a gap above where it began.
    let view = tops[0];
    assert_eq!(
        book,
        view + GAP / 2,
        "the list does not begin under the bar"
    );
    assert!(
        warned() && stage.bar() == Some(arabic),
        "the warning scrolled away"
    );
    let second = tops[1];
    // The first page ends a gap above the second. Six rows more and it is out.
    let past = second - GAP - view + 6;
    wheel(win.window(), -(past as f32));
    stage.until("the warning to go with the page", || !warned());
    stage.wait_for("the bar to go", |s| s.bar().is_none());
    assert_eq!(
        stage.page_tops(arabic),
        [second - past],
        "the pages moved when the warning went"
    );
    // Nothing of the first page is left: from the top of the list down to
    // the second page there is only the gap.
    for y in view..second - past {
        assert_ne!(
            stage.pixel(COLUMN, y),
            WHITE,
            "row {y} still shows the first page"
        );
    }
    // Back up by the same amount: the page and the warning return in place.
    wheel(win.window(), past as f32);
    stage.until("the warning to come back with the page", warned);
    stage.wait_for("the bar to come back", |s| s.bar() == Some(arabic));
    assert_eq!(
        stage.page_tops(arabic),
        tops,
        "the pages moved when the warning came back"
    );

    // ---- Far away and back.
    wheel(win.window(), -100_000.);
    stage.until("the warning to go at the end", || !warned());
    stage.wait_for("the bar to go at the end", |s| s.bar().is_none());
    wheel(win.window(), 100_000.);
    stage.until("the warning at the top again", warned);
    stage.wait_for("the bar at the top again", |s| s.bar() == Some(arabic));

    // ---- A new zoom shows the old raster until the page is drawn again.
    // The warning belongs to the raster on screen and must not drop meanwhile.
    win.set_zoom(0.5);
    stage.turn();
    assert!(
        warned(),
        "the warning dropped while the old raster was shown"
    );
    stage.until("the page to be drawn at the new zoom", || {
        step(&probe.log(), 0, Step::Completed, 0.5).is_some()
    });
    assert!(warned() && stage.bar() == Some(arabic));

    // ---- A render that is given up is asked for again and finished. The
    // worker is kept waiting on the first page, so nothing here is a race.
    probe.hold(Some(0));
    let before = probe.log().len();
    win.set_zoom(1.5);
    stage.until("the worker to take the page at the new zoom", || {
        step(&probe.log(), before, Step::Started, 1.5).is_some()
    });
    let started = step(&probe.log(), before, Step::Started, 1.5).unwrap();
    // Scrolled out of view while it is on the worker: it is abandoned.
    wheel(win.window(), -100_000.);
    stage.until("the worker to give the page up", || {
        step(&probe.log(), started, Step::Abandoned, 1.5).is_some()
    });
    let log = probe.log();
    let abandoned = step(&log, started, Step::Abandoned, 1.5).unwrap();
    assert_eq!(
        step(&log, before, Step::Completed, 1.5),
        None,
        "the page was finished, not given up: {log:?}"
    );
    // Back in view: it is asked for again, taken again and finished.
    wheel(win.window(), 100_000.);
    stage.until("the page to be asked for again", || {
        step(&probe.log(), started + 1, Step::Requested, 1.5).is_some()
    });
    probe.hold(None);
    stage.until("the page to be drawn at the new zoom", || {
        step(&probe.log(), abandoned, Step::Completed, 1.5).is_some()
    });
    let log = probe.log();
    let again = step(&log, abandoned, Step::Started, 1.5).expect("not taken again");
    let completed = step(&log, abandoned, Step::Completed, 1.5).unwrap();
    assert!(
        again < completed,
        "finished without being taken again: {log:?}"
    );
    assert_eq!(win.get_error_text().as_str(), "");
    stage.until("the warning for the page that came back", warned);

    // ---- A narrow window: the warning wraps and is not cut.
    win.set_rtl(false);
    stage.settle();
    stage.resize(&win, NARROW, HEIGHT);
    stage.wait_for("the bar in the narrow window", |s| s.bar().is_some());
    let narrow = stage.bar().unwrap();
    assert!(
        narrow.right < NARROW as usize && narrow.right - narrow.left > NARROW as usize / 2,
        "the bar does not fit the narrow window: {narrow:?}"
    );
    assert!(
        narrow.height() >= english.height() + 8,
        "the warning did not wrap: {narrow:?} against {english:?}"
    );
    assert!(stage.ink(narrow) >= 40, "the wrapped warning has no text");
    // The text is on several lines, each whole, with the fill of the bar
    // around them: above the first, under the last and on both sides.
    let lines = stage.bands(narrow);
    assert!(
        lines.len() >= 2,
        "the warning is not on several lines: {lines:?}"
    );
    assert!(
        lines.iter().all(|line| line.1 - line.0 >= 4),
        "a line of the warning is cut: {lines:?} in {narrow:?}"
    );
    let (first, last) = (lines[0], lines[lines.len() - 1]);
    assert!(
        first.0 >= narrow.top + 2 && last.1 + 2 <= narrow.bottom,
        "the warning runs out of its bar: {lines:?} in {narrow:?}"
    );
    let (left, right) = stage.ink_span(narrow);
    assert!(
        left >= narrow.left + 2 && right + 2 <= narrow.right,
        "the warning is cut at the side: {left}..{right} in {narrow:?}"
    );
    assert!(
        narrow.bottom + 1 < HEIGHT as usize,
        "the bar runs out of the window"
    );
    assert!(warned());
    win.hide().unwrap();
}

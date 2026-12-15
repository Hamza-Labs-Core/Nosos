// SPDX-License-Identifier: MPL-2.0
// Peak memory of the parser on packages built to make the XML tree as large
// as possible. This binary holds one test: the allocator counts every thread.
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Cursor, Write};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use zip::{write::SimpleFileOptions, ZipWriter};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
fn grow(bytes: usize) {
    let live = LIVE.fetch_add(bytes, Relaxed) + bytes;
    PEAK.fetch_max(live, Relaxed);
}
// SAFETY: every call is passed to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grow(layout.size())
        }
        p
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            grow(layout.size())
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        unsafe { System.dealloc(p, layout) };
        LIVE.fetch_sub(layout.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, layout, size) };
        if !q.is_null() {
            // Both blocks can exist while the contents move.
            grow(size);
            LIVE.fetch_sub(layout.size(), Relaxed);
        }
        q
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

const MB: usize = 1024 * 1024;
/// Just under the 8 MB an entry may hold, so four of them fit a 32 MB package.
const PART: usize = 8 * MB - 128 * 1024;

fn repeat(unit: &str, bytes: usize) -> String {
    unit.repeat(bytes / unit.len())
}
/// A package whose four XML parts are all in memory at once, each filled with `filler`.
fn package(filler: &str) -> Vec<u8> {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    for (name, open, close) in [
        (
            "word/document.xml",
            format!("<w:document {ns}><w:body>"),
            "</w:body></w:document>",
        ),
        ("word/styles.xml", format!("<w:styles {ns}>"), "</w:styles>"),
        (
            "word/numbering.xml",
            format!("<w:numbering {ns}>"),
            "</w:numbering>",
        ),
        (
            "word/settings.xml",
            format!("<w:settings {ns}>"),
            "</w:settings>",
        ),
    ] {
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(open.as_bytes()).unwrap();
        zip.write_all(filler.as_bytes()).unwrap();
        zip.write_all(close.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn parts_share_one_memory_budget() {
    // Sixty-four empty attributes on every element: the most attribute
    // records a byte of markup can ask for.
    let attributes: String = (0..64).map(|i| format!(r#" a{i}="""#)).collect();
    let element = format!("<w:x{attributes}/>");
    // The strict parser reserves an attribute record for every `=` and a node
    // record for every `<`, wherever they are.
    let equals = format!("<w:t>{}</w:t>", "=".repeat(PART));
    let comment = format!("<!--{}-->", "<".repeat(PART));
    // An element that declares a namespace copies the scope it inherits.
    let depth = 40;
    let mut scope = String::new();
    for level in 0..depth {
        scope.push_str("<w:x");
        for i in 0..60 {
            scope.push_str(&format!(r#" xmlns:n{level}_{i}="urn:n""#))
        }
        scope.push('>');
    }
    let room = PART - 2 * scope.len();
    scope.push_str(&repeat(r#"<w:x xmlns:z="urn:z"/>"#, room));
    scope.push_str(&"</w:x>".repeat(depth));

    let mut report = String::new();
    let mut worst = 0;
    for (name, filler) in [
        ("64 attributes an element", repeat(&element, PART)),
        ("text of equals signs", equals),
        ("comment of angle brackets", comment),
        ("deep namespace scope", scope),
    ] {
        let bytes = package(&filler);
        assert!(bytes.len() > 31 * MB && bytes.len() <= 32 * MB, "{name}");
        drop(filler);
        let before = LIVE.load(Relaxed);
        PEAK.store(before, Relaxed);
        let result = nosos_core::parse(&bytes).map(|d| d.truncated);
        let peak = PEAK.load(Relaxed).saturating_sub(before);
        report.push_str(&format!(
            "memory: {name}: peak {:.1} MB over a {:.1} MB package, parse {result:?}\n",
            peak as f64 / MB as f64,
            bytes.len() as f64 / MB as f64,
        ));
        assert_eq!(result, Ok(true), "{name}: the cut was not reported");
        worst = worst.max(peak);
    }
    // Written directly so that the figures show in the log of a passing run.
    std::io::stderr().write_all(report.as_bytes()).unwrap();
    assert!(
        worst < 160 * MB,
        "peak memory during parse was {} MB\n{report}",
        worst / MB
    );
}

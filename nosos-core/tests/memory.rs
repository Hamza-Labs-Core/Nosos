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
/// The four parts held in memory together until the end of the parse.
const HELD: [&str; 4] = [
    "word/document.xml",
    "word/styles.xml",
    "word/numbering.xml",
    "word/settings.xml",
];
/// The package relationships and the notes beside the body and the styles:
/// before they were charged to the same total, each had an allowance of its own.
const BESIDE: [&str; 4] = [
    "_rels/.rels",
    "word/document.xml",
    "word/styles.xml",
    "word/footnotes.xml",
];
/// Sixty-four empty attributes on one element: the most attribute records a
/// byte of markup can ask for.
fn element() -> String {
    let attributes: String = (0..64).map(|i| format!(r#" a{i}="""#)).collect();
    format!("<w:x{attributes}/>")
}
/// One main part near the 24 MB an entry may hold.
fn attributes() -> String {
    repeat(&element(), 20 * MB)
}
/// More nodes than one part may have.
fn nodes() -> String {
    "<a/>".repeat(2_450_000)
}
/// The same with an end tag each, which is a second `<` for every node.
fn paired_nodes() -> String {
    "<a></a>".repeat(2_450_000)
}
/// An ordinary long report: 20,000 paragraphs of ninety nodes each.
fn dense() -> String {
    let look = "<w:b/><w:bCs/><w:i/><w:iCs/><w:noProof/><w:strike/><w:snapToGrid/>";
    let run = |text: &str| {
        format!(r#"<w:r><w:rPr>{look}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    let runs: String = ["Row", " of", " many", " small", " runs", " with"]
        .map(run)
        .concat();
    let open = format!("<w:p><w:pPr><w:widowControl/><w:kinsoku/><w:wordWrap/><w:overflowPunct/><w:topLinePunct/><w:autoSpaceDE/><w:autoSpaceDN/><w:adjustRightInd/><w:contextualSpacing/><w:mirrorIndents/><w:snapToGrid/></w:pPr>{runs}");
    (0..20_000)
        .map(|i| format!("{open}{}</w:p>", run(&format!(" number {i}"))))
        .collect()
}
/// A name, what fills the main part, and whether the reader has to cut it.
type Whole = (&'static str, fn() -> String, bool);

/// The most memory that opening the file takes, and whether it was cut.
fn opened(name: &str, bytes: &[u8], report: &mut String) -> (usize, nosos_core::Result<bool>) {
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let result = nosos_core::parse(bytes).map(|d| d.truncated);
    let peak = PEAK.load(Relaxed).saturating_sub(before);
    report.push_str(&format!(
        "memory: {name}: peak {:.1} MB over a {:.1} MB package, parse {result:?}\n",
        peak as f64 / MB as f64,
        bytes.len() as f64 / MB as f64,
    ));
    (peak, result)
}
/// A package of XML parts, each filled with `filler`.
fn package(names: &[&str], filler: &str) -> Vec<u8> {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    for name in names {
        let (open, close) = match *name {
            "word/document.xml" => (
                format!("<w:document {ns}><w:body>"),
                "</w:body></w:document>",
            ),
            "_rels/.rels" => (format!("<Relationships {ns}>"), "</Relationships>"),
            _ => (format!("<w:part {ns}>"), "</w:part>"),
        };
        zip.start_file(
            *name,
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
    let element = element();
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
    for (name, parts, filler) in [
        ("64 attributes an element", HELD, repeat(&element, PART)),
        (
            "64 attributes an element, with package relationships and notes",
            BESIDE,
            repeat(&element, PART),
        ),
        ("text of equals signs", HELD, equals),
        ("comment of angle brackets", HELD, comment),
        ("deep namespace scope", HELD, scope),
    ] {
        let bytes = package(&parts, &filler);
        assert!(bytes.len() > 31 * MB && bytes.len() <= 32 * MB, "{name}");
        drop(filler);
        let (peak, result) = opened(name, &bytes, &mut report);
        assert_eq!(result, Ok(true), "{name}: the cut was not reported");
        worst = worst.max(peak);
    }
    // One main part as large as an entry may be, which takes all of its
    // allowance by itself.
    let whole: [Whole; 4] = [
        ("a full part of 64 attributes an element", attributes, true),
        ("a full part of empty elements", nodes, true),
        ("a full part of elements with end tags", paired_nodes, true),
        ("20,000 dense paragraphs", dense, false),
    ];
    let mut worst_whole = 0;
    for (name, filler, cut) in whole {
        let bytes = package(&["word/document.xml"], &filler());
        assert!(bytes.len() > 9 * MB && bytes.len() < 24 * MB, "{name}");
        let (peak, result) = opened(name, &bytes, &mut report);
        assert_eq!(result, Ok(cut), "{name}");
        worst_whole = worst_whole.max(peak);
    }
    // Written directly so that the figures show in the log of a passing run.
    std::io::stderr().write_all(report.as_bytes()).unwrap();
    // The main part may take 176 MB and those beside it 16 MB. The unpacked
    // parts and the text kept of each are the rest.
    assert!(
        worst < 272 * MB,
        "peak memory during parse was {} MB\n{report}",
        worst / MB
    );
    // roxmltree 0.21.3 reserves a node for every `<`, up to the limit on nodes,
    // and an attribute for every `=`. It gives back what it did not use with
    // `shrink_to_fit`. The allocator above counts the old and the new block of
    // that together, so these take about twice the 176 MB of the main part, and
    // the package.
    assert!(
        worst_whole < 416 * MB,
        "peak memory for one full part was {} MB\n{report}",
        worst_whole / MB
    );
}

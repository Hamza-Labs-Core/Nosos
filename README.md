# Nosos · نصوص

نصوص means “texts”. Nosos is the document tool in an Arabic-native office suite alongside Jadawel, Shara2e7 and Rosoom. The roadmap starts with a desktop attachment viewer for Bareed, continues with Bareed Mobile, then adds editing. This repository contains the read-only desktop implementation.

```sh
cargo run --release --locked -p nosos -- report.docx
cargo run --release --locked -p nosos -- notes.odt
```

## Architecture

| Crate | Responsibility |
| --- | --- |
| nosos-text | Shared shaping, line layout and visual carets over immutable UTF-8 |
| nosos-core | In-memory ZIP and XML readers, editable Rust data structures, pagination, display lists and hit testing |
| nosos-render | tiny-skia outline rasterization, PNG and JPEG decoding, PNG output |
| nosos-slint | Embeddable Slint 1.19.1 component and Rust session |
| nosos | Desktop file viewer with a winit software renderer |

The core has no GUI dependency. Call `nosos_core::parse(bytes)`, inspect `Document::external`, then call `nosos_core::layout(&document)`. Pages contain logical text, visual lines and `Item` commands for glyph groups, rectangles, lines, images and links. Coordinates are points. `nosos_render::render(&page, scale)` returns a pixmap at pixels per point.

## Sharing the text engine

```toml
[dependencies]
nosos-text = { git = "https://github.com/Hamza-Labs-Core/Nosos", branch = "main" }
```

```rust
use nosos_text::{layout, Font, Options, Span, Style};

let text = "موعد الاجتماع 10:30 — Room B";
let style = Style {
    font: Font::resolve("Calibri", false, false),
    size: 15.0,
    ..Default::default()
};
let spans = [Span { range: 0..text.len(), style }];
let lines = layout(text, &spans, Options {
    width: 280.0, rtl: Some(true), justify: true,
    ..Default::default()
})?;
let byte = lines[0].hit(18.0);
let boxes = lines[0].selection(0..byte);
Ok::<(), &'static str>(())
```

Use one paragraph per call. Supply sorted, disjoint UTF-8 byte ranges. An empty span list uses the default style. `Options` controls available width, automatic or explicit base direction, justification, Eastern Arabic digits and English hyphenation. `Line::glyphs` is visual order. Each glyph retains its source byte and span index, face, size, baseline offsets and advance. `Font::face()` gives the matching outline face. `Line::carets` retains both visual positions when a logical offset is ambiguous. Store the visual stop as well as the byte to preserve affinity. Ligature interiors use evenly divided grapheme advances. `Line::selection` returns visual x ranges for a logical byte range. Generated tatweels and displayed digits preserve source offsets.

Rustybuzz supplies OpenType shaping and direct cluster control. HarfRust also provides low-level shaping. Cosmic Text and Parley offer more integrated font and paragraph layout. Here, direct shaping lets us re-shape joining pairs for kashida while keeping the original logical buffer, explicit fallback order and deterministic font outlines. Unicode Bidi and Unicode Linebreak implement UAX #9 and #14. Soft hyphens and optional US English dictionary breaks are supported. Arabic justification inserts tatweel at eligible joins, avoids lam-alef and distributes remaining space between words. It is a heuristic, without font-specific alternates or calligraphic balancing.

## Viewer and fidelity

Import `DocumentViewer` from [viewer.slint](nosos-slint/ui/viewer.slint) in the host Slint tree. Bind the page count and size, then forward the component callbacks to `nosos_slint::Session` as shown by [window](nosos-slint/src/lib.rs). For a separate window, call `window(Session::open(bytes)?)` and register `on_link`. The CLI prints clicked targets. Bareed should decide which targets can open. No navigation or remote image request occurs inside the viewer.

The Arabic toolbar has search, copy, zoom, fit and a dark workspace switch. The page rail and search jump to pages. Drag to select within a page. Search is exact, case-sensitive and wraps. Virtualized list delegates request page rasters and thumbnails on demand. A bounded 96 MiB cache holds up to 32 images. Highlights are separate overlays. Layout is eager and raster misses are synchronous, so complex pages can delay the UI. Paper stays white in dark mode.

The readers cover styled runs, headings, simple lists, paragraph and run direction, inline pictures, links, page settings, explicit breaks, headers, footers and tables. Pagination applies two-line widow/orphan and keep-next heuristics and splits tables at line boundaries. Word insertions and deletions are shown inline. Comments and footnotes are collected after the body.

Known limits include a single section geometry, approximate cell widths, merged rows and borders, simplified numbering and inherited styles, no floating layout, fields, charts, embedded objects or font embedding. Headers and footers are simplified and notes do not follow the reference page. ODF insertions and deletions are shown inline for basic change markers. Formatting revisions and complex numbering are incomplete. Only PNG/JPEG pictures are decoded. The viewer does not save edits or reproduce every Word or Writer pagination decision.

| Arabic | English |
| --- | --- |
| ![Arabic page](docs/arabic.png) | ![English page](docs/english.png) |

## Attachment handling

Packages are read in memory. Limits include 32 MiB input and total expanded bytes, 8 MiB per entry, 1,024 entries and 200× expansion. Ordinary single-disk ZIPs only. Unsafe paths, symlinks, DTDs, invalid UTF-8 XML, excessive nesting and style cycles fail. Each XML tree has a 100,000-node ceiling and a depth limit of 64. The parser never executes macros, fields, ActiveX or OLE and never resolves external references. External pictures get placeholders. URLs are untrusted data.

The layout engine limits paragraph size to 32 KiB and 4,096 spans, limits aggregate layout work and stops at 512 pages. Rasterization limits the output to 16 million pixels and each decoded image to 4,096 pixels per dimension. Unsupported or malformed parts may be skipped or rejected. These checks are defense in depth. There is no process isolation or hard wall-clock timeout. Run untrusted document processing in an isolated worker with host resource limits before deploying to an email client.

## Verification

```sh
cargo build --release --locked -j 4
cargo test --release --locked -j 4
cargo clippy --release --locked -j 4 --workspace --all-targets -- -D warnings
cargo +nightly fuzz run attachment
```

Tests build their own DOCX and ODT packages from XML. Golden PNGs are rendered at two pixels per point. Dimensions must match and at most 0.1% of RGBA channels may differ by more than four levels. Set `UPDATE_GOLDENS=1` for a deliberate refresh and inspect both files before committing. The fuzz harness needs cargo-fuzz and nightly on a supported platform.

## License

Nosos code is distributed under [MPL-2.0](LICENSE). The bundled fonts retain their own SIL Open Font Licenses in [nosos-text/fonts](nosos-text/fonts). Carlito and Caladea substitute for Calibri and Cambria. Liberation Sans and Serif substitute for Arial and Times New Roman. Noto Naskh Arabic provides Arabic shaping. Carlito, Caladea and Noto Naskh Arabic come from Google Fonts. Liberation comes from Debian's fonts-liberation2 2.1.5-1 package.

Slint is used under its royalty-free license. The reusable nosos-slint component does not require a badge of its own. Applications embedding it must meet [Slint's license terms](https://slint.dev/pricing.html), including applicable attribution requirements.


<img src="assets/logo.svg" alt="Nosos logo" width="64" height="64">

# Nosos · نصوص

[![Made with Slint](https://slint.dev/logo/MadeWithSlint-logo-light.svg)](https://slint.dev/)

نصوص means “texts”. Nosos is the document tool in an Arabic-native office suite alongside Jadawel, Shara2e7 and Rosoom. The desktop app is one editor window. The page renderer and a read-only viewer component are also available to other apps, such as Bareed.

```sh
cargo run --release --locked -p nosos -- report.docx
cargo run --release --locked -p nosos -- notes.odt
cargo run --release --locked -p nosos -- export notes.odt -o notes.md
```

## Editing

Run `nosos` for a blank document or `nosos --lang=ar report.docx` to open a file for editing: DOCX, DOCM, DOC, ODT, FODT, OTT, Markdown, plain text, RTF, DOTX or DOTM. A double click, Open with and the Start menu do the same. `nosos edit` and `--edit` from earlier versions are still accepted. The interface language does not change the direction of paragraphs. **Settings** (Ctrl+,) holds the language, the theme and the dark page, shared by all Maktab apps that use the shared Settings, and the format of new documents (Word, OpenDocument or Markdown), which is for Nosos only. **Help** (F1) shows the guide in [docs/guide](docs/guide), which is built into the app.

A document that was not read in full, is too long to lay out in full, or holds no text opens read-only in the same window, with a line that says why. A file that cannot be read at all leaves a blank document and a line with the reason. On Windows `nosos` is a GUI program and opens no console window; from a terminal, the commands still write to it, and an error that keeps the window from opening is shown in a message box when there is no terminal.

- Click the paper to move the caret. Drag or hold Shift with the arrow keys to select. Ctrl+B, Ctrl+I and Ctrl+U apply to the selection or to subsequent typing. Ctrl+Z undoes an edit. Ctrl+Y and Ctrl+Shift+Z redo it.
- Input methods show preedit text at the caret. Escape cancels a composition. Save, Undo and selection changes commit pending text first. Screen readers can read, select and edit the active paragraph.
- Insert a 2×2 table after the active block. Click or Tab between cells. Enter starts a new paragraph in the cell, and the down arrow in the last row goes on below the table. Text in a cell takes fonts, sizes, colors, alignment, direction, styles and lists like any other text. Cells that hold several paragraphs, a picture, a note or a comment take typing too.
- Spelling is checked as you type in Arabic and in American and British English, offline, each text in the language the file names for it. F7 goes to the next word in doubt, and a right-click or Shift+F10 shows suggestions, Ignore and Add to my dictionary. The word lists are SCOWL and Ayaspell; `nosos-spell/words/README.md` has their sources and licenses.
- Ctrl+N opens a new document in a window of its own. Ctrl+O, or Open in the File menu, opens other documents with the system's own window: in this window when it is blank and unchanged, otherwise in a new one. The File menu lists the last 10 files, which can be pinned, removed or cleared; the list holds only their paths and stays on the computer. Ctrl+F finds text in the body, tables, headers, footers, footnotes, endnotes and comments. A match outside the body and tables is highlighted on its page, and the caret stays where it was. F3 and Shift+F3 move between matches. Exact match makes capitals, vowel marks, tatweel and the forms of alef count, and Whole words leaves out longer words. Ctrl+H opens Replace for one match or all of them; Replace all is one step to undo. The new text takes the formatting and the link of what it replaces, and, unless the match is exact, its capitals. Replace all goes over headers and footers too. Text in notes and comments is found but not replaced yet, and the notice counts it. Ctrl+K adds a link, or changes or removes the one at the caret: to a web or mail address, or to a heading or bookmark of the document. Ctrl+click follows a link: one inside the document goes there at once, and one to an address opens after its full address is shown and confirmed; only web and mail addresses can be opened.
- Insert a picture with the button in the second row of the ribbon, by dropping a file on the page, or by pasting. PNG, JPEG, GIF and BMP work. A photo is turned the right way up, and one over 2,400 pixels on its longer side is made smaller. Click a picture to choose it, then drag a corner or type a width; its proportions stay. It can stand in the line, or at the left or the right with the text beside it, and it takes a description for screen readers. Typing with a picture chosen goes after it. A picture can't be put in a table cell yet, and one in a group, linked from another file or in a header is drawn and kept but not changed. The crop, rotation and effects of a picture are not shown, but they stay in the file; replacing the picture removes its crop, and Nosos says so.
- Double-click the top or the bottom of a page, or use Header in the second row of the ribbon, to write the header or footer in place. Page numbers and the number of pages take 123 or ١٢٣ digits. The first page and even pages can have their own, and a section can stop following the one before it. Page setup sets the paper, its direction, the margins and the distance of header and footer, for the document, the section or from the paragraph on.
- Use the outline and page thumbnails to jump through the document. Scroll through all pages, one under the other or side by side.
- Ctrl+S saves over the open file in its own format. An ODT, FODT or Markdown file never turns into a Word file by itself, and the parts of a Markdown file that were not edited are written back as they were. The new file is written in full beside the old one and then takes its place, so a failed save leaves the old one whole. Only the paragraphs you edited are written; pictures, headers, footers, notes, comments, tracked changes, styles, themes and everything else in the file stay as they were. An edit that would damage such a part is refused when saving, and the message says which part. The work is safe then too: Nosos offers to save a copy as a new Word file, with all of the text, and names what the copy lacks. The recovery copy for a crash is made the same way.
- Ctrl+Shift+S or F12 opens Save As with the system's own window, which asks before a file is replaced. A typed path, on a desktop without that window, never replaces one. Ctrl+S goes there too for a new document or one from a template, a read-only file, a file that something else changed since it was opened, and a copy that does not last: one in the temporary folder, or opened with `--attachment`.
- Unsaved work is copied every few seconds, after a change, to a folder of the app for this user. After a crash the next start offers it. Saving or discarding removes the copy.
- Objects the page does not draw, such as charts and shapes, do not stop editing. A notice says that they are there.
- Save As and Export write DOCX, ODT, FODT, OTT, Markdown, plain text, RTF, DOTX and DOTM, and Export also HTML. Markdown is CommonMark with the tables, tasks and struck text of GitHub; HTML in it stays inert text, and nothing is fetched. Markdown, HTML and plain text exports leave unsaved changes pending. `nosos export <in> -o <out>` and `nosos new <out>` take the format from the ending of the file. An ODT with pictures, headers, footers, comments, notes or tracked changes cannot be saved as DOCX yet.
- Hosts may import `DocumentEditor` from `nosos-slint/ui/editor.slint` or attach `EditorController` to `EditorWindow`. Only the desktop binary selects winit.

## Architecture

| Crate | Responsibility |
| --- | --- |
| nosos-text | Shared shaping, line layout and visual carets over immutable UTF-8 |
| nosos-core | In-memory ZIP and XML readers, editable Rust data structures, pagination, display lists and hit testing |
| nosos-render | tiny-skia outline rasterization, PNG, JPEG, GIF and BMP decoding, PNG output |
| nosos-slint | Embeddable Slint 1.19.1 component and Rust session |
| nosos | Desktop editor with a winit software renderer |

The core has no GUI dependency. Call `nosos_core::parse(bytes)`, inspect `Document::external`, then call `nosos_core::layout(&document)`. Pages contain logical text, visual lines and `Item` commands for glyph groups, rectangles, lines, images and links. Coordinates are points. `nosos_render::render_checked(&page, scale, &cancel)` returns a pixmap at pixels per point and says whether part of the page was left out.

## Sharing the text engine

Pin a tested revision or release tag. Replace the placeholder below with the full SHA of the revision used in your integration. Existing consumers should update their pins only after migrating the caret and span types.

```toml
[dependencies]
nosos-text = { git = "https://github.com/Hamza-Labs-Core/Nosos", rev = "<tested-full-commit-SHA>" }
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
let caret = lines[0].hit(18.0);
let boxes = lines[0].selection(0..caret.byte);
Ok::<(), nosos_text::Error>(())
```

Use one paragraph per call. Supply sorted, disjoint UTF-8 byte ranges. An empty span list uses the default style. `Options` controls available width, automatic or explicit base direction, justification, Eastern Arabic digits and English hyphenation. `Line::glyphs` is visual order. Each glyph retains its source byte and optional span index, face, size, baseline offsets and advance. `Font::face()` gives the matching outline face. `Line::carets` retains both visual positions when a logical offset is ambiguous. The result of Line::hit includes the byte, x coordinate and upstream or downstream affinity. Line::visual_step moves between visual stops. Glyph::span is None for unstyled text and gaps in the span list. Font::metrics and Line::metrics expose ascent, descent, baseline, line gap and underline dimensions.

Use measure for one-line measurement and set Options::ellipsis to elide text. Options also supports first_line_indent, max_lines, limits, language, OpenType features, letter_spacing, tab_width and kashida. Supply a static Feature slice for settings such as tnum, liga, kern and locl. Errors are typed and non-exhaustive. Default text limits are 32 KiB, 4,096 spans and 256 bytes per grapheme. The viewer uses a larger bounded profile.

`FontRegistry::register` accepts trusted font bytes, weights and italic flags. On native targets, call `load_system_fonts` before `resolve` for system discovery. The process retains up to 32 extra faces and 64 MiB of registered bytes so display lists keep stable font identifiers. Built-in aliases work without a system scan. Never register fonts from attachments.

### Using external fonts

The default `bundled-fonts` feature embeds the desktop fonts. For a shared font pack, set `default-features = false` on every direct dependency on `nosos-text`, `nosos-core` and `nosos-render`. Cargo combines features across dependencies. WASM builds omit system font discovery and atomic disk saves. Byte-based `parse`, `write_docx` and `render_checked` remain available.

The [font pack manifest](nosos-text/fonts/manifest.json) lists the base and optional extended faces. Verify each decoded TTF's length and SHA-256 against a trusted copy of the manifest before registration. Paths are relative to the manifest and every face uses index 0. Register both base faces before layout.

```rust
fn install_base(carlito: &[u8], naskh: &[u8]) -> Result<(), nosos_text::Error> {
    let fonts = nosos_text::FontRegistry::default();
    fonts.register("Carlito", 400, false, carlito, 0)?;
    fonts.register("Noto Naskh Arabic", 400, false, naskh, 0)?;
    Ok(())
}
```

Before registration, `layout` and `measure` return `Error::Font`. Use `Font::try_face` to check availability before calling `face` or `metrics`. Register optional faces as needed and lay out the document again. The Arabic bold face reuses the base variable font at weight 700. Existing glyphs keep their original outlines.

Ligature interiors use evenly divided grapheme advances. `Line::selection` returns visual x ranges for a logical byte range. Generated tatweels and displayed digits preserve source offsets.

Rustybuzz supplies OpenType shaping and direct cluster control. HarfRust also provides low-level shaping. Cosmic Text and Parley offer more integrated font and paragraph layout. Here, direct shaping lets us re-shape joining pairs for kashida while keeping the original logical buffer, explicit fallback order and deterministic font outlines. Unicode Bidi and Unicode Linebreak implement UAX #9 and #14. Soft hyphens and optional US English dictionary breaks are supported. Arabic justification inserts tatweel at eligible joins, avoids lam-alef and distributes remaining space between words. It is a heuristic, without font-specific alternates or calligraphic balancing.

## Viewer and fidelity

Import `DocumentViewer` from [viewer.slint](nosos-slint/ui/viewer.slint) in the host Slint tree. Bind the page count and size, then forward the component callbacks to `nosos_slint::Session` (`raster`, `partial`, `highlights`, `select`, `copy`, `find` and `previous`). The host decides which links can open. No navigation or remote image request occurs inside the component.

Page::hit returns a caret with page-relative x, a UTF-8 byte offset in Page::text and affinity. Run Session::open on a worker and move the result to the event loop. Session::raster draws a page on the calling thread and keeps the newest pages in a cache of up to 96 MiB. It keeps at least the most recent image. A host with its own render worker can call `nosos_render::render_checked` on Session::pages. Use classify_link before allowing any URL and apply your host policy. No link opens automatically.

In the component, Ctrl+F searches, Previous and Next move between matches and Ctrl+C copies a selection. Matching, there and in the editor, folds case, Arabic diacritics, tatweel, common hamza forms and Eastern digits while preserving offsets into the original text. Page sizes follow section geometry. The RTL workspace pans from the right and opens on white paper by default.

Both readers handle styled runs, lists, inline pictures, page breaks, tables and simple revisions. PNG, JPEG, GIF and BMP images are decoded subject to budgets. Other formats and broken pictures show placeholders. Word headers and footers are selected by section and page type. Footnotes and endnotes reserve space on their reference page. Comments follow the body.

Fidelity limits include flattened text boxes and tables nested more than four levels deep, simplified table border styles, list indentation, multi-column and continuous sections, widow/orphan heuristics and very long notes. A picture at the left or the right of the column has the text beside it; other anchored pictures use page offsets behind the text. Text wrapping around other floating objects, field evaluation, charts and embedded fonts are unsupported. Selection stays within a page. Session::truncated flags incomplete results. A bilingual banner above the first page reports truncation. Oversized paragraphs are skipped and running content is clipped to preserve body space.

| Arabic | English |
| --- | --- |
| ![Arabic page](docs/arabic.png) | ![English page](docs/english.png) |

## Attachment handling

Packages are read in memory. Limits include 64 MiB input and total expanded bytes, 24 MiB per entry, 1,024 entries and 200× expansion. Ordinary single-disk ZIPs only. Unsafe paths, symlinks, DTDs, invalid UTF-8 XML, and excessive nesting fail. Style cycles stop inheritance and mark the result incomplete. The XML parts share an estimated memory budget rather than having one each: 176 MiB for the main part, 192 MiB for it together with the styles, settings, numbering and relationship parts that stay parsed beside it, at most 32 MiB for those parts, and 16 MiB for each part read on its own (a header, the notes, the comments). The estimate counts source bytes, nodes, attribute records and inherited namespace scopes. Each XML tree has a 2,400,000-node ceiling and a depth limit of 64. The parser never executes macros, fields, ActiveX or OLE and never resolves external references. External pictures get placeholders. URLs are untrusted data.

Nosos limits a paragraph to 128 KiB, 16,384 spans and 1,024 bytes per grapheme. Layout allows up to 10,000 pages and 6,000,000 units of drawing work across the document. Each page allows 120,000 units of drawing work, 200,000 units of text shaping, 32,000 glyphs and 256 floating drawings. A complex document can reach a work limit before the page limit. Oversized bodies retain a bounded prefix. Rasterization limits the output to 16 million pixels and each decoded image to 4,096 pixels per dimension, and bounds the drawing work for a page; `render_checked` lets a host cancel a page. A page that layout produced within its own limits is drawn whole at every scale, unless it holds a picture over 4,096 pixels a side or one that needs more than 48 MiB to decode: that picture is a placeholder. When a display list holds more than the allowance, the item that does not fit is left out, a picture with a placeholder in its place, and `render_checked` reports it in `Rendered::partial`. The editor then shows a warning in its interface language ("Part of a page in view couldn't be shown" / "تعذّر عرض جزء من إحدى الصفحات الظاهرة"); a host that calls `render_checked` or `Session::partial` should do the same. `render` and `render_with` drop that report and are deprecated. The interface is Arabic or English. The application takes `--lang=ar` or `--lang=en`, then the language chosen in Settings, then the language of the system, and is English when none of them says. Unsupported or malformed parts may be skipped or rejected. These checks are defense in depth. There is no process isolation or hard wall-clock timeout. Run untrusted document processing in an isolated worker with host resource limits before deploying to an email client.

## Verification

```sh
cargo build --release --locked -j 4
cargo test --release --locked -j 4
cargo clippy --release --locked -j 4 --workspace --all-targets -- -D warnings
cargo test --release --locked -j 4 --test crash_and_memory -- --ignored --nocapture --test-threads=1
cargo +nightly fuzz run attachment
```

The test `crash_and_memory` starts the real app and the editor with English and Arabic documents in every format that Nosos opens and saves. It fails at a crash or a panic, and at a peak outside 1 to 220 MiB (320 MiB in a debug build). It opens windows, so it needs a display. CI runs it for a release and a debug build on Windows, macOS and Linux, with a table of the peaks in the summary of the run, and runs all tests in a debug build on Linux. A debug build also stops at a failed `debug_assert!` and at a number that overflows.

Tests build their own DOCX and ODT packages from XML. Golden PNGs are rendered at two pixels per point. Dimensions must match. Every pixel is checked independently and no RGBA channel may differ by more than four levels. See [baseline reproductions](docs/reproductions.md). Set `UPDATE_GOLDENS=1` for a deliberate refresh and inspect both files before committing. The fuzz harness needs cargo-fuzz and nightly on a supported platform.

## License

Nosos code is distributed under [MPL-2.0](LICENSE). The bundled fonts retain their own SIL Open Font Licenses in [nosos-text/fonts](nosos-text/fonts). Carlito and Caladea substitute for Calibri and Cambria. Liberation Sans and Serif substitute for Arial and Times New Roman. Noto Naskh Arabic provides Arabic shaping. Noto Emoji, Noto Sans Symbols 2 and Liberation Mono cover common symbols, monochrome emoji and monospace text. Nosos Symbols, a small set of signs taken from Noto Sans, Noto Sans Math and Noto Sans Symbols, fills the gaps for text set in Wingdings, Webdings and Symbol ([license](nosos-text/fonts/NososSymbols-OFL.txt)). The interface itself is set in Alexandria, which comes with the shared Maktab chrome ([Maktab-Kit](https://github.com/Hamza-Labs-Core/Maktab-Kit)) under its own SIL Open Font License; the same variable font is available to documents at regular and bold weights. Files save the family name Alexandria. Other applications may substitute if it is unavailable. See the [license](nosos-text/fonts/Alexandria-OFL.txt) and [metrics note](nosos-text/fonts/Alexandria-UI-NOTE.md). **Hosts must ship the OFL texts and copyright notices for all fonts they distribute, including those in external packs.** Carlito, Caladea and Noto Naskh Arabic come from Google Fonts. Liberation comes from Debian's fonts-liberation2 2.1.5-1 package.

Some icons of the interface come from Tabler Icons. Their MIT license is in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt), ships with the app and is shown in its About dialog.

Slint is used under its royalty-free license. The application includes the AboutSlint widget in its About dialog. The reusable nosos-slint component does not require a badge of its own. Applications embedding it must meet [Slint's license terms](https://slint.dev/pricing.html), including applicable attribution requirements.

## Page view and shortcuts

In the dark theme the page is dark too, and in the light theme it is white. To switch between a dark and a white page in the dark theme, press **Ctrl+Shift+9** (macOS **⌘⇧9**) or choose **White page** in the title toolbar, which shows the original colours. Open the adjacent **Page view** arrow to choose Graphite, Slate or Warm charcoal. The choice is also in Settings and holds for all Maktab apps that use the shared Settings. Press **Alt+Q** to find the same commands by name.

في المظهر الداكن تكون الصفحة داكنة أيضًا. اضغط **Ctrl+Shift+9** (macOS **⌘⇧9**) للتبديل بين **صفحة داكنة** و**صفحة بيضاء**. افتح قائمة **عرض الصفحة** لاختيار رمادي أو أزرق رمادي أو بنّي دافئ. تجد الاختيار نفسه في الإعدادات، وهو لكل تطبيقات مكتب التي تستخدم الإعدادات المشتركة. لا تتغيّر ألوان المستند عند الحفظ أو الطباعة.

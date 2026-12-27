# Nosos — Phase 2: Core Rich-Text Editing & Lossless `.docx` Save

**Depends on:** Phase 1 Viewer (`main` @ `7d67890`)  
**Goal:** Turn `nosos-core`, `nosos-slint`, and `nosos` from a read-only viewer into a fast, memory-safe, Arabic-native rich-text document editor with deterministic undo/redo and valid OOXML `.docx` + text/Markdown/HTML export.

---

## 1. Core Editing Model (`nosos-core::edit`)

### 1.1 Document Addressing (`DocPos` & `DocRange`)
- `DocPos { block: usize, para_in_cell: Option<(usize, usize, usize)>, offset: usize }` (UTF-8 byte offset clamped to Unicode grapheme cluster boundaries via `nosos-text`).
- `DocRange { anchor: DocPos, focus: DocPos }` supporting collapsed caret and directional selection across runs, paragraphs, and table cells.

### 1.2 `EditSession` & Reversible Command Journal
- Wraps an owned `Document` (either newly created via `EditSession::new_blank(rtl: bool)` or opened from bytes via `EditSession::open(bytes, limits)`).
- Rejects mutations on truncated/incomplete imports (`ensure_editable()`) so saving can never silently drop unexposed pages/blocks.
- Every edit produces an invertible `EditCommand` pushed onto a bounded undo stack (and clears redo stack), incrementing `revision: u64` and tracking `saved_revision: u64` (`is_dirty()`):
  - `InsertText { pos, text, format }` / `DeleteRange { range }`
  - `SplitParagraph { pos }` (Enter) / `MergeParagraph { block }` (Backspace at paragraph start)
  - `ToggleRunFormat { range, patch: RunFormatPatch }` (bold, italic, underline, strike, font, size, color, highlight, cs/western split)
  - `SetParagraphFormat { blocks, patch: ParaFormatPatch }` (align: start/center/end/justify/kashida, `rtl`, `heading: 0..=6`, `list`, `indent`, `spacing`)
  - `InsertPageBreak { block }`
- Coalescing: consecutive single-grapheme typing insertions within the same paragraph coalesce into one undo step; cursor jumps, newlines, and formatting changes start a new step.

### 1.3 BiDi Caret & Selection Navigation
- Visual left/right arrow movement delegates to `nosos-text` visual run ordering (ArrowLeft moves visually left even inside RTL Arabic runs!).
- Logical Home/End, Ctrl+Left/Right (word boundary), Shift+Selection, Ctrl+A (select all), Copy/Cut/Paste (plain UTF-8 + internal rich fragment).

---

## 2. Serialization & Export (`nosos-core::write`)

### 2.1 `.docx` Writer (`write_docx(&Document) -> Result<Vec<u8>>`)
- Writes a valid, standards-compliant OOXML ZIP archive (`[Content_Types].xml`, `_rels/.rels`, `word/document.xml`, `word/_rels/document.xml.rels`, `word/styles.xml`, `word/numbering.xml`, `word/media/*`):
  - Full `w:pPr` (`w:bidi`, `w:jc`, `w:pStyle` for Heading 1–6, `w:numPr` for bullet/ordered/Arabic-Indic lists, `w:ind`, `w:spacing`, `w:keepNext`, `w:pageBreakBefore`).
  - Full `w:rPr` (`w:rFonts` for `ascii`/`hAnsi`/`cs`, `w:sz`/`w:szCs`, `w:b`/`w:bCs`, `w:i`/`w:iCs`, `w:u`, `w:strike`, `w:color`, `w:highlight`, `w:rtl`).
  - Tables (`w:tbl`, `w:tblPr` with `w:bidiVisual`, `w:tr`, `w:tc`, `w:gridSpan`, `w:vMerge`, borders, shading) and embedded pictures (`word/media/*`).
  - Exact round-trip invariant: `parse(&write_docx(&doc)?)` preserves text, BiDi direction, formatting, headings, lists, and tables!

### 2.2 Text, Markdown & HTML Export
- `export_text(&Document, ExportFormat::PlainText | Markdown | Html) -> Result<String>`:
  - HTML sets `dir="rtl"` / `dir="ltr"` per paragraph and escapes all `&`, `<`, `>`, `"`, `'`.
  - Markdown emits `#`..`######` headings, `**bold**`, `*italic*`, lists, and GFM tables.

---

## 3. UI & Desktop Host (`nosos-slint` & `nosos`)

- Mode toggle (`View` / `Edit` or direct editable canvas in standalone `nosos`), compact formatting toolbar (RTL/LTR toggle, Heading selector, Bold/Italic/Underline/Strike, Alignment, Bullet/Numbered list, Undo/Redo, Save).
- Blinking caret overlay and selection highlight rectangles rendered from layout hit-test boxes.
- Atomic save (`write_atomic`) refusing to overwrite the input path silently (writes `<stem>-edited.docx` or explicit `-o` target with hard-link/canonical alias protection).
- CLI subcommands: `nosos new`, `nosos export --format md|html|txt`, `nosos render --png`.

---

## 4. Verification & TDD Gate
1. Unit tests for every `EditCommand` + undo/redo round-trip (Arabic RTL, English LTR, mixed BiDi, multi-paragraph selection deletion, coalescing).
2. Round-trip `.docx` tests: build/edit document -> `write_docx` -> `parse` -> verify identical text, RTL flags, styles, lists, tables, and rendered non-blank pixels.
3. Truncated-document guard test: truncated input refuses all edit mutations before modifying revision/dirty state.
4. Slint session tests covering keyboard typing, Backspace/Enter, formatting toggles, Undo/Redo, and live layout/render cache invalidation.
5. 100% green GitHub Actions CI (`--release --locked`, `clippy -D warnings`, `fuzz-check`, `cargo-deny`) + independent source-only review (`SHIP`).

## 5. Automation and embedded content

Nosos treats documents as data. It never executes VBA, OpenDocument Basic, Office.js add-ins or embedded OLE applications. It will not provide a general-purpose macro language, macro recorder or document-triggered automation. Predictable offline editing and the security of opening an unfamiliar file take precedence. Repeated tasks belong in built-in, user-initiated features such as reusable blocks, templates and mail merge.

Normal saves keep opaque package parts. A separate command serializes current edits to a new DOCX and removes automation parts, their relationship records, macro content types and invalidated signatures. It does not remove ordinary attachments. Extraction requires an explicit warning and acknowledgement, only writes a new file chosen by the user, and never launches it. The document operations log records the action and outcome without document content, paths or reviewer names.

# Nosos (نصوص) — Full Multi-Phase Roadmap & Specification

**Status:** Phase 1 (Desktop Viewer) `SHIP` (`main` @ `7d67890`)  
**License:** MPL-2.0 (`cargo-deny` permissive-only dependencies)  
**Target Parity:** Microsoft Word / LibreOffice Writer parity with Arabic-first typography, memory-safe pure Rust (`#![forbid(unsafe_code)]` in core/text/render), deterministic bounded parsing, and zero macros/remote fetches.

---

## Crate Architecture

- `nosos-text`: Shared Arabic/BiDi shaping, kashida justification, cursor/selection/grapheme editing primitives, bundled OFL font registry (used across **Nosos**, **Jadawel**, **Rosoom**, and **Shara2e7**).
- `nosos-core`: Bounded OOXML (`.docx`), ODF (`.odt`), RTF, and plain-text readers; editable `Document` / `Block` / `Paragraph` / `Run` / `Cell` / `Section` model; command/undo-redo journal; deterministic pagination & hit-testing; and lossless `.docx` / `.odt` / `.txt` / `.md` / `.html` / PDF export.
- `nosos-render`: Pure-Rust `tiny-skia` page rasterizer with `render_checked`, cancellation, and partial-page reporting.
- `nosos-slint`: Embeddable Slint 1.19.1 `DocumentViewer` / `DocumentEditor` component (no forced desktop `winit`, mobile-ready for Bareed Mobile).
- `nosos`: Standalone desktop host & CLI (`--render-png`, batch convert/export).

---

## Phases

| Phase | Scope | Status |
|---|---|---|
| **Phase 1 — Hardened Desktop Viewer** | `.docx`/`.odt`/`.rtf` bounded viewer, BiDi/RTL, tables, floating pictures, partial-render warnings, accessibility, Bareed Desktop embedding | **SHIP** (`7d67890`) |
| **Phase 2 — Core Rich-Text Editing & Lossless `.docx` Save** | `EditSession` with undo/redo command log, caret/selection/IME editing (Arabic/Latin BiDi), paragraph & run formatting (font, size, bold/italic/underline/strike, color, highlight, alignment, RTL/LTR, headings, lists, kashida), atomic `.docx` writer + `.txt`/`.md`/`.html` export, dirty-state & save-target collision protection | **Next** (see `01-phase2-document-editing.md`) |
| **Phase 3 — Tables, Images, Headers/Footers & Page Setup** | Interactive table editing (insert/delete rows & cols, merge/split cells, borders, shading, RTL table mirroring), inline & floating image insertion/resize/crop, section breaks, headers/footers, page numbers (Western & Arabic-Indic), margins & orientation | Planned |
| **Phase 4 — Styles, Footnotes, Track Changes & Comments** | Named style hierarchy (`styles.xml`), TOC generation, footnotes & endnotes, full Track Changes (`w:ins`/`w:del` accept/reject + author/timestamp), anchored review comments, find & replace (with regex & Arabic diacritic-insensitive matching) | Planned |
| **Phase 5 — Mobile, Print/PDF Export & Pro Workflows** | Bareed Mobile touch editor (`nosos-slint`), direct PDF export (sharing Wathaeq PDF writer primitives), `.odt` save, spellcheck/hyphenation integration, mail merge, document comparison | Planned |

---

## Non-Negotiable Invariants

1. **Security & Bounds:** Zero macros, zero OLE/ActiveX execution, zero network/filesystem fetches during open/render, bounded ZIP/XML expansion, never overwrite an input file on save without explicit non-colliding target verification, never echo secrets or raw document content into logs or CLI error messages.
2. **Arabic-First BiDi:** Every editing operation (caret movement, word selection, Backspace/Delete, Enter paragraph split, list numbering, table column mirroring, kashida justification) must work identically for Arabic RTL, English LTR, and mixed BiDi paragraphs.
3. **TDD + CI Gate:** Every feature lands with unit/integration/golden tests passing `--release --locked` across Linux, macOS, and Windows, `clippy --workspace --all-targets -- -D warnings`, `fuzz-check`, and `cargo-deny`.

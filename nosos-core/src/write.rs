// SPDX-License-Identifier: MPL-2.0
//! Deterministic OOXML `.docx` serializer and PlainText / Markdown / HTML exporters.
use crate::{classify_link, Block, Color, Document, Format, LinkScheme, Paragraph, Result};
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

/// Maximum single XML part size (matches `package.rs` 8 MiB cap).
const MAX_XML_ENTRY_BYTES: usize = 8 * 1024 * 1024;
/// Safe expansion-ratio ceiling below `package.rs`'s 200× bomb cap.
const MAX_SAFE_RATIO: u64 = 150;

const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CT_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const STYLES_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const NUMBERING_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering";
const HYPERLINK_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";
const OFFICE_DOC_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";

/// Export format supported by [`export_text`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    PlainText,
    Markdown,
    Html,
}

/// Escape text content for XML 1.0, stripping forbidden C0 control characters.
fn escape_xml_text(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' | '\n' | '\r' => out.push(ch),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
}

/// Escape attribute values for XML 1.0 / HTML5.
fn escape_xml_attr(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
}

fn hex_color(c: Color) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

fn is_safe_external_link(url: &str) -> bool {
    matches!(
        classify_link(url),
        LinkScheme::Http | LinkScheme::Https | LinkScheme::Mailto
    )
}

fn highlight_name(c: Color) -> Option<&'static str> {
    match c {
        [255, 255, 0] => Some("yellow"),
        [0, 255, 0] => Some("green"),
        [0, 255, 255] => Some("cyan"),
        [255, 0, 0] => Some("red"),
        [0, 0, 255] => Some("blue"),
        [0, 0, 0] => Some("black"),
        [255, 255, 255] => Some("white"),
        _ => None,
    }
}

fn write_run_props(f: &Format, out: &mut String) {
    let mut inner = String::new();
    let has_fonts = !f.font.is_empty() || !f.western_font.is_empty() || !f.cs_font.is_empty();
    if has_fonts {
        inner.push_str("<w:rFonts");
        if !f.font.is_empty() {
            inner.push_str(" w:ascii=\"");
            escape_xml_attr(&f.font, &mut inner);
            inner.push('"');
        }
        if !f.western_font.is_empty() {
            inner.push_str(" w:hAnsi=\"");
            escape_xml_attr(&f.western_font, &mut inner);
            inner.push('"');
        }
        if !f.cs_font.is_empty() {
            inner.push_str(" w:cs=\"");
            escape_xml_attr(&f.cs_font, &mut inner);
            inner.push('"');
        }
        inner.push_str("/>");
    }
    if f.bold {
        inner.push_str("<w:b/>");
    }
    if f.cs_bold == Some(true) {
        inner.push_str("<w:bCs/>");
    }
    if f.italic {
        inner.push_str("<w:i/>");
    }
    if f.cs_italic == Some(true) {
        inner.push_str("<w:iCs/>");
    }
    if f.underline {
        inner.push_str("<w:u w:val=\"single\"/>");
    }
    if f.strike {
        inner.push_str("<w:strike/>");
    }
    if f.hidden {
        inner.push_str("<w:vanish/>");
    }
    if let Some(col) = f.color {
        inner.push_str(&format!("<w:color w:val=\"{}\"/>", hex_color(col)));
    }
    if let Some(hl) = f.highlight {
        if let Some(name) = highlight_name(hl) {
            inner.push_str(&format!("<w:highlight w:val=\"{name}\"/>"));
        }
    }
    if let Some(sz) = f.size.filter(|v| v.is_finite()) {
        let half_pt = (sz.clamp(4.0, 144.0) * 2.0).round() as u32;
        inner.push_str(&format!("<w:sz w:val=\"{half_pt}\"/>"));
    }
    if let Some(sz) = f.cs_size.filter(|v| v.is_finite()) {
        let half_pt = (sz.clamp(4.0, 144.0) * 2.0).round() as u32;
        inner.push_str(&format!("<w:szCs w:val=\"{half_pt}\"/>"));
    }
    if f.rtl {
        inner.push_str("<w:rtl/>");
    }
    if let Some(lang) = f.language {
        inner.push_str("<w:lang w:bidi=\"");
        escape_xml_attr(lang, &mut inner);
        inner.push_str("\"/>");
    }
    if !inner.is_empty() {
        out.push_str("<w:rPr>");
        out.push_str(&inner);
        out.push_str("</w:rPr>");
    }
}

/// Escape literal text for Markdown so imported text never becomes active markup or HTML.
fn escape_markdown_text(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '#' | '~' | '|' | '!' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
}

fn validate_lossless_docx_support(doc: &Document) -> Result<()> {
    if !doc.header.is_empty()
        || !doc.footer.is_empty()
        || !doc.running.is_empty()
        || !doc.footnotes.is_empty()
        || !doc.endnotes.is_empty()
        || !doc.comments.is_empty()
    {
        return Err("refusing lossy docx save: headers, footers, notes, or comments are not yet serializable");
    }
    let has_picture = |p: &Paragraph| p.runs.iter().any(|r| r.picture.is_some());
    for block in &doc.blocks {
        match block {
            Block::Paragraph(p) if has_picture(p) => {
                return Err("refusing lossy docx save: embedded pictures are not yet serializable");
            }
            Block::Table(rows) => {
                for row in rows {
                    for cell in row {
                        if cell.paragraphs.iter().any(has_picture) {
                            return Err("refusing lossy docx save: embedded pictures are not yet serializable");
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn canonical_num_id(list: &str) -> &'static str {
    match list {
        "bullet" | "1" => "1",
        "decimal" | "ordered" | "2" => "2",
        "arabic" | "3" => "3",
        _ => "1",
    }
}

fn write_para_xml(
    p: &Paragraph,
    hyperlinks: &mut Vec<(String, String)>,
    out: &mut String,
) {
    out.push_str("<w:p>");
    let f = &p.format;
    let mut ppr = String::new();
    if f.heading > 0 && f.heading <= 6 {
        ppr.push_str(&format!("<w:pStyle w:val=\"Heading{}\"/>", f.heading));
        ppr.push_str(&format!("<w:outlineLvl w:val=\"{}\"/>", f.heading - 1));
    }
    if f.keep {
        ppr.push_str("<w:keepNext/>");
    }
    if f.page_break {
        ppr.push_str("<w:pageBreakBefore/>");
    }
    if !f.list.is_empty() && f.list.as_ref() != "0" {
        let num_id = canonical_num_id(f.list.as_ref());
        ppr.push_str(&format!(
            "<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{num_id}\"/></w:numPr>",
            f.level.min(8)
        ));
    }
    if let Some(bidi) = f.bidi {
        ppr.push_str(if bidi { "<w:bidi/>" } else { "<w:bidi w:val=\"0\"/>" });
    }
    let has_spacing = f.spacing.iter().any(|v| v.is_some());
    if has_spacing {
        ppr.push_str("<w:spacing");
        if let Some(b) = f.spacing[0].filter(|v| v.is_finite()) {
            ppr.push_str(&format!(" w:before=\"{}\"", (b.max(0.0) * 20.0).round() as i64));
        }
        if let Some(a) = f.spacing[1].filter(|v| v.is_finite()) {
            ppr.push_str(&format!(" w:after=\"{}\"", (a.max(0.0) * 20.0).round() as i64));
        }
        if let Some(l) = f.spacing[2].filter(|v| v.is_finite()) {
            if l < 0.0 {
                ppr.push_str(&format!(
                    " w:line=\"{}\" w:lineRule=\"auto\"",
                    ((-l).clamp(0.1, 10.0) * 240.0).round() as i64
                ));
            } else {
                ppr.push_str(&format!(
                    " w:line=\"{}\" w:lineRule=\"exact\"",
                    (l.clamp(0.0, 1000.0) * 20.0).round() as i64
                ));
            }
        }
        ppr.push_str("/>");
    }
    if f.indent.iter().any(|v| v.is_finite() && v.abs() > 0.01) {
        ppr.push_str("<w:ind");
        if f.indent[0].abs() > 0.01 {
            ppr.push_str(&format!(" w:left=\"{}\"", (f.indent[0] * 20.0).round() as i64));
        }
        if f.indent[1].abs() > 0.01 {
            ppr.push_str(&format!(" w:right=\"{}\"", (f.indent[1] * 20.0).round() as i64));
        }
        if f.indent[2] > 0.01 {
            ppr.push_str(&format!(
                " w:firstLine=\"{}\"",
                (f.indent[2] * 20.0).round() as i64
            ));
        } else if f.indent[2] < -0.01 {
            ppr.push_str(&format!(
                " w:hanging=\"{}\"",
                ((-f.indent[2]) * 20.0).round() as i64
            ));
        }
        ppr.push_str("/>");
    }
    if !f.align.is_empty() {
        let jc = match f.align.as_ref() {
            "physical-left" | "left" | "start" => "left",
            "physical-right" | "right" | "end" => "right",
            "center" => "center",
            "both" | "justify" => "both",
            "distribute" | "kashida" => "distribute",
            _ => "left",
        };
        ppr.push_str(&format!("<w:jc w:val=\"{jc}\"/>"));
    }
    if !ppr.is_empty() {
        out.push_str("<w:pPr>");
        out.push_str(&ppr);
        out.push_str("</w:pPr>");
    }

    for run in &p.runs {
        if run.format.generated_marker && !f.list.is_empty() && f.list.as_ref() != "0" {
            continue;
        }
        let safe_link = run
            .format
            .link
            .as_deref()
            .filter(|u| is_safe_external_link(u));
        let rid = safe_link.map(|url| {
            let id = format!("rId{}", hyperlinks.len() + 3);
            hyperlinks.push((id.clone(), url.to_string()));
            id
        });
        if let Some(ref rid) = rid {
            out.push_str(&format!("<w:hyperlink r:id=\"{rid}\">"));
        }
        out.push_str("<w:r>");
        write_run_props(&run.format, out);
        // Split run text on `\t`, `\n`, `\u{000C}` so OOXML uses native `<w:tab/>` and `<w:br/>`.
        let mut seg = String::new();
        let flush_seg = |buf: &mut String, dest: &mut String| {
            if !buf.is_empty() {
                dest.push_str("<w:t xml:space=\"preserve\">");
                escape_xml_text(buf, dest);
                dest.push_str("</w:t>");
                buf.clear();
            }
        };
        for ch in run.text.chars() {
            match ch {
                '\t' => {
                    flush_seg(&mut seg, out);
                    out.push_str("<w:tab/>");
                }
                '\n' => {
                    flush_seg(&mut seg, out);
                    out.push_str("<w:br/>");
                }
                '\u{000C}' => {
                    flush_seg(&mut seg, out);
                    out.push_str("<w:br w:type=\"page\"/>");
                }
                c => seg.push(c),
            }
        }
        flush_seg(&mut seg, out);
        out.push_str("</w:r>");
        if rid.is_some() {
            out.push_str("</w:hyperlink>");
        }
    }
    out.push_str("</w:p>");
}

/// Serialize `doc` into a valid, self-contained OOXML `.docx` ZIP package.
pub fn write_docx(doc: &Document) -> Result<Vec<u8>> {
    if doc.truncated {
        return Err("refusing to serialize truncated document");
    }
    validate_lossless_docx_support(doc)?;
    let mut hyperlinks: Vec<(String, String)> = Vec::new();
    let mut body = String::with_capacity(4096);
    body.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    body.push_str(&format!(
        "<w:document xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\"><w:body>"
    ));

    for block in &doc.blocks {
        if body.len() > MAX_XML_ENTRY_BYTES {
            return Err("serialized document.xml exceeds reader 8 MiB part limit");
        }
        match block {
            Block::Paragraph(p) => write_para_xml(p, &mut hyperlinks, &mut body),
            Block::Break => {
                body.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>");
            }
            Block::Table(rows) => {
                let bidi_tbl = rows
                    .first()
                    .and_then(|r| r.first())
                    .is_some_and(|c| c.mirrored);
                body.push_str("<w:tbl><w:tblPr>");
                if bidi_tbl {
                    body.push_str("<w:bidiVisual/>");
                }
                body.push_str("</w:tblPr>");
                if let Some(first_row) = rows
                    .first()
                    .filter(|r| r.iter().any(|c| c.width.is_some()))
                {
                    body.push_str("<w:tblGrid>");
                    for cell in first_row {
                        let dxa = (cell.width.unwrap_or(100.0).clamp(1.0, 2000.0) * 20.0)
                            .round() as u32;
                        body.push_str(&format!("<w:gridCol w:w=\"{dxa}\"/>"));
                    }
                    body.push_str("</w:tblGrid>");
                }
                for row in rows {
                    body.push_str("<w:tr>");
                    for cell in row {
                        body.push_str("<w:tc><w:tcPr>");
                        if let Some(w) = cell.width.filter(|v| v.is_finite() && *v > 0.0) {
                            let dxa = (w.clamp(1.0, 2000.0) * 20.0).round() as u32;
                            body.push_str(&format!("<w:tcW w:w=\"{dxa}\" w:type=\"dxa\"/>"));
                        }
                        if cell.span > 1 {
                            body.push_str(&format!("<w:gridSpan w:val=\"{}\"/>", cell.span));
                        }
                        if cell.continuation {
                            body.push_str("<w:vMerge/>");
                        } else if cell.rows > 1 {
                            body.push_str("<w:vMerge w:val=\"restart\"/>");
                        }
                        let side_tags = ["top", "right", "bottom", "left"];
                        let has_any_border =
                            cell.sides.iter().any(|s| s.is_some()) || cell.border.is_some();
                        if has_any_border {
                            body.push_str("<w:tcBorders>");
                            for (idx, tag) in side_tags.iter().enumerate() {
                                if let Some(col) = cell.sides[idx].or(cell.border) {
                                    body.push_str(&format!(
                                        "<w:{tag} w:val=\"single\" w:sz=\"4\" w:color=\"{}\"/>",
                                        hex_color(col)
                                    ));
                                } else {
                                    body.push_str(&format!("<w:{tag} w:val=\"none\"/>"));
                                }
                            }
                            body.push_str("</w:tcBorders>");
                        }
                        if let Some(fill) = cell.fill {
                            body.push_str(&format!(
                                "<w:shd w:val=\"clear\" w:fill=\"{}\"/>",
                                hex_color(fill)
                            ));
                        }
                        body.push_str("</w:tcPr>");
                        if cell.paragraphs.is_empty() {
                            body.push_str("<w:p/>");
                        } else {
                            for p in &cell.paragraphs {
                                write_para_xml(p, &mut hyperlinks, &mut body);
                            }
                        }
                        body.push_str("</w:tc>");
                    }
                    body.push_str("</w:tr>");
                }
                body.push_str("</w:tbl>");
            }
        }
    }

    // Section properties (`w:pgSz`, `w:pgMar`, `w:bidi`).
    let s = &doc.section;
    let pg_w = (s.width.clamp(72.0, 2000.0) * 20.0).round() as u32;
    let pg_h = (s.height.clamp(72.0, 2000.0) * 20.0).round() as u32;
    let mt = (s.margins[0].clamp(0.0, 500.0) * 20.0).round() as u32;
    let mr = (s.margins[1].clamp(0.0, 500.0) * 20.0).round() as u32;
    let mb = (s.margins[2].clamp(0.0, 500.0) * 20.0).round() as u32;
    let ml = (s.margins[3].clamp(0.0, 500.0) * 20.0).round() as u32;
    body.push_str(&format!(
        "<w:sectPr><w:pgSz w:w=\"{pg_w}\" w:h=\"{pg_h}\"/>\
         <w:pgMar w:top=\"{mt}\" w:right=\"{mr}\" w:bottom=\"{mb}\" w:left=\"{ml}\"/>"
    ));
    if s.rtl == Some(true) {
        body.push_str("<w:bidi/>");
    }
    body.push_str("</w:sectPr></w:body></w:document>");

    let content_types = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Types xmlns=\"{CT_NS}\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
         <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
         <Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\
         </Types>"
    );

    let root_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"{REL_NS}\">\
         <Relationship Id=\"rId1\" Type=\"{OFFICE_DOC_REL_TYPE}\" Target=\"word/document.xml\"/>\
         </Relationships>"
    );

    let mut doc_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"{REL_NS}\">\
         <Relationship Id=\"rId1\" Type=\"{STYLES_REL_TYPE}\" Target=\"styles.xml\"/>\
         <Relationship Id=\"rId2\" Type=\"{NUMBERING_REL_TYPE}\" Target=\"numbering.xml\"/>"
    );
    for (rid, target) in &hyperlinks {
        doc_rels.push_str(&format!(
            "<Relationship Id=\"{rid}\" Type=\"{HYPERLINK_REL_TYPE}\" Target=\""
        ));
        escape_xml_attr(target, &mut doc_rels);
        doc_rels.push_str("\" TargetMode=\"External\"/>");
    }
    doc_rels.push_str("</Relationships>");

    let mut styles = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:styles xmlns:w=\"{W_NS}\">\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\">\
         <w:name w:val=\"Normal\"/>\
         <w:rPr><w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/></w:rPr>\
         </w:style>"
    );
    let heading_sizes = [40, 32, 28, 24, 22, 20];
    for (i, &hsz) in heading_sizes.iter().enumerate() {
        let lvl = i + 1;
        styles.push_str(&format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{lvl}\">\
             <w:name w:val=\"heading {lvl}\"/>\
             <w:pPr><w:keepNext/><w:outlineLvl w:val=\"{i}\"/></w:pPr>\
             <w:rPr><w:b/><w:bCs/><w:sz w:val=\"{hsz}\"/><w:szCs w:val=\"{hsz}\"/></w:rPr>\
             </w:style>"
        ));
    }
    styles.push_str("</w:styles>");

    let mut numbering = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:numbering xmlns:w=\"{W_NS}\">"
    );
    for (abs_id, fmt, txt) in [
        (0, "bullet", "•"),
        (1, "decimal", "%1."),
        (2, "arabicAbjad", "%1."),
    ] {
        numbering.push_str(&format!("<w:abstractNum w:abstractNumId=\"{abs_id}\">"));
        for ilvl in 0..9 {
            let start = if fmt == "bullet" {
                ""
            } else {
                "<w:start w:val=\"1\"/>"
            };
            numbering.push_str(&format!(
                "<w:lvl w:ilvl=\"{ilvl}\">{start}<w:numFmt w:val=\"{fmt}\"/><w:lvlText w:val=\"{txt}\"/></w:lvl>"
            ));
        }
        numbering.push_str("</w:abstractNum>");
    }
    numbering.push_str(
        "<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\
         <w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>\
         <w:num w:numId=\"3\"><w:abstractNumId w:val=\"2\"/></w:num>\
         </w:numbering>",
    );

    let entries: [(&str, &[u8]); 6] = [
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/numbering.xml", numbering.as_bytes()),
        ("word/document.xml", body.as_bytes()),
    ];
    for &(_, bytes) in &entries {
        if bytes.len() > MAX_XML_ENTRY_BYTES {
            return Err("serialized XML part exceeds reader 8 MiB limit");
        }
    }

    let build_zip = |store_large: bool| -> Result<Vec<u8>> {
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let mut zip = ZipWriter::new(Cursor::new(Vec::with_capacity(body.len() + 2048)));
        for &(name, bytes) in &entries {
            let opts = if store_large { stored } else { deflated };
            zip.start_file(name, opts)
                .map_err(|_| "failed to start zip entry")?;
            zip.write_all(bytes)
                .map_err(|_| "failed to write zip entry")?;
        }
        let cursor = zip.finish().map_err(|_| "failed to finish zip archive")?;
        Ok(cursor.into_inner())
    };

    let candidate = build_zip(false)?;
    let mut needs_store = false;
    if let Ok(mut archive) = ZipArchive::new(Cursor::new(&candidate)) {
        for i in 0..archive.len() {
            if let Ok(entry) = archive.by_index(i) {
                let comp = entry.compressed_size().max(1);
                if entry.size() > comp.saturating_mul(MAX_SAFE_RATIO) {
                    needs_store = true;
                    break;
                }
            }
        }
    }
    if needs_store {
        build_zip(true)
    } else {
        Ok(candidate)
    }
}

/// Export `doc` to PlainText, Markdown, or sanitized HTML with explicit RTL/LTR directionality.
/// Fails closed on truncated documents; use [`export_text_with_options`] to explicitly opt into
/// partial export.
pub fn export_text(doc: &Document, format: ExportFormat) -> Result<String> {
    export_text_with_options(doc, format, false)
}

/// Export `doc` to PlainText, Markdown, or sanitized HTML with optional `allow_partial` override.
pub fn export_text_with_options(
    doc: &Document,
    format: ExportFormat,
    allow_partial: bool,
) -> Result<String> {
    if doc.truncated && !allow_partial {
        return Err("refusing to export truncated document");
    }
    let mut out = String::new();
    match format {
        ExportFormat::PlainText => {
            for (i, block) in doc.blocks.iter().enumerate() {
                if i > 0 {
                    out.push('\n');
                }
                match block {
                    Block::Paragraph(p) => {
                        for r in &p.runs {
                            out.push_str(&r.text);
                        }
                    }
                    Block::Break => out.push_str("---"),
                    Block::Table(rows) => {
                        for (ri, row) in rows.iter().enumerate() {
                            if ri > 0 {
                                out.push('\n');
                            }
                            for (ci, cell) in row.iter().enumerate() {
                                if ci > 0 {
                                    out.push('\t');
                                }
                                for (pi, p) in cell.paragraphs.iter().enumerate() {
                                    if pi > 0 {
                                        out.push(' ');
                                    }
                                    for r in &p.runs {
                                        out.push_str(&r.text);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        ExportFormat::Markdown => {
            for (i, block) in doc.blocks.iter().enumerate() {
                if i > 0 {
                    out.push_str("\n\n");
                }
                match block {
                    Block::Paragraph(p) => {
                        if p.format.heading > 0 && p.format.heading <= 6 {
                            for _ in 0..p.format.heading {
                                out.push('#');
                            }
                            out.push(' ');
                        } else if !p.format.list.is_empty() {
                            for _ in 0..p.format.level.min(8) {
                                out.push_str("  ");
                            }
                            if matches!(p.format.list.as_ref(), "decimal" | "ordered" | "2") {
                                out.push_str("1. ");
                            } else {
                                out.push_str("- ");
                            }
                        }
                        for r in &p.runs {
                            if r.text.is_empty()
                                || (r.format.generated_marker
                                    && !p.format.list.is_empty()
                                    && p.format.list.as_ref() != "0")
                            {
                                continue;
                            }
                            let emit_bold = r.format.bold && p.format.heading == 0;
                            if emit_bold {
                                out.push_str("**");
                            }
                            if r.format.italic {
                                out.push('*');
                            }
                            if r.format.strike {
                                out.push_str("~~");
                            }
                            escape_markdown_text(&r.text, &mut out);
                            if r.format.strike {
                                out.push_str("~~");
                            }
                            if r.format.italic {
                                out.push('*');
                            }
                            if emit_bold {
                                out.push_str("**");
                            }
                        }
                    }
                    Block::Break => out.push_str("---"),
                    Block::Table(rows) => {
                        for (ri, row) in rows.iter().enumerate() {
                            out.push('|');
                            for cell in row {
                                out.push(' ');
                                for (pi, p) in cell.paragraphs.iter().enumerate() {
                                    if pi > 0 {
                                        out.push(' ');
                                    }
                                    for r in &p.runs {
                                        escape_markdown_text(&r.text, &mut out);
                                    }
                                }
                                out.push_str(" |");
                            }
                            out.push('\n');
                            if ri == 0 {
                                out.push('|');
                                for _ in row {
                                    out.push_str(" --- |");
                                }
                                out.push('\n');
                            }
                        }
                    }
                }
            }
        }
        ExportFormat::Html => {
            let doc_dir = if doc.section.rtl == Some(true) {
                "rtl"
            } else {
                "ltr"
            };
            out.push_str(&format!(
                "<!DOCTYPE html><html dir=\"{doc_dir}\"><head><meta charset=\"utf-8\"></head><body>"
            ));
            for block in &doc.blocks {
                match block {
                    Block::Paragraph(p) => write_html_paragraph(p, doc.section.rtl, &mut out),
                    Block::Break => out.push_str("<hr/>"),
                    Block::Table(rows) => {
                        let tbl_dir = if rows
                            .first()
                            .and_then(|r| r.first())
                            .is_some_and(|c| c.mirrored)
                        {
                            "rtl"
                        } else {
                            "ltr"
                        };
                        out.push_str(&format!("<table dir=\"{tbl_dir}\">"));
                        for row in rows {
                            out.push_str("<tr>");
                            for cell in row {
                                out.push_str("<td>");
                                for p in &cell.paragraphs {
                                    write_html_paragraph(p, doc.section.rtl, &mut out);
                                }
                                out.push_str("</td>");
                            }
                            out.push_str("</tr>");
                        }
                        out.push_str("</table>");
                    }
                }
            }
            out.push_str("</body></html>");
        }
    }
    Ok(out)
}

fn write_html_paragraph(p: &Paragraph, doc_rtl: Option<bool>, out: &mut String) {
    let para_rtl = p.format.bidi.or(doc_rtl) == Some(true);
    let dir = if para_rtl { "rtl" } else { "ltr" };
    let tag = match p.format.heading {
        1 => "h1",
        2 => "h2",
        3 => "h3",
        4 => "h4",
        5 => "h5",
        6 => "h6",
        _ => "p",
    };
    out.push_str(&format!("<{tag} dir=\"{dir}\">"));
    for r in &p.runs {
        let link = r
            .format
            .link
            .as_deref()
            .filter(|u| is_safe_external_link(u));
        let explicit_dir = if r.format.rtl != para_rtl {
            Some(if r.format.rtl { "rtl" } else { "ltr" })
        } else {
            None
        };
        if let Some(d) = explicit_dir {
            out.push_str(&format!("<span dir=\"{d}\">"));
        }
        if let Some(url) = link {
            out.push_str("<a href=\"");
            escape_xml_attr(url, out);
            out.push_str("\">");
        }
        if r.format.bold {
            out.push_str("<strong>");
        }
        if r.format.italic {
            out.push_str("<em>");
        }
        if r.format.underline {
            out.push_str("<u>");
        }
        if r.format.strike {
            out.push_str("<s>");
        }
        escape_xml_text(&r.text, out);
        if r.format.strike {
            out.push_str("</s>");
        }
        if r.format.underline {
            out.push_str("</u>");
        }
        if r.format.italic {
            out.push_str("</em>");
        }
        if r.format.bold {
            out.push_str("</strong>");
        }
        if link.is_some() {
            out.push_str("</a>");
        }
        if explicit_dir.is_some() {
            out.push_str("</span>");
        }
    }
    out.push_str(&format!("</{tag}>"));
}

/// Atomically write raw bytes to `target` using exclusive temporary-file creation (`create_new`),
/// fsync, rename, and source-file identity protection.
pub fn write_bytes_atomic(
    bytes: &[u8],
    target: &Path,
    protected_input: Option<&Path>,
    allow_overwrite: bool,
) -> Result<()> {
    if protected_input.is_some_and(|src| same_file_identity(src, target)) {
        return Err("refusing to overwrite protected input document");
    }
    if !allow_overwrite && target.exists() {
        return Err("destination file already exists (pass --force to overwrite)");
    }
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let stem = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("document.docx");
    let pid = std::process::id();
    let mut created: Option<(PathBuf, fs::File)> = None;
    for attempt in 0u32..64 {
        let candidate = parent.join(format!(".{stem}.tmp.{pid}.{attempt}"));
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(file) => {
                created = Some((candidate, file));
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("failed to create temporary file"),
        }
    }
    let Some((temp, mut file)) = created else {
        return Err("failed to allocate unique temporary file");
    };
    if file.write_all(bytes).and_then(|_| file.sync_all()).is_err() {
        drop(file);
        let _ = fs::remove_file(&temp);
        return Err("failed to write temporary file");
    }
    drop(file);
    if fs::rename(&temp, target).is_err() {
        let _ = fs::remove_file(&temp);
        return Err("failed to commit saved file");
    }
    Ok(())
}

/// Atomically save a [`Document`] as `.docx` to `target`, refusing to silently clobber
/// `protected_input` (if provided) and refusing to overwrite an existing file unless
/// `allow_overwrite` is `true`.
pub fn save_docx_atomic(
    doc: &Document,
    target: &Path,
    protected_input: Option<&Path>,
    allow_overwrite: bool,
) -> Result<()> {
    let bytes = write_docx(doc)?;
    write_bytes_atomic(&bytes, target, protected_input, allow_overwrite)
}

fn same_file_identity(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if fs::canonicalize(a)
        .ok()
        .zip(fs::canonicalize(b).ok())
        .is_some_and(|(ca, cb)| ca == cb)
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fs::metadata(a)
            .ok()
            .zip(fs::metadata(b).ok())
            .is_some_and(|(ma, mb)| ma.dev() == mb.dev() && ma.ino() == mb.ino())
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{DocPos, DocRange, EditSession, ParaFormatPatch, RunFormatPatch};

    #[test]
    fn docx_round_trip_preserves_arabic_rtl_formatting_headings_tables_and_blocks_unsafe_links() {
        let mut s = EditSession::new_blank(true);
        s.apply_paragraph_format(
            0,
            0,
            &ParaFormatPatch {
                heading: Some(1),
                rtl: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        let end = s
            .insert_text(DocPos::new(0, 0), "عنوان عربي <script>", None, false)
            .unwrap();
        let p1 = s.split_paragraph(end).unwrap();
        let p1_end = s
            .insert_text(p1, "نص منسق مع رابط", None, false)
            .unwrap();
        s.apply_run_format(
            DocRange::new(p1, p1_end),
            &RunFormatPatch {
                bold: Some(true),
                italic: Some(true),
                color: Some(Some([10, 80, 160])),
                link: Some(Some("javascript:alert(1)".into())),
                ..Default::default()
            },
        )
        .unwrap();
        let tbl = s.insert_table(1, 2, 2).unwrap();
        s.set_cell_text(tbl, 0, 0, "خلية ١").unwrap();
        s.set_cell_text(tbl, 1, 1, "Cell 2").unwrap();

        let bytes = write_docx(s.document()).expect("write_docx succeeds");
        let reopened = crate::parse(&bytes).expect("reopen written docx");
        assert!(!reopened.truncated);
        assert_eq!(reopened.section.rtl, Some(true));
        assert!(reopened.blocks.len() >= 3);

        if let Block::Paragraph(h) = &reopened.blocks[0] {
            assert_eq!(h.format.heading, 1);
            assert_eq!(h.format.bidi, Some(true));
            let text: String = h.runs.iter().map(|r| r.text.as_str()).collect();
            assert_eq!(text, "عنوان عربي <script>");
        } else {
            panic!("expected heading paragraph");
        }
        if let Block::Paragraph(body) = &reopened.blocks[1] {
            assert!(body.runs[0].format.bold);
            assert!(body.runs[0].format.italic);
            assert_eq!(body.runs[0].format.color, Some([10, 80, 160]));
            assert!(
                body.runs[0].format.link.is_none(),
                "javascript: link must be stripped during docx serialization"
            );
        } else {
            panic!("expected body paragraph");
        }

        // Export HTML must escape `<script>` and drop `javascript:` links while preserving `dir="rtl"`.
        let html = export_text(&reopened, ExportFormat::Html).unwrap();
        assert!(html.contains("dir=\"rtl\""));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("javascript:"));

        // Export Markdown escapes literal `<script>` while preserving `# ` heading and `***` bold+italic.
        let md = export_text(&reopened, ExportFormat::Markdown).unwrap();
        assert!(md.starts_with("# عنوان عربي \\<script\\>"));
        assert!(md.contains("***نص منسق مع رابط***"));
    }

    #[test]
    fn save_docx_atomic_protects_input_existing_files_and_roundtrips() {
        let s = EditSession::new_blank(true);
        let dir = std::env::temp_dir().join(format!("nosos-save-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let input = dir.join("source.docx");
        let output = dir.join("edited.docx");
        let _ = fs::remove_file(&input);
        let _ = fs::remove_file(&output);
        save_docx_atomic(s.document(), &input, None, false).unwrap();
        // Existing file refused without allow_overwrite.
        assert!(save_docx_atomic(s.document(), &input, None, false).is_err());
        // Protected input refused even with allow_overwrite.
        assert!(save_docx_atomic(s.document(), &input, Some(&input), true).is_err());
        save_docx_atomic(s.document(), &output, Some(&input), false).unwrap();
        let reopened = crate::parse(&fs::read(&output).unwrap()).unwrap();
        assert_eq!(reopened.section.rtl, Some(true));
        let _ = fs::remove_file(&input);
        let _ = fs::remove_file(&output);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn round2_regressions_dirty_branching_graphemes_lists_and_lossy_guards() {
        // 1. Branching undo/edit never falsely reports clean after saving rev 1.
        let mut s = EditSession::new_blank(true);
        s.insert_text(DocPos::new(0, 0), "مرحبا", None, false).unwrap();
        s.mark_saved();
        assert!(!s.is_dirty());
        assert!(s.undo());
        assert!(s.is_dirty());
        s.insert_text(DocPos::new(0, 0), "سلام", None, false).unwrap();
        assert!(s.is_dirty(), "new branched edit must remain dirty even after undoing from saved rev");

        // 2. Arabic combining mark grapheme boundary is never split mid-cluster.
        let mut g = EditSession::new_blank(true);
        let word = "بَ"; // BA (2 bytes) + FATHA (2 bytes) = 1 extended grapheme cluster (4 bytes)
        g.insert_text(DocPos::new(0, 0), word, None, false).unwrap();
        let pos = g.insert_text(DocPos::new(0, 2), "X", None, false).unwrap();
        assert_eq!(pos.offset, 1, "offset inside Arabic diacritic must clamp to cluster start 0");
        assert_eq!(g.paragraph_text(0).unwrap(), "Xبَ");

        // 3. List marker does not duplicate on write -> parse -> write -> parse round-trip.
        let mut ls = EditSession::new_blank(false);
        ls.insert_text(DocPos::new(0, 0), "First item", None, false).unwrap();
        ls.apply_paragraph_format(
            0,
            0,
            &crate::edit::ParaFormatPatch {
                list: Some("bullet".into()),
                level: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
        let bytes1 = write_docx(ls.document()).unwrap();
        let doc1 = crate::parse(&bytes1).unwrap();
        let bytes2 = write_docx(&doc1).unwrap();
        let doc2 = crate::parse(&bytes2).unwrap();
        let t1 = export_text(&doc1, ExportFormat::Markdown).unwrap();
        let t2 = export_text(&doc2, ExportFormat::Markdown).unwrap();
        assert_eq!(t1, t2, "list round-trip must not duplicate bullet markers");

        // 4. Truncated documents refuse export by default unless allow_partial is set.
        let mut trunc = ls.document().clone();
        trunc.truncated = true;
        assert!(export_text(&trunc, ExportFormat::Markdown).is_err());
        assert!(export_text_with_options(&trunc, ExportFormat::Markdown, true).is_ok());
        assert!(write_docx(&trunc).is_err());

        // 5. Unsupported headers/comments/pictures fail closed on write_docx (zero silent loss).
        let mut with_header = ls.document().clone();
        with_header.header.push(Paragraph::default());
        assert!(write_docx(&with_header).is_err());
    }
}

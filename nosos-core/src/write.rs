// SPDX-License-Identifier: MPL-2.0
//! Deterministic OOXML `.docx` serializer and PlainText / Markdown / HTML exporters.
mod markdown;
/// Save a Word template while keeping any embedded VBA project intact.
pub fn write_template(doc: &crate::Document, macros: bool) -> crate::Result<Vec<u8>> {
    if doc.has_macros() && !macros {
        return Err("the document uses markup that cannot be edited safely");
    }
    crate::patch::template(&write_docx(doc)?, macros)
}
pub(crate) mod odt;
pub use crate::{flat::write_fodt, format::write_text, markdown::write_markdown};
pub use odt::{write_odt, write_ott};

/// Serialize a document as a file of this format.
pub fn write_as(doc: &crate::Document, format: crate::DocumentFormat) -> crate::Result<Vec<u8>> {
    use crate::DocumentFormat as F;
    match format {
        F::Word => write_docx(doc),
        F::OpenDocument => write_odt(doc),
        F::OpenDocumentTemplate => write_ott(doc),
        F::FlatOpenDocument => write_fodt(doc),
        F::RichText => crate::rtf::write(doc),
        F::Markdown => write_markdown(doc),
        F::PlainText => write_text(doc),
    }
    .inspect_err(|error| tracing::warn!(?format, error, "a document could not be written"))
}
mod assess;
mod marks;
mod objects;
mod styled;
#[cfg(not(target_arch = "wasm32"))]
use crate::store::{FileStamp, CHANGED_MEANWHILE};
use crate::{
    classify_link, Block, Cell, Change, Color, Document, Format, LinkScheme, Paragraph, Picture,
    Result, Run, Script,
};
pub use assess::{assess_save, SaveAssessment, SaveIssue, SaveRoute};
pub(crate) use objects::collect as objects;
pub use objects::PreservedObject;
use std::fmt::Write as _;
#[cfg(not(target_arch = "wasm32"))]
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

/// Maximum single XML part size (matches `package.rs` 24 MiB cap).
pub(crate) const MAX_XML_ENTRY_BYTES: usize = 24 * 1024 * 1024;
/// Maximum XML nodes per part (safely under `package.rs`'s 2,391,808-node cap).
pub(crate) const MAX_XML_NODES: u32 = 2_380_000;
/// Safe expansion-ratio ceiling below `package.rs`'s 200× bomb cap.
pub(crate) const MAX_SAFE_RATIO: u64 = 150;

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
const IMAGE_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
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
pub(crate) fn escape_xml_text(s: &str, out: &mut String) {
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

/// Text as a save leaves it: without the characters XML cannot hold, and with
/// one kind of line break.
pub(crate) fn clean_text(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '\r' => out.push('\n'),
            '\t' | '\n' | '\u{c}' => out.push(ch),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
}

/// Escape attribute values for XML 1.0 / HTML5.
pub(crate) fn escape_xml_attr(s: &str, out: &mut String) {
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

/// A link that is written: to a web or mail address, or to a bookmark.
pub(crate) fn is_safe_link(url: &str) -> bool {
    is_safe_external_link(url) || url.len() > 1 && url.starts_with('#')
}

/// Keep a range so Word REF fields can display the target text.
pub(crate) fn bookmark_xml(name: &str, id: u64, out: &mut String, ends: &mut String) {
    out.push_str(&format!("<w:bookmarkStart w:id=\"{id}\" w:name=\""));
    escape_xml_attr(name, out);
    out.push_str("\"/>");
    ends.push_str(&format!("<w:bookmarkEnd w:id=\"{id}\"/>"));
}

pub(crate) fn underline_xml(f: &Format) -> String {
    let mut xml = String::from("<w:u w:val=\"");
    escape_xml_attr(
        if f.underline {
            f.underline_kind.as_deref().unwrap_or("single")
        } else {
            "none"
        },
        &mut xml,
    );
    if let Some(c) = f.underline_color {
        xml.push_str(&format!("\" w:color=\"{}", hex_color(c)));
    }
    xml.push_str("\"/>");
    xml
}
pub(crate) fn hex_color(c: Color) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

pub(crate) fn is_safe_external_link(url: &str) -> bool {
    matches!(
        classify_link(url),
        LinkScheme::Http | LinkScheme::Https | LinkScheme::Mailto
    )
}

pub(crate) fn highlight_name(c: Color) -> Option<&'static str> {
    match c {
        [255, 0, 255] => Some("magenta"),
        [0, 0, 128] => Some("darkBlue"),
        [0, 128, 128] => Some("darkCyan"),
        [0, 128, 0] => Some("darkGreen"),
        [128, 0, 128] => Some("darkMagenta"),
        [128, 0, 0] => Some("darkRed"),
        [128, 128, 0] => Some("darkYellow"),
        [128, 128, 128] => Some("darkGray"),
        [192, 192, 192] => Some("lightGray"),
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

fn shading_xml(c: Color) -> String {
    format!(
        "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>",
        hex_color(c)
    )
}

pub(crate) fn border_kind(b: &crate::Border) -> &'static str {
    match b.style {
        crate::BorderStyle::Thick => "thick",
        crate::BorderStyle::Single => "single",
        crate::BorderStyle::Double => "double",
        crate::BorderStyle::Dotted => "dotted",
        crate::BorderStyle::Dashed => "dashed",
    }
}
/// In eighths of a point.
pub(crate) fn border_size(b: &crate::Border) -> u32 {
    (b.width.clamp(0.25, 12.) * 8.).round() as u32
}
fn painted_shading(c: Color, pattern: Option<&crate::Pattern>) -> String {
    let Some(p) = pattern else {
        return shading_xml(c);
    };
    let mut kind = String::new();
    escape_xml_attr(&p.kind, &mut kind);
    format!(
        r#"<w:shd w:val="{kind}" w:color="{}" w:fill="{}"/>"#,
        hex_color(p.ink),
        hex_color(p.paper)
    )
}
/// The borders and shading of a paragraph, in schema order.
fn write_frame(frame: &crate::Frame, out: &mut String) {
    if frame.borders.iter().any(Option::is_some) {
        out.push_str("<w:pBdr>");
        for (tag, i) in [
            ("top", 0),
            ("left", 3),
            ("bottom", 2),
            ("right", 1),
            ("between", 4),
        ] {
            if let Some(b) = frame.borders[i] {
                out.push_str(&format!(
                    "<w:{tag} w:val=\"{}\" w:sz=\"{}\" w:space=\"{}\" w:color=\"{}\"/>",
                    border_kind(&b),
                    border_size(&b),
                    b.space.clamp(0., 31.).round() as u32,
                    hex_color(b.color)
                ))
            }
        }
        out.push_str("</w:pBdr>")
    }
    if let Some(fill) = frame.fill {
        out.push_str(&painted_shading(fill, frame.pattern.as_deref()))
    }
}

/// What Word calls superscript, subscript and neither.
pub(crate) fn script_name(script: Script) -> &'static str {
    match script {
        Script::Above => "superscript",
        Script::Below => "subscript",
        _ => "baseline",
    }
}
pub(crate) fn half_points(points: f32) -> String {
    ((points.clamp(-200., 200.) * 2.).round() as i32).to_string()
}

/// Flatten a foreign style's inheritance into local properties. No relationship
/// IDs, embedded objects or references to a foreign base style cross packages.
pub(crate) fn imported_style(
    id: &str,
    name: &str,
    character: bool,
    look: &Format,
) -> Result<String> {
    let kind = if character { "character" } else { "paragraph" };
    let mut xml =
        format!(r#"<w:style w:type="{kind}" w:customStyle="1" w:styleId="{id}"><w:name w:val=""#);
    escape_xml_attr(name, &mut xml);
    xml.push_str(r#""/>"#);
    if !character {
        let styles = crate::Styles::new_document();
        let tree = styles.tree()?;
        let mut sheet = styled::Sheet::new(&styles, &tree);
        let mut base = look.clone();
        base.style_id = "".into();
        base.restyled = true;
        xml.push_str("<w:pPr>");
        xml.push_str(&sheet.paragraph(&base, None));
        xml.push_str("</w:pPr>");
    }
    write_run_props(look, None, &mut xml);
    xml.push_str("</w:style>");
    Ok(xml)
}

fn write_run_props(f: &Format, style: Option<usize>, out: &mut String) {
    let mut inner = String::new();
    if let Some(id) = style {
        inner.push_str(&format!(r#"<w:rStyle w:val="Odt{id}"/>"#))
    }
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
    } else if f.bold_set {
        inner.push_str("<w:b w:val=\"0\"/>");
    }
    if let Some(cs_b) = f.cs_bold {
        inner.push_str(if cs_b {
            "<w:bCs/>"
        } else {
            "<w:bCs w:val=\"0\"/>"
        });
    }
    if f.italic {
        inner.push_str("<w:i/>");
    }
    if let Some(cs_i) = f.cs_italic {
        inner.push_str(if cs_i {
            "<w:iCs/>"
        } else {
            "<w:iCs w:val=\"0\"/>"
        });
    }
    if f.caps {
        inner.push_str("<w:caps/>");
    }
    if f.small_caps {
        inner.push_str("<w:smallCaps/>");
    }
    if f.strike {
        inner.push_str("<w:strike/>");
    }
    if f.double_strike {
        inner.push_str("<w:dstrike/>");
    }
    let proof = f.proofing.as_deref();
    if proof.is_some_and(|p| p.off) {
        inner.push_str("<w:noProof/>");
    }
    if f.hidden {
        inner.push_str("<w:vanish/>");
    }
    if let Some(col) = f.color {
        inner.push_str(&format!("<w:color w:val=\"{}\"/>", hex_color(col)));
    }
    if f.letter_spacing != 0. && f.letter_spacing.is_finite() {
        inner.push_str(&format!(
            r#"<w:spacing w:val="{}"/>"#,
            (f.letter_spacing * 20.).round() as i64
        ));
    }
    if let Some(width) = f.text_scale {
        inner.push_str(&format!(r#"<w:w w:val="{width}"/>"#));
    }
    if let Some(kern) = f.kern {
        inner.push_str(&format!(r#"<w:kern w:val="{kern}"/>"#));
    }
    if f.raised != 0. {
        inner.push_str(&format!(
            "<w:position w:val=\"{}\"/>",
            half_points(f.raised)
        ));
    }
    if let Some(sz) = f.size.filter(|v| v.is_finite()) {
        let half_pt = (sz.clamp(crate::SIZES[0], crate::SIZES[1]) * 2.0).round() as u32;
        inner.push_str(&format!("<w:sz w:val=\"{half_pt}\"/>"));
    }
    if let Some(sz) = f.cs_size.filter(|v| v.is_finite()) {
        let half_pt = (sz.clamp(crate::SIZES[0], crate::SIZES[1]) * 2.0).round() as u32;
        inner.push_str(&format!("<w:szCs w:val=\"{half_pt}\"/>"));
    }
    if let Some(hl) = f.highlight {
        if let Some(name) = highlight_name(hl) {
            inner.push_str(&format!("<w:highlight w:val=\"{name}\"/>"));
        }
    }
    if f.underline {
        inner.push_str(&underline_xml(f));
    }
    if let Some(b) = f.run_border {
        inner.push_str(&format!(
            r#"<w:bdr w:val="{}" w:sz="{}" w:space="{}" w:color="{}"/>"#,
            border_kind(&b),
            border_size(&b),
            b.space.round(),
            hex_color(b.color)
        ))
    }
    if let Some(shade) = f
        .shade
        .or_else(|| f.highlight.filter(|c| highlight_name(*c).is_none()))
    {
        inner.push_str(&painted_shading(shade, f.pattern.as_deref()));
    }
    if f.script != Script::None {
        inner.push_str(&format!(
            "<w:vertAlign w:val=\"{}\"/>",
            script_name(f.script)
        ));
    }
    if f.rtl {
        inner.push_str("<w:rtl/>");
    }
    let latin = proof.and_then(|p| p.latin.as_deref());
    let complex = proof.and_then(|p| p.complex.as_deref()).or(f.language);
    let east = proof.and_then(|p| p.east_asia.as_deref());
    if latin.or(complex).or(east).is_some() {
        inner.push_str("<w:lang");
        for (name, lang) in [("val", latin), ("bidi", complex), ("eastAsia", east)] {
            if let Some(lang) = lang {
                inner.push_str(&format!(" w:{name}=\""));
                escape_xml_attr(lang, &mut inner);
                inner.push('"');
            }
        }
        inner.push_str("/>");
    }
    crate::typography::properties(&Format::default(), f, |_, xml| {
        if let Some(xml) = xml {
            inner.push_str(&xml);
        }
    });
    if !inner.is_empty() {
        out.push_str("<w:rPr>");
        out.push_str(&inner);
        out.push_str("</w:rPr>");
    }
}

/// Escape literal text for Markdown so imported text never becomes active markup, lists,
/// thematic breaks, or HTML character references.
fn escape_markdown_text(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '\\' | '*' | '_' | '`' | '[' | ']' | '<' | '>' | '#' | '~' | '|' | '!' | '-' | '+'
            | '.' | '&' | '(' | ')' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
}

/// Markdown has no sign of its own for superscript and subscript. Their HTML
/// is part of it, and without it m² would read m2.
fn script_tag(f: &Format) -> Option<&'static str> {
    match f.script {
        Script::Above => Some("sup"),
        Script::Below => Some("sub"),
        _ => None,
    }
}
fn markdown_words(r: &Run, out: &mut String) {
    let tag = script_tag(&r.format);
    if let Some(tag) = tag {
        out.push_str(&format!("<{tag}>"))
    }
    escape_markdown_text(&crate::layout::signs(r), out);
    if let Some(tag) = tag {
        out.push_str(&format!("</{tag}>"))
    }
}

pub const REVISION_SAVE_ERROR: &str =
    "refusing lossy docx save: tracked changes cannot be preserved";

fn serializable(picture: &Picture, odt: bool) -> bool {
    if let Some(art) = picture.art.as_deref() {
        return !picture.locked && !matches!(art, crate::artwork::Artwork::Diagram(_));
    }
    // ODF frames are locked for editing, including ordinary inline images.
    (!picture.locked || (odt && !picture.cropped && picture.anchor.is_none()))
        && (picture.anchor.is_none() || picture.side.is_some() || picture.floating.is_some())
        && picture
            .data
            .as_ref()
            .is_some_and(|d| crate::drawing::kind(d).is_some())
}

fn no_comments<T>() -> Result<T> {
    Err("refusing lossy docx save: headers, footers, notes, or comments are not yet serializable")
}
/// What a new Word file could not keep of `doc`, with the reason a save gives.
fn docx_issues(doc: &Document) -> Vec<(SaveIssue, &'static str)> {
    let mut out = vec![];
    let mut add = |issue, check: Result<()>| {
        if let Err(reason) = check {
            out.push((issue, reason))
        }
    };
    let odt = doc.odt_origin.is_some();
    let parted = || marks::parted(doc).map(|_| ());
    add(
        SaveIssue::TrackedChanges,
        marks::check(doc).and_then(|()| parted()),
    );
    if (!odt && (!doc.header.is_empty() || !doc.footer.is_empty()))
        || !doc.running.is_empty()
        || !marks::notes_fit(doc)
    {
        add(SaveIssue::CommentsAndNotes, no_comments())
    }
    let strange = |r: &Run| {
        let link = r.format.link.as_deref();
        link.is_some_and(|url| !is_safe_link(url))
    };
    if odt && doc.any_paragraph(|p| p.runs.iter().any(strange)) {
        add(
            SaveIssue::Links,
            Err("refusing lossy docx save: unsupported OpenDocument hyperlink target"),
        )
    }
    let objects =
        || Err("refusing lossy docx save: unsupported OpenDocument objects or hidden text");
    let pictures = || Err("refusing lossy docx save: embedded pictures are not yet serializable");
    if odt && doc.any_paragraph(|p| p.runs.iter().any(|r| r.format.equation.is_some())) {
        add(SaveIssue::Equations, objects())
    }
    // A placeholder stands for an object, and is not a picture that is drawn.
    let lost = |g: &crate::Graphic| g.placeholder.is_some() && !objects::holds(doc, g);
    let graphics = |p: &Paragraph, test: &dyn Fn(&crate::Graphic) -> bool| {
        let all = p.format.graphics.as_deref().unwrap_or_default();
        all.iter().any(test)
    };
    if objects::kept(doc, true).is_none() || doc.any_paragraph(|p| graphics(p, &lost)) {
        add(
            SaveIssue::UndrawnObjects,
            if doc.format.is_open_document() {
                objects()
            } else {
                pictures()
            },
        )
    }
    if doc.any_paragraph(|p| {
        graphics(p, &|g| g.placeholder.is_none())
            || p.runs
                .iter()
                .filter_map(|r| r.picture.as_ref())
                .any(|i| !serializable(i, odt))
    }) {
        add(SaveIssue::Pictures, pictures())
    }
    out
}

fn validate_lossless_docx_support(doc: &Document) -> Result<()> {
    let first = docx_issues(doc).into_iter().next();
    first.map_or(Ok(()), |(_, reason)| Err(reason))
}

/// The document without its headers and what a new file does not say of its
/// pages, which are added to a file that has the rest.
fn without_pages(doc: &Document) -> Option<Document> {
    let own = |s: &crate::Section| {
        s.first
            || s.even
            || s.headers.iter().chain(&s.footers).any(Option::is_some)
            || (s.header_distance, s.footer_distance) != (36., 36.)
    };
    if !doc
        .running
        .keys()
        .all(|part| doc.stories.contains_key(part))
        || (doc.compat == Default::default()
            && doc.hyphenation == Default::default()
            && !doc
                .sections
                .iter()
                .map(|(_, s)| s)
                .chain([&doc.section])
                .any(own))
    {
        return None;
    }
    let mut text = doc.clone();
    text.compat = Default::default();
    text.hyphenation = Default::default();
    text.running.clear();
    text.stories.clear();
    for s in text
        .sections
        .iter_mut()
        .map(|(_, s)| s)
        .chain([&mut text.section])
    {
        (s.first, s.even) = (false, false);
        (s.headers, s.footers) = Default::default();
        (s.header_distance, s.footer_distance) = (36., 36.)
    }
    Some(text)
}

pub(crate) fn infer_list_abstract_kind(p: &Paragraph, lists: &Lists) -> u8 {
    match p.format.list.as_ref() {
        "bullet" => return 0,
        "decimal" | "ordered" => return 1,
        "arabic" => return 2,
        _ => {}
    }
    // A list with levels of its own says what it numbers with.
    if let Some(style) = lists.get(&p.format.list) {
        return match &*style.levels[p.format.level.min(8)].format {
            "bullet" | "none" => 0,
            "arabicAbjad" | "arabicAlpha" => 2,
            _ => 1,
        };
    }
    if let Some(marker) = p.runs.iter().find(|r| r.format.generated_marker) {
        let trimmed = marker.text.trim();
        if let Some(first) = trimmed.chars().next() {
            // An `o` alone is the bullet Word draws for a second level; `o.`
            // or `o)` is a letter.
            if first == 'o' && trimmed.len() > 1 {
                return 1;
            }
            if matches!(
                first,
                '•' | '◦'
                    | '▪'
                    | '-'
                    | '–'
                    | '—'
                    | '*'
                    | '○'
                    | '■'
                    | '➢'
                    | '✓'
                    | '‣'
                    | 'o'
                    | '❖'
                    | '❑'
                    | '◻'
                    | '⬥'
                    | '−'
                    | '→'
                    | '●'
                    | '□'
                    | '◆'
                    | '➔'
                    | '⇨'
                    | '☑'
                    | '☒'
                    | '♦'
                    | '✔'
                    | '✘'
                    | '☐'
                    | '▲'
                    | '▼'
                    | '◀'
                    | '▶'
            ) {
                return 0;
            }
            if ('\u{0621}'..='\u{064A}').contains(&first) {
                return 2;
            }
            return 1;
        }
    }
    match p.format.list.as_ref() {
        "1" => 0,
        "3" => 2,
        _ => 1,
    }
}

pub(crate) type Lists = std::collections::BTreeMap<std::sync::Arc<str>, crate::ListStyle>;

type StyleIds = std::collections::BTreeMap<(&'static str, std::sync::Arc<str>), usize>;
/// The numbering instances a save writes, as it goes through the paragraphs.
struct Numbering<'d> {
    lists: &'d Lists,
    /// Each numbering instance, with the canonical abstract list it falls back to.
    defs: Vec<(String, u8)>,
    /// The instance each canonical kind of authored list was given.
    authored: [Option<String>; 3],
    /// Lists built by hand with levels of their own, by the instance each was
    /// given, so each keeps its own numbering.
    named: Vec<(&'d str, String)>,
    /// The names of the bookmarks written so far, which are numbered too.
    bookmarks: std::collections::HashSet<String>,
    /// The images of the pictures in the text, and how many drawings show them.
    pictures: Vec<std::sync::Arc<[u8]>>,
    drawings: u32,
    art: Vec<crate::artwork::Part>,
    /// The styles that paragraphs and text can have.
    sheet: styled::Sheet<'d>,
    references: String,
    odt_styles: Option<StyleIds>,
    marks: marks::Marks,
    /// The undrawn objects written so far.
    objects: Vec<std::sync::Arc<PreservedObject>>,
}
impl Numbering<'_> {
    fn odt_style(&mut self, kind: &'static str, name: &std::sync::Arc<str>) -> Option<usize> {
        let styles = self.odt_styles.as_mut()?;
        if name.is_empty() {
            return None;
        }
        let next = styles.len() + 1;
        Some(*styles.entry((kind, name.clone())).or_insert(next))
    }
    fn unused_id(&self, preferred: &str) -> String {
        if !self.defs.iter().any(|(id, _)| id == preferred) {
            return preferred.to_string();
        }
        let mut candidate = 100u32;
        loop {
            let s = candidate.to_string();
            if !self.defs.iter().any(|(id, _)| id == &s) {
                break s;
            }
            candidate = candidate.saturating_add(1);
        }
    }
    /// The list and levels a numbering instance writes, if it has levels of its own.
    fn style(&self, id: &str) -> Option<(&str, &crate::ListStyle)> {
        self.lists
            .iter()
            .find(|(list, _)| canonical_imported_num_id(list).as_deref() == Some(id))
            .map(|(list, style)| (&**list, style))
            .or_else(|| {
                let (list, _) = self.named.iter().find(|(_, named)| named == id)?;
                self.lists.get_key_value(*list).map(|(l, s)| (&**l, s))
            })
    }
}

pub(crate) fn is_zero_list_id(list: &str) -> bool {
    !list.is_empty() && list.bytes().all(|b| b == b'0')
}

pub(crate) fn canonical_imported_num_id(list: &str) -> Option<String> {
    if list.is_empty() || !list.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let trimmed = list.trim_start_matches('0');
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn reserve_imported_num_id(p: &Paragraph, num: &mut Numbering<'_>) {
    let Some(canon) = canonical_imported_num_id(p.format.list.as_ref()) else {
        return;
    };
    if !num.defs.iter().any(|(id, _)| id == &canon) {
        let kind = infer_list_abstract_kind(p, num.lists);
        num.defs.push((canon, kind));
    }
}

fn resolve_num_id(p: &Paragraph, num: &mut Numbering<'_>) -> String {
    let abs_kind = infer_list_abstract_kind(p, num.lists);
    if let Some(canon) = canonical_imported_num_id(p.format.list.as_ref()) {
        if !num.defs.iter().any(|(id, _)| id == &canon) {
            num.defs.push((canon.clone(), abs_kind));
        }
        return canon;
    }
    if let Some((list, _)) = num.lists.get_key_value(&p.format.list) {
        if let Some((_, id)) = num.named.iter().find(|(named, _)| *named == &**list) {
            return id.clone();
        }
        let id = num.unused_id("100");
        num.defs.push((id.clone(), abs_kind));
        num.named.push((list, id.clone()));
        return id;
    }
    if let Some(ref existing) = num.authored[abs_kind as usize] {
        return existing.clone();
    }
    let chosen = num.unused_id(match abs_kind {
        0 => "1",
        2 => "3",
        _ => "2",
    });
    num.defs.push((chosen.clone(), abs_kind));
    num.authored[abs_kind as usize] = Some(chosen.clone());
    chosen
}

/// One level of a list: start, number format, restart, legal numbering and
/// label from the model, with the source's other properties (paragraph style,
/// suffix, picture bullet, justification, indents, label font) rebuilt from the
/// allow-list, in schema order. A level the source did not define numbers in
/// decimals. A bullet or unnumbered level with no label keeps none. A picture
/// bullet is named only while the file holds it.
fn write_list_level(ilvl: usize, level: &crate::ListLevel, pictures: &[&str], out: &mut String) {
    use crate::numbering::{rebuilt, AFTER_TEXT, BEFORE_TEXT};
    let format: &str = if level.format.is_empty() {
        "decimal"
    } else {
        &level.format
    };
    let text = if level.text.is_empty() && !matches!(format, "none" | "bullet") {
        format!("%{}.", ilvl + 1)
    } else {
        level.text.to_string()
    };
    let [style, suffix] =
        <[String; 2]>::try_from(rebuilt(&level.before_text, &BEFORE_TEXT)).unwrap_or_default();
    let mut after = rebuilt(&level.after_text, &AFTER_TEXT);
    crate::numbering::marker_properties(level, &mut after);
    let picture = std::mem::take(&mut after[0]);
    out.push_str(&format!(
        "<w:lvl w:ilvl=\"{ilvl}\"><w:start w:val=\"{}\"/><w:numFmt w:val=\"",
        level.start
    ));
    escape_xml_attr(format, out);
    out.push_str("\"/>");
    if let Some(restart) = level.restart {
        out.push_str(&format!("<w:lvlRestart w:val=\"{}\"/>", restart.min(9)));
    }
    out.push_str(&style);
    if level.legal {
        out.push_str("<w:isLgl/>");
    }
    out.push_str(&suffix);
    out.push_str("<w:lvlText w:val=\"");
    escape_xml_attr(&text, out);
    out.push_str("\"/>");
    let named = roxmltree::Document::parse(&format!("<w:x xmlns:w=\"{W_NS}\">{picture}</w:x>"))
        .ok()
        .and_then(|tree| {
            let id = tree.root_element().first_element_child()?;
            id.attribute((W_NS, "val")).map(|v| pictures.contains(&v))
        })
        .unwrap_or(false);
    if named {
        out.push_str(&picture);
    }
    for piece in &after[1..] {
        out.push_str(piece);
    }
    out.push_str("</w:lvl>");
}

/// The nine levels of a list made in the editor: bullets, numbers or Arabic
/// letters, by the kind [`infer_list_abstract_kind`] gives.
pub(crate) fn authored_levels(kind: u8, out: &mut String) {
    let format = ["bullet", "decimal", "arabicAbjad"][usize::from(kind.min(2))];
    for ilvl in 0..9 {
        let (start, text) = if kind == 0 {
            ("", "•".to_string())
        } else {
            ("<w:start w:val=\"1\"/>", format!("%{}.", ilvl + 1))
        };
        out.push_str(&format!(
            "<w:lvl w:ilvl=\"{ilvl}\">{start}<w:numFmt w:val=\"{format}\"/><w:lvlText w:val=\"{text}\"/></w:lvl>"
        ));
    }
}

/// A list definition with the levels of `style`.
pub(crate) fn abstract_list_xml(id: usize, style: &crate::ListStyle, out: &mut String) {
    out.push_str(&format!("<w:abstractNum w:abstractNumId=\"{id}\">"));
    for piece in crate::numbering::rebuilt(&style.head, &crate::numbering::HEAD) {
        out.push_str(&piece);
    }
    for (ilvl, level) in style.levels.iter().enumerate() {
        write_list_level(ilvl, level, &[], out);
    }
    out.push_str("</w:abstractNum>");
}

/// The style of a heading level, for a file that has none.
pub(crate) fn heading_style_xml(id: &str, level: usize) -> String {
    let size = [40, 32, 28, 24, 22, 20][level.clamp(1, 6) - 1];
    format!(
        "<w:style w:type=\"paragraph\" w:styleId=\"{id}\">\
         <w:name w:val=\"heading {level}\"/>\
         <w:pPr><w:keepNext/><w:outlineLvl w:val=\"{}\"/></w:pPr>\
         <w:rPr><w:b/><w:bCs/><w:sz w:val=\"{size}\"/><w:szCs w:val=\"{size}\"/></w:rPr>\
         </w:style>",
        level - 1
    )
}

fn link_relationships(links: &[(String, String)], out: &mut String) {
    for (rid, target) in links {
        out.push_str(&format!(
            "<Relationship Id=\"{rid}\" Type=\"{HYPERLINK_REL_TYPE}\" Target=\""
        ));
        escape_xml_attr(target, out);
        out.push_str("\" TargetMode=\"External\"/>");
    }
}

fn write_sect_pr_xml(s: &crate::Section, references: &str, out: &mut String) {
    let pg_w = (s.width.clamp(72.0, 2000.0) * 20.0).round() as u32;
    let pg_h = (s.height.clamp(72.0, 2000.0) * 20.0).round() as u32;
    let mt = (s.margins[0].clamp(0.0, 500.0) * 20.0).round() as u32;
    let mr = (s.margins[1].clamp(0.0, 500.0) * 20.0).round() as u32;
    let mb = (s.margins[2].clamp(0.0, 500.0) * 20.0).round() as u32;
    let ml = (s.margins[3].clamp(0.0, 500.0) * 20.0).round() as u32;
    let start = if s.break_type() == "nextPage" {
        String::new()
    } else {
        format!(r#"<w:type w:val="{}"/>"#, s.break_type())
    };
    let orientation = if s.width > s.height {
        r#" w:orient="landscape""#
    } else {
        ""
    };
    let mut notes = String::new();
    let usual = crate::scholar::default_notes();
    for ((kind, own), usual) in ["footnotePr", "endnotePr"]
        .into_iter()
        .zip(&s.notes)
        .zip(&usual)
    {
        if own != usual {
            notes.push_str(&format!(
                r#"<w:{kind}><w:pos w:val="{}"/><w:numFmt w:val="{}"/><w:numStart w:val="{}"/><w:numRestart w:val="{}"/></w:{kind}>"#,
                own.position, own.format, own.start, own.restart
            ))
        }
    }
    out.push_str(&format!(
        "<w:sectPr>{references}{notes}{start}<w:pgSz w:w=\"{pg_w}\" w:h=\"{pg_h}\"{orientation}/>\
         <w:pgMar w:top=\"{mt}\" w:right=\"{mr}\" w:bottom=\"{mb}\" w:left=\"{ml}\"/>"
    ));
    out.push_str(&s.numbering_xml("w").unwrap_or_default());
    if let Some(numbers) = s.line_numbers {
        out.push_str(&numbers.xml("w"));
    }
    if let Some(xml) = s.columns_xml("w") {
        out.push_str(&xml);
    }
    out.push_str(&s.alignment_xml("w").unwrap_or_default());
    if s.direction != crate::table::Turn::Horizontal {
        let dir = if s.direction == crate::table::Turn::Up {
            "btLr"
        } else {
            "tbRl"
        };
        out.push_str(&format!(r#"<w:textDirection w:val="{dir}"/>"#));
    }
    if let Some(rtl) = s.rtl {
        out.push_str(if rtl {
            "<w:bidi/>"
        } else {
            "<w:bidi w:val=\"0\"/>"
        });
    }
    out.push_str("</w:sectPr>");
}

pub(crate) fn write_tabs(f: &Format, ppr: &mut String) {
    if f.tab_stops.is_some() || !f.tab_clears.is_empty() {
        let stops = f.tab_stops.as_deref().unwrap_or_default();
        use nosos_text::{TabAlignment, TabLeader};
        ppr.push_str("<w:tabs>");
        for pos in &*f.tab_clears {
            ppr.push_str(&format!(r#"<w:tab w:val="clear" w:pos="{pos}"/>"#));
        }
        for stop in stops {
            let kind = match stop.alignment {
                TabAlignment::Left => "left",
                TabAlignment::Right => "right",
                TabAlignment::Center => "center",
                TabAlignment::Decimal => "decimal",
                TabAlignment::Bar => "bar",
            };
            let leader = match stop.leader {
                Some(TabLeader::Solid) => "underscore",
                Some(TabLeader::Dot) => "dot",
                Some(TabLeader::Hyphen) => "hyphen",
                None => "none",
            };
            ppr.push_str(&format!(
                r#"<w:tab w:val="{kind}" w:leader="{leader}" w:pos="{}"/>"#,
                (stop.position * 20.).round() as i64
            ));
        }
        ppr.push_str("</w:tabs>");
    }
}

/// The look of a paragraph, or the one it had before a tracked change.
fn paragraph_look(p: &Paragraph, num: &mut Numbering<'_>, ppr: &mut String) {
    let f = &p.format;
    if f.restyled {
        let listed = !f.list.is_empty() && !is_zero_list_id(&f.list);
        let number = listed.then(|| resolve_num_id(p, num));
        ppr.push_str(&num.sheet.paragraph(f, number))
    } else {
        write_look(p, num, ppr)
    }
}

/// Direct paragraph properties and the imported style or heading they refine.
fn write_look(p: &Paragraph, num: &mut Numbering<'_>, ppr: &mut String) {
    let f = &p.format;
    if let Some(id) = num.odt_style("paragraph", &f.style_id) {
        ppr.push_str(&format!(r#"<w:pStyle w:val="Odt{id}"/>"#));
    } else if f.heading > 0 && f.heading <= 6 {
        ppr.push_str(&format!("<w:pStyle w:val=\"Heading{}\"/>", f.heading));
    }
    if f.keep {
        ppr.push_str("<w:keepNext/>");
    } else if f.heading > 0 && f.heading <= 6 {
        // The style asks for it.
        ppr.push_str("<w:keepNext w:val=\"0\"/>");
    }
    if f.keep_lines {
        ppr.push_str("<w:keepLines/>");
    }
    if f.page_break {
        ppr.push_str("<w:pageBreakBefore/>");
    }
    if let Some(frame) = &f.text_frame {
        ppr.push_str(&frame.xml());
    }
    if let Some(on) = f.widow_control {
        ppr.push_str(if on {
            "<w:widowControl/>"
        } else {
            "<w:widowControl w:val=\"0\"/>"
        });
    }
    if !f.list.is_empty() && !is_zero_list_id(f.list.as_ref()) {
        let num_id = resolve_num_id(p, num);
        ppr.push_str(&format!(
            "<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{num_id}\"/></w:numPr>",
            f.level.min(8)
        ));
    }
    if let Some(on) = f.suppress_line_numbers {
        ppr.push_str(&format!(
            r#"<w:suppressLineNumbers w:val="{}"/>"#,
            u8::from(on)
        ));
    }
    if let Some(frame) = &f.frame {
        write_frame(frame, ppr);
    }
    write_tabs(f, ppr);
    for (tag, value) in [
        (
            "suppressAutoHyphens",
            f.suppress_auto_hyphens.or(f.hyphenate.then_some(false)),
        ),
        ("autoSpaceDE", f.auto_space_de),
        ("autoSpaceDN", f.auto_space_dn),
    ] {
        if let Some(on) = value {
            ppr.push_str(&format!(r#"<w:{tag} w:val="{}"/>"#, u8::from(on)));
        }
    }
    if let Some(bidi) = f.bidi {
        ppr.push_str(if bidi {
            "<w:bidi/>"
        } else {
            "<w:bidi w:val=\"0\"/>"
        });
    }
    let has_spacing = f.spacing.iter().any(|v| v.is_some()) || f.auto_spacing.contains(&true);
    if has_spacing {
        ppr.push_str("<w:spacing");
        for (on, name) in f.auto_spacing.iter().zip(["before", "after"]) {
            if *on {
                ppr.push_str(&format!(" w:{name}Autospacing=\"1\""))
            }
        }
        if let Some(b) = f.spacing[0].filter(|v| v.is_finite()) {
            ppr.push_str(&format!(
                " w:before=\"{}\"",
                (b.max(0.0) * 20.0).round() as i64
            ));
        }
        if let Some(a) = f.spacing[1].filter(|v| v.is_finite()) {
            ppr.push_str(&format!(
                " w:after=\"{}\"",
                (a.max(0.0) * 20.0).round() as i64
            ));
        }
        if let Some(l) = f.spacing[2].filter(|v| v.is_finite()) {
            if l < 0.0 {
                ppr.push_str(&format!(
                    " w:line=\"{}\" w:lineRule=\"auto\"",
                    ((-l).clamp(0.1, 10.0) * 240.0).round() as i64
                ));
            } else {
                let rule = if f.line_rule_at_least {
                    "atLeast"
                } else {
                    "exact"
                };
                ppr.push_str(&format!(
                    " w:line=\"{}\" w:lineRule=\"{rule}\"",
                    (l.clamp(0.0, 1000.0) * 20.0).round() as i64
                ));
            }
        }
        ppr.push_str("/>");
    }
    // An item of a list says "0" where the list asks for an indent.
    let level = num.lists.get(&f.list);
    let level = level.map_or([None; 3], |list| list.levels[f.level.min(8)].indent);
    let some = |v: f32| v.is_finite() && v.abs() > 0.01;
    let told = [0, 1, 2].map(|i| some(f.indent[i]) || level[i].is_some_and(some));
    if told.contains(&true) {
        ppr.push_str("<w:ind");
        if told[0] {
            ppr.push_str(&format!(
                " w:{}=\"{}\"",
                if f.bidi.unwrap_or(f.rtl) {
                    "start"
                } else {
                    "left"
                },
                (f.indent[0] * 20.0).round() as i64
            ));
        }
        if told[1] {
            ppr.push_str(&format!(
                " w:{}=\"{}\"",
                if f.bidi.unwrap_or(f.rtl) {
                    "end"
                } else {
                    "right"
                },
                (f.indent[1] * 20.0).round() as i64
            ));
        }
        if told[2] && f.indent[2] > -0.01 {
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
    if f.contextual_spacing {
        ppr.push_str("<w:contextualSpacing/>")
    }
    if !f.align.is_empty() {
        let jc = match f.align.as_ref() {
            "physical-left" if f.bidi == Some(true) => "right",
            "physical-right" if f.bidi == Some(true) => "left",
            "physical-left" | "left" | "start" => "left",
            "physical-right" | "right" | "end" => "right",
            "center" => "center",
            "both" | "justify" => "both",
            "distribute" | "kashida" => "distribute",
            _ => "left",
        };
        ppr.push_str(&format!("<w:jc w:val=\"{jc}\"/>"));
    }
    if f.heading > 0 && f.heading <= 9 {
        ppr.push_str(&format!("<w:outlineLvl w:val=\"{}\"/>", f.heading - 1));
    }
}

fn write_para_xml(
    p: &Paragraph,
    hyperlinks: &mut Vec<(String, String)>,
    num: &mut Numbering<'_>,
    trailing_section: Option<&crate::Section>,
    out: &mut String,
) {
    out.push_str("<w:p>");
    let f = &p.format;
    let mut ppr = String::new();
    paragraph_look(p, num, &mut ppr);
    let look = f.mark.as_ref().map(|mark| mark.xml()).unwrap_or_default();
    if let Some(change) = num.marks.paragraph_mark(f) {
        // Its change goes before its look.
        let rest = look.strip_prefix("<w:rPr>").unwrap_or("</w:rPr>");
        ppr.push_str(&format!("<w:rPr>{change}{rest}"))
    } else {
        ppr.push_str(&look)
    }
    if let Some(sec) = trailing_section {
        write_sect_pr_xml(sec, &num.references, &mut ppr);
    }
    if let Some(info) = marks::formatting(&Format::default(), f) {
        // What it looked like is not in every file. Then it did as it does.
        let old = Paragraph {
            format: f.original_style.as_deref().unwrap_or(f).clone(),
            runs: vec![],
        };
        ppr.push_str(&num.marks.stamp("pPrChange", info));
        ppr.push_str("><w:pPr>");
        paragraph_look(&old, num, &mut ppr);
        ppr.push_str("</w:pPr></w:pPrChange>");
    }
    if !ppr.is_empty() {
        out.push_str("<w:pPr>");
        out.push_str(&ppr);
        out.push_str("</w:pPr>");
    }
    let mut ends = String::new();
    let mut caption_end = String::new();
    out.push_str(&std::mem::take(&mut num.marks.lead));
    if f.contents {
        out.push_str(crate::edit::references::BEGIN);
    }
    for name in p.format.bookmarks.as_deref().unwrap_or(&[]) {
        // Both halves of a split paragraph have its names.
        if num.bookmarks.insert(name.to_lowercase()) {
            bookmark_xml(
                name,
                num.bookmarks.len() as u64,
                out,
                if name.starts_with("_NososCaption") {
                    &mut caption_end
                } else {
                    &mut ends
                },
            )
        }
    }

    let mut after = String::new();
    // One change can be on many runs. They stay in one element, unless a
    // comment, a link or a field starts or ends between them.
    let mut group = None;
    let mut group_end = "";
    let mut cited: Option<&Format> = None;
    for run in &p.runs {
        if marks::passed(&run.format, true) {
            continue;
        }
        let mut before = String::new();
        let next = if num.marks.body {
            num.marks.comment(run, &mut before)
        } else {
            String::new()
        };
        let own = marks::change(&run.format);
        let alone = run.format.link.is_some()
            || run.format.field.is_some()
            || run.format.field_code.is_some();
        if group.is_some() && (alone || group != own || !after.is_empty() || !before.is_empty()) {
            out.push_str(group_end);
            group = None
        }
        out.push_str(&std::mem::replace(&mut after, next));
        out.push_str(&before);
        if num.marks.body && num.marks.knows(&run.format) {
            continue;
        }
        if cited
            .take()
            .is_some_and(|note| num.marks.repeats(note, run))
        {
            continue;
        }
        let deleted = own.is_some_and(|(kind, _)| *kind == Change::Deletion);
        let (mut change, mut changed) = (String::new(), "");
        if group.is_none() {
            (change, changed) = num.marks.around(&run.format);
            if !alone && own.is_some() {
                out.push_str(&std::mem::take(&mut change));
                group_end = std::mem::take(&mut changed);
                group = own
            }
        }
        let safe_link = run.format.link.as_deref().filter(|u| is_safe_link(u));
        match safe_link.map(|url| (url, url.strip_prefix('#'))) {
            Some((_, Some(name))) => {
                out.push_str("<w:hyperlink w:anchor=\"");
                escape_xml_attr(name, out);
                out.push_str("\">");
            }
            Some((url, None)) => {
                let id = format!("rId{}", hyperlinks.len() + 3);
                out.push_str(&format!("<w:hyperlink r:id=\"{id}\">"));
                hyperlinks.push((id, url.to_string()));
            }
            None => {}
        }
        if let Some(object) = objects::object(run) {
            out.push_str(&change);
            out.push_str("<w:r>");
            out.push_str(&objects::drawing(object, &mut num.drawings));
            out.push_str("</w:r>");
            out.push_str(changed);
            num.objects.push(object.clone());
            if safe_link.is_some() {
                out.push_str("</w:hyperlink>");
            }
            continue;
        }
        if run.format.numbered_note {
            if let Some(id) = run.format.note.as_deref() {
                out.push_str(&change);
                out.push_str(r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id=""#);
                escape_xml_attr(id, out);
                out.push_str(r#""/></w:r>"#);
                out.push_str(changed);
                if safe_link.is_some() {
                    out.push_str("</w:hyperlink>");
                }
                continue;
            }
        }
        let citation = if num.marks.body {
            num.marks.citation(&run.format)
        } else {
            None
        };
        if let Some(citation) = citation {
            cited = Some(&run.format);
            out.push_str(&change);
            out.push_str(&citation);
            out.push_str(changed);
            if safe_link.is_some() {
                out.push_str("</w:hyperlink>");
            }
            continue;
        }
        let field = run.format.field.filter(|_| run.picture.is_none());
        if let Some(code) = run
            .format
            .field_code
            .as_deref()
            .filter(|_| field.is_none() && run.picture.is_none())
        {
            out.push_str("<w:fldSimple w:instr=\"");
            escape_xml_attr(code, out);
            out.push_str("\">");
        }
        if let Some(kind) = field {
            let instr = match kind {
                crate::PageField::Page => "PAGE",
                crate::PageField::NumPages => "NUMPAGES",
                crate::PageField::SectionPages => "SECTIONPAGES",
            };
            out.push_str(&format!(r#"<w:fldSimple w:instr="{instr}">"#));
        }
        out.push_str(&change);
        out.push_str("<w:r>");
        let mut props = text_look(f, &run.format, num);
        if let Some(info) = marks::formatting(f, &run.format) {
            let old = run.format.original_style.as_deref();
            let old = text_look(f, old.unwrap_or(&run.format), num);
            let old = if old.is_empty() { "<w:rPr/>" } else { &old };
            let stamp = num.marks.stamp("rPrChange", info);
            let head = props.strip_suffix("</w:rPr>").unwrap_or("<w:rPr>");
            props = format!("{head}{stamp}>{old}</w:rPrChange></w:rPr>");
        }
        out.push_str(&props);
        let words = if deleted { "delText" } else { "t" };
        if let Some(picture) = &run.picture {
            num.drawings += 1;
            let id = if picture.art.is_some() {
                let id = format!("rIdArtwork{}", num.drawings);
                num.art.extend(picture.art_parts(&id));
                id
            } else {
                // Only pictures that can be written come this far.
                let known = num
                    .pictures
                    .iter()
                    .position(|d| Some(d) == picture.data.as_ref());
                let at = known.unwrap_or_else(|| {
                    num.pictures.extend(picture.data.clone());
                    num.pictures.len() - 1
                });
                format!("rIdPicture{}", at + 1)
            };
            out.push_str(&crate::drawing::new(picture, &id, num.drawings, false));
            out.push_str("</w:r>");
            out.push_str(changed);
            if safe_link.is_some() {
                out.push_str("</w:hyperlink>");
            }
            continue;
        }
        if let Some(warp) = run.format.art {
            let mut escaped = String::new();
            escape_xml_text(&run.text, &mut escaped);
            num.drawings += 1;
            out.push_str(&crate::typography::drawing(warp, &escaped, num.drawings));
            out.push_str("</w:r>");
            out.push_str(changed);
            if safe_link.is_some() {
                out.push_str("</w:hyperlink>");
            }
            continue;
        }
        // Split run text on `\t`, `\n`, `\u{000C}` so OOXML uses native `<w:tab/>` and `<w:br/>`.
        let mut seg = String::new();
        let flush_seg = |buf: &mut String, dest: &mut String| {
            if !buf.is_empty() {
                let _ = write!(dest, "<w:{words} xml:space=\"preserve\">");
                escape_xml_text(buf, dest);
                let _ = write!(dest, "</w:{words}>");
                buf.clear();
            }
        };
        for ch in run.text.chars() {
            if let Some(sign) = sign_xml(&run.format, ch) {
                flush_seg(&mut seg, out);
                out.push_str(&sign);
                continue;
            }
            match ch {
                '\t' => {
                    flush_seg(&mut seg, out);
                    out.push_str("<w:tab/>");
                }
                '\u{2011}' => {
                    flush_seg(&mut seg, out);
                    out.push_str("<w:noBreakHyphen/>");
                }
                '\u{ad}' => {
                    flush_seg(&mut seg, out);
                    out.push_str("<w:softHyphen/>");
                }
                '\n' => {
                    flush_seg(&mut seg, out);
                    out.push_str(if run.format.column_break {
                        r#"<w:br w:type="column"/>"#
                    } else {
                        "<w:br/>"
                    });
                }
                '\u{b}' => {
                    flush_seg(&mut seg, out);
                    out.push_str(r#"<w:br w:type="column"/>"#);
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
        out.push_str(changed);
        if field.is_some() || (run.format.field_code.is_some() && run.picture.is_none()) {
            out.push_str("</w:fldSimple>")
        }
        if safe_link.is_some() {
            out.push_str("</w:hyperlink>");
        }
        if matches!(run.format.reference, Some(crate::Reference::Sequence(_))) {
            out.push_str(&caption_end);
            caption_end.clear();
        }
    }
    if group.is_some() {
        out.push_str(group_end)
    }
    out.push_str(&after);
    out.push_str(&caption_end);
    out.push_str(&ends);
    if f.contents {
        out.push_str(crate::edit::references::END);
    }
    if f.break_after {
        out.push_str(r#"<w:r><w:br w:type="page"/></w:r>"#)
    }
    out.push_str("</w:p>");
}

/// The look of text, or the one it had before a tracked change.
fn text_look(paragraph: &Format, f: &Format, num: &mut Numbering<'_>) -> String {
    if paragraph.restyled || f.restyled {
        return num.sheet.text(paragraph, f);
    }
    let mut out = String::new();
    write_run_props(f, num.odt_style("character", &f.char_style), &mut out);
    out
}

/// The sign a character of a text stands for, as the file named it.
pub(crate) fn sign_xml(format: &Format, c: char) -> Option<String> {
    let sign = format.symbol.as_ref().filter(|s| s.shown == c)?;
    let mut xml = String::from("<w:sym w:font=\"");
    escape_xml_attr(&sign.font, &mut xml);
    xml.push_str("\" w:char=\"");
    escape_xml_attr(&sign.code, &mut xml);
    xml.push_str("\"/>");
    Some(xml)
}

pub(crate) fn gallery_styles(doc: &Document, mut exists: impl FnMut(&str) -> bool) -> String {
    let mut out = String::new();
    for palette in crate::table::PALETTES {
        let id = palette.id();
        let used = doc.blocks.iter().any(|block| {
            let Block::Table(rows) = block else {
                return false;
            };
            rows.iter()
                .flatten()
                .next()
                .and_then(|c| c.origin.gallery)
                .is_some_and(|g| g.palette == palette)
        });
        if !used || exists(id) {
            continue;
        }
        out += &format!(
            r#"<w:style w:type="table" w:customStyle="1" w:styleId="{id}"><w:name w:val="{id}"/><w:tblPr><w:tblStyleRowBandSize w:val="1"/></w:tblPr>"#
        );
        for (part, shade) in crate::table::REGIONS.into_iter().zip(palette.shades()) {
            out += &format!(
                r#"<w:tblStylePr w:type="{part}"><w:tcPr><w:shd w:val="clear" w:fill="{}"/></w:tcPr></w:tblStylePr>"#,
                hex_color(shade)
            );
        }
        out += "</w:style>";
    }
    out
}
pub(crate) fn layout_xml(fixed: bool) -> String {
    let mode = if fixed { "fixed" } else { "autofit" };
    format!(r#"<w:tblLayout w:type="{mode}"/>"#)
}
pub(crate) fn gallery_tags(g: crate::table::Gallery) -> [String; 2] {
    let bits = if g.vertical_bands { 0 } else { 0x400 }
        | if g.last { 256 } else { 0 }
        | if g.header { 32 } else { 0 }
        | if g.total { 64 } else { 0 }
        | if g.first { 128 } else { 0 }
        | if g.bands { 0 } else { 512 };
    [
        format!(r#"<w:tblStyle w:val="{}"/>"#, g.palette.id()),
        format!(r#"<w:tblLook w:val="{bits:04X}"/>"#),
    ]
}
pub(crate) fn cell_turn(c: &Cell) -> Option<String> {
    use crate::table::Turn::*;
    let val = match c.origin.turn {
        Horizontal => return None,
        Down => "tbRl",
        Up => "btLr",
    };
    Some(format!(r#"<w:textDirection w:val="{val}"/>"#))
}
pub(crate) fn cell_vertical(c: &Cell) -> Option<String> {
    use crate::table::Vertical::*;
    let val = match c.origin.vertical {
        Top => return None,
        Center => "center",
        Bottom => "bottom",
    };
    Some(format!(r#"<w:vAlign w:val="{val}"/>"#))
}
pub(crate) fn cell_fill(fill: Option<Color>) -> String {
    let color = fill.map_or_else(|| "auto".to_owned(), hex_color);
    format!(r#"<w:shd w:val="clear" w:fill="{color}"/>"#)
}
pub(crate) fn cell_edges(c: &Cell) -> String {
    let mut out = String::from("<w:tcBorders>");
    for (tag, i) in [("top", 0), ("left", 3), ("bottom", 2), ("right", 1)] {
        match c.origin.dress.sides[i] {
            Some(Some(b)) => {
                out += &format!(
                    r#"<w:{tag} w:val="{}" w:sz="{}" w:color="{}"/>"#,
                    border_kind(&b),
                    border_size(&b),
                    hex_color(b.color)
                )
            }
            Some(None) => out += &format!(r#"<w:{tag} w:val="nil"/>"#),
            None => {}
        }
    }
    out += "</w:tcBorders>";
    out
}

pub(crate) fn margin_xml(tag: &str, m: [f32; 4]) -> String {
    let mut out = format!("<w:{tag}>");
    for (side, i) in [("top", 0), ("left", 3), ("bottom", 2), ("right", 1)] {
        out += &format!(r#"<w:{side} w:w="{}" w:type="dxa"/>"#, (m[i] * 20.).round());
    }
    format!("{out}</w:{tag}>")
}
pub(crate) fn row_dimensions(cell: &Cell) -> String {
    let mut out = String::new();
    if cell.origin.keep {
        out += "<w:cantSplit/>";
    }
    if let Some((v, exact)) = cell.row_height {
        out += &format!(
            r#"<w:trHeight w:val="{}" w:hRule="{}"/>"#,
            (v * 20.).round(),
            if exact { "exact" } else { "atLeast" }
        );
    }
    out
}

/// A table in full. `paragraph` writes the paragraphs of its cells.
pub(crate) fn table_xml<'p>(
    rows: &'p [Vec<Cell>],
    out: &mut String,
    paragraph: &mut dyn FnMut(&'p Paragraph, &mut String),
) {
    table_content(rows, &[], out, paragraph)
}
fn table_content<'p>(
    rows: &'p [Vec<Cell>],
    mut rest: &'p [Paragraph],
    out: &mut String,
    paragraph: &mut dyn FnMut(&'p Paragraph, &mut String),
) {
    let bidi_tbl = rows
        .first()
        .and_then(|r| r.first())
        .is_some_and(|c| c.mirrored);
    out.push_str("<w:tbl><w:tblPr>");
    let tags = rows
        .iter()
        .flatten()
        .next()
        .and_then(|c| c.origin.gallery)
        .map(gallery_tags);
    if let Some(tags) = &tags {
        out.push_str(&tags[0]);
    }
    if bidi_tbl {
        out.push_str("<w:bidiVisual/>");
    }
    let width = rows
        .iter()
        .flatten()
        .next()
        .map(|c| (c.table_width, c.table_fraction));
    let (value, unit) = match width {
        Some((Some(w), _)) => ((w * 20.).round() as u32, "dxa"),
        Some((_, Some(w))) => ((w * 5000.).round() as u32, "pct"),
        _ => (0, "auto"),
    };
    out.push_str(&format!(r#"<w:tblW w:w="{value}" w:type="{unit}"/>"#));
    if let Some(fixed) = rows
        .iter()
        .flatten()
        .next()
        .and_then(|c| c.origin.fixed_layout)
    {
        *out += &layout_xml(fixed);
    }
    if let Some(m) = rows
        .iter()
        .flatten()
        .next()
        .and_then(|c| c.origin.table_margins)
    {
        *out += &margin_xml("tblCellMar", m);
    }
    if let Some(tags) = tags {
        out.push_str(&tags[1]);
    }
    out.push_str("</w:tblPr>");
    out.push_str("<w:tblGrid>");
    for w in crate::table::widths(rows, |c| c.width) {
        match w {
            Some(w) => out.push_str(&format!(
                r#"<w:gridCol w:w="{}"/>"#,
                (w * 20.).round().max(1.)
            )),
            None => out.push_str("<w:gridCol/>"),
        }
    }
    out.push_str("</w:tblGrid>");
    // `parse.rs` swaps `sides[1]` and `sides[3]` on mirrored RTL tables; invert here.
    // The schema wants the left side before the bottom one.
    let sides = if bidi_tbl {
        [("top", 0), ("left", 1), ("bottom", 2), ("right", 3)]
    } else {
        [("top", 0), ("left", 3), ("bottom", 2), ("right", 1)]
    };
    for row in rows {
        out.push_str("<w:tr>");
        if let Some(c) = row.first() {
            let mut props = row_dimensions(c);
            if c.header_row {
                props += "<w:tblHeader/>";
            }
            if !props.is_empty() {
                out.push_str(&format!("<w:trPr>{props}</w:trPr>"));
            }
        }
        for cell in row {
            out.push_str("<w:tc><w:tcPr>");
            if let Some(w) = cell.width.filter(|v| v.is_finite() && *v > 0.0) {
                let dxa = (w.clamp(1.0, 2000.0) * 20.0).round() as u32;
                out.push_str(&format!("<w:tcW w:w=\"{dxa}\" w:type=\"dxa\"/>"));
            }
            if cell.span > 1 {
                out.push_str(&format!("<w:gridSpan w:val=\"{}\"/>", cell.span));
            }
            if cell.continuation {
                out.push_str("<w:vMerge/>");
            } else if cell.rows > 1 {
                out.push_str("<w:vMerge w:val=\"restart\"/>");
            }
            let has_any_border = cell.sides.iter().any(|s| s.is_some()) || cell.border.is_some();
            if has_any_border {
                out.push_str("<w:tcBorders>");
                for (tag, idx) in sides {
                    if let Some(b) = &cell.sides[idx] {
                        out.push_str(&format!(
                            "<w:{tag} w:val=\"{}\" w:sz=\"{}\" w:color=\"{}\"/>",
                            border_kind(b),
                            border_size(b),
                            hex_color(b.color)
                        ));
                    } else if let Some(col) = cell.border {
                        out.push_str(&format!(
                            "<w:{tag} w:val=\"single\" w:sz=\"4\" w:color=\"{}\"/>",
                            hex_color(col)
                        ));
                    } else {
                        out.push_str(&format!("<w:{tag} w:val=\"none\"/>"));
                    }
                }
                out.push_str("</w:tcBorders>");
            }
            if cell.origin.gallery.is_some() {
                if let Some(fill) = cell.origin.dress.fill {
                    out.push_str(&cell_fill(fill));
                }
            } else if let Some(fill) = cell.fill {
                out.push_str(&format!(
                    "<w:shd w:val=\"clear\" w:fill=\"{}\"/>",
                    hex_color(fill)
                ));
            }
            if let Some(m) = cell
                .cell_margins
                .filter(|_| cell.origin.custom_margins || cell.origin.table_margins.is_none())
            {
                out.push_str(&margin_xml("tcMar", m));
            }
            if let Some(tag) = cell_turn(cell) {
                out.push_str(&tag);
            }
            if let Some(tag) = cell_vertical(cell) {
                out.push_str(&tag);
            }
            out.push_str("</w:tcPr>");
            let mut needs_end = true;
            for (ps, grid) in cell.content(cell.take_text(&mut rest)) {
                needs_end = grid.is_some();
                if let Some(rows) = grid {
                    table_content(rows, ps, out, paragraph);
                } else {
                    for p in ps {
                        paragraph(p, out);
                    }
                }
            }
            if needs_end {
                out.push_str("<w:p/>");
            }
            out.push_str("</w:tc>");
        }
        out.push_str("</w:tr>");
    }
    out.push_str("</w:tbl>");
}

const APP_REL: &str = r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties" Target="docProps/app.xml"/>"#;
const APP_TYPE: &str = r#"<Override PartName="/docProps/app.xml" ContentType="application/vnd.openxmlformats-officedocument.extended-properties+xml"/>"#;
const APP_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>Nosos</Application></Properties>"#;
const PARAGRAPH_DEFAULTS: &str = r#"<w:docDefaults><w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="276" w:lineRule="auto"/></w:pPr></w:pPrDefault></w:docDefaults>"#;

fn root_relationships(properties: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"{REL_NS}\">\
         <Relationship Id=\"rId1\" Type=\"{OFFICE_DOC_REL_TYPE}\" Target=\"word/document.xml\"/>\
         {properties}</Relationships>"
    )
}

fn content_types_xml(media_types: &str, properties: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Types xmlns=\"{CT_NS}\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         {media_types}\
         <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
         <Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
         <Override PartName=\"/word/numbering.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml\"/>\
         {properties}</Types>"
    )
}

fn styles_xml(defaults: &str) -> String {
    let mut styles = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:styles xmlns:w=\"{W_NS}\">\
         {defaults}\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\">\
         <w:name w:val=\"Normal\"/>\
         <w:rPr><w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/></w:rPr>\
         </w:style>"
    );
    for i in 0..6 {
        styles.push_str(&heading_style_xml(&format!("Heading{}", i + 1), i + 1));
    }
    styles.push_str("</w:styles>");

    styles
}

/// The styles of a new file.
pub(crate) fn new_styles_xml() -> String {
    styles_xml(PARAGRAPH_DEFAULTS)
}

/// Older packages had no producer marker. Compare the writer's fixed parts
/// as bytes, without trimming, normalizing XML or guessing from style names.
pub(crate) fn legacy_nosos(parts: &crate::package::Parts) -> bool {
    !parts.contains_key("docProps/app.xml")
        && parts
            .get("_rels/.rels")
            .is_some_and(|b| b.as_ref() == root_relationships("").as_bytes())
        && parts
            .get("[Content_Types].xml")
            .and_then(|b| without_picture_types(b))
            .is_some_and(|b| {
                let own = content_types_xml("", "");
                extends(b.as_bytes(), &own, &["Default", "Override"])
            })
        && parts
            .get("word/styles.xml")
            .is_some_and(|b| extends(b, &styles_xml(""), &["style"]))
}

/// The content types without those of the pictures, where the old writer put
/// them: right after the type of XML, one for each ending, in small letters.
/// Anything else stays where it is, and then is not of Nosos.
fn without_picture_types(data: &[u8]) -> Option<String> {
    const XML_TYPE: &str = r#"<Default Extension="xml" ContentType="application/xml"/>"#;
    let text = std::str::from_utf8(data).ok()?;
    let (head, mut rest) = text.split_at(text.find(XML_TYPE)? + XML_TYPE.len());
    let mut seen: Vec<&str> = vec![];
    while let Some(ending) = rest
        .strip_prefix("<Default Extension=\"")
        .and_then(|r| Some(r.split_once('"')?.0))
    {
        let small = !ending.bytes().any(|b| b.is_ascii_uppercase());
        let kind = crate::numbering::image_type(&format!(".{ending}"))
            .filter(|_| small && !seen.contains(&ending));
        let Some(after) = kind.and_then(|kind| {
            rest.strip_prefix(&*format!(
                "<Default Extension=\"{ending}\" ContentType=\"{kind}\"/>"
            ))
        }) else {
            break;
        };
        seen.push(ending);
        rest = after;
    }
    Some(format!("{head}{rest}"))
}

/// Whether `data` is `own` as it was written, or with some elements of these
/// names added at its end, as a save adds them.
fn extends(data: &[u8], own: &str, names: &[&str]) -> bool {
    let (head, close) = own.split_at(own.rfind("</").unwrap_or(own.len()));
    let data = std::str::from_utf8(data).ok();
    let added = data.and_then(|d| d.strip_prefix(head)?.strip_suffix(close));
    let (Some(data), Some(added)) = (data, added) else {
        return false;
    };
    if added.is_empty() {
        return true;
    }
    let read = |text: &str| -> Option<Vec<String>> {
        let tree = roxmltree::Document::parse(text).ok()?;
        let all = tree.root_element().children();
        Some(all.map(|n| n.tag_name().name().to_owned()).collect())
    };
    let known = read(own).map_or(0, |all| all.len());
    let all = read(data).unwrap_or_default();
    all.len() > known && all[known..].iter().all(|n| names.contains(&&**n))
}

/// Serialize `doc` into an OOXML `.docx` ZIP package. A document read from one is
/// saved into it: only the edited paragraphs change, and the rest of the package
/// stays as it was. Any other document gets a package of its own, and one that
/// holds what that cannot keep is refused.
pub fn write_docx(doc: &Document) -> Result<Vec<u8>> {
    let directed = directed(doc);
    let doc = directed.as_ref().unwrap_or(doc);
    let bytes = crate::patch::pages::decorate(serialize(doc)?, doc)?;
    let mut bytes = crate::patch::pages::footnotes(bytes, doc)?;
    if doc.track_changes && doc.origin.is_none() {
        bytes = crate::patch::pages::tracking(&bytes, true)?;
    }
    let bytes = crate::properties::docx(bytes, doc)?;
    let marked = |p: &crate::Paragraph| p.runs.iter().any(|r| r.text.contains('⟦'));
    let aside = doc.running.values().flatten().any(marked)
        || doc.header.iter().chain(&doc.footer).any(marked)
        || doc.stories.values().any(|s| s.doc.any_paragraph(marked));
    if aside
        || doc.blocks.iter().any(|b| match b {
            crate::Block::Paragraph(p) => marked(p),
            crate::Block::Table(rows) => rows
                .iter()
                .flatten()
                .any(|cell| cell.paragraphs.iter().any(marked)),
            _ => false,
        })
    {
        crate::merge::fields(bytes)
    } else {
        Ok(bytes)
    }
}

/// OpenDocument text that says no direction goes with its page. In Word it
/// goes from left to right, so there the paragraphs of a right-to-left page
/// have to say theirs.
fn directed(doc: &Document) -> Option<Document> {
    let rtl = |s: &crate::Section| s.rtl == Some(true);
    if doc.origin.is_some()
        || !(doc.odt_origin.is_some() || doc.format.is_open_document())
        || !(rtl(&doc.section) || doc.sections.iter().any(|(_, s)| rtl(s)))
    {
        return None;
    }
    let mut out = doc.clone();
    let mut count = 0usize;
    let mut turn = |p: &mut Paragraph| {
        if p.format.bidi.is_none() {
            p.format.bidi = Some(true);
            count += 1
        }
    };
    for (i, block) in out.blocks.iter_mut().enumerate() {
        let section = doc.sections.iter().find(|(end, _)| i < *end);
        if !rtl(section.map_or(&doc.section, |(_, s)| s)) {
            continue;
        }
        match block {
            Block::Paragraph(p) => turn(p),
            Block::Table(rows) => rows
                .iter_mut()
                .flatten()
                .flat_map(|cell| &mut cell.paragraphs)
                .for_each(&mut turn),
            Block::Break => {}
        }
    }
    if rtl(&doc.section) {
        out.header
            .iter_mut()
            .chain(&mut out.footer)
            .chain(&mut out.footnotes)
            .for_each(&mut turn)
    }
    tracing::debug!(count, "gave paragraphs the direction of their page");
    (count > 0).then_some(out)
}

/// The parts a new Word file has, or can get when its pages, its notes and its
/// properties are added.
const OWN_PARTS: [&str; 20] = [
    "[Content_Types].xml",
    "_rels/.rels",
    "docProps/app.xml",
    "docProps/core.xml",
    "docProps/custom.xml",
    "word/_rels/document.xml.rels",
    "word/_rels/numbering.xml.rels",
    "word/_rels/settings.xml.rels",
    "word/comments.xml",
    "word/commentsExtended.xml",
    "word/document.xml",
    "word/endnotes.xml",
    "word/fontTable.xml",
    "word/footnotes.xml",
    "word/numbering.xml",
    "word/settings.xml",
    "word/styles.xml",
    "word/stylesWithEffects.xml",
    "word/theme/theme1.xml",
    "word/webSettings.xml",
];

fn serialize(doc: &Document) -> Result<Vec<u8>> {
    if doc.incomplete() {
        return Err("refusing to serialize truncated document");
    }
    if let Some(settled) = crate::patch::pages::without_empty(doc) {
        return serialize(&settled);
    }
    if let Some(origin) = &doc.origin {
        return crate::patch::save(doc, origin);
    }
    if let Some(text) = without_pages(doc) {
        return crate::patch::pages::finish(serialize(&text)?, doc);
    }
    tracing::info!(
        event = "document.save.rebuild",
        blocks = doc.blocks.len(),
        objects = doc.preserved_objects.len(),
        "writing a new Word file"
    );
    validate_lossless_docx_support(doc)?;
    // From here on every paragraph and every object has a place of its own.
    let expected = objects::kept(doc, true);
    let parted = marks::parted(doc)?;
    let doc = parted.as_ref().unwrap_or(doc);
    let placed = objects::place(doc);
    let doc = placed.as_ref().unwrap_or(doc);
    let mut hyperlinks: Vec<(String, String)> = Vec::new();
    let sheet = styled::of(doc);
    let sheet_tree = sheet.tree()?;
    let mut num = Numbering {
        sheet: styled::Sheet::new(&sheet, &sheet_tree),
        references: String::new(),
        lists: &doc.lists,
        defs: Vec::new(),
        authored: [None, None, None],
        named: Vec::new(),
        bookmarks: Default::default(),
        odt_styles: doc.odt_origin.as_ref().map(|_| Default::default()),
        pictures: vec![],
        drawings: 0,
        art: vec![],
        marks: marks::Marks::of(doc, true),
        objects: vec![],
    };
    // Pre-reserve every imported numeric numId across the entire document before assigning
    // IDs to newly authored lists so an earlier authored list never steals an imported numId.
    for block in &doc.blocks {
        match block {
            Block::Paragraph(p) => reserve_imported_num_id(p, &mut num),
            Block::Table(rows) => {
                for row in rows {
                    for cell in row {
                        for p in &cell.paragraphs {
                            reserve_imported_num_id(p, &mut num);
                        }
                    }
                }
            }
            Block::Break => {}
        }
    }
    let mut body = String::with_capacity(4096);
    body.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
    body.push_str(&format!(
        "<w:document xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\"><w:body>"
    ));

    // Running text has its own relationship scope, but shares the body's
    // media, numbering and styles.
    let mut stories = Vec::new();

    let mut story_types = String::new();
    let mut story_rels = String::new();
    for (kind, tag, paragraphs) in [
        ("header", "hdr", &doc.header),
        ("footer", "ftr", &doc.footer),
    ] {
        if paragraphs.is_empty() {
            continue;
        }
        let mut xml = format!(r#"<w:{tag} xmlns:w="{W_NS}" xmlns:r="{R_NS}">"#);
        let mut links = vec![];
        for p in paragraphs {
            write_para_xml(p, &mut links, &mut num, None, &mut xml)
        }
        xml.push_str(&format!("</w:{tag}>"));
        num.references.push_str(&format!(
            r#"<w:{kind}Reference w:type="default" r:id="rId{kind}"/>"#
        ));
        story_types.push_str(&format!(r#"<Override PartName="/word/{kind}1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#));
        story_rels.push_str(&format!(
            r#"<Relationship Id="rId{kind}" Type="{R_NS}/{kind}" Target="{kind}1.xml"/>"#
        ));
        stories.push((format!("{kind}1"), xml, links));
    }
    num.marks.body = true;
    for (block_idx, block) in doc.blocks.iter().enumerate() {
        if body.len() > MAX_XML_ENTRY_BYTES {
            return Err("serialized document.xml exceeds reader 24 MiB part limit");
        }
        let sec_at_end: Vec<&crate::Section> = doc
            .sections
            .iter()
            .filter(|(end, _)| *end == block_idx + 1)
            .map(|(_, s)| s)
            .collect();
        match block {
            Block::Paragraph(p) => {
                let first_sec = sec_at_end.first().copied();
                write_para_xml(p, &mut hyperlinks, &mut num, first_sec, &mut body);
                for sec in sec_at_end.iter().skip(1) {
                    body.push_str("<w:p><w:pPr>");
                    write_sect_pr_xml(sec, &num.references, &mut body);
                    body.push_str("</w:pPr></w:p>");
                }
            }
            Block::Break => {
                body.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>");
                for sec in &sec_at_end {
                    body.push_str("<w:p><w:pPr>");
                    write_sect_pr_xml(sec, &num.references, &mut body);
                    body.push_str("</w:pPr></w:p>");
                }
            }
            Block::Table(rows) => {
                table_xml(rows, &mut body, &mut |p, out| {
                    write_para_xml(p, &mut hyperlinks, &mut num, None, out)
                });
                for sec in &sec_at_end {
                    body.push_str("<w:p><w:pPr>");
                    write_sect_pr_xml(sec, &num.references, &mut body);
                    body.push_str("</w:pPr></w:p>");
                }
            }
        }
    }

    write_sect_pr_xml(&doc.section, &num.references, &mut body);
    body.push_str("</w:body></w:document>");
    num.marks.body = false;
    if !num.marks.whole() {
        return no_comments();
    }
    if expected != Some(num.objects.len()) {
        return Err("refusing lossy docx save: embedded pictures are not yet serializable");
    }
    let unmarked = marks::without_comment_marks(doc);
    let body = crate::patch::bookmarks::sync(body, None, unmarked.as_ref().unwrap_or(doc))?;
    for story in marks::stories(doc, &mut num) {
        let kind = &story.0;
        if story.1.contains("rIdArtwork") {
            return no_comments();
        }
        let _ = write!(
            story_types,
            r#"<Override PartName="/word/{kind}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#
        );
        let scope = if kind == "commentsExtended" {
            "http://schemas.microsoft.com/office/2011/relationships"
        } else {
            R_NS
        };
        let _ = write!(
            story_rels,
            r#"<Relationship Id="rId{kind}" Type="{scope}/{kind}" Target="{kind}.xml"/>"#
        );
        stories.push(story);
    }

    let root_rels = root_relationships(APP_REL);
    let mut doc_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"{REL_NS}\">\
         <Relationship Id=\"rId1\" Type=\"{STYLES_REL_TYPE}\" Target=\"styles.xml\"/>\
         <Relationship Id=\"rId2\" Type=\"{NUMBERING_REL_TYPE}\" Target=\"numbering.xml\"/>"
    );
    doc_rels.push_str(&story_rels);
    link_relationships(&hyperlinks, &mut doc_rels);
    let mut added = num.sheet.added();
    added += &gallery_styles(doc, |_| false);
    for ((kind, name), id) in num.odt_styles.take().into_iter().flatten() {
        added.push_str(&format!(
            r#"<w:style w:type="{kind}" w:customStyle="1" w:styleId="Odt{id}"><w:name w:val=""#
        ));
        escape_xml_attr(&name, &mut added);
        added.push_str(r#""/>"#);
        if let Some(base) = doc.odt_styles.get(&name) {
            if kind == "paragraph" {
                let p = Paragraph {
                    format: (**base).clone(),
                    ..Default::default()
                };
                added.push_str("<w:pPr>");
                write_look(&p, &mut num, &mut added);
                added.push_str("</w:pPr>");
            }
            write_run_props(base, None, &mut added);
        }
        added.push_str("</w:style>");
    }
    added.push_str("</w:styles>");
    let styles = new_styles_xml().replace("</w:styles>", &added);

    let body_images: Vec<(String, &'static str, &'static str, &[u8])> = num
        .pictures
        .iter()
        .enumerate()
        .filter_map(|(i, data)| {
            let (extension, kind) = crate::drawing::kind(data)?;
            // Picture bullets keep the names they came with.
            let path = (0..)
                .map(|n| match n {
                    0 => format!("word/media/picture{}.{extension}", i + 1),
                    n => format!("word/media/picture{}-{n}.{extension}", i + 1),
                })
                .find(|path| {
                    !doc.picture_bullets
                        .iter()
                        .flat_map(|b| &b.images)
                        .any(|image| image.path.eq_ignore_ascii_case(path))
                })?;
            Some((path, extension, kind, &**data))
        })
        .collect();
    let image_start = doc_rels.len();
    for (i, (path, ..)) in body_images.iter().enumerate() {
        doc_rels.push_str(&format!(
            "<Relationship Id=\"rIdPicture{}\" Type=\"{IMAGE_REL_TYPE}\" Target=\"{}\"/>",
            i + 1,
            path.trim_start_matches("word/")
        ));
    }
    let image_end = doc_rels.len();
    for part in &num.art {
        let rel = if part.relationship.starts_with("http") {
            part.relationship.to_owned()
        } else {
            format!(
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/{}",
                part.relationship
            )
        };
        let _ = write!(
            doc_rels,
            r#"<Relationship Id="{}" Type="{rel}" Target="{}"/>"#,
            part.id,
            part.path.trim_start_matches("word/")
        );
        let _ = write!(
            story_types,
            r#"<Override PartName="/{}" ContentType="{}"/>"#,
            part.path, part.mime
        );
    }
    // A part of an object can have the name of one the new file has for itself.
    let written: Vec<String> = stories
        .iter()
        .flat_map(|(name, ..)| {
            [
                format!("word/{name}.xml"),
                format!("word/_rels/{name}.xml.rels"),
            ]
        })
        .collect();
    let mut taken = OWN_PARTS.to_vec();
    taken.extend(written.iter().map(String::as_str));
    taken.extend(body_images.iter().map(|(path, ..)| path.as_str()));
    taken.extend(num.art.iter().map(|part| part.path.as_str()));
    let bullets = doc.picture_bullets.iter().flat_map(|b| &b.images);
    taken.extend(bullets.map(|image| image.path.as_ref()));
    let object_parts = objects::added(&num.objects, &taken);
    doc_rels.push_str(&object_parts.links);
    story_types.push_str(&object_parts.types);
    let mut story_parts = Vec::new();
    for (kind, xml, links) in stories {
        let mut rels = format!(r#"<Relationships xmlns="{REL_NS}">"#);
        link_relationships(&links, &mut rels);
        if xml.contains("rIdPicture") {
            rels.push_str(&doc_rels[image_start..image_end]);
        }
        rels.push_str("</Relationships>");
        story_parts.push((format!("word/{kind}.xml"), xml));
        story_parts.push((format!("word/_rels/{kind}.xml.rels"), rels));
    }
    doc_rels.push_str("</Relationships>");

    // Picture bullets keep their pictures, with the namespaces their XML uses
    // declared on the numbering part's root. One that no longer fits what the
    // part already holds is left out, and its levels draw a plain bullet.
    let mut declared = format!("xmlns:w=\"{W_NS}\"");
    let mut prefixes: Vec<(&str, &str)> = vec![];
    let mut pictures = String::new();
    let mut picture_ids: Vec<&str> = vec![];
    let mut images: Vec<(&str, &str, &[u8])> = vec![];
    for bullet in &doc.picture_bullets {
        if picture_ids.contains(&&*bullet.id) {
            continue;
        }
        let names_fit = bullet.namespaces.iter().all(|(prefix, uri)| {
            crate::numbering::declarable(prefix, uri)
                && prefixes
                    .iter()
                    .all(|(p, u)| *p != &**prefix || *u == &**uri)
        });
        let images_fit = bullet.images.iter().all(|image| {
            let (rid, path, bytes) = (&image.rel, &image.path, &image.bytes);
            crate::numbering::media_path(path)
                && rid.len() <= 64
                && rid.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && images.iter().all(|(r, p, b)| {
                    (*r != &**rid || *p == &**path) && (*p != &**path || *b == &**bytes)
                })
        });
        if !names_fit || !images_fit {
            continue;
        }
        let mut with = declared.clone();
        let mut added = vec![];
        for (prefix, uri) in &bullet.namespaces {
            if prefixes.iter().chain(&added).any(|(p, _)| *p == &**prefix) {
                continue;
            }
            with.push_str(if prefix.is_empty() {
                " xmlns"
            } else {
                " xmlns:"
            });
            with.push_str(prefix);
            with.push_str("=\"");
            escape_xml_attr(uri, &mut with);
            with.push('"');
            added.push((&**prefix, &**uri));
        }
        let Some(xml) = crate::numbering::picture_xml(bullet, &with) else {
            continue;
        };
        declared = with;
        prefixes.extend(added);
        for image in &bullet.images {
            if !images.iter().any(|(r, _, _)| *r == &*image.rel) {
                images.push((&image.rel, &image.path, &image.bytes));
            }
        }
        pictures.push_str(&xml);
        picture_ids.push(&bullet.id);
    }
    let mut numbering = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <w:numbering {declared}>{pictures}"
    );
    for abs_id in 0..3 {
        numbering.push_str(&format!("<w:abstractNum w:abstractNumId=\"{abs_id}\">"));
        authored_levels(abs_id, &mut numbering);
        numbering.push_str("</w:abstractNum>");
    }
    // An imported list keeps its own levels: what it numbers with, from where, how
    // its labels read and look, so the file opens again looking as it did. Lists
    // that share a count share one abstract list, so they go on sharing it.
    // An abstract list keeps its own properties too (its id, kind, template,
    // name and style link), so headings numbered by it stay linked; a second
    // copy of it, for a list that overrides a level, keeps only its kind.
    let mut custom: Vec<(&str, usize)> = Vec::new();
    let mut shared: Vec<(std::sync::Arc<str>, usize)> = Vec::new();
    let mut heads: Vec<&str> = Vec::new();
    for (id, _) in &num.defs {
        let Some((list, style)) = num.style(id) else {
            continue;
        };
        let key = style.count_key(list);
        if let Some((_, abs_id)) = shared.iter().find(|(counter, _)| *counter == key) {
            custom.push((id, *abs_id));
            continue;
        }
        let abs_id = 3 + shared.len();
        shared.push((key, abs_id));
        custom.push((id, abs_id));
        numbering.push_str(&format!("<w:abstractNum w:abstractNumId=\"{abs_id}\">"));
        let head = crate::numbering::rebuilt(&style.head, &crate::numbering::HEAD);
        let copy = heads.contains(&&*style.head);
        for (tag, piece) in crate::numbering::HEAD.iter().zip(&head) {
            if !copy || *tag == "multiLevelType" {
                numbering.push_str(piece);
            }
        }
        if !style.head.is_empty() {
            heads.push(&style.head);
        }
        for (ilvl, level) in style.levels.iter().enumerate() {
            write_list_level(ilvl, level, &picture_ids, &mut numbering);
        }
        numbering.push_str("</w:abstractNum>");
    }
    if num.defs.is_empty() {
        numbering.push_str(
            "<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>\
             <w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>\
             <w:num w:numId=\"3\"><w:abstractNumId w:val=\"2\"/></w:num>",
        );
    } else {
        for (id, abs_kind) in &num.defs {
            let abs = custom
                .iter()
                .find(|(custom, _)| *custom == id.as_str())
                .map_or(usize::from(*abs_kind), |(_, abs)| *abs);
            numbering.push_str(&format!(
                "<w:num w:numId=\"{id}\"><w:abstractNumId w:val=\"{abs}\"/></w:num>"
            ));
        }
    }
    numbering.push_str("</w:numbering>");

    // The pictures picture bullets show, named by the numbering part's own
    // relationships and typed by their file extensions.
    let mut media_types = story_types;
    let mut extensions: Vec<String> = vec![];
    for (_, extension, kind, _) in &body_images {
        if !extensions.iter().any(|e| e == extension) {
            media_types.push_str(&format!(
                "<Default Extension=\"{extension}\" ContentType=\"{kind}\"/>"
            ));
            extensions.push((*extension).to_owned());
        }
    }
    let mut numbering_rels = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
         <Relationships xmlns=\"{REL_NS}\">"
    );
    for (rid, path, _) in &images {
        let ext = path
            .rsplit_once('.')
            .map_or("", |(_, e)| e)
            .to_ascii_lowercase();
        if !extensions.contains(&ext) {
            let kind = crate::numbering::image_type(path).unwrap_or("application/octet-stream");
            media_types.push_str(&format!(
                "<Default Extension=\"{ext}\" ContentType=\"{kind}\"/>"
            ));
            extensions.push(ext);
        }
        numbering_rels.push_str(&format!(
            "<Relationship Id=\"{rid}\" Type=\"{IMAGE_REL_TYPE}\" Target=\""
        ));
        escape_xml_attr(path.trim_start_matches("word/"), &mut numbering_rels);
        numbering_rels.push_str("\"/>");
    }
    numbering_rels.push_str("</Relationships>");
    let content_types = content_types_xml(&media_types, APP_TYPE);
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", content_types.as_bytes()),
        ("_rels/.rels", root_rels.as_bytes()),
        ("docProps/app.xml", APP_XML.as_bytes()),
        ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
        ("word/styles.xml", styles.as_bytes()),
        ("word/numbering.xml", numbering.as_bytes()),
        ("word/document.xml", body.as_bytes()),
    ];
    for (path, xml) in &story_parts {
        entries.push((path, xml.as_bytes()))
    }
    if !images.is_empty() {
        entries.push(("word/_rels/numbering.xml.rels", numbering_rels.as_bytes()));
    }
    for part in &num.art {
        entries.push((&part.path, &part.bytes));
    }
    for (path, bytes) in &object_parts.parts {
        entries.push((path, bytes));
    }
    for (path, _, _, bytes) in &body_images {
        entries.push((path, bytes));
    }
    for (_, path, bytes) in &images {
        if !entries.iter().any(|(name, _)| name == path) {
            entries.push((path, bytes));
        }
    }
    for &(_, bytes) in &entries {
        if bytes.len() > MAX_XML_ENTRY_BYTES {
            return Err("serialized XML part exceeds reader 24 MiB limit");
        }
    }
    // Enforce `package.rs`'s XML node-count cutoff so written documents never reopen truncated.
    if roxmltree::Document::parse_with_options(
        &body,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_XML_NODES,
            ..Default::default()
        },
    )
    .is_err()
    {
        return Err("serialized document.xml exceeds reader XML node limit");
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
    {
        let mut archive =
            ZipArchive::new(Cursor::new(&candidate)).map_err(|_| "failed to verify docx zip")?;
        for i in 0..archive.len() {
            let entry = archive
                .by_index(i)
                .map_err(|_| "failed to inspect docx zip entry")?;
            let comp = entry.compressed_size().max(1);
            if entry.size() > comp.saturating_mul(MAX_SAFE_RATIO) {
                needs_store = true;
                break;
            }
        }
    }
    let final_bytes = if needs_store {
        build_zip(true)?
    } else {
        candidate
    };
    // Validate full reader compatibility (including package.rs bounded_xml memory budget) before returning.
    let reopened = crate::parse(&final_bytes)?;
    if reopened.truncated {
        return Err("serialized docx exceeds reader budgets");
    }
    tracing::info!(
        event = "document.save.verify",
        bytes = final_bytes.len(),
        "read a new Word file back"
    );
    Ok(final_bytes)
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
                        for r in p.runs.iter().filter(|r| !r.format.hidden) {
                            out.push_str(&crate::layout::signs(r));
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
                                    for r in p.runs.iter().filter(|r| !r.format.hidden) {
                                        out.push_str(&crate::layout::signs(r));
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
                        let marked = !p.format.list.is_empty() && p.format.list.as_ref() != "0";
                        let runs = p
                            .runs
                            .iter()
                            .filter(|r| !(marked && r.format.generated_marker));
                        markdown::paragraph(runs, p.format.heading == 0, &mut out);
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
                                    markdown::paragraph(p.runs.iter(), true, &mut out);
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
            let first_sec_rtl = doc
                .sections
                .first()
                .map(|(_, s)| s.rtl)
                .unwrap_or(doc.section.rtl);
            let doc_dir = if first_sec_rtl == Some(true) {
                "rtl"
            } else {
                "ltr"
            };
            out.push_str(&format!(
                "<!DOCTYPE html><html dir=\"{doc_dir}\"><head><meta charset=\"utf-8\"></head><body>"
            ));
            for (block_idx, block) in doc.blocks.iter().enumerate() {
                let block_sec_rtl = doc
                    .sections
                    .iter()
                    .find(|(end, _)| block_idx < *end)
                    .map(|(_, s)| s.rtl)
                    .unwrap_or(doc.section.rtl);
                match block {
                    Block::Paragraph(p) => write_html_paragraph(p, block_sec_rtl, &mut out),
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
                                    write_html_paragraph(p, block_sec_rtl, &mut out);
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
    for r in p.runs.iter().filter(|r| !r.format.hidden) {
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
        let strike = r.format.strike || r.format.double_strike;
        if r.format.double_strike {
            out.push_str("<s style=\"text-decoration-style:double\">");
        } else if strike {
            out.push_str("<s>");
        }
        let script = script_tag(&r.format);
        if let Some(tag) = script {
            out.push_str(&format!("<{tag}>"));
        }
        let mut look = String::new();
        if r.format.caps {
            look.push_str("text-transform:uppercase;")
        } else if r.format.small_caps {
            look.push_str("font-variant:small-caps;")
        }
        if r.format.raised != 0. {
            look.push_str(&format!("vertical-align:{}pt;", r.format.raised))
        }
        if !look.is_empty() {
            out.push_str(&format!("<span style=\"{look}\">"));
        }
        escape_xml_text(&crate::layout::signs(r), out);
        if !look.is_empty() {
            out.push_str("</span>");
        }
        if let Some(tag) = script {
            out.push_str(&format!("</{tag}>"));
        }
        if strike {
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

/// The longest name a temporary file gets, in bytes, with room for the
/// `.old` a replacement on Windows adds to it. File systems take 255.
#[cfg(not(target_arch = "wasm32"))]
const TEMPORARY_NAME: usize = 240;

/// The name of a temporary file for the file named `name`, written by the
/// process `pid`: `.name.tmp.pid.attempt`. A long name is cut short, so that
/// a file whose name is near the limit can still be saved.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn temporary_name(name: &str, pid: u32, attempt: u32) -> String {
    let tail = format!(".tmp.{pid}.{attempt}");
    let room = TEMPORARY_NAME.saturating_sub(tail.len() + 1);
    let mut cut = name.len().min(room);
    while !name.is_char_boundary(cut) {
        cut -= 1
    }
    format!(".{}{tail}", &name[..cut])
}

/// The process that wrote a temporary file for the file named `name`, when
/// `file` is one: what [`temporary_name`] gives, by any process.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn temporary_of(file: &str, name: &str) -> Option<u32> {
    let (stem, pid) = temporary_parts(file)?;
    let ours = stem == name
        || (stem.len() < name.len()
            && name.starts_with(stem)
            // A name is cut only to fit, and at most three bytes short of it.
            && file.len() + 3 >= TEMPORARY_NAME
            && !stem.is_empty());
    ours.then_some(pid)
}

/// The name a temporary file is for and the process that wrote it, when
/// `file` is the name of one.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn temporary_parts(file: &str) -> Option<(&str, u32)> {
    let rest = file.strip_prefix('.')?;
    let mut parts = rest.rsplitn(4, '.');
    let _attempt: u32 = parts.next()?.parse().ok()?;
    let pid: u32 = parts.next()?.parse().ok()?;
    (parts.next()? == "tmp").then_some(())?;
    Some((parts.next().filter(|stem| !stem.is_empty())?, pid))
}

/// A new file beside `target` that holds `bytes`, written through to the disk.
/// Gives what failed and why when it cannot be written.
#[cfg(not(target_arch = "wasm32"))]
fn write_temporary(
    bytes: &[u8],
    target: &Path,
    permissions: Option<fs::Permissions>,
) -> std::result::Result<PathBuf, (&'static str, std::io::Error)> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("document.docx");
    let pid = std::process::id();
    let mut created: Option<(PathBuf, fs::File)> = None;
    for attempt in 0u32..64 {
        let candidate = parent.join(temporary_name(stem, pid, attempt));
        // A backup the system left under this name holds the only copy of
        // an earlier version, and replacing would write over it.
        let mut backup = candidate.clone().into_os_string();
        backup.push(".old");
        if fs::symlink_metadata(&backup).is_ok() {
            continue;
        }
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(file) => {
                created = Some((candidate, file));
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(("failed to create temporary file", err)),
        }
    }
    let Some((temp, mut file)) = created else {
        return Err((
            "failed to allocate unique temporary file",
            std::io::ErrorKind::AlreadyExists.into(),
        ));
    };
    let write_res = file
        .write_all(bytes)
        .and_then(|_| {
            if let Some(perms) = permissions {
                file.set_permissions(perms)?;
            }
            Ok(())
        })
        .and_then(|_| file.sync_all());
    if let Err(err) = write_res {
        drop(file);
        let _ = fs::remove_file(&temp);
        return Err(("failed to write temporary file", err));
    }
    drop(file);
    Ok(temp)
}

/// Whether Windows says that another program holds a file: access denied, a
/// sharing violation or a lock violation.
#[cfg(not(target_arch = "wasm32"))]
fn held(error: &std::io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// A virus scanner or the search index can hold a file for a moment, so a save
/// tries again for this long, in all its steps together. Only the waiting
/// counts, not how long a slow drive takes to write.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Patience(Duration);

#[cfg(not(target_arch = "wasm32"))]
impl Patience {
    pub(crate) fn new() -> Self {
        Self(Duration::from_millis(800))
    }

    /// Tries at least once. Anything can happen to the file between two
    /// attempts, so `attempt` has to look at it each time.
    pub(crate) fn run<T>(
        &mut self,
        mut attempt: impl FnMut() -> std::io::Result<T>,
    ) -> std::io::Result<T> {
        let mut since = None;
        let result = loop {
            let result = attempt();
            if !result.as_ref().is_err_and(held) {
                break result;
            }
            let waited = since.get_or_insert_with(Instant::now).elapsed();
            let left = self.0.saturating_sub(waited);
            if left.is_zero() {
                break result;
            }
            std::thread::sleep(left.min(Duration::from_millis(20)))
        };
        if let Some(since) = since {
            self.0 = self.0.saturating_sub(since.elapsed());
        }
        result
    }
}

/// What a file holds now. Nothing when it is not there.
#[cfg(not(target_arch = "wasm32"))]
fn look(path: &Path) -> std::io::Result<Option<FileStamp>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(FileStamp::of(&bytes))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

/// Move a file over another one that still holds what it held `before`. What
/// another program wrote into it since stays.
#[cfg(not(target_arch = "wasm32"))]
fn move_over(
    from: &Path,
    to: &Path,
    before: Option<FileStamp>,
    patience: &mut Patience,
) -> std::io::Result<()> {
    patience.run(|| {
        if look(to)? != before {
            return Err(std::io::ErrorKind::AlreadyExists.into());
        }
        fs::rename(from, to)
    })
}

/// Write a new name in a folder through to the disk. The file is there, also
/// on a drive that cannot do that, so it is no failed save.
#[cfg(unix)]
fn sync_parent(target: &Path) {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let _ = fs::File::open(parent).and_then(|dir| dir.sync_all());
}

/// Put `bytes` in the place of the file at `target`, all of them or none. Waits
/// this long for another program that holds the file, and gives the error of
/// the system, so that the caller can tell whether trying again later helps.
/// What that program writes meanwhile is lost: this is for a file whose writers
/// take turns.
#[cfg(not(target_arch = "wasm32"))]
pub fn replace_file(bytes: &[u8], target: &Path, patience: Duration) -> std::io::Result<()> {
    let permissions = fs::metadata(target).ok().map(|m| m.permissions());
    let temp = write_temporary(bytes, target, permissions).map_err(|(_, err)| err)?;
    if let Err(err) = Patience(patience).run(|| fs::rename(&temp, target)) {
        let _ = fs::remove_file(&temp);
        return Err(err);
    }
    #[cfg(unix)]
    sync_parent(target);
    Ok(())
}

/// Put `bytes` in a new file at `target`. One that is there by then stays.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_new_file(bytes: &[u8], target: &Path) -> Result<()> {
    let temp = write_temporary(bytes, target, None).map_err(|(what, _)| what)?;
    publish_new(&temp, target, CHANGED_MEANWHILE)
}

/// Move the finished file at `temp` over one that still is as `before`, or
/// remove it.
#[cfg(not(target_arch = "wasm32"))]
fn move_into_place(
    temp: &Path,
    target: &Path,
    before: Option<FileStamp>,
    patience: &mut Patience,
) -> Result<()> {
    if let Err(err) = move_over(temp, target, before, patience) {
        let _ = fs::remove_file(temp);
        return Err(if err.kind() == std::io::ErrorKind::AlreadyExists {
            CHANGED_MEANWHILE
        } else {
            "failed to commit saved file"
        });
    }
    #[cfg(unix)]
    sync_parent(target);
    Ok(())
}

/// Give the finished file at `temp` the name `target`. When that name is
/// `taken`, this removes `temp` and says so.
#[cfg(not(target_arch = "wasm32"))]
fn publish_new(temp: &Path, target: &Path, taken: &'static str) -> Result<()> {
    if let Err(err) = crate::new_name::publish(temp, target) {
        let _ = fs::remove_file(temp);
        return Err(if err.kind() == std::io::ErrorKind::AlreadyExists {
            taken
        } else {
            "failed to commit saved file"
        });
    }
    #[cfg(unix)]
    sync_parent(target);
    Ok(())
}

/// Atomically write raw bytes to `target` using exclusive temporary-file creation (`create_new`),
/// fsync, rename, and source-file identity protection.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_bytes_atomic(
    bytes: &[u8],
    target: &Path,
    protected_input: Option<&Path>,
    allow_overwrite: bool,
) -> Result<()> {
    write_prepared(bytes, target, protected_input, allow_overwrite, |_| {})
}

/// The same, and `prepare` has the finished file before it gets its name, such
/// as to mark it: nobody ever finds it there without that.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_prepared(
    bytes: &[u8],
    target: &Path,
    protected_input: Option<&Path>,
    allow_overwrite: bool,
    prepare: impl FnOnce(&Path),
) -> Result<()> {
    if protected_input.is_some_and(|src| same_file_identity(src, target)) {
        return Err("refusing to overwrite protected input document");
    }
    if !allow_overwrite && target.exists() {
        return Err("destination file already exists (pass --force to overwrite)");
    }
    // For reading and replacing together.
    let mut patience = Patience::new();
    // The file may be replaced as it is now, and not what comes after.
    let before = if allow_overwrite {
        match patience.run(|| look(target)) {
            Err(err) if held(&err) => return Err("failed to commit saved file"),
            before => before.ok(),
        }
    } else {
        None
    };
    let permissions = if allow_overwrite {
        fs::metadata(target).ok().map(|m| m.permissions())
    } else {
        None
    };
    let temp = write_temporary(bytes, target, permissions).map_err(|(what, _)| what)?;
    prepare(&temp);
    if allow_overwrite {
        if let Some(before) = before {
            return move_into_place(&temp, target, before, &mut patience);
        }
        // One that may be replaced but not read.
        if patience.run(|| fs::rename(&temp, target)).is_err() {
            let _ = fs::remove_file(&temp);
            return Err("failed to commit saved file");
        }
    } else {
        let taken = "destination file already exists (pass --force to overwrite)";
        return publish_new(&temp, target, taken);
    }
    #[cfg(unix)]
    sync_parent(target);
    Ok(())
}

/// Atomically save a [`Document`] as `.docx` to `target`, refusing to silently clobber
/// `protected_input` (if provided) and refusing to overwrite an existing file unless
/// `allow_overwrite` is `true`.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_docx_atomic(
    doc: &Document,
    target: &Path,
    protected_input: Option<&Path>,
    allow_overwrite: bool,
) -> Result<()> {
    let bytes = write_docx(doc)?;
    write_bytes_atomic(&bytes, target, protected_input, allow_overwrite)
}

#[cfg(not(target_arch = "wasm32"))]
/// Whether both paths lead to the same file.
pub fn same_file_identity(a: &Path, b: &Path) -> bool {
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
    use crate::new_name::stick;

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    /// USB sticks with exFAT or FAT32 refuse every hard link.
    #[test]
    fn a_new_file_is_saved_without_hard_links() {
        let folder = std::env::temp_dir().join(format!("nosos-stick-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        let count = || fs::read_dir(&folder).unwrap().count();
        let (first, second) = (folder.join("عقد.docx"), folder.join("عقد.txt"));
        stick::pretend(|| write_bytes_atomic(b"first", &first, None, false)).unwrap();
        stick::pretend(|| write_new_file(b"second", &second)).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"first");
        // One that is there stays, and nothing is left beside it.
        assert!(write_bytes_atomic(b"late", &first, None, false).is_err());
        let late = stick::pretend(|| write_new_file(b"late", &second));
        assert_eq!(late, Err(CHANGED_MEANWHILE));
        assert_eq!(fs::read(&second).unwrap(), b"second");
        assert_eq!(count(), 2);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_new_file_is_saved_in_a_folder_with_a_long_path() {
        let root = std::env::temp_dir().join(format!("nosos-long-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let folder = (0..6).fold(root.clone(), |path, _| {
            path.join("long name ".repeat(5) + "x")
        });
        assert!(folder.as_os_str().len() > 300);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("new.docx");
        write_bytes_atomic(b"whole", &file, None, false).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"whole");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    /// A slow USB stick takes longer to write than this waits for others.
    #[cfg(windows)]
    #[test]
    fn only_waiting_for_another_program_counts() {
        const HELD: i32 = 32;
        let mut tries = 0;
        let result = Patience(Duration::from_millis(50)).run(|| {
            tries += 1;
            if tries > 1 {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
            Err(std::io::Error::from_raw_os_error(HELD))
        });
        assert!(result.is_ok());
        assert_eq!(tries, 2);
    }

    /// Another program that looks at the file for a moment, as a virus scanner
    /// does, is no reason to say that it cannot be saved.
    #[cfg(windows)]
    #[test]
    fn a_file_that_is_held_for_a_moment_is_saved() {
        use std::os::windows::fs::OpenOptionsExt;
        let name = format!("nosos-held-{}.txt", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::write(&path, "old").unwrap();
        // Nobody else may touch the file while this is open.
        let mut options = fs::OpenOptions::new();
        let held = options.read(true).share_mode(0).open(&path).unwrap();
        let other = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            drop(held)
        });
        write_bytes_atomic(b"new", &path, None, true).unwrap();
        other.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        fs::remove_file(path).unwrap();
    }

    /// What another program saved since stays, also when it held the file.
    #[test]
    fn only_the_file_that_was_seen_is_replaced() {
        let folder = std::env::temp_dir().join(format!("nosos-seen-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let (ours, file) = (folder.join("ours"), folder.join("file"));
        fs::write(&ours, "ours").unwrap();
        fs::write(&file, "before").unwrap();
        let before = look(&file).unwrap();
        let patience = || Patience(Duration::from_secs(60));
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 1;
            let mut options = OpenOptions::new();
            options.write(true).share_mode(FILE_SHARE_READ);
            let mut theirs = options.open(&file).unwrap();
            std::thread::scope(|scope| {
                scope.spawn(move || {
                    std::thread::sleep(Duration::from_millis(100));
                    // Before it lets go, so that nothing comes between.
                    theirs.write_all(b"theirs").unwrap();
                    drop(theirs)
                });
                assert!(move_over(&ours, &file, before, &mut patience()).is_err());
            });
        }
        #[cfg(not(windows))]
        fs::write(&file, "theirs").unwrap();
        assert!(move_over(&ours, &file, before, &mut patience()).is_err());
        assert!(move_over(&ours, &file, None, &mut patience()).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"theirs");
        // The same where nothing was before.
        assert_eq!(write_new_file(b"new", &file), Err(CHANGED_MEANWHILE));
        assert_eq!(fs::read(&file).unwrap(), b"theirs");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
        write_new_file(b"new", &folder.join("new")).unwrap();
        assert_eq!(fs::read(folder.join("new")).unwrap(), b"new");
        move_over(&ours, &file, look(&file).unwrap(), &mut patience()).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"ours");
        fs::remove_dir_all(folder).unwrap();
    }

    /// A DOCX package with the given numbering definitions and body.
    fn numbered_docx(numbering: &str, body: &str) -> Vec<u8> {
        package_docx("", numbering, body, &[])
    }

    /// A package with a numbering part whose root declares `declared` too, and
    /// `extra` parts beside it.
    fn package_docx(
        declared: &str,
        numbering: &str,
        body: &str,
        extra: &[(&str, &[u8])],
    ) -> Vec<u8> {
        let document = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <w:document xmlns:w=\"{W}\"><w:body>{body}</w:body></w:document>"
        );
        let numbering = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <w:numbering xmlns:w=\"{W}\" {declared}>{numbering}</w:numbering>"
        );
        let types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
            <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
            <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
            <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
            <Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
            </Types>";
        let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
            </Relationships>";
        let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, part) in [
            ("[Content_Types].xml", types.to_string()),
            ("_rels/.rels", rels.to_string()),
            ("word/document.xml", document),
            ("word/numbering.xml", numbering),
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, part.as_bytes()).unwrap();
        }
        for (name, bytes) in extra {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut zip, bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// One abstract list and its numbering instance. `levels` gives numFmt and
    /// lvlText per level, from level 0; `start_over` overrides level 0's start.
    fn list_def(num: u32, levels: &[(&str, &str)], start_over: Option<u32>) -> String {
        let mut out = format!("<w:abstractNum w:abstractNumId=\"{num}\">");
        for (ilvl, (format, text)) in levels.iter().enumerate() {
            out.push_str(&format!(
                "<w:lvl w:ilvl=\"{ilvl}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{format}\"/>\
                 <w:lvlText w:val=\"{text}\"/></w:lvl>"
            ));
        }
        out.push_str("</w:abstractNum>");
        out
            + &format!("<w:num w:numId=\"{num}\"><w:abstractNumId w:val=\"{num}\"/>")
            + &start_over.map_or(String::new(), |start| {
                format!("<w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"{start}\"/></w:lvlOverride>")
            })
            + "</w:num>"
    }

    fn item(num: &str, level: usize, text: &str) -> String {
        format!(
            "<w:p><w:pPr><w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{num}\"/></w:numPr></w:pPr>\
             <w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r></w:p>"
        )
    }

    fn plain(text: &str) -> String {
        format!("<w:p><w:r><w:t xml:space=\"preserve\">{text}</w:t></w:r></w:p>")
    }

    /// The text of every paragraph, markers included, table cells in order.
    fn texts(doc: &Document) -> Vec<String> {
        let text = |p: &Paragraph| p.runs.iter().map(|r| r.text.as_str()).collect::<String>();
        let mut out = Vec::new();
        for block in &doc.blocks {
            match block {
                Block::Paragraph(p) => out.push(text(p)),
                Block::Table(rows) => {
                    for cell in rows.iter().flatten() {
                        out.extend(cell.paragraphs.iter().map(text));
                    }
                }
                Block::Break => {}
            }
        }
        out
    }

    /// What the edited document reads, checked against what it reads once saved
    /// and opened again.
    fn reads(s: &EditSession) -> Vec<String> {
        let now = texts(s.document());
        let reopened = crate::parse(&write_docx(s.document()).unwrap()).unwrap();
        assert_eq!(now, texts(&reopened), "save and reopen reads the same");
        now
    }

    fn level(s: &mut EditSession, block: usize, level: usize) {
        s.apply_paragraph_format(
            block,
            block,
            &ParaFormatPatch {
                level: Some(level),
                ..Default::default()
            },
        )
        .unwrap();
    }

    fn open(numbering: &str, body: &str) -> EditSession {
        EditSession::open(&numbered_docx(numbering, body)).unwrap()
    }

    #[test]
    fn a_list_item_changing_level_keeps_its_lists_own_numbering() {
        let alpha = [("lowerLetter", "%1."), ("lowerRoman", "%2)")];
        let legal = [("decimal", "%1."), ("decimal", "%1.%2.")];
        let abjad = [("arabicAbjad", "%1-"), ("arabicAbjad", "%2-")];
        let bullet = [("bullet", "o"), ("bullet", "-")];
        for (levels, before, after) in [
            (
                &alpha,
                ["a.  A", "b.  B", "c.  C", "d.  D"],
                ["a.  A", "i)  B", "ii)  C", "b.  D"],
            ),
            (
                &legal,
                ["1.  A", "2.  B", "3.  C", "4.  D"],
                ["1.  A", "1.1.  B", "1.2.  C", "2.  D"],
            ),
            (
                &abjad,
                ["أ-  A", "ب-  B", "ج-  C", "د-  D"],
                ["أ-  A", "أ-  B", "ب-  C", "ب-  D"],
            ),
            (
                &bullet,
                ["o  A", "o  B", "o  C", "o  D"],
                ["o  A", "-  B", "-  C", "o  D"],
            ),
        ] {
            let body = ["A", "B", "C", "D"].map(|t| item("1", 0, t)).concat();
            let mut s = open(&list_def(1, levels, None), &body);
            assert_eq!(reads(&s), before);
            level(&mut s, 1, 1);
            level(&mut s, 2, 1);
            assert_eq!(reads(&s), after);
            // One undo takes back the level and the numbers with it.
            assert!(s.undo());
            assert!(s.undo());
            assert_eq!(reads(&s), before);
        }
    }

    fn saved_numbering(s: &EditSession) -> String {
        saved_part(&write_new(s.document()).unwrap(), "word/numbering.xml")
    }

    fn saved_bytes(docx: &[u8], name: &str) -> Option<Vec<u8>> {
        let mut zip = ZipArchive::new(Cursor::new(docx)).unwrap();
        let mut entry = zip.by_name(name).ok()?;
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut out).unwrap();
        Some(out)
    }

    fn saved_part(docx: &[u8], name: &str) -> String {
        String::from_utf8(saved_bytes(docx, name).unwrap()).unwrap()
    }

    fn lvl(ilvl: usize, format: &str, text: &str, more: &str) -> String {
        format!(
            "<w:lvl w:ilvl=\"{ilvl}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{format}\"/>\
             {more}<w:lvlText w:val=\"{text}\"/></w:lvl>"
        )
    }

    #[test]
    fn symbol_and_wingdings_bullets_are_drawn_and_saved_with_their_fonts_and_indents() {
        let numbering = String::from("<w:abstractNum w:abstractNumId=\"1\">")
            + "<w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/>\
               <w:lvlText w:val=\"\u{F0B7}\"/><w:lvlJc w:val=\"left\"/>\
               <w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr>\
               <w:rPr><w:rFonts w:ascii=\"Symbol\" w:hAnsi=\"Symbol\" w:hint=\"default\"/></w:rPr></w:lvl>"
            + "<w:lvl w:ilvl=\"1\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/>\
               <w:lvlText w:val=\"o\"/><w:pPr><w:ind w:left=\"1440\" w:hanging=\"360\"/></w:pPr>\
               <w:rPr><w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\"/></w:rPr></w:lvl>"
            + "<w:lvl w:ilvl=\"2\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/>\
               <w:lvlText w:val=\"\u{F0A7}\"/>\
               <w:rPr><w:rFonts w:ascii=\"Wingdings\" w:hAnsi=\"Wingdings\"/></w:rPr></w:lvl>"
            + "</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>";
        let body = item("1", 0, "A") + &item("1", 1, "B") + &item("1", 2, "C");
        let mut s = open(&numbering, &body);
        assert_eq!(reads(&s), ["•  A", "o  B", "▪  C"]);
        level(&mut s, 0, 1);
        assert_eq!(reads(&s), ["o  A", "o  B", "▪  C"]);
        // Word draws the saved bullets in their own fonts, where they were.
        let xml = saved_numbering(&s);
        for kept in [
            "<w:lvlText w:val=\"\u{F0B7}\"/>",
            "<w:rFonts w:ascii=\"Symbol\" w:hAnsi=\"Symbol\" w:hint=\"default\"/>",
            "<w:ind w:left=\"720\" w:hanging=\"360\"/>",
            "<w:lvlJc w:val=\"left\"/>",
            "<w:rFonts w:ascii=\"Wingdings\" w:hAnsi=\"Wingdings\"/>",
            "<w:ind w:left=\"1440\" w:hanging=\"360\"/>",
        ] {
            assert!(xml.contains(kept), "{kept} in {xml}");
        }
    }

    #[test]
    fn text_typed_after_a_bullet_has_the_look_of_the_paragraph() {
        for font in ["Symbol", "Wingdings", "Courier New"] {
            let numbering = format!(
                "<w:abstractNum w:abstractNumId=\"1\"><w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/>\
                 <w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"\u{F0B7}\"/>\
                 <w:rPr><w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\"/><w:b/>\
                 <w:color w:val=\"FF0000\"/><w:sz w:val=\"40\"/></w:rPr></w:lvl>\
                 </w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>"
            );
            let mut s = open(&numbering, &item("1", 0, ""));
            let end = s.paragraph_text(0).unwrap().len();
            let at = crate::edit::DocPos::new(0, end);
            let end = s.insert_text(at, "Joy", None, false).unwrap();
            // And so has the text of the next item.
            let next = s.split_paragraph(end).unwrap();
            s.insert_text(next, "Joy", None, false).unwrap();
            let saved = write_docx(s.document()).unwrap();
            for s in [s, EditSession::open(&saved).unwrap()] {
                for block in &s.document().blocks[..2] {
                    let crate::Block::Paragraph(p) = block else {
                        panic!()
                    };
                    let mark = p.runs.iter().find(|r| r.format.generated_marker).unwrap();
                    assert_eq!(&*mark.format.font, font);
                    let typed = &p.runs.iter().find(|r| r.text == "Joy").unwrap().format;
                    let look = |f: &Format| {
                        let fonts = crate::edit::fonts(f).map(|name| name.to_string());
                        (fonts, f.color, f.size, f.bold)
                    };
                    assert_eq!(look(typed), look(&p.format), "{font}");
                }
            }
        }
    }

    #[test]
    fn a_level_without_a_number_saves_without_one() {
        let numbering = String::from("<w:abstractNum w:abstractNumId=\"1\">")
            + &lvl(0, "decimal", "%1.", "")
            + &lvl(1, "none", "", "")
            + "</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>";
        let body = item("1", 0, "A") + &item("1", 1, "B") + &item("1", 0, "C");
        let mut s = open(&numbering, &body);
        assert_eq!(reads(&s), ["1.  A", "B", "2.  C"]);
        level(&mut s, 2, 1);
        assert_eq!(reads(&s), ["1.  A", "B", "C"]);
        let xml = saved_numbering(&s);
        assert!(
            xml.contains("<w:numFmt w:val=\"none\"/><w:lvlText w:val=\"\"/>"),
            "{xml}"
        );
    }

    #[test]
    fn legal_numbering_and_level_restarts_read_as_in_word() {
        let numbering = String::from("<w:abstractNum w:abstractNumId=\"1\">")
            + &lvl(0, "upperRoman", "%1.", "")
            + &lvl(1, "decimal", "%1.%2.", "<w:isLgl/>")
            + &lvl(2, "decimal", "%3)", "<w:lvlRestart w:val=\"0\"/>")
            + "</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>";
        let body = item("1", 0, "A")
            + &item("1", 1, "B")
            + &item("1", 2, "C")
            + &item("1", 0, "D")
            + &item("1", 1, "E")
            + &item("1", 2, "F");
        let mut s = open(&numbering, &body);
        // A legal level shows the roman first level in decimals; the third level
        // never starts again.
        assert_eq!(
            reads(&s),
            ["I.  A", "1.1.  B", "1)  C", "II.  D", "2.1.  E", "2)  F"]
        );
        level(&mut s, 3, 1);
        assert_eq!(
            reads(&s),
            ["I.  A", "1.1.  B", "1)  C", "1.2.  D", "1.3.  E", "2)  F"]
        );
        let xml = saved_numbering(&s);
        assert!(xml.contains("<w:isLgl/>") && xml.contains("<w:lvlRestart w:val=\"0\"/>"));
    }

    #[test]
    fn a_list_style_link_reads_the_levels_of_the_list_it_names() {
        let numbering = String::from(
            "<w:abstractNum w:abstractNumId=\"1\"><w:numStyleLink w:val=\"Outline\"/></w:abstractNum>\
             <w:abstractNum w:abstractNumId=\"2\"><w:styleLink w:val=\"Outline\"/>",
        ) + &lvl(0, "lowerLetter", "%1)", "")
            + &lvl(1, "lowerRoman", "(%2)", "")
            + "</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>";
        let body = item("1", 0, "A") + &item("1", 0, "B") + &item("1", 0, "C");
        let mut s = open(&numbering, &body);
        assert_eq!(reads(&s), ["a)  A", "b)  B", "c)  C"]);
        level(&mut s, 1, 1);
        assert_eq!(reads(&s), ["a)  A", "(i)  B", "b)  C"]);
    }

    #[test]
    fn lists_of_one_abstract_list_continue_each_other_unless_one_starts_again() {
        let numbering = String::from("<w:abstractNum w:abstractNumId=\"1\">")
            + &lvl(0, "decimal", "%1.", "")
            + "</w:abstractNum>\
               <w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>\
               <w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/></w:num>\
               <w:num w:numId=\"3\"><w:abstractNumId w:val=\"1\"/>\
               <w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"1\"/></w:lvlOverride></w:num>";
        let body = item("1", 0, "A")
            + &item("2", 0, "B")
            + &item("1", 0, "C")
            + &item("3", 0, "D")
            + &item("3", 0, "E");
        let mut s = open(&numbering, &body);
        assert_eq!(reads(&s), ["1.  A", "2.  B", "3.  C", "1.  D", "2.  E"]);
        // B leaving its list renumbers the list it shares a count with.
        s.apply_paragraph_format(
            1,
            1,
            &ParaFormatPatch {
                list: Some("".into()),
                level: Some(0),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(reads(&s), ["1.  A", "B", "2.  C", "1.  D", "2.  E"]);
    }

    #[test]
    fn arabic_numbering_is_drawn_and_kept_through_tab_and_saving() {
        for (format, labels) in [
            (
                "hindiNumbers",
                ["١", "٢", "٣", "٤", "٥", "٦", "٧", "٨", "٩", "١٠", "١١"],
            ),
            (
                "arabicAlpha",
                ["أ", "ب", "ت", "ث", "ج", "ح", "خ", "د", "ذ", "ر", "ز"],
            ),
            (
                "arabicAbjad",
                ["أ", "ب", "ج", "د", "ه", "و", "ز", "ح", "ط", "ي", "ك"],
            ),
        ] {
            let levels = [(format, "%1."), (format, "%1.%2.")];
            let texts_in: Vec<String> = (0..11).map(|n| format!("T{n}")).collect();
            let body: String = texts_in.iter().map(|t| item("1", 0, t)).collect();
            let mut s = open(&list_def(1, &levels, None), &body);
            let before: Vec<String> = labels
                .iter()
                .zip(&texts_in)
                .map(|(label, t)| format!("{label}.  {t}"))
                .collect();
            assert_eq!(reads(&s), before, "{format}");
            // Tab on the second item: it counts afresh at its level, under the first.
            level(&mut s, 1, 1);
            let after = reads(&s);
            assert_eq!(after[0], before[0], "{format}");
            assert_eq!(after[1], format!("{0}.{0}.  T1", labels[0]), "{format}");
            assert_eq!(after[2], format!("{}.  T2", labels[1]), "{format}");
            assert_eq!(after[10], format!("{}.  T10", labels[9]), "{format}");
            assert!(s.undo());
            assert_eq!(reads(&s), before, "{format}");
        }
    }

    #[test]
    fn numbering_keeps_its_start_and_runs_on_across_plain_paragraphs_and_tables() {
        let decimal = [("decimal", "%1."), ("decimal", "%2.")];
        let body = item("1", 0, "A")
            + &item("1", 0, "B")
            + &plain("Between")
            + &item("1", 0, "C")
            + "<w:tbl><w:tr><w:tc>"
            + &item("1", 0, "Cell")
            + "</w:tc></w:tr></w:tbl>"
            + &item("1", 0, "D");
        let mut s = open(&list_def(1, &decimal, Some(5)), &body);
        assert_eq!(
            reads(&s),
            ["5.  A", "6.  B", "Between", "7.  C", "8.  Cell", "9.  D"]
        );
        level(&mut s, 1, 1);
        assert_eq!(
            reads(&s),
            ["5.  A", "1.  B", "Between", "6.  C", "7.  Cell", "8.  D"]
        );
        // Leaving the list: the items after it count one fewer.
        s.apply_paragraph_format(
            0,
            0,
            &ParaFormatPatch {
                list: Some("".into()),
                level: Some(0),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            reads(&s),
            ["A", "1.  B", "Between", "5.  C", "6.  Cell", "7.  D"]
        );
    }

    #[test]
    fn only_the_list_that_changed_is_numbered_again() {
        let decimal = [("decimal", "%1."), ("decimal", "%2.")];
        let letters = [("upperLetter", "%1)"), ("lowerLetter", "%2)")];
        let numbering = list_def(1, &decimal, None) + &list_def(2, &letters, None);
        let body = item("1", 0, "A")
            + &item("2", 0, "X")
            + &item("1", 0, "B")
            + &item("2", 0, "Y")
            + &item("1", 0, "C");
        let mut s = open(&numbering, &body);
        assert_eq!(reads(&s), ["1.  A", "A)  X", "2.  B", "B)  Y", "3.  C"]);
        level(&mut s, 2, 1);
        assert_eq!(reads(&s), ["1.  A", "A)  X", "1.  B", "B)  Y", "2.  C"]);
        level(&mut s, 3, 1);
        assert_eq!(reads(&s), ["1.  A", "A)  X", "1.  B", "a)  Y", "2.  C"]);
    }

    #[test]
    fn enter_in_a_list_item_starts_the_next_item_and_a_join_renumbers() {
        let decimal = [("decimal", "%1."), ("decimal", "%2.")];
        let body = item("1", 0, "AX") + &item("1", 0, "B") + &item("1", 0, "C");
        let mut s = open(&list_def(1, &decimal, None), &body);
        // Enter between "A" and "X": X is the second item, as in Word.
        let at = s.split_paragraph(DocPos::new(0, "1.  A".len())).unwrap();
        assert_eq!(at, DocPos::new(1, "2.  ".len()));
        assert_eq!(reads(&s), ["1.  A", "2.  X", "3.  B", "4.  C"]);
        // Enter at the start of an item's text puts an empty item before it.
        let at = s.split_paragraph(DocPos::new(2, "3.  ".len())).unwrap();
        assert_eq!(at, DocPos::new(3, "4.  ".len()));
        assert_eq!(reads(&s), ["1.  A", "2.  X", "3.  ", "4.  B", "5.  C"]);
        // A split inside the marker splits after it.
        s.split_paragraph(DocPos::new(4, 1)).unwrap();
        assert_eq!(
            reads(&s),
            ["1.  A", "2.  X", "3.  ", "4.  B", "5.  ", "6.  C"]
        );
        // Joining an item to the one before takes its text, not its marker.
        let at = s.merge_with_previous(5).unwrap();
        assert_eq!(at, DocPos::new(4, "5.  ".len()));
        assert_eq!(reads(&s), ["1.  A", "2.  X", "3.  ", "4.  B", "5.  C"]);
        let at = s.merge_with_previous(1).unwrap();
        assert_eq!(at, DocPos::new(0, "1.  A".len()));
        assert_eq!(reads(&s), ["1.  AX", "2.  ", "3.  B", "4.  C"]);
        // Each is one undo step.
        assert!(s.undo());
        assert_eq!(reads(&s), ["1.  A", "2.  X", "3.  ", "4.  B", "5.  C"]);
    }

    #[test]
    fn hostile_numbering_is_labelled_as_the_reader_labels_it() {
        // A numbering instance with no abstract definition, one that does not
        // exist, and a level past the deepest.
        let numbering = "<w:num w:numId=\"4\"><w:abstractNumId w:val=\"99\"/></w:num>";
        let body = item("4", 0, "A")
            + &item("4", 0, "B")
            + &item("7", 0, "C")
            + &item("7", 12, "D")
            + &item("7", 12, "E");
        let mut s = open(numbering, &body);
        let before = reads(&s);
        assert_eq!(before[0], "1.  A");
        level(&mut s, 1, 1);
        reads(&s);
        level(&mut s, 4, 0);
        reads(&s);
    }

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
        let p1_end = s.insert_text(p1, "نص منسق مع رابط", None, false).unwrap();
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

    #[cfg(not(target_arch = "wasm32"))]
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
        s.insert_text(DocPos::new(0, 0), "مرحبا", None, false)
            .unwrap();
        s.mark_saved();
        assert!(!s.is_dirty());
        assert!(s.undo());
        assert!(s.is_dirty());
        s.insert_text(DocPos::new(0, 0), "سلام", None, false)
            .unwrap();
        assert!(
            s.is_dirty(),
            "new branched edit must remain dirty even after undoing from saved rev"
        );

        // 2. Arabic combining mark grapheme boundary is never split mid-cluster.
        let mut g = EditSession::new_blank(true);
        let word = "بَ"; // BA (2 bytes) + FATHA (2 bytes) = 1 extended grapheme cluster (4 bytes)
        g.insert_text(DocPos::new(0, 0), word, None, false).unwrap();
        let pos = g.insert_text(DocPos::new(0, 2), "X", None, false).unwrap();
        assert_eq!(
            pos.offset, 1,
            "offset inside Arabic diacritic must clamp to cluster start 0"
        );
        assert_eq!(g.paragraph_text(0).unwrap(), "Xبَ");

        // 3. List marker does not duplicate on write -> parse -> write -> parse round-trip.
        let mut ls = EditSession::new_blank(false);
        ls.insert_text(DocPos::new(0, 0), "First item", None, false)
            .unwrap();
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

    #[test]
    fn round3_regressions_list_authoring_markdown_tables_sections_and_node_limit() {
        // 1. Typing immediately after an imported list marker preserves authored text across save/reload.
        let mut ls = EditSession::new_blank(false);
        ls.insert_text(DocPos::new(0, 0), "Item", None, false)
            .unwrap();
        ls.apply_paragraph_format(
            0,
            0,
            &crate::edit::ParaFormatPatch {
                list: Some("bullet".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let bytes = write_docx(ls.document()).unwrap();
        let reopened = crate::parse(&bytes).unwrap();
        let mut imported = EditSession::from_document(reopened);
        // Offset 0 or right after the generated marker run must NEVER mark newly inserted text as generated.
        let marker_len = match &imported.document().blocks[0] {
            Block::Paragraph(p) => p
                .runs
                .iter()
                .filter(|r| r.format.generated_marker)
                .map(|r| r.text.len())
                .sum::<usize>(),
            _ => 0,
        };
        assert!(
            marker_len > 0,
            "reopened bullet paragraph should carry generated marker"
        );
        imported
            .insert_text(DocPos::new(0, marker_len), "Authored ", None, false)
            .unwrap();
        let saved2 = write_docx(imported.document()).unwrap();
        let reloaded2 = crate::parse(&saved2).unwrap();
        let txt = export_text(&reloaded2, ExportFormat::PlainText).unwrap();
        assert!(
            txt.contains("Authored Item"),
            "authored text typed right after list marker must survive round-trip, got: {txt:?}"
        );

        // 2. Markdown escapes list/heading/entity metacharacters (-, +, ., &, (, )).
        let mut md_s = EditSession::new_blank(false);
        md_s.insert_text(
            DocPos::new(0, 0),
            "- bullet 1. item &copy; (x)",
            None,
            false,
        )
        .unwrap();
        let md = export_text(md_s.document(), ExportFormat::Markdown).unwrap();
        assert!(
            md.contains("\\- bullet 1\\. item \\&copy; \\(x\\)"),
            "got: {md:?}"
        );

        // 3. Mirrored RTL table preserves asymmetric left/right borders and spanned gridCol count.
        let mut t_s = EditSession::new_blank(true);
        let t_idx = t_s.insert_table(0, 2, 2).unwrap();
        let mut doc_tbl = t_s.document().clone();
        if let Block::Table(ref mut rows) = doc_tbl.blocks[t_idx] {
            // Mark mirrored with asymmetric left vs right border colors (sides: [top, right, bottom, left]).
            for row in rows.iter_mut() {
                for cell in row.iter_mut() {
                    cell.mirrored = true;
                }
            }
            rows[0][0].sides[1].as_mut().unwrap().color = [255, 0, 0]; // right = red
            rows[0][0].sides[3].as_mut().unwrap().color = [0, 0, 255]; // left = blue
                                                                       // Supply explicit widths so `<w:tblGrid>` generation is exercised across `span = 2`!
            rows[0].pop();
            rows[0][0].span = 2;
            rows[0][0].width = Some(200.0);
            rows[1][0].width = Some(100.0);
            rows[1][1].width = Some(100.0);
        }
        let tbl_bytes = write_docx(&doc_tbl).unwrap();
        let mut tbl_zip = ZipArchive::new(Cursor::new(&tbl_bytes)).unwrap();
        let mut doc_xml_str = String::new();
        std::io::Read::read_to_string(
            &mut tbl_zip.by_name("word/document.xml").unwrap(),
            &mut doc_xml_str,
        )
        .unwrap();
        assert_eq!(
            doc_xml_str.matches("<w:gridCol ").count(),
            2,
            "spanned first row must emit 2 gridCol entries"
        );
        let tbl_reopened = crate::parse(&tbl_bytes).unwrap();
        if let Block::Table(ref rows) = tbl_reopened.blocks[t_idx] {
            assert_eq!(
                rows[0][0].sides[1].map(|b| b.color),
                Some([255, 0, 0]),
                "right border must round-trip"
            );
            assert_eq!(
                rows[0][0].sides[3].map(|b| b.color),
                Some([0, 0, 255]),
                "left border must round-trip"
            );
            assert_eq!(rows[0][0].span, 2, "spanned cell must round-trip");
            assert_eq!(rows[1].len(), 2, "second row must retain 2 columns");
        } else {
            panic!("expected table block");
        }

        // 4. Multi-section document preserves per-section geometry and RTL across DOCX & HTML.
        let mut sec_s = EditSession::new_blank(false);
        sec_s
            .insert_text(DocPos::new(0, 0), "LTR section", None, false)
            .unwrap();
        let p1 = sec_s.split_paragraph(DocPos::new(0, 11)).unwrap();
        sec_s.insert_text(p1, "قسم عربي", None, false).unwrap();
        let mut multi_sec = sec_s.document().clone();
        // Clear explicit paragraph bidi so each paragraph inherits its own section's RTL direction.
        for block in &mut multi_sec.blocks {
            if let Block::Paragraph(p) = block {
                p.format.bidi = None;
            }
        }
        let mut first_sec = multi_sec.section.clone();
        first_sec.rtl = Some(false);
        first_sec.width = 595.0;
        first_sec.height = 842.0;
        let mut second_sec = multi_sec.section.clone();
        second_sec.rtl = Some(true);
        second_sec.width = 842.0;
        second_sec.height = 595.0;
        multi_sec.sections = vec![(1, first_sec)];
        multi_sec.section = second_sec;
        let sec_bytes = write_docx(&multi_sec).unwrap();
        let sec_reopened = crate::parse(&sec_bytes).unwrap();
        assert_eq!(
            sec_reopened.sections.len(),
            1,
            "earlier section must round-trip"
        );
        assert_eq!(sec_reopened.sections[0].1.rtl, Some(false));
        assert_eq!(sec_reopened.section.rtl, Some(true));
        let html = export_text(&sec_reopened, ExportFormat::Html).unwrap();
        assert!(
            html.contains("<p dir=\"ltr\">LTR section</p>"),
            "got: {html:?}"
        );
        assert!(html.contains("<p dir=\"rtl\">"), "got: {html:?}");
        assert!(html.contains("قسم عربي"), "got: {html:?}");

        // 5. XML node budget (>2_380_000 nodes) fails closed before emitting unreadable DOCX.
        let mut big = EditSession::new_blank(false);
        let chunk = "\t".repeat(120_000);
        let mut pos = DocPos::new(0, 0);
        for i in 0..20 {
            pos = big.insert_text(pos, &chunk, None, false).unwrap();
            if i < 19 {
                pos = big.split_paragraph(pos).unwrap();
            }
        }
        assert!(
            write_docx(big.document()).is_err(),
            "document exceeding the reader XML node cap must fail closed"
        );

        // 6. No-op formatting patch must not dirty a clean session.
        let mut clean = EditSession::new_blank(false);
        clean
            .insert_text(DocPos::new(0, 0), "Hello", None, false)
            .unwrap();
        clean
            .apply_run_format(
                DocRange::new(DocPos::new(0, 0), DocPos::new(0, 5)),
                &RunFormatPatch {
                    bold: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        clean.mark_saved();
        clean
            .apply_run_format(
                DocRange::new(DocPos::new(0, 0), DocPos::new(0, 5)),
                &RunFormatPatch {
                    bold: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(
            !clean.is_dirty(),
            "unchanged run format patch must not dirty session"
        );

        // 7. Imported bullet list with custom numId=7 preserves BOTH bullet kind and numId=7,
        //    and an authored bullet preceding an imported decimal numId=1 never collides with numId=1.
        let mut bdoc = imported.document().clone();
        if let Block::Paragraph(ref mut p) = bdoc.blocks[0] {
            p.format.list = "7".into();
        }
        let b7_bytes = write_new(&bdoc).unwrap();
        {
            let mut zr = zip::ZipArchive::new(std::io::Cursor::new(&b7_bytes)).unwrap();
            let mut doc_xml = String::new();
            std::io::Read::read_to_string(
                &mut zr.by_name("word/document.xml").unwrap(),
                &mut doc_xml,
            )
            .unwrap();
            assert!(
                doc_xml.contains("w:numId w:val=\"7\""),
                "custom imported numId=7 must survive serialization in document.xml"
            );
            let mut num_xml = String::new();
            std::io::Read::read_to_string(
                &mut zr.by_name("word/numbering.xml").unwrap(),
                &mut num_xml,
            )
            .unwrap();
            assert!(
                num_xml.contains("<w:num w:numId=\"7\"><w:abstractNumId w:val=\"0\"/></w:num>"),
                "custom imported numId=7 must keep bullet abstractNumId=0 in numbering.xml"
            );
        }
        let b7_reopened = crate::parse(&b7_bytes).unwrap();
        if let Block::Paragraph(ref p) = b7_reopened.blocks[0] {
            assert_eq!(p.format.list.as_ref(), "7");
            let marker = p
                .runs
                .iter()
                .find(|r| r.format.generated_marker)
                .map(|r| r.text.as_str())
                .unwrap_or("");
            assert!(
                marker.contains('•'),
                "imported bullet numId=7 must remain bullet, got marker: {marker:?}"
            );
        }

        // Authored bullet BEFORE an imported decimal list with non-canonical numId="01" must not
        // collide on integer numId 1 after OOXML numeric normalization.
        let mut col_doc = Document::default();
        col_doc.blocks.push(Block::Paragraph(Box::new(Paragraph {
            format: Format {
                list: "bullet".into(),
                ..Default::default()
            },
            runs: vec![crate::Run {
                text: "Authored bullet".into(),
                format: Format::default(),
                picture: None,
            }],
        })));
        col_doc.blocks.push(Block::Paragraph(Box::new(Paragraph {
            format: Format {
                list: "01".into(),
                ..Default::default()
            },
            runs: vec![
                crate::Run {
                    text: "1. ".into(),
                    format: Format {
                        generated_marker: true,
                        ..Default::default()
                    },
                    picture: None,
                },
                crate::Run {
                    text: "Imported decimal".into(),
                    format: Format::default(),
                    picture: None,
                },
            ],
        })));
        let col_reopened = crate::parse(&write_docx(&col_doc).unwrap()).unwrap();
        if let Block::Paragraph(ref p0) = col_reopened.blocks[0] {
            assert_ne!(p0.format.list.as_ref(), "1");
            assert_ne!(p0.format.list.as_ref(), "01");
            let m0 = p0
                .runs
                .iter()
                .find(|r| r.format.generated_marker)
                .map(|r| r.text.as_str())
                .unwrap_or("");
            assert!(
                m0.contains('•'),
                "authored bullet must stay bullet, got: {m0:?}"
            );
        }
        if let Block::Paragraph(ref p1) = col_reopened.blocks[1] {
            assert_eq!(p1.format.list.as_ref(), "1");
            let m1 = p1
                .runs
                .iter()
                .find(|r| r.format.generated_marker)
                .map(|r| r.text.as_str())
                .unwrap_or("");
            assert!(
                m1.contains('1'),
                "imported decimal numId=01 must stay decimal, got: {m1:?}"
            );
        }

        let mut clear_list = EditSession::from_document(b7_reopened);
        clear_list
            .apply_paragraph_format(
                0,
                0,
                &crate::edit::ParaFormatPatch {
                    list: Some("".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let cleared_bytes = write_docx(clear_list.document()).unwrap();
        let cleared_doc = crate::parse(&cleared_bytes).unwrap();
        let cleared_txt = export_text(&cleared_doc, ExportFormat::PlainText).unwrap();
        assert!(
            !cleared_txt.contains('•'),
            "removing list formatting must strip synthetic marker, got: {cleared_txt:?}"
        );

        // 8. Explicit unbolding of both Latin and Arabic (complex-script) heading runs survives round-trip.
        let mut hs = EditSession::new_blank(true);
        let hend = hs
            .insert_text(DocPos::new(0, 0), "عنوان عربي", None, false)
            .unwrap();
        hs.apply_paragraph_format(
            0,
            0,
            &crate::edit::ParaFormatPatch {
                heading: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        hs.apply_run_format(
            DocRange::new(DocPos::new(0, 0), hend),
            &RunFormatPatch {
                bold: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
        let h_bytes = write_docx(hs.document()).unwrap();
        {
            let mut zr = zip::ZipArchive::new(std::io::Cursor::new(&h_bytes)).unwrap();
            let mut doc_xml = String::new();
            std::io::Read::read_to_string(
                &mut zr.by_name("word/document.xml").unwrap(),
                &mut doc_xml,
            )
            .unwrap();
            assert!(
                doc_xml.contains("<w:b w:val=\"0\"/>") && doc_xml.contains("<w:bCs w:val=\"0\"/>"),
                "unbolded heading run must emit explicit <w:b w:val=\"0\"/> and <w:bCs w:val=\"0\"/>"
            );
        }
        let h_reopened = crate::parse(&h_bytes).unwrap();
        if let Block::Paragraph(ref p) = h_reopened.blocks[0] {
            assert!(
                !p.runs[0].format.bold,
                "explicit unbolding on heading must survive reload"
            );
            assert_eq!(
                p.runs[0].format.cs_bold,
                Some(false),
                "explicit complex-script unbolding must survive reload"
            );
        }

        // 9. Undo history accounting includes Section header/footer heap strings (both doc.section & doc.sections).
        let mut hdoc = Document::default();
        hdoc.blocks.push(Block::Paragraph(Box::default()));
        hdoc.section.headers[0] = Some("H".repeat(9 * 1024 * 1024));
        let mut sec2 = crate::Section::default();
        sec2.footers[0] = Some("F".repeat(17 * 1024 * 1024));
        hdoc.sections.push((1, sec2));
        assert!(
            crate::edit::approx_document_bytes(&hdoc) >= 18 * 1024 * 1024,
            "approx_document_bytes must account for section header/footer strings"
        );
        let mut h_sess = EditSession::from_document(hdoc);
        // Delta undo for a single paragraph edit stays tiny and succeeds without copying sections.
        h_sess
            .insert_text(DocPos::new(0, 0), "x", None, false)
            .unwrap();
        assert!(h_sess.can_undo());
        // A structural split that has to snapshot >16 MiB of sections must not exceed history budget.
        h_sess.split_paragraph(DocPos::new(0, 1)).unwrap();
        assert!(
            !h_sess.can_undo(),
            "undo delta >16 MiB due to section headers/footers must not exceed history budget"
        );

        // 10. Multi-section direction during insert_table and insert_page_break uses the target section.
        let mut ms_doc = Document::default();
        ms_doc.section.rtl = Some(false); // section 2 (trailing): LTR
        let s1 = crate::Section {
            rtl: Some(true), // section 1: RTL
            ..Default::default()
        };
        ms_doc.sections.push((1, s1));
        ms_doc.blocks.push(Block::Paragraph(Box::new(Paragraph {
            format: Format {
                bidi: Some(true),
                ..Default::default()
            },
            runs: vec![crate::Run {
                text: "قسم أول".into(),
                format: Format::default(),
                picture: None,
            }],
        })));
        ms_doc.blocks.push(Block::Paragraph(Box::new(Paragraph {
            format: Format {
                bidi: Some(false),
                ..Default::default()
            },
            runs: vec![crate::Run {
                text: "Section 2".into(),
                format: Format::default(),
                picture: None,
            }],
        })));
        let mut ms = EditSession::from_document(ms_doc);
        // Exercise BOTH sections: first RTL section (differs from trailing doc.section.rtl = Some(false))
        // AND second trailing LTR section!
        let rtl_tbl_idx = ms.insert_table(0, 1, 2).unwrap();
        if let Block::Table(ref rows) = ms.document().blocks[rtl_tbl_idx] {
            assert!(
                rows[0][0].mirrored,
                "table inserted in RTL section 1 must be mirrored even when doc.section.rtl is false"
            );
            assert_eq!(rows[0][0].paragraphs[0].format.bidi, Some(true));
        } else {
            panic!("expected Table at {rtl_tbl_idx}");
        }
        let rtl_pb_idx = ms.insert_page_break(rtl_tbl_idx).unwrap();
        if let Block::Paragraph(ref p) = ms.document().blocks[rtl_pb_idx] {
            assert_eq!(
                p.format.bidi,
                Some(true),
                "page break inserted in RTL section 1 must inherit section 1 RTL direction"
            );
        } else {
            panic!("expected Paragraph at {rtl_pb_idx}");
        }
        // Now insert into trailing LTR section 2 (currently at the last block index).
        let sec2_idx = ms.document().blocks.len() - 1;
        let tbl_idx = ms.insert_table(sec2_idx, 1, 2).unwrap();
        if let Block::Table(ref rows) = ms.document().blocks[tbl_idx] {
            assert!(
                !rows[0][0].mirrored,
                "table inserted in LTR section 2 must not inherit RTL from section 1"
            );
            assert_eq!(rows[0][0].paragraphs[0].format.bidi, Some(false));
        } else {
            panic!("expected Table at {tbl_idx}");
        }
        let pb_para_idx = ms.insert_page_break(tbl_idx).unwrap();
        if let Block::Paragraph(ref p) = ms.document().blocks[pb_para_idx] {
            assert_eq!(
                p.format.bidi,
                Some(false),
                "page break inserted in LTR section 2 must inherit section 2 LTR direction"
            );
        } else {
            panic!("expected Paragraph at {pb_para_idx}");
        }

        // 11. Document exceeding package.rs 72-byte `=` charge fails closed in write_docx (never truncates).
        let mut eq_s = EditSession::new_blank(false);
        let eq_chunk = "=".repeat(120_000);
        let mut eq_pos = DocPos::new(0, 0);
        for i in 0..22 {
            eq_pos = eq_s.insert_text(eq_pos, &eq_chunk, None, false).unwrap();
            if i < 21 {
                eq_pos = eq_s.split_paragraph(eq_pos).unwrap();
            }
        }
        assert!(
            write_docx(eq_s.document()).is_err(),
            "22x120k '=' exceeding 176 MiB reader attribute budget must fail closed"
        );
    }

    #[test]
    fn structural_revisions_rejected_and_comments_not_misreported_as_revisions() {
        let build_docx = |body_xml: &str, comments_xml: Option<&str>| -> Vec<u8> {
            let mut buf = Cursor::new(Vec::new());
            let mut z = ZipWriter::new(&mut buf);
            let opt = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            z.start_file("[Content_Types].xml", opt).unwrap();
            let comments_override = if comments_xml.is_some() {
                r#"<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>"#
            } else {
                ""
            };
            write!(
                z,
                r#"<?xml version="1.0"?><Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>{comments_override}</Types>"#
            )
            .unwrap();
            z.start_file("_rels/.rels", opt).unwrap();
            write!(
                z,
                r#"<?xml version="1.0"?><Relationships xmlns="{REL_NS}"><Relationship Id="rId1" Type="{OFFICE_DOC_REL_TYPE}" Target="word/document.xml"/></Relationships>"#
            )
            .unwrap();
            z.start_file("word/_rels/document.xml.rels", opt).unwrap();
            let comments_rel = if comments_xml.is_some() {
                r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/>"#
            } else {
                ""
            };
            write!(
                z,
                r#"<?xml version="1.0"?><Relationships xmlns="{REL_NS}">{comments_rel}</Relationships>"#
            )
            .unwrap();
            z.start_file("word/document.xml", opt).unwrap();
            write!(
                z,
                r#"<?xml version="1.0"?><w:document xmlns:w="{W_NS}"><w:body>{body_xml}</w:body></w:document>"#
            )
            .unwrap();
            if let Some(cxml) = comments_xml {
                z.start_file("word/comments.xml", opt).unwrap();
                write!(z, "{cxml}").unwrap();
            }
            z.finish().unwrap();
            buf.into_inner()
        };

        // 1. Structural revisions without changed text must set has_revisions and fail with REVISION_SAVE_ERROR.
        for (name, xml) in [
            (
                "tblGridChange",
                r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/><w:tblGridChange w:id="1"><w:tblGrid><w:gridCol w:w="1000"/></w:tblGrid></w:tblGridChange></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
            ),
            (
                "tblPrExChange",
                r#"<w:tbl><w:tr><w:tblPrEx><w:tblPrExChange w:id="1" w:author="A"><w:tblPrEx/></w:tblPrExChange></w:tblPrEx><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
            ),
            (
                "numberingChange",
                r#"<w:p><w:pPr><w:numPr><w:numberingChange w:id="1" w:author="A"/></w:numPr></w:pPr><w:r><w:t>Item</w:t></w:r></w:p>"#,
            ),
        ] {
            let bytes = build_docx(xml, None);
            let doc = crate::parse(&bytes).unwrap();
            assert!(doc.has_revisions, "{name} must set doc.has_revisions");
            assert_eq!(write_new(&doc), Err(REVISION_SAVE_ERROR), "{name}");
            // Saved into its own file, the change is still there.
            assert!(write_docx(&doc).unwrap() == bytes, "{name}");
        }

        // 2. Ordinary comments without tracked changes must NOT be reported as tracked revisions.
        let comment_bytes = build_docx(
            r#"<w:p><w:commentRangeStart w:id="0"/><w:r><w:t>Hello</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p>"#,
            Some(&format!(
                r#"<?xml version="1.0"?><w:comments xmlns:w="{W_NS}"><w:comment w:id="0" w:author="A"><w:p><w:r><w:t>Note</w:t></w:r></w:p></w:comment></w:comments>"#
            )),
        );
        let comment_doc = crate::parse(&comment_bytes).unwrap();
        assert!(!comment_doc.has_revisions);
        assert!(write_docx(&comment_doc).unwrap() == comment_bytes);
        let anew = write_new(&comment_doc).unwrap();
        // The Open XML SDK checks it in CI.
        if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
            std::fs::create_dir_all(&folder).unwrap();
            let path = std::path::Path::new(&folder).join("review-unit-comment.docx");
            std::fs::write(path, &anew).unwrap();
        }
        let reopened = crate::parse(&anew).unwrap();
        assert_eq!(reopened.comments.len(), 1);
        assert!(saved_part(&anew, "word/comments.xml").contains("Note"));

        // 3. Programmatic Document with Change::Comment on a body run and empty doc.comments
        //    must still be rejected by the comments guard rather than silently losing metadata.
        let mut standalone_comment = Document::default();
        standalone_comment
            .blocks
            .push(Block::Paragraph(Box::new(Paragraph {
                format: Format::default(),
                runs: vec![crate::Run {
                    text: "Annotated".into(),
                    format: Format {
                        change: Some(Change::Comment),
                        ..Default::default()
                    },
                    picture: None,
                }],
            })));
        let standalone_err = write_docx(&standalone_comment).unwrap_err();
        assert_ne!(standalone_err, REVISION_SAVE_ERROR);
        assert!(
            standalone_err.contains("comments"),
            "expected comments error for standalone Change::Comment, got: {standalone_err}"
        );
    }

    /// The package a document gets when it has no file of its own to go back to.
    fn write_new(doc: &Document) -> Result<Vec<u8>> {
        let mut doc = doc.clone();
        doc.origin = None;
        write_docx(&doc)
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR picture bullet";

    #[test]
    fn chapter_move_preserves_source_objects() {
        let body = r#"<w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>First</w:t></w:r></w:p>
 <w:p xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:hyperlink r:id="link"><w:r><w:t>Visit</w:t></w:r></w:hyperlink><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:pict xmlns:v="urn:schemas-microsoft-com:vml"><v:shape style="width:12pt;height:12pt"><v:imagedata r:id="photo"/></v:shape></w:pict></w:r></w:p>
 <w:p><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:r><w:t>Second</w:t></w:r></w:p>"#;
        let rels=br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="photo" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/photo.png"/><Relationship Id="link" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/" TargetMode="External"/></Relationships>"#;
        let notes = format!(
            r#"<w:footnotes xmlns:w="{W}"><w:footnote w:id="1"><w:p><w:r><w:t>Note</w:t></w:r></w:p></w:footnote></w:footnotes>"#
        );
        let bytes = package_docx(
            "",
            "",
            body,
            &[
                ("word/_rels/document.xml.rels", rels),
                ("word/media/photo.png", PNG),
                ("word/footnotes.xml", notes.as_bytes()),
            ],
        );
        let mut s = crate::edit::EditSession::open(&bytes).unwrap();
        assert_eq!(s.move_chapter(0, 2).unwrap(), 1);
        let saved = write_docx(s.document()).unwrap();
        let xml = saved_part(&saved, "word/document.xml");
        assert!(xml.find("Second").unwrap() < xml.find("First").unwrap());
        for marker in ["footnoteReference", "imagedata", "hyperlink"] {
            assert!(xml.find("First").unwrap() < xml.find(marker).unwrap());
        }
        assert_eq!(saved_bytes(&saved, "word/media/photo.png").unwrap(), PNG);
        assert_eq!(
            saved_bytes(&saved, "word/footnotes.xml").unwrap(),
            notes.as_bytes()
        );
        let reopened = crate::edit::EditSession::open(&saved).unwrap();
        assert_eq!(reopened.paragraph_text(0).unwrap(), "Second");
        assert!(s.undo());
        assert_eq!(s.paragraph_text(0).unwrap(), "First");
    }

    #[test]
    fn picture_bullets_keep_their_pictures_through_a_save() {
        let declared = format!(
            "xmlns:v=\"urn:schemas-microsoft-com:vml\" \
             xmlns:o=\"urn:schemas-microsoft-com:office:office\" xmlns:r=\"{R_NS}\""
        );
        let numbering = String::from(
            "<w:numPicBullet w:numPicBulletId=\"0\"><w:pict>\
             <v:shape id=\"_x0000_i1025\" type=\"#_x0000_t75\" style=\"width:9pt;height:9pt\" o:bullet=\"t\">\
             <v:imagedata r:id=\"rId1\" o:title=\"dot\"/></v:shape></w:pict></w:numPicBullet>\
             <w:numPicBullet w:numPicBulletId=\"1\"><w:pict>\
             <v:shape><v:imagedata r:id=\"rId9\"/></v:shape></w:pict></w:numPicBullet>\
             <w:abstractNum w:abstractNumId=\"1\">",
        ) + "<w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/>\
               <w:lvlText w:val=\"\u{F0B7}\"/><w:lvlPicBulletId w:val=\"0\"/><w:lvlJc w:val=\"left\"/>\
               <w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr>\
               <w:rPr><w:rFonts w:ascii=\"Symbol\" w:hAnsi=\"Symbol\" w:hint=\"default\"/></w:rPr></w:lvl>"
            + "<w:lvl w:ilvl=\"1\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/>\
               <w:lvlText w:val=\"\u{F0B7}\"/><w:lvlPicBulletId w:val=\"1\"/>\
               <w:rPr><w:rFonts w:ascii=\"Symbol\" w:hAnsi=\"Symbol\"/></w:rPr></w:lvl>"
            + "</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>";
        let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
            <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
            <Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image1.png\"/>\
            </Relationships>";
        let body = item("1", 0, "A") + &item("1", 1, "B");
        let docx = package_docx(
            &declared,
            &numbering,
            &body,
            &[
                ("word/_rels/numbering.xml.rels", rels.as_bytes()),
                ("word/media/image1.png", PNG),
            ],
        );
        let mut s = EditSession::open(&docx).unwrap();
        // The bullet whose picture is missing is left out; its level draws a plain bullet.
        let bullets = s.document().picture_bullets.clone();
        assert_eq!(bullets.len(), 1);
        assert_eq!(&*bullets[0].id, "0");
        assert_eq!(&*bullets[0].images[0].bytes, PNG);
        level(&mut s, 1, 0);
        assert_eq!(reads(&s), ["•  A", "•  B"]);

        let saved = write_new(s.document()).unwrap();
        assert_eq!(saved_bytes(&saved, "word/media/image1.png").unwrap(), PNG);
        let saved_rels = saved_part(&saved, "word/_rels/numbering.xml.rels");
        assert!(
            saved_rels.contains(
                "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"media/image1.png\"/>"
            ),
            "{saved_rels}"
        );
        let types = saved_part(&saved, "[Content_Types].xml");
        assert!(
            types.contains("<Default Extension=\"png\" ContentType=\"image/png\"/>"),
            "{types}"
        );
        let xml = saved_part(&saved, "word/numbering.xml");
        for kept in [
            "<v:imagedata r:id=\"rId1\" o:title=\"dot\"/>",
            "<w:numPicBullet w:numPicBulletId=\"0\">",
            "<w:lvlText w:val=\"\u{F0B7}\"/><w:lvlPicBulletId w:val=\"0\"/><w:lvlJc w:val=\"left\"/>",
        ] {
            assert!(xml.contains(kept), "{kept} in {xml}");
        }
        assert!(!xml.contains("w:numPicBulletId=\"1\""), "{xml}");
        assert!(!xml.contains("<w:lvlPicBulletId w:val=\"1\"/>"), "{xml}");
        // The numbering part comes first with its pictures, before its lists.
        assert!(xml.find("<w:numPicBullet").unwrap() < xml.find("<w:abstractNum").unwrap());

        // Opened again, it holds the same picture, and saves the same again.
        let reopened = crate::parse(&saved).unwrap();
        assert_eq!(reopened.picture_bullets, bullets);
        let again = write_new(&reopened).unwrap();
        assert_eq!(saved_part(&again, "word/numbering.xml"), xml);
        assert_eq!(saved_bytes(&again, "word/media/image1.png").unwrap(), PNG);
    }

    /// The tags of a saved level, each a known level property, once, in schema order.
    fn assert_schema_order(xml: &str) {
        const LEVEL: [&str; 12] = [
            "start",
            "numFmt",
            "lvlRestart",
            "pStyle",
            "isLgl",
            "suff",
            "lvlText",
            "lvlPicBulletId",
            "legacy",
            "lvlJc",
            "pPr",
            "rPr",
        ];
        let tree = roxmltree::Document::parse(xml).unwrap();
        for lvl in tree.descendants().filter(|n| n.has_tag_name((W_NS, "lvl"))) {
            let order: Vec<usize> = lvl
                .children()
                .filter(|c| c.is_element())
                .map(|c| {
                    LEVEL
                        .iter()
                        .position(|t| c.has_tag_name((W_NS, *t)))
                        .unwrap_or_else(|| panic!("{:?} in a level", c.tag_name()))
                })
                .collect();
            assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?} in {xml}");
            assert!(lvl
                .descendants()
                .skip(1)
                .all(|d| !d.has_tag_name((W_NS, "lvl"))));
            for d in lvl.descendants() {
                for banned in ["numPr", "pStyle", "rStyle", "sectPr", "lvlText"] {
                    if d.parent().is_some_and(|p| {
                        p.has_tag_name((W_NS, "pPr")) || p.has_tag_name((W_NS, "rPr"))
                    }) {
                        assert!(!d.has_tag_name((W_NS, banned)), "{banned} in {xml}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_hand_built_level_saves_only_known_level_properties_in_schema_order() {
        let numbering = String::from("<w:abstractNum w:abstractNumId=\"1\">")
            + &lvl(0, "decimal", "%1.", "")
            + "</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>";
        let mut doc = crate::parse(&numbered_docx(
            &numbering,
            &(item("1", 0, "A") + &item("1", 0, "B")),
        ))
        .unwrap();
        let style = doc.lists.get_mut("1").unwrap();
        style.head = "<w:nsid w:val=\"0A\"/><w:lvl w:ilvl=\"0\"/><w:abstractNumId w:val=\"9\"/>\
                      <w:nsid w:val=\"0B\"/>"
            .into();
        style.levels[0].before_text = "<w:start w:val=\"9\"/><w:numFmt w:val=\"upperRoman\"/>\
            <w:lvl w:ilvl=\"0\"><w:start w:val=\"7\"/></w:lvl><w:suff w:val=\"space\"/>\
            <w:pStyle w:val=\"Heading1\"/><w:lvlRestart w:val=\"0\"/><w:isLgl/>"
            .into();
        style.levels[0].after_text = "<w:rPr><w:rStyle w:val=\"X\"/><w:b/></w:rPr>\
            <w:pPr><w:numPr><w:numId w:val=\"5\"/></w:numPr><w:pStyle w:val=\"Y\"/>\
            <w:ind w:left=\"720\"/><w:keepNext/></w:pPr>\
            <w:lvlJc w:val=\"left\"/><w:lvlJc w:val=\"right\"/><w:lvlText w:val=\"%9\"/><w:foo/>\
            <x:suff xmlns:x=\"urn:other\" w:val=\"nothing\"/>"
            .into();
        // XML that does not parse keeps nothing.
        style.levels[1].after_text = "<w:pPr><w:ind w:left=\"1\"/>".into();
        let saved = write_new(&doc).unwrap();
        let xml = saved_part(&saved, "word/numbering.xml");
        assert_schema_order(&xml);
        assert!(
            xml.contains(
                "<w:abstractNum w:abstractNumId=\"3\"><w:nsid w:val=\"0A\"/><w:lvl w:ilvl=\"0\">\
                 <w:start w:val=\"1\"/><w:numFmt w:val=\"decimal\"/><w:pStyle w:val=\"Heading1\"/>\
                 <w:suff w:val=\"space\"/><w:lvlText w:val=\"%1.\"/><w:lvlJc w:val=\"left\"/>\
                 <w:pPr><w:keepNext/><w:ind w:left=\"720\"/></w:pPr><w:rPr><w:b/></w:rPr></w:lvl>"
            ),
            "{xml}"
        );
        assert!(!xml.contains("w:val=\"9\""), "{xml}");
        assert!(!xml.contains("urn:other"), "{xml}");
        let reopened = crate::parse(&saved).unwrap();
        assert_eq!(texts(&reopened), ["1.  A", "2.  B"]);
        assert_eq!(
            saved_part(&write_new(&reopened).unwrap(), "word/numbering.xml"),
            xml
        );
    }

    fn font_lvl(ilvl: usize, code: u32, font: &str) -> String {
        let code = char::from_u32(code).unwrap();
        format!(
            "<w:lvl w:ilvl=\"{ilvl}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/>\
             <w:lvlText w:val=\"{code}\"/>\
             <w:rPr><w:rFonts w:ascii=\"{font}\" w:hAnsi=\"{font}\"/></w:rPr></w:lvl>"
        )
    }

    #[test]
    fn wingdings_and_symbol_bullets_are_drawn_from_their_own_fonts_tables() {
        let mut numbering = String::from("<w:abstractNum w:abstractNumId=\"1\">");
        for (ilvl, code) in [0x6C, 0x6F, 0x75, 0xA1, 0xE8, 0xF0, 0xFE, 0xFD]
            .into_iter()
            .enumerate()
        {
            numbering += &font_lvl(ilvl, 0xF000 + code, "Wingdings");
        }
        numbering += &font_lvl(8, 0xF0A8, "Symbol");
        numbering += "</w:abstractNum><w:abstractNum w:abstractNumId=\"2\">";
        for (ilvl, (code, font)) in [
            (0x50, "Wingdings 2"),
            (0x4F, "Wingdings 2"),
            (0x52, "Wingdings 2"),
            (0x54, "Wingdings 2"),
            (0xA3, "Wingdings 2"),
            (0x70, "Wingdings 3"),
            (0x71, "Wingdings 3"),
            (0x74, "Wingdings 3"),
            (0x75, "Wingdings 3"),
        ]
        .into_iter()
        .enumerate()
        {
            numbering += &font_lvl(ilvl, 0xF000 + code, font);
        }
        numbering += "</w:abstractNum>\
            <w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>\
            <w:num w:numId=\"2\"><w:abstractNumId w:val=\"2\"/></w:num>";
        let body: String = (0..9).map(|l| item("1", l, "A")).collect::<String>()
            + &(0..9).map(|l| item("2", l, "B")).collect::<String>();
        let s = open(&numbering, &body);
        let drawn: Vec<String> = reads(&s)
            .iter()
            .map(|t| t.trim_end_matches(['A', 'B']).trim_end().to_string())
            .collect();
        assert_eq!(
            drawn,
            [
                "●", "□", "◆", "○", "➔", "⇨", "☑", "☒", "♦", "✔", "✘", "☑", "☒", "☐", "▲", "▼",
                "◀", "▶"
            ]
        );
    }

    #[test]
    fn a_level_override_falls_back_to_the_abstract_level_one_property_at_a_time() {
        let numbering = String::from("<w:abstractNum w:abstractNumId=\"1\">")
            + "<w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"bullet\"/>\
               <w:lvlText w:val=\"\u{F0A7}\"/><w:lvlJc w:val=\"left\"/>\
               <w:pPr><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr>\
               <w:rPr><w:rFonts w:ascii=\"Wingdings\" w:hAnsi=\"Wingdings\"/><w:sz w:val=\"20\"/></w:rPr></w:lvl>"
            + "</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/>\
               <w:lvlOverride w:ilvl=\"0\"><w:lvl w:ilvl=\"0\"><w:lvlText w:val=\"\u{F0FC}\"/>\
               <w:pPr><w:spacing w:after=\"0\"/></w:pPr><w:rPr><w:b/></w:rPr></w:lvl></w:lvlOverride></w:num>";
        let s = open(&numbering, &(item("1", 0, "A") + &item("1", 0, "B")));
        // The override's own label, in the abstract level's font and format.
        assert_eq!(reads(&s), ["✓  A", "✓  B"]);
        let xml = saved_numbering(&s);
        assert_schema_order(&xml);
        assert!(
            xml.contains(
                "<w:numFmt w:val=\"bullet\"/><w:lvlText w:val=\"\u{F0FC}\"/><w:lvlJc w:val=\"left\"/>\
                 <w:pPr><w:spacing w:after=\"0\"/><w:ind w:left=\"720\" w:hanging=\"360\"/></w:pPr>\
                 <w:rPr><w:rFonts w:ascii=\"Wingdings\" w:hAnsi=\"Wingdings\"/><w:b/><w:sz w:val=\"20\"/></w:rPr>"
            ),
            "{xml}"
        );
    }

    #[test]
    fn heading_numbering_keeps_its_list_properties_and_paragraph_styles() {
        let numbering = String::from(
            "<w:abstractNum w:abstractNumId=\"7\"><w:nsid w:val=\"1A2B3C4D\"/>\
             <w:multiLevelType w:val=\"multilevel\"/><w:tmpl w:val=\"0409001F\"/>\
             <w:name w:val=\"Headings\"/><w:styleLink w:val=\"HeadingList\"/>",
        ) + &lvl(0, "decimal", "%1.", "<w:pStyle w:val=\"Heading1\"/>")
            + &lvl(1, "decimal", "%1.%2.", "<w:pStyle w:val=\"Heading2\"/>")
            + "</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"7\"/></w:num>\
               <w:num w:numId=\"2\"><w:abstractNumId w:val=\"7\"/>\
               <w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"5\"/></w:lvlOverride></w:num>";
        let body = item("1", 0, "A") + &item("1", 1, "B") + &item("2", 0, "C");
        let s = open(&numbering, &body);
        assert_eq!(reads(&s), ["1.  A", "1.1.  B", "5.  C"]);
        let xml = saved_numbering(&s);
        assert_schema_order(&xml);
        assert!(
            xml.contains(
                "<w:nsid w:val=\"1A2B3C4D\"/><w:multiLevelType w:val=\"multilevel\"/>\
                 <w:tmpl w:val=\"0409001F\"/><w:name w:val=\"Headings\"/>\
                 <w:styleLink w:val=\"HeadingList\"/><w:lvl w:ilvl=\"0\">"
            ),
            "{xml}"
        );
        assert!(
            xml.contains("<w:numFmt w:val=\"decimal\"/><w:pStyle w:val=\"Heading1\"/><w:lvlText w:val=\"%1.\"/>"),
            "{xml}"
        );
        assert!(xml.contains("<w:pStyle w:val=\"Heading2\"/>"), "{xml}");
        // The copy for the list that starts again names neither the list id
        // nor the style a second time.
        assert_eq!(xml.matches("<w:nsid ").count(), 1, "{xml}");
        assert_eq!(xml.matches("<w:styleLink ").count(), 1, "{xml}");
        assert_eq!(xml.matches("<w:multiLevelType ").count(), 2, "{xml}");
        let reopened = crate::parse(&write_new(s.document()).unwrap()).unwrap();
        assert_eq!(
            saved_part(&write_new(&reopened).unwrap(), "word/numbering.xml"),
            xml
        );
    }

    #[test]
    fn an_o_numbered_in_letters_is_saved_as_a_number_not_a_bullet() {
        let numbering = String::from("<w:abstractNum w:abstractNumId=\"1\">")
            + "<w:lvl w:ilvl=\"0\"><w:start w:val=\"15\"/><w:numFmt w:val=\"lowerLetter\"/>\
               <w:lvlText w:val=\"%1.\"/></w:lvl>"
            + "<w:lvl w:ilvl=\"1\"><w:start w:val=\"15\"/><w:numFmt w:val=\"lowerLetter\"/>\
               <w:lvlText w:val=\"%2\"/></w:lvl>"
            + "</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>\
               <w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/>\
               <w:lvlOverride w:ilvl=\"1\"><w:startOverride w:val=\"15\"/></w:lvlOverride></w:num>";
        let body = item("1", 0, "A") + &item("2", 1, "B");
        let mut doc = crate::parse(&numbered_docx(&numbering, &body)).unwrap();
        assert_eq!(texts(&doc), ["o.  A", "o  B"]);
        // With its levels, an `o` alone in a letter list is a letter.
        let Block::Paragraph(second) = &doc.blocks[1] else {
            panic!()
        };
        assert_eq!(infer_list_abstract_kind(second, &doc.lists), 1);
        let reopened = crate::parse(&write_new(&doc).unwrap()).unwrap();
        assert_eq!(texts(&reopened), ["o.  A", "o  B"]);
        // Without them, `o.` reads as a letter, and the list saves numbered.
        doc.lists.clear();
        let saved = write_new(&doc).unwrap();
        let xml = saved_part(&saved, "word/numbering.xml");
        assert!(
            xml.contains("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>"),
            "{xml}"
        );
        assert_eq!(texts(&crate::parse(&saved).unwrap())[0], "1.  A");
    }

    #[test]
    fn lists_built_by_hand_keep_their_own_numbering() {
        let numbering = String::from("<w:abstractNum w:abstractNumId=\"1\">")
            + &lvl(0, "decimal", "%1.", "")
            + "</w:abstractNum><w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/></w:num>";
        let body = item("1", 0, "A") + &item("1", 0, "B") + &item("1", 0, "C") + &item("1", 0, "D");
        let mut doc = crate::parse(&numbered_docx(&numbering, &body)).unwrap();
        let mut levels: [crate::ListLevel; 9] = Default::default();
        for (i, level) in levels.iter_mut().enumerate() {
            level.start = 1;
            level.format = "decimal".into();
            level.text = format!("%{}.", i + 1).into();
        }
        let hand_built = crate::ListStyle {
            levels,
            ..Default::default()
        };
        doc.lists.clear();
        for (i, block) in doc.blocks.iter_mut().enumerate() {
            if let Block::Paragraph(p) = block {
                p.format.list = if i < 2 { "x" } else { "y" }.into();
            }
        }
        doc.lists.insert("x".into(), hand_built.clone());
        doc.lists.insert("y".into(), hand_built);
        let mut s = EditSession::from_document(doc);
        for depth in [1, 0] {
            s.apply_paragraph_format(
                0,
                3,
                &ParaFormatPatch {
                    level: Some(depth),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        assert_eq!(reads(&s), ["1.  A", "2.  B", "1.  C", "2.  D"]);
    }
}

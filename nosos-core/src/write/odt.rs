// SPDX-License-Identifier: MPL-2.0
//! OpenDocument Text serialization.
use super::*;
use crate::package::{self, Parts};
use crate::review::{Info, Kind};
use std::fmt::Write as _;
use std::sync::Arc;

/// The type of a document in the package and in its manifest.
pub(crate) const MIME: &str = "application/vnd.oasis.opendocument.text";
pub(crate) const MANIFEST: &str = "META-INF/manifest.xml";
pub(crate) const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;
const NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" office:version="1.3""#;
const DC: &str = "http://purl.org/dc/elements/1.1/";
const LOEXT: &str = "urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0";
const LIMIT: &str = "expanded size limit";
pub(super) const OBJECTS: &str = "an object cannot be saved into this file yet";
/// When a change was made that has no time. The schema wants one.
const NEVER: &str = "1970-01-01T00:00:00";

fn no_changes<T>() -> Result<T> {
    Err("tracked changes cannot be saved into this file yet")
}
fn no_notes<T>() -> Result<T> {
    Err("header, footer, note or comment changes cannot be saved into this file yet")
}
/// What a new file could not keep of `doc`, with the reason a save gives.
pub(super) fn issues(doc: &Document) -> Vec<(SaveIssue, &'static str)> {
    let mut out = vec![];
    let mut add = |issue, check: Result<()>| {
        if let Err(reason) = check {
            out.push((issue, reason))
        }
    };
    let changes = marks::check(doc).is_ok()
        && marks::parted(doc).is_ok_and(|parted| {
            let doc = parted.as_ref().unwrap_or(doc);
            let placed = objects::place(doc);
            let doc = placed.as_ref().unwrap_or(doc);
            mark_revisions_fit(doc) && deleted_runs_fit(doc)
        });
    if !changes {
        add(SaveIssue::TrackedChanges, no_changes())
    }
    if !marks::notes_fit(doc) {
        add(SaveIssue::CommentsAndNotes, no_notes())
    }
    let foreign = |r: &Run| r.format.equation.as_ref().is_some_and(|m| m.odf.is_none());
    if marks::paragraphs(doc, false).any(|p| p.runs.iter().any(foreign)) {
        add(SaveIssue::Equations, Err(OBJECTS))
    }
    if objects::kept(doc, false).is_none() {
        add(SaveIssue::UndrawnObjects, Err(OBJECTS))
    }
    out
}

/// Who did something, and when.
fn signed(author: &str, time: &str, missing: Option<&str>) -> String {
    let mut out = String::from("<dc:creator>");
    escape_xml_text(author, &mut out);
    out.push_str("</dc:creator>");
    if let Some(time) = marks::date(time).or_else(|| missing.map(Into::into)) {
        write!(out, "<dc:date>{time}</dc:date>").unwrap();
    }
    out
}
/// The name of a comment, for the numbers of a Word file too.
fn annotation_name(id: &str) -> String {
    if id.bytes().all(|b| b.is_ascii_digit() || b == b'#') {
        format!("NososComment{}", id.trim_start_matches('#'))
    } else {
        attr(id)
    }
}
/// Whether a paragraph can be written as one with that beside it.
fn joins(p: &Paragraph) -> bool {
    let f = &p.format;
    let figures = |r: &Run| matches!(r.format.reference, Some(crate::Reference::Figures(_)));
    (f.list.is_empty() || &*f.list == "0")
        && f.heading == 0
        && !f.contents
        && !p.runs.iter().any(figures)
        && marks::formatting(&Format::default(), f).is_none()
}

/// Whether the change of the end of a paragraph can be written, before the
/// paragraph `next`. `last` is for the last ones of the text or of a cell.
fn end_fits(p: &Paragraph, next: Option<&Paragraph>, last: bool) -> bool {
    match (&p.format.mark_revision, next) {
        (None, _) => true,
        (Some(info), Some(_)) if matches!(info.kind, Kind::Insertion | Kind::To) => true,
        // The two are one until the change is rejected.
        (Some(_), Some(next)) => joins(p) && joins(next),
        // The last end of the text, or of a cell, cannot go.
        (Some(_), None) => last,
    }
}
fn ends_fit<'a>(ps: impl IntoIterator<Item = &'a Paragraph>, last: bool) -> bool {
    let mut ps = ps.into_iter().peekable();
    while let Some(p) = ps.next() {
        if !end_fits(p, ps.peek().copied(), last) {
            return false;
        }
    }
    true
}
/// The same for the cells of a table, in the order of `Writer::table`.
fn cells_fit<'a>(rows: &'a [Vec<Cell>], mut rest: &'a [Paragraph]) -> bool {
    for c in rows.iter().flatten() {
        // What a covered cell holds is passed over, so that the cells after
        // it find their own text.
        let text = c.take_text(&mut rest);
        if c.continuation {
            continue;
        }
        let mut parts = c.content(text).peekable();
        while let Some((ps, grid)) = parts.next() {
            let fits = match grid {
                Some(inner) => cells_fit(inner, ps),
                None => ends_fit(ps, parts.peek().is_none()),
            };
            if !fits {
                return false;
            }
        }
    }
    true
}
/// Whether every change of the end of a paragraph can be written. The
/// paragraphs beside each other are those of `Writer::body`.
fn mark_revisions_fit(doc: &Document) -> bool {
    let mut start = 0;
    let ends = doc.sections.iter().map(|(end, _)| *end);
    for end in ends.chain([doc.blocks.len()]) {
        // The writer has an error of its own for a section that is not there.
        let blocks = doc.blocks.get(start..end).unwrap_or_default();
        let mut done = start;
        start = end;
        for chunk in blocks.chunk_by(beside) {
            done += chunk.len();
            let fits = match &chunk[0] {
                Block::Paragraph(_) => ends_fit(texts(chunk), done == doc.blocks.len()),
                Block::Table(rows) => cells_fit(rows, &[]),
                Block::Break => true,
            };
            if !fits {
                return false;
            }
        }
    }
    true
}
fn beside(a: &Block, b: &Block) -> bool {
    matches!((a, b), (Block::Paragraph(_), Block::Paragraph(_)))
}
fn texts(blocks: &[Block]) -> impl Iterator<Item = &Paragraph> {
    blocks.iter().filter_map(|b| match b {
        Block::Paragraph(p) => Some(&**p),
        _ => None,
    })
}
/// Whether the list of changes cannot have this run, which has more than words.
fn unsupported_deleted_run(r: &Run) -> bool {
    let f = &r.format;
    r.picture.is_some()
        || f.note.is_some()
        || f.comment_reference
        || f.equation.is_some()
        || f.reference.is_some()
        || f.field.is_some()
        || f.field_code.is_some()
        || f.ruby.is_some()
        || f.art.is_some()
        || objects::object(r).is_some()
}
/// Whether a paragraph of a note or a comment has no change of its own end or
/// look, for which there is no place there.
fn aside_para_fits(p: &Paragraph) -> bool {
    p.format.mark_revision.is_none() && marks::formatting(&Format::default(), &p.format).is_none()
}
/// Whether the list of changes can have all that is deleted in the text, and
/// all the changes in the notes and comments that are written with it.
fn deleted_runs_fit(doc: &Document) -> bool {
    let marks = marks::Marks::of(doc, false);
    let fits = |r: &Run| {
        let deleted = matches!(marks::change(&r.format), Some((Change::Deletion, _)));
        !deleted || marks::passed(&r.format, false) || !unsupported_deleted_run(r)
    };
    let mut notes = std::collections::HashSet::new();
    for p in marks::paragraphs(doc, false) {
        let mut cited: Option<&Format> = None;
        for r in &p.runs {
            // What `Writer::paragraph` passes over before it asks for changes.
            if marks::passed(&r.format, false)
                || marks.knows(&r.format)
                || cited.take().is_some_and(|note| marks.repeats(note, r))
            {
                continue;
            }
            if !fits(r) {
                return false;
            }
            if let Some(id) = r.format.note.as_deref() {
                cited = Some(&r.format);
                notes.insert(id);
            }
        }
    }
    let aside = doc.footnotes.iter().chain(&doc.endnotes);
    let cited = |p: &&Paragraph| {
        let id = p.format.note.as_deref();
        id.is_some_and(|id| notes.contains(id))
    };
    // The mark the reader put before the words of a note is not written.
    let own = |p: &Paragraph| {
        usize::from(p.format.numbered_note || (doc.directed_runs && marks.labelled(p)))
    };
    let mut aside = aside.filter(cited);
    if !aside.all(|p| aside_para_fits(p) && p.runs.iter().skip(own(p)).all(fits)) {
        return false;
    }
    let mut comments = marks.written().into_iter();
    comments.all(|id| {
        marks::words(doc, &id)
            .iter()
            .all(|p| aside_para_fits(p) && p.runs.iter().all(fits))
    })
}

fn attr(s: &str) -> String {
    let mut escaped = String::new();
    escape_xml_attr(s, &mut escaped);
    escaped
}

pub(crate) fn words(text: &str, out: &mut String) {
    let mut rest = text;
    while let Some(i) = rest.find([' ', '\t', '\n', '\r', '\u{b}', '\u{c}']) {
        escape_xml_text(&rest[..i], out);
        rest = &rest[i..];
        match rest.as_bytes()[0] {
            b' ' => {
                let count = rest.bytes().take(256).take_while(|b| *b == b' ').count();
                write!(out, r#"<text:s text:c="{count}"/>"#).unwrap();
                rest = &rest[count..];
                continue;
            }
            b'\t' => out.push_str("<text:tab/>"),
            _ => out.push_str("<text:line-break/>"),
        }
        rest = &rest[1..];
    }
    escape_xml_text(rest, out);
}

fn columns(s: &crate::Section) -> String {
    let count = s.columns.unwrap_or(1);
    let gap = s.column_gap.unwrap_or(36.);
    let mut xml = format!(r#"<style:columns fo:column-count="{count}" fo:column-gap="{gap}pt">"#);
    if s.column_separator {
        xml.push_str(r##"<style:column-sep style:style="solid" style:width="0.5pt" style:color="#000000"/>"##);
    }
    for &(width, end) in &s.column_sizes {
        let weight = ((width * 20.).round() as u32).max(1);
        write!(xml,r#"<style:column style:rel-width="{weight}*" fo:start-indent="0pt" fo:end-indent="{end}pt"/>"#).unwrap();
    }
    xml.push_str("</style:columns>");
    xml
}
fn mode(rtl: bool) -> &'static str {
    if rtl {
        "rl-tb"
    } else {
        "lr-tb"
    }
}

fn edge_xml(s: &mut String, side: &str, b: crate::Border) {
    let (style, scale) = match b.style {
        crate::BorderStyle::Dotted => ("dotted", 1.),
        crate::BorderStyle::Dashed => ("dashed", 1.),
        crate::BorderStyle::Double => ("double", 3.),
        crate::BorderStyle::Thick => ("solid", 2.),
        crate::BorderStyle::Single => ("solid", 1.),
    };
    write!(
        s,
        r##" fo:border{side}="{}pt {style} #{}" fo:padding{side}="{}pt""##,
        b.width * scale,
        hex_color(b.color),
        b.space
    )
    .unwrap()
}
pub(crate) fn text_properties(
    f: &Format,
    fonts: &mut std::collections::BTreeSet<Arc<str>>,
) -> String {
    let mut s = String::from("<style:text-properties");
    if let Some(b) = f.run_border {
        edge_xml(&mut s, "", b)
    }
    let font = if f.font.is_empty() {
        &f.western_font
    } else {
        &f.font
    };
    let cs = if f.cs_font.is_empty() {
        font
    } else {
        &f.cs_font
    };
    for (key, value) in [("style:font-name", font), ("style:font-name-complex", cs)] {
        if !value.is_empty() {
            fonts.insert(value.clone());
            write!(s, " {key}=\"{}\"", attr(value)).unwrap()
        }
    }
    for (key, value) in [
        ("fo:font-size", f.size),
        ("style:font-size-complex", f.cs_size.or(f.size)),
    ] {
        if let Some(size) = value {
            write!(s, " {key}=\"{size}pt\"").unwrap()
        }
    }
    // Keep an explicit normal weight. Without it a Latin-only bold span
    // inherits bold for Arabic too when the file is reopened.
    for (key, bold) in [
        ("fo:font-weight", f.bold),
        ("style:font-weight-complex", f.cs_bold.unwrap_or(f.bold)),
    ] {
        let weight = if bold { "bold" } else { "normal" };
        write!(s, r#" {key}="{weight}""#).unwrap();
    }
    for (key, on, value) in [
        ("fo:font-style", f.italic, "italic"),
        (
            "style:font-style-complex",
            f.cs_italic.unwrap_or(f.italic),
            "italic",
        ),
        ("text:display", f.hidden, "none"),
        (
            "style:text-line-through-style",
            f.strike || f.double_strike,
            "solid",
        ),
        ("style:text-line-through-type", f.double_strike, "double"),
        ("fo:text-transform", f.caps, "uppercase"),
        ("fo:font-variant", f.small_caps, "small-caps"),
        (
            "style:text-position",
            f.script == Script::Above,
            "super 58%",
        ),
        ("style:text-position", f.script == Script::Below, "sub 58%"),
    ] {
        if on {
            write!(s, " {key}=\"{value}\"").unwrap()
        }
    }
    let proof = f.proofing.as_deref();
    for (prefix, suffix, tag) in [
        ("fo", "", proof.and_then(|p| p.latin.as_deref())),
        (
            "style",
            "-complex",
            proof
                .and_then(|p| p.complex.as_deref())
                .or(f.language)
                .or(f.rtl.then_some("ar")),
        ),
        (
            "style",
            "-asian",
            proof.and_then(|p| p.east_asia.as_deref()),
        ),
    ] {
        if let Some(tag) = tag {
            let (language, country) = tag.split_once(['-', '_']).unwrap_or((tag, "none"));
            write!(
                s,
                r#" {prefix}:language{suffix}="{}" {prefix}:country{suffix}="{}""#,
                attr(language),
                attr(country)
            )
            .unwrap();
        }
    }
    if f.letter_spacing != 0. {
        write!(s, r#" fo:letter-spacing="{}pt""#, f.letter_spacing).unwrap();
    }
    if let Some(n) = f.text_scale {
        write!(s, r#" style:text-scale="{n}%""#).unwrap();
    }
    if let Some(k) = f.kern {
        write!(s,r#" style:letter-kerning="{}" xmlns:nosos="urn:nosos:typography" nosos:kern-half-points="{k}""#,k!=0).unwrap();
    }
    if f.underline {
        let kind = f.underline_kind.as_deref().unwrap_or("single");
        let style = match kind {
            "wave" | "wavyDouble" => "wave",
            "dash" => "dash",
            "dotted" => "dotted",
            "dashLong" => "long-dash",
            "dotDash" => "dot-dash",
            "dotDotDash" => "dot-dot-dash",
            _ => "solid",
        };
        write!(s, r#" style:text-underline-style="{style}""#).unwrap();
        s.push_str(match kind {
            "double" | "wavyDouble" => r#" style:text-underline-type="double""#,
            "words" => r#" style:text-underline-mode="skip-white-space""#,
            "thick" => r#" style:text-underline-width="bold""#,
            _ => "",
        });
        if let Some(c) = f.underline_color {
            write!(s, " style:text-underline-color=\"#{}\"", hex_color(c)).unwrap();
        }
    }
    for (key, color) in [
        ("color", f.color),
        ("background-color", f.highlight.or(f.shade)),
    ] {
        if let Some(c) = color {
            write!(s, " fo:{key}=\"#{}\"", hex_color(c)).unwrap()
        }
    }
    s.push_str("/>");
    s
}

// Model indents are logical start/end. ODT uses physical margins, including
// explicit zeroes that cancel a parent style's indent.
fn indent_keys(rtl: bool) -> [&'static str; 3] {
    if rtl {
        ["margin-right", "margin-left", "text-indent"]
    } else {
        ["margin-left", "margin-right", "text-indent"]
    }
}

pub(crate) fn paragraph_properties(f: &Format, rtl: bool) -> String {
    let rtl = f.bidi.unwrap_or(rtl);
    let [start, end, first] = indent_keys(rtl);
    let mut s = format!(
        r#"<style:paragraph-properties style:writing-mode="{}""#,
        mode(rtl)
    );
    if let Some(frame) = &f.frame {
        if let Some(c) = frame.fill {
            write!(s, r##" fo:background-color="#{}""##, hex_color(c)).unwrap()
        }
        for (side, line) in ["-top", "-right", "-bottom", "-left"]
            .into_iter()
            .zip(frame.borders)
        {
            if let Some(b) = line {
                edge_xml(&mut s, side, b)
            }
        }
    }
    let align = match &*f.align {
        "physical-left" => "left",
        "physical-right" => "right",
        "left" | "start" => "start",
        "right" | "end" => "end",
        "center" => "center",
        "both" | "justify" => "justify",
        _ => "",
    };
    if !align.is_empty() {
        write!(s, " fo:text-align=\"{align}\"").unwrap()
    }
    for (name, value) in [
        ("margin-top", f.spacing[0]),
        ("margin-bottom", f.spacing[1]),
        (start, Some(f.indent[0])),
        (end, Some(f.indent[1])),
        (first, Some(f.indent[2])),
    ] {
        if let Some(v) = value.filter(|x| *x != 0.) {
            write!(s, " fo:{name}=\"{v}pt\"").unwrap()
        }
    }
    for (key, on, value) in [
        ("keep-with-next", f.keep, "always"),
        ("keep-together", f.keep_lines, "always"),
        ("break-before", f.page_break, "page"),
        ("break-after", f.break_after, "page"),
    ] {
        if on {
            write!(s, " fo:{key}=\"{value}\"").unwrap()
        }
    }
    if let Some(stops) = &f.tab_stops {
        use nosos_text::{TabAlignment, TabLeader};
        s.push_str("><style:tab-stops>");
        for stop in &**stops {
            let kind = match stop.alignment {
                TabAlignment::Left => "left",
                TabAlignment::Right => "right",
                TabAlignment::Center => "center",
                TabAlignment::Decimal => r#"char" style:char="."#,
                TabAlignment::Bar => r#"left" xmlns:nosos="urn:nosos:tabs:1" nosos:bar="true"#,
            };
            let leader = match stop.leader {
                None => "",
                Some(TabLeader::Dot) => r#" style:leader-style="dotted" style:leader-text=".""#,
                Some(TabLeader::Hyphen) => r#" style:leader-style="dash" style:leader-text="-""#,
                Some(TabLeader::Solid) => r#" style:leader-style="solid""#,
            };
            write!(
                s,
                r#"<style:tab-stop style:position="{}pt" style:type="{kind}"{leader}/>"#,
                stop.position
            )
            .unwrap();
        }
        s.push_str("</style:tab-stops></style:paragraph-properties>");
    } else {
        s.push_str("/>");
    }
    s
}

/// The change that is on the text being written, which can be many runs.
#[derive(Default)]
struct Group<'a> {
    of: Option<(&'a Change, &'a Arc<Info>)>,
    /// The words that were deleted, or the name of what was added.
    text: String,
}
#[derive(Default)]
struct Writer {
    master: Option<(usize, Option<u32>)>,
    styles: String,
    fonts: std::collections::BTreeSet<Arc<str>>,
    names: std::collections::HashMap<(&'static str, String), String>,
    pictures: Parts,
    /// The undrawn objects written so far.
    objects: Vec<Arc<PreservedObject>>,
    /// Where the comments go, and the tracked changes the text refers to.
    marks: marks::Marks,
    regions: String,
    /// Marks of a change that crosses the end of the paragraph being written:
    /// one at its end, and one at the start of the next.
    ending: String,
    opening: String,
    /// Nothing comes after these paragraphs where they are.
    last: bool,
    indexes: usize,
    source_marks: std::collections::HashMap<u32, Vec<Arc<str>>>,
    sequences: std::collections::BTreeSet<String>,
    tables: usize,
    page: bool,
}

impl Writer {
    fn font_faces(&self) -> String {
        let mut faces = String::from("<office:font-face-decls>");
        for name in &self.fonts {
            let family = attr(name);
            write!(
                faces,
                r#"<style:font-face style:name="{family}" svg:font-family="{family}"/>"#
            )
            .unwrap();
        }
        faces.push_str("</office:font-face-decls>");
        faces
    }

    fn style(&mut self, family: &'static str, props: String) -> String {
        let key = (family, props);
        if let Some(name) = self.names.get(&key) {
            return name.clone();
        }
        let name = format!(
            "Nosos{}{}",
            if self.page { "Page" } else { "" },
            self.names.len() + 1
        );
        write!(
            self.styles,
            r#"<style:style style:name="{name}" style:family="{family}">{}</style:style>"#,
            key.1
        )
        .unwrap();
        self.names.insert(key, name.clone());
        name
    }

    fn image(&mut self, p: &Picture, out: &mut String) -> Result<()> {
        let mut contour_xml = String::new();
        let text_box = match p.art.as_deref() {
            Some(crate::artwork::Artwork::Shape(s)) if &*s.style.geometry == "textBox" => Some(s),
            _ => None,
        };
        let mut box_paint = String::new();
        if let Some(s) = text_box {
            let dir = if s.rtl { "rl-tb" } else { "lr-tb" };
            write!(box_paint, r#" style:writing-mode="{dir}""#).unwrap();
            if let Some([r, g, b]) = s.style.fill {
                write!(
                    box_paint,
                    r##" draw:fill="solid" draw:fill-color="#{r:02X}{g:02X}{b:02X}""##
                )
                .unwrap();
            }
            if let Some(line) = &s.style.stroke {
                let [r, g, b] = line.color;
                write!(box_paint,r##" draw:stroke="solid" svg:stroke-color="#{r:02X}{g:02X}{b:02X}" svg:stroke-width="{}pt""##,line.width).unwrap();
            }
        }
        let frame = if let Some(fl) = &p.floating {
            use crate::{AnchorRef, WrapMode, WrapSide};
            let wrap = match fl.wrap {
                WrapMode::None => "run-through",
                WrapMode::TopAndBottom => "none",
                _ => match fl.text {
                    WrapSide::Both => "parallel",
                    WrapSide::Left => "left",
                    WrapSide::Right => "right",
                    WrapSide::Largest => "dynamic",
                },
            };
            let layer = if fl.behind {
                "background"
            } else {
                "foreground"
            };
            let contour = matches!(fl.wrap, WrapMode::Tight | WrapMode::Through);
            let mode = if fl.wrap == WrapMode::Through {
                "full"
            } else {
                "outside"
            };
            let reference = |r| match r {
                AnchorRef::Page => "page",
                AnchorRef::Margin => "page-content",
                AnchorRef::Line | AnchorRef::Paragraph => "paragraph",
            };
            let (hr, vr) = (reference(fl.horizontal), reference(fl.vertical));
            let hp = attr(fl.align[0].as_deref().unwrap_or("from-left"));
            let vp = attr(fl.align[1].as_deref().unwrap_or("from-top"));
            let [t, r, b, l] = fl.distance;
            if contour && !fl.polygon.is_empty() {
                contour_xml.push_str(
                    r#"<draw:contour-polygon svg:viewBox="0 0 21600 21600" draw:points=""#,
                );
                for point in fl.polygon.iter() {
                    let [x, y] = point.map(|v| (v * 21600.).round() as i64);
                    write!(contour_xml, "{x},{y} ").unwrap();
                }
                contour_xml.push_str(r#""/>"#)
            }
            let mut paint = String::new();
            if let Some(shape) = &fl.shape {
                if let Some([r, g, b]) = shape.fill {
                    write!(
                        paint,
                        r##" draw:fill="solid" draw:fill-color="#{r:02x}{g:02x}{b:02x}""##
                    )
                    .unwrap();
                } else {
                    paint.push_str(r#" draw:fill="none""#)
                }
                if let Some(stroke) = &shape.stroke {
                    let [r, g, b] = stroke.color;
                    write!(paint,r##" draw:stroke="solid" svg:stroke-width="{}pt" svg:stroke-color="#{r:02x}{g:02x}{b:02x}""##,stroke.width).unwrap();
                } else {
                    paint.push_str(r#" draw:stroke="none""#)
                }
            }
            let style=self.style("graphic",format!(r#"<style:graphic-properties{paint}{box_paint} style:wrap="{wrap}" style:run-through="{layer}" style:wrap-contour="{contour}" style:wrap-contour-mode="{mode}" style:horizontal-rel="{hr}" style:vertical-rel="{vr}" style:horizontal-pos="{hp}" style:vertical-pos="{vp}" fo:margin-top="{t}pt" fo:margin-bottom="{b}pt" fo:margin-left="{l}pt" fo:margin-right="{r}pt"/>"#));
            let [x, y] = p.anchor.unwrap_or_default();
            let anchor = attr(fl.odt_anchor.as_deref().unwrap_or("paragraph"));
            format!(
                r#"draw:style-name="{style}" text:anchor-type="{anchor}" draw:z-index="{}" svg:x="{x}pt" svg:y="{y}pt""#,
                fl.z
            )
        } else if text_box.is_some() {
            let style = self.style("graphic", format!("<style:graphic-properties{box_paint}/>"));
            format!(r#"draw:style-name="{style}" text:anchor-type="as-char""#)
        } else {
            r#"text:anchor-type="as-char""#.to_owned()
        };
        if let Some(s) = text_box {
            write!(
                out,
                r#"<draw:frame {frame} svg:width="{}pt" svg:height="{}pt"><draw:text-box>"#,
                p.width, p.height
            )
            .unwrap();
            for para in s.text.split('\n') {
                out.push_str("<text:p>");
                words(para, out);
                out.push_str("</text:p>");
            }
            write!(
                out,
                "</draw:text-box>{contour_xml}<svg:desc>{}</svg:desc></draw:frame>",
                attr(&p.alt)
            )
            .unwrap();
            return Ok(());
        }
        if let Some(shape) = p.floating.as_ref().and_then(|f| f.shape.as_ref()) {
            let tag = match shape.geometry.as_ref() {
                "rect" => "rect",
                "ellipse" => "ellipse",
                _ => return Err("an object cannot be saved into this file yet"),
            };
            write!(out,r#"<draw:{tag} {frame} svg:width="{}pt" svg:height="{}pt"><svg:desc>{}</svg:desc></draw:{tag}>"#,p.width,p.height,attr(&p.alt)).unwrap();
            return Ok(());
        }
        let data = p
            .data
            .as_ref()
            .ok_or("linked picture cannot be saved into this file yet")?;
        let ext = crate::drawing::kind(data).map_or("bin", |k| k.0);
        let path = if self.pictures.get(&*p.source) == Some(data) {
            p.source.to_string()
        } else {
            let mut index = self.pictures.len() + 1;
            let path = loop {
                let name = format!("Pictures/Nosos{index}.{ext}");
                if !self.pictures.contains_key(&name) {
                    break name;
                }
                index += 1;
            };
            self.pictures.insert(path.clone(), data.clone());
            path
        };
        write!(out,r#"<draw:frame {frame} svg:width="{}pt" svg:height="{}pt"><draw:image xlink:href="{}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/>{contour_xml}<svg:desc>{}</svg:desc></draw:frame>"#,p.width,p.height,attr(&path),attr(&p.alt)).unwrap();
        Ok(())
    }

    /// Note a tracked change, and give the name its marks have.
    fn region(&mut self, kind: &str, info: &Info, more: &str, payload: &str) -> String {
        let id = format!("nososct{}", self.marks.next_change());
        let who = signed(&info.author, &info.date, Some(NEVER));
        write!(
            self.regions,
            r#"<text:changed-region xml:id="{id}" text:id="{id}"{more}><text:{kind}><office:change-info>{who}</office:change-info>{payload}</text:{kind}></text:changed-region>"#
        )
        .unwrap();
        id
    }
    /// Write a comment, and the answers that go where it does.
    fn annotation(&mut self, doc: &Document, id: &Arc<str>, out: &mut String) -> Result<()> {
        let none = Default::default();
        for id in self.marks.thread(id) {
            let info = doc.comment_info.get(&id).unwrap_or(&none);
            write!(
                out,
                r#"<office:annotation xmlns:dc="{DC}" xmlns:loext="{LOEXT}" office:name="{}""#,
                annotation_name(&id)
            )
            .unwrap();
            if let Some(parent) = info.parent.as_ref().filter(|p| self.marks.has(p)) {
                write!(out, r#" loext:parent-name="{}""#, annotation_name(parent)).unwrap();
            }
            if info.resolved {
                out.push_str(r#" loext:resolved="true""#);
            }
            write!(out, ">{}", signed(&info.author, &info.date, None)).unwrap();
            for p in marks::words(doc, &id) {
                self.paragraph(doc, &p, out, false)?;
            }
            out.push_str("</office:annotation>");
        }
        Ok(())
    }
    /// Text that was deleted, for the list of changes.
    fn deleted(&mut self, r: &Run) -> Result<String> {
        let f = &r.format;
        if unsupported_deleted_run(r) {
            return no_changes();
        }
        let props = text_properties(f, &mut self.fonts);
        let mut out = format!(
            r#"<text:span text:style-name="{}">"#,
            self.style("text", props)
        );
        words(&r.text, &mut out);
        out.push_str("</text:span>");
        Ok(out)
    }
    /// End the change that the text before this has.
    fn end_change(&mut self, group: &mut Group<'_>, out: &mut String) {
        let Some((kind, info)) = group.of.take() else {
            return;
        };
        if *kind == Change::Deletion {
            // Only the list of changes has the text.
            let payload = format!("<text:p>{}</text:p>", std::mem::take(&mut group.text));
            let id = self.region("deletion", info, "", &payload);
            write!(out, r#"<text:change text:change-id="{id}"/>"#).unwrap()
        } else {
            let id = std::mem::take(&mut group.text);
            write!(out, r#"<text:change-end text:change-id="{id}"/>"#).unwrap()
        }
    }

    fn paragraph(
        &mut self,
        doc: &Document,
        p: &Paragraph,
        out: &mut String,
        body: bool,
    ) -> Result<()> {
        if !body && !self.page && !aside_para_fits(p) {
            return no_changes();
        }
        let f = &p.format;
        let index = p.runs.iter().find_map(|r| match &r.format.reference {
            Some(crate::Reference::Figures(label)) => Some(label),
            _ => None,
        });
        if f.contents {
            self.indexes += 1;
            write!(out,r#"<text:table-of-content text:name="NososContents{}"><text:table-of-content-source text:outline-level="3" text:use-outline-level="true">"#,self.indexes).unwrap();
            for level in 1..=3 {
                write!(out,r#"<text:table-of-content-entry-template text:outline-level="{level}" text:style-name="Standard"><text:index-entry-link-start/><text:index-entry-text/><text:index-entry-tab-stop style:type="right" style:leader-char="."/><text:index-entry-page-number/><text:index-entry-link-end/></text:table-of-content-entry-template>"#).unwrap();
            }
            out.push_str("</text:table-of-content-source><text:index-body>");
        }
        if let Some(label) = index {
            self.indexes += 1;
            write!(out,r#"<text:illustration-index text:name="NososFigures_{}"><text:illustration-index-source text:caption-sequence-name="{}" text:use-caption="true"><text:illustration-index-entry-template text:style-name="Standard"><text:index-entry-text/></text:illustration-index-entry-template></text:illustration-index-source><text:index-body>"#,self.indexes,attr(label)).unwrap();
        }
        let props = paragraph_properties(f, doc.section.rtl == Some(true));
        let name = if let Some((index, start)) = self.master.take().filter(|_| body) {
            let name = format!("NososStart{index}");
            let props = if let Some(n) = start {
                props.replacen(
                    "<style:paragraph-properties",
                    &format!(r#"<style:paragraph-properties style:page-number="{n}""#),
                    1,
                )
            } else {
                props
            };
            write!(self.styles,r#"<style:style style:name="{name}" style:family="paragraph" style:master-page-name="NososMaster{index}">{props}</style:style>"#).unwrap();
            name
        } else {
            self.style("paragraph", props)
        };
        let tag = if f.heading > 0 { "h" } else { "p" };
        write!(out, "<text:{tag} text:style-name=\"{name}\"").unwrap();
        if f.heading > 0 {
            write!(out, " text:outline-level=\"{}\"", f.heading.min(10)).unwrap()
        }
        out.push('>');
        // Headers have changes of their own, which are not written.
        let review = !self.page;
        out.push_str(&std::mem::take(&mut self.opening));
        // A note in this paragraph has ends of its own.
        let ending = std::mem::take(&mut self.ending);
        let mut close = String::new();
        if let Some(info) = marks::formatting(&Format::default(), f).filter(|_| review && body) {
            let old = f.original_style.as_deref().unwrap_or(f);
            let props = paragraph_properties(old, doc.section.rtl == Some(true));
            let old = self.style("paragraph", props);
            let more = format!(r#" nr:scope="paragraph" nr:previous-style="{old}""#);
            let id = self.region("format-change", info, &more, "");
            write!(out, r#"<text:change-start text:change-id="{id}"/>"#).unwrap();
            close = format!(r#"<text:change-end text:change-id="{id}"/>"#);
        }
        let source_marks = if body {
            self.source_marks.remove(&f.source).unwrap_or_default()
        } else {
            vec![]
        };
        for bookmark in f
            .bookmarks
            .iter()
            .flat_map(|b| b.iter())
            .chain(&source_marks)
            .filter(|name| {
                !f.anchors
                    .iter()
                    .flat_map(|v| v.iter())
                    .any(|m| m.name == **name)
            })
        {
            write!(
                out,
                r#"<text:bookmark-start text:name="{}"/>"#,
                attr(bookmark)
            )
            .unwrap();
        }
        let mut marker = 0;
        let mut marks = f.anchors.iter().flat_map(|v| v.iter()).peekable();
        let mut emit = |out: &mut String, offset: usize| {
            while let Some(m) = marks.next_if(|m| m.offset <= offset) {
                let suffix = match m.start {
                    None => "",
                    Some(true) => "-start",
                    Some(false) => "-end",
                };
                write!(
                    out,
                    r#"<text:bookmark{suffix} text:name="{}"/>"#,
                    attr(&m.name)
                )
                .unwrap();
            }
        };
        let mut offset = 0;
        let mut split = Vec::new();
        if let Some(marks) = &f.anchors {
            let mut cuts = marks.iter().peekable();
            for r in &p.runs {
                let end = offset + r.text.len();
                let mut from = 0;
                while let Some(m) = cuts.next_if(|m| m.offset < end) {
                    let cut = m.offset.saturating_sub(offset);
                    if cut > from && r.text.is_char_boundary(cut) {
                        split.push(Run {
                            text: r.text[from..cut].into(),
                            ..r.clone()
                        });
                        from = cut
                    }
                }
                split.push(Run {
                    text: r.text[from..].into(),
                    ..r.clone()
                });
                offset = end;
            }
        }
        offset = 0;
        let runs = if split.is_empty() { &p.runs } else { &split };
        // What goes after the run before this one.
        let mut after = String::new();
        let mut group = Group::default();
        let mut cited: Option<&Format> = None;
        for (i, r) in runs.iter().enumerate() {
            let at = offset;
            offset += r.text.len();
            let rf = &r.format;
            if marks::passed(rf, false) {
                continue;
            }
            // The mark the reader put before the words of a note.
            if !body && i == 0 && (f.numbered_note || (doc.directed_runs && self.marks.labelled(p)))
            {
                continue;
            }
            let mut before = String::new();
            emit(&mut before, at);
            let mut next = String::new();
            if body && review {
                let edges = self.marks.edges(r);
                for id in edges.starts.iter().chain(&edges.point) {
                    self.annotation(doc, id, &mut before)?;
                }
                for id in &edges.ends {
                    write!(
                        next,
                        r#"<office:annotation-end office:name="{}"/>"#,
                        annotation_name(id)
                    )
                    .unwrap();
                }
            }
            let own = marks::change(rf).filter(|_| review);
            // Deleted text is in one place, which nothing can be in the middle of.
            let whole = after.is_empty() && before.is_empty();
            let deleted = group.of.is_some_and(|(kind, _)| *kind == Change::Deletion);
            if group.of != own || (deleted && !whole) {
                self.end_change(&mut group, out)
            }
            out.push_str(&std::mem::replace(&mut after, next));
            out.push_str(&before);
            if body && review && self.marks.knows(rf) {
                continue;
            }
            if cited.take().is_some_and(|note| self.marks.repeats(note, r)) {
                continue;
            }
            if let Some((kind, info)) = own {
                let new = group.of.is_none();
                group.of = own;
                if *kind == Change::Deletion {
                    let words = self.deleted(r)?;
                    group.text.push_str(&words);
                    continue;
                }
                if new {
                    group.text = self.region("insertion", info, "", "");
                    write!(
                        out,
                        r#"<text:change-start text:change-id="{}"/>"#,
                        group.text
                    )
                    .unwrap()
                }
            }
            if let Some(object) = objects::object(r) {
                let (frame, style) = objects::frame(object);
                out.push_str(frame);
                self.styles.push_str(style);
                self.objects.push(object.clone());
                continue;
            }
            if let Some(m) = &rf.equation {
                let source = m.odf.as_deref().ok_or(OBJECTS)?;
                out.push_str(source);
                continue;
            }
            if let Some(pic) = &r.picture {
                self.image(pic, out)?;
                continue;
            }
            if body {
                if let Some(id) = rf.note.as_deref() {
                    cited = Some(rf);
                    let (class, notes, number) = match id.strip_prefix("end:") {
                        Some(n) => ("endnote", &doc.endnotes, n),
                        None => ("footnote", &doc.footnotes, id),
                    };
                    marker += 1;
                    let mut note_id = f
                        .bookmarks
                        .iter()
                        .flat_map(|b| b.iter())
                        .chain(&source_marks)
                        .find(|name| crate::edit::note_index(name) == Some(marker))
                        .map(|name| format!(r#" text:id="{}""#, attr(name)))
                        .unwrap_or_default();
                    let number = if rf.numbered_note {
                        if note_id.is_empty() {
                            note_id = format!(r#" text:id="NososFootnote{}""#, attr(id));
                        }
                        r.text.as_str()
                    } else {
                        number
                    };
                    let own = self.marks.own_mark(id).filter(|_| !rf.numbered_note);
                    let own = own.map(|(mark, label)| (mark.clone(), label));
                    let number = attr(own.as_ref().map_or(number, |(mark, _)| mark.as_ref()));
                    let label = match own {
                        Some((_, true)) => format!(r#" text:label="{number}""#),
                        _ => String::new(),
                    };
                    write!(out,r#"<text:note text:note-class="{class}"{note_id}><text:note-citation{label}>{number}</text:note-citation><text:note-body>"#).unwrap();
                    for (i, note) in notes
                        .iter()
                        .filter(|n| n.format.note.as_deref() == Some(id))
                        .enumerate()
                    {
                        // A Word file has such a mark in the words too.
                        let own = own.as_ref().filter(|_| i == 0 && doc.directed_runs);
                        let words = own.map(|(mark, _)| marks::unmarked(note, mark));
                        self.paragraph(doc, words.as_ref().unwrap_or(note), out, false)?;
                    }
                    out.push_str("</text:note-body></text:note>");
                    continue;
                }
            }
            let link = rf.link.as_deref().filter(|s| is_safe_link(s));
            if let Some(url) = link {
                write!(
                    out,
                    r#"<text:a xlink:type="simple" xlink:href="{}">"#,
                    attr(url)
                )
                .unwrap()
            }
            // The look it had is around the change, and the new one inside.
            let mut restore = String::new();
            if let Some(info) = marks::formatting(f, rf).filter(|_| review) {
                let old = rf.original_style.as_deref().unwrap_or(rf);
                let props = text_properties(old, &mut self.fonts);
                let old = self.style("text", props);
                let more = r#" nr:scope="text" nr:previous-style="""#;
                let id = self.region("format-change", info, more, "");
                write!(
                    out,
                    r#"<text:span text:style-name="{old}"><text:change-start text:change-id="{id}"/>"#
                )
                .unwrap();
                restore = format!(r#"<text:change-end text:change-id="{id}"/></text:span>"#);
            }
            let props = text_properties(rf, &mut self.fonts);
            let name = self.style("text", props);
            write!(out, "<text:span text:style-name=\"{name}\">").unwrap();
            let field = rf.field.map(|k| match k {
                crate::PageField::Page => "page-number",
                crate::PageField::NumPages | crate::PageField::SectionPages => "page-count",
            });
            let code = rf
                .field_code
                .as_deref()
                .filter(|_| field.is_none() && rf.reference.is_none());
            let field = field.or_else(|| {
                code.map(|c| {
                    match c
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .to_ascii_uppercase()
                        .as_str()
                    {
                        "DATE" => "date",
                        "TIME" => "time",
                        "FILENAME" => "file-name",
                        "AUTHOR" => "author-name",
                        "TITLE" => "title",
                        "DOCPROPERTY" => "user-defined",
                        _ => "span",
                    }
                })
            });
            if let Some(tag) = field {
                write!(out, "<text:{tag}").unwrap();
                if rf.field == Some(crate::PageField::SectionPages) {
                    out.push_str(r#" xmlns:nosos="urn:nosos:fields:1" nosos:section-count="true""#)
                }
                if let Some(code) = code {
                    write!(
                        out,
                        r#" xmlns:nosos="urn:nosos:fields:1" nosos:instruction="{}""#,
                        attr(code)
                    )
                    .unwrap();
                    if tag == "user-defined" {
                        let name = code
                            .split_once(char::is_whitespace)
                            .map_or("", |(_, s)| s.trim().trim_matches('"'));
                        write!(out, r#" text:name="{}""#, attr(name)).unwrap();
                    }
                }
                out.push('>');
            }
            match &rf.reference {
                Some(crate::Reference::Sequence(label)) => {
                    let label = attr(label);
                    self.sequences.insert(label.clone());
                    write!(out,r#"<text:sequence text:name="{label}" text:formula="ooow:{label}+1" style:num-format="1">"#).unwrap();
                    escape_xml_text(&r.text, out);
                    out.push_str("</text:sequence>");
                }
                Some(crate::Reference::Note(name)) if name.starts_with("_NososNote") => {
                    write!(
                        out,
                        r#"<text:note-ref text:ref-name="{}" text:reference-format="text">"#,
                        attr(name)
                    )
                    .unwrap();
                    escape_xml_text(&r.text, out);
                    out.push_str("</text:note-ref>");
                }
                Some(crate::Reference::Target(name) | crate::Reference::Note(name)) => {
                    write!(
                        out,
                        r#"<text:bookmark-ref text:ref-name="{}" text:reference-format="text">"#,
                        attr(name)
                    )
                    .unwrap();
                    escape_xml_text(&r.text, out);
                    out.push_str("</text:bookmark-ref>");
                }
                Some(crate::Reference::Figures(_)) => escape_xml_text(&r.text, out),
                None => words(&r.text, out),
            }
            if let Some(tag) = field {
                write!(out, "</text:{tag}>").unwrap()
            }
            out.push_str("</text:span>");
            out.push_str(&restore);
            if link.is_some() {
                out.push_str("</text:a>")
            }
            if out.len() + self.styles.len() > MAX_XML_ENTRY_BYTES {
                return Err(LIMIT);
            }
        }
        self.end_change(&mut group, out);
        out.push_str(&after);
        emit(out, usize::MAX);
        for bookmark in f
            .bookmarks
            .iter()
            .flat_map(|b| b.iter())
            .chain(&source_marks)
            .filter(|name| {
                !f.anchors
                    .iter()
                    .flat_map(|v| v.iter())
                    .any(|m| m.name == **name)
            })
        {
            write!(
                out,
                r#"<text:bookmark-end text:name="{}"/>"#,
                attr(bookmark)
            )
            .unwrap();
        }
        out.push_str(&close);
        out.push_str(&ending);
        write!(out, "</text:{tag}>").unwrap();
        if f.contents {
            out.push_str("</text:index-body></text:table-of-content>");
        }
        if index.is_some() {
            out.push_str("</text:index-body></text:illustration-index>");
        }
        Ok(())
    }

    fn paragraphs<'a>(
        &mut self,
        doc: &Document,
        ps: impl IntoIterator<Item = &'a Paragraph>,
        out: &mut String,
    ) -> Result<()> {
        let mut current = None;
        let mut depth = 0;
        let mut joined: Option<Arc<Info>> = None;
        let mut ps = ps.into_iter().peekable();
        while let Some(p) = ps.next() {
            let f = &p.format;
            let listed = !f.list.is_empty() && &*f.list != "0";
            let level = if listed { f.level.min(8) + 1 } else { 0 };
            let number = p
                .runs
                .first()
                .filter(|r| r.format.generated_marker)
                .and_then(|r| r.text.trim().trim_end_matches('.').parse::<usize>().ok());
            let kind = if number.is_some()
                || doc
                    .lists
                    .get(&f.list)
                    .is_some_and(|l| &*l.levels[f.level.min(8)].format != "bullet")
            {
                "NososNumber"
            } else {
                "NososBullet"
            };
            let key = (&f.list, kind);
            while depth > level || (depth > 0 && current != Some(key)) {
                out.push_str("</text:list-item></text:list>");
                depth -= 1;
            }
            if level != 0 && level == depth {
                out.push_str("</text:list-item><text:list-item>")
            }
            while depth < level {
                write!(
                    out,
                    r#"<text:list text:style-name="{kind}"><text:list-item"#
                )
                .unwrap();
                if let Some(n) = number.filter(|n| *n > 1 && depth + 1 == level) {
                    write!(out, " text:start-value=\"{n}\"").unwrap()
                }
                out.push('>');
                depth += 1;
            }
            current = Some(key);
            let next = ps.peek().copied();
            let ends = f.mark_revision.clone().filter(|_| !self.page);
            if ends.is_some() && !end_fits(p, next, self.last) {
                return no_changes();
            }
            let mut following = String::new();
            let mut join = None;
            match (ends, next) {
                (Some(info), Some(_)) if matches!(info.kind, Kind::Insertion | Kind::To) => {
                    let more = r#" nr:paragraph-break="true""#;
                    let id = self.region("insertion", &info, more, "");
                    self.ending = format!(r#"<text:change-start text:change-id="{id}"/>"#);
                    following = format!(r#"<text:change-end text:change-id="{id}"/>"#);
                }
                (Some(info), Some(_)) => join = Some(info),
                _ => {}
            }
            let start = out.len();
            self.paragraph(doc, p, out, true)?;
            self.opening = following;
            if let Some(info) = joined.take() {
                let own = out.split_off(start);
                let Some((head, rest)) = own.split_once('>') else {
                    return no_changes();
                };
                let style = head.split('"').nth(1).unwrap_or_default();
                let payload = format!(r#"<text:p/><text:p text:style-name="{style}"/>"#);
                let more = r#" nr:paragraph-break="true""#;
                let id = self.region("deletion", &info, more, &payload);
                out.truncate(out.len() - "</text:p>".len());
                write!(out, r#"<text:change text:change-id="{id}"/>{rest}"#).unwrap();
            }
            joined = join;
        }
        for _ in 0..depth {
            out.push_str("</text:list-item></text:list>")
        }
        Ok(())
    }

    fn table<'a>(
        &mut self,
        doc: &Document,
        rows: &'a [Vec<Cell>],
        mut rest: &'a [Paragraph],
        out: &mut String,
    ) -> Result<()> {
        self.tables += 1;
        let first = rows.iter().flatten().next();
        let mirrored = first.is_some_and(|c| c.mirrored);
        let width = match first.map(|c| (c.table_width, c.table_fraction)) {
            Some((Some(w), _)) => format!(r#" style:width="{}pt""#, w),
            Some((_, Some(w))) => format!(r#" style:rel-width="{}%""#, w * 100.),
            _ => String::new(),
        };
        let style = self.style(
            "table",
            format!(
                r#"<style:table-properties style:writing-mode="{}"{width}/>"#,
                mode(mirrored)
            ),
        );
        write!(
            out,
            r#"<table:table table:name="Table{}" table:style-name="{style}">"#,
            self.tables
        )
        .unwrap();
        let optimal = first
            .and_then(|c| c.origin.fixed_layout)
            .map(|fixed| format!(r#" style:use-optimal-column-width="{}""#, !fixed))
            .unwrap_or_default();
        for width in crate::table::widths(rows, |c| c.width).into_iter().take(64) {
            if width.is_some() || !optimal.is_empty() {
                let dimension = width
                    .map(|w| format!(r#" style:column-width="{w}pt""#))
                    .unwrap_or_default();
                let style = self.style(
                    "table-column",
                    format!(r#"<style:table-column-properties{dimension}{optimal}/>"#),
                );
                write!(out, r#"<table:table-column table:style-name="{style}"/>"#).unwrap()
            } else {
                out.push_str("<table:table-column/>")
            }
        }
        for row in rows {
            let mut attrs = String::new();
            if let Some(c) = row.first() {
                if c.origin.keep {
                    attrs += r#" fo:keep-together="always""#;
                }
                if let Some((v, exact)) = c.row_height {
                    attrs += &format!(
                        r#" style:{}row-height="{v}pt""#,
                        if exact { "" } else { "min-" }
                    );
                }
            }
            if attrs.is_empty() {
                out.push_str("<table:table-row>");
            } else {
                let style =
                    self.style("table-row", format!("<style:table-row-properties{attrs}/>"));
                write!(out, r#"<table:table-row table:style-name="{style}">"#).unwrap();
            }
            for c in row {
                let span = c.span.clamp(1, 64);
                let text = c.take_text(&mut rest);
                if !c.continuation {
                    let mut props = String::from("<style:table-cell-properties");
                    if let Some(m) = c.cell_margins {
                        for (side, v) in ["top", "right", "bottom", "left"].into_iter().zip(m) {
                            props += &format!(r#" fo:padding-{side}="{v}pt""#);
                        }
                    }
                    use crate::table::{Turn, Vertical};
                    let vertical = match c.origin.vertical {
                        Vertical::Top => "top",
                        Vertical::Center => "middle",
                        Vertical::Bottom => "bottom",
                    };
                    write!(props, r#" style:vertical-align="{vertical}""#).unwrap();
                    if c.origin.turn != Turn::Horizontal {
                        let angle = if c.origin.turn == Turn::Down { 270 } else { 90 };
                        write!(props, r#" style:rotation-angle="{angle}""#).unwrap();
                    }
                    if let Some(fill) = c.fill {
                        write!(props, " fo:background-color=\"#{}\"", hex_color(fill)).unwrap()
                    }
                    if let Some(line) = c.border {
                        write!(props, " fo:border=\"0.5pt solid #{}\"", hex_color(line)).unwrap()
                    }
                    for (side, b) in ["top", "right", "bottom", "left"].into_iter().zip(c.sides) {
                        if let Some(b) = b {
                            write!(
                                props,
                                " fo:border-{side}=\"{}pt {} #{}\"",
                                if border_kind(&b) == "double" {
                                    3. * b.width
                                } else {
                                    b.width
                                },
                                if border_kind(&b) == "single" {
                                    "solid"
                                } else {
                                    border_kind(&b)
                                },
                                hex_color(b.color)
                            )
                            .unwrap()
                        }
                    }
                    props.push_str("/>");
                    let style = self.style("table-cell", props);
                    write!(out,r#"<table:table-cell table:style-name="{style}" table:number-columns-spanned="{span}" table:number-rows-spanned="{}">"#,c.rows.max(1)).unwrap();
                    let mut parts = c.content(text).peekable();
                    while let Some((ps, grid)) = parts.next() {
                        self.last = parts.peek().is_none();
                        if let Some(inner) = grid {
                            self.table(doc, inner, ps, out)?;
                        } else {
                            self.paragraphs(doc, ps, out)?;
                        }
                    }
                    out.push_str("</table:table-cell>");
                }
                for _ in usize::from(!c.continuation)..span {
                    out.push_str("<table:covered-table-cell/>")
                }
            }
            out.push_str("</table:table-row>");
        }
        out.push_str("</table:table>");
        Ok(())
    }

    fn body(&mut self, doc: &Document) -> Result<String> {
        let mut out = String::new();
        let mut start = 0;
        for (index, (end, s)) in doc
            .sections
            .iter()
            .map(|(end, s)| (*end, s))
            .chain([(doc.blocks.len(), &doc.section)])
            .enumerate()
        {
            let blocks = doc.blocks.get(start..end).ok_or("invalid section")?;
            let mut done = start;
            start = end;
            if !s.continuous
                && (!doc.sections.is_empty()
                    || s.page_format.is_some()
                    || s.page_start.is_some()
                    || s.vertical != "top")
            {
                self.master = Some((index, s.page_start));
            }
            let wrap = s.continuous;
            if wrap {
                let direction = mode(s.rtl.or(doc.section.rtl) == Some(true));
                let final_section = index == doc.sections.len();
                let start = s.page_start.map(|n| n.to_string()).unwrap_or_default();
                write!(self.styles,r#"<style:style style:name="Columns{index}" style:family="section"><style:section-properties xmlns:nosos="urn:nosos:section:1" nosos:implicit-columns="{}" nosos:final="{final_section}" nosos:start="{start}" nosos:align="{}" nosos:format="{}" style:writing-mode="{direction}">{}</style:section-properties></style:style>"#,s.columns.is_none(),attr(s.vertical),attr(s.page_format.unwrap_or("")),columns(s)).unwrap();
                write!(
                    out,
                    r#"<text:section text:name="Section{index}" text:style-name="Columns{index}">"#
                )
                .unwrap();
            }
            for chunk in blocks.chunk_by(beside) {
                done += chunk.len();
                self.last = done == doc.blocks.len();
                match &chunk[0] {
                    Block::Paragraph(_) => self.paragraphs(doc, texts(chunk), &mut out)?,
                    Block::Table(rows) => self.table(doc, rows, &[], &mut out)?,
                    Block::Break => self.paragraph(
                        doc,
                        &Paragraph {
                            format: Format {
                                page_break: true,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        &mut out,
                        true,
                    )?,
                }
                if out.len() + self.styles.len() > MAX_XML_ENTRY_BYTES {
                    return Err(LIMIT);
                }
            }
            if wrap {
                out.push_str("</text:section>");
            }
        }
        Ok(out)
    }

    fn master_contents(
        &mut self,
        doc: &Document,
        s: &crate::Section,
        mark: &str,
        master: &mut String,
    ) -> Result<()> {
        for (tag, refs, fallback) in [
            ("header", &s.headers, &doc.header),
            ("footer", &s.footers, &doc.footer),
        ] {
            for (i, suffix) in ["", "-first", "-left"].iter().enumerate() {
                if i != 0 && refs[i].is_none() {
                    continue;
                }
                let name = format!("{tag}{suffix}");
                let default = format!("odt:{name}");
                let key = refs[i].as_deref().unwrap_or(&default);
                let ps = doc.running.get(key).unwrap_or(fallback);
                let blocks = doc.story_blocks(key);
                if blocks.is_some() || !ps.is_empty() || (tag == "header" && !mark.is_empty()) {
                    write!(master, "<style:{name}>").unwrap();
                    if tag == "header" {
                        master.push_str(mark)
                    }
                    if let Some(blocks) = blocks {
                        for block in blocks {
                            match block {
                                Block::Table(rows) => self.table(doc, rows, &[], master)?,
                                Block::Paragraph(p) => self.paragraph(doc, p, master, false)?,
                                Block::Break => {}
                            }
                        }
                    } else {
                        for p in ps {
                            self.paragraph(doc, p, master, false)?
                        }
                    }
                    write!(master, "</style:{name}>").unwrap();
                }
            }
        }
        Ok(())
    }
    fn page_styles(&mut self, doc: &Document) -> Result<String> {
        self.page = true;
        let s = &doc.section;
        let mut master = String::new();
        let mut decor = String::new();
        if let Some(c) = doc.design.paper {
            write!(
                decor,
                r##" fo:background-color="#{}""##,
                crate::PageDesign::rgb(c)
            )
            .unwrap()
        }
        if let Some(c) = doc.design.border {
            write!(
                decor,
                r##" fo:border="1pt solid #{}""##,
                crate::PageDesign::rgb(c)
            )
            .unwrap()
        }
        let mut mark = String::new();
        if let Some(m) = &doc.design.watermark {
            let side = s.width.min(s.height) * 0.6;
            let x = (s.width - side) / 2.;
            let y = (s.height - side) / 2.;
            let content = match m {
                crate::Watermark::Text(t) => format!(
                    r#"<draw:text-box><text:p text:style-name="NososMarkText">{}</text:p></draw:text-box>"#,
                    attr(t)
                ),
                crate::Watermark::Picture(data) => {
                    let ext = crate::drawing::kind(data)
                        .ok_or("unsupported document design")?
                        .0;
                    let mut i = 0;
                    let path = loop {
                        let key = format!("Pictures/Watermark{i}.{ext}");
                        if self.pictures.get(&key).is_none_or(|v| v == data) {
                            break key;
                        }
                        i += 1;
                    };
                    self.pictures.insert(path.clone(), data.clone());
                    format!(
                        r#"<draw:image xlink:href="{path}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/>"#
                    )
                }
            };
            self.styles.push_str(r##"<style:style style:name="NososMarkText" style:family="paragraph"><style:paragraph-properties fo:text-align="center"/><style:text-properties fo:font-size="48pt" style:font-size-complex="48pt" fo:color="#D2D2D2"/></style:style>"##);
            self.styles.push_str(r#"<style:style style:name="NososMark" style:family="graphic"><style:graphic-properties style:wrap="run-through" style:run-through="background" draw:textarea-vertical-align="middle" style:horizontal-rel="page" style:vertical-rel="page" draw:fill="none" draw:stroke="none"/></style:style>"#);
            mark = format!(
                r#"<text:p><draw:frame draw:name="Watermark" draw:style-name="NososMark" text:anchor-type="paragraph" svg:x="{x}pt" svg:y="{y}pt" svg:width="{side}pt" svg:height="{side}pt">{content}</draw:frame></text:p>"#
            );
        }
        self.master_contents(doc, s, &mark, &mut master)?;
        let [top, right, bottom, left] = s.margins;
        let mut layouts = String::new();
        let mut masters = String::new();
        for (i, sec) in doc.sections.iter().map(|(_, s)| s).chain([s]).enumerate() {
            if sec.continuous
                || (doc.sections.is_empty()
                    && sec.page_format.is_none()
                    && sec.page_start.is_none()
                    && sec.vertical == "top")
            {
                continue;
            }
            let [t, r, b, l] = sec.margins;
            let num = match sec.page_format {
                Some("lowerRoman") => "i",
                Some("upperRoman") => "I",
                Some("lowerLetter") => "a",
                Some("upperLetter") => "A",
                _ => "1",
            };
            let side = match sec.parity {
                Some(odd) if odd != sec.rtl.unwrap_or(false) => "right",
                Some(_) => "left",
                None => "all",
            };
            let cols = if sec.columns.is_some() {
                columns(sec)
            } else {
                String::new()
            };
            write!(layouts,r#"<style:page-layout style:name="NososLayout{i}" style:page-usage="{side}"><style:page-layout-properties xmlns:nosos="urn:nosos:section:1" nosos:format="{}" nosos:align="{}" style:num-format="{num}" fo:page-width="{}pt" fo:page-height="{}pt" fo:margin-top="{t}pt" fo:margin-right="{r}pt" fo:margin-bottom="{b}pt" fo:margin-left="{l}pt" style:writing-mode="{}">{cols}</style:page-layout-properties></style:page-layout>"#,attr(sec.page_format.unwrap_or("")),attr(sec.vertical),sec.width,sec.height,mode(sec.rtl==Some(true))).unwrap();
            write!(masters,r#"<style:master-page style:name="NososMaster{i}" style:page-layout-name="NososLayout{i}">"#).unwrap();
            self.master_contents(doc, sec, &mark, &mut masters)?;
            masters.push_str("</style:master-page>");
            if masters.len() + layouts.len() > MAX_XML_ENTRY_BYTES {
                return Err(LIMIT);
            }
        }
        let mode = mode(s.rtl == Some(true));
        let cols = if s.columns.is_some() {
            columns(s)
        } else {
            String::new()
        };
        Ok(format!(
            r#"{XML}<office:document-styles {NS}>{}<office:styles/><office:automatic-styles>{}<style:page-layout style:name="NososPage"><style:page-layout-properties{decor} fo:page-width="{}pt" fo:page-height="{}pt" fo:margin-top="{top}pt" fo:margin-right="{right}pt" fo:margin-bottom="{bottom}pt" fo:margin-left="{left}pt" style:writing-mode="{mode}">{cols}</style:page-layout-properties></style:page-layout>{layouts}</office:automatic-styles><office:master-styles><style:master-page style:name="Standard" style:page-layout-name="NososPage">{master}</style:master-page>{masters}</office:master-styles></office:document-styles>"#,
            self.font_faces(),
            self.styles,
            s.width,
            s.height
        ))
    }
}

fn list_styles() -> String {
    let mut s = String::new();
    for kind in ["NososNumber", "NososBullet"] {
        write!(s, r#"<text:list-style style:name="{kind}">"#).unwrap();
        for i in 1..=9 {
            if kind == "NososNumber" {
                write!(s,r#"<text:list-level-style-number text:level="{i}" style:num-format="1" style:num-suffix="."/>"#).unwrap()
            } else {
                write!(
                    s,
                    r#"<text:list-level-style-bullet text:level="{i}" text:bullet-char="•"/>"#
                )
                .unwrap()
            }
        }
        s.push_str("</text:list-style>")
    }
    s
}

// Keep named styles, page decorations and headers when only margins changed.
fn patch_margins(source: &[u8], old: &Document, doc: &Document, goal: &str) -> Option<String> {
    if old.section.margins == doc.section.margins {
        return None;
    }
    let mut updated = old.clone();
    updated.section.margins = doc.section.margins;
    if Writer::default().page_styles(&updated).ok()? != goal {
        return None;
    }
    let tree = package::xml(source).ok()?;
    let mut layouts = tree
        .descendants()
        .filter(|n| n.tag_name().name() == "page-layout-properties");
    let node = layouts.next()?;
    if layouts.next().is_some() {
        return None;
    }
    let mut result = tree.input_text().to_owned();
    let mut missing = String::new();
    let mut changes = Vec::new();
    for (side, value) in ["top", "right", "bottom", "left"]
        .into_iter()
        .zip(doc.section.margins)
    {
        let key = format!("margin-{side}");
        if let Some(a) = node.attributes().find(|a| a.name() == key) {
            changes.push((a.range_value(), format!("{value}pt")));
        } else {
            node.lookup_namespace_uri(Some("fo"))?;
            write!(missing, r#" fo:{key}="{value}pt""#).unwrap();
        }
    }
    changes.sort_by_key(|(range, _)| range.start);
    for (range, text) in changes.into_iter().rev() {
        result.replace_range(range, &text);
    }
    let start = node.range().start;
    let at = start
        + result
            .get(start..)?
            .find([' ', '\t', '\r', '\n', '/', '>'])?;
    result.insert_str(at, &missing);
    Some(result)
}

// Keep the source XML (including extensions, fields and style definitions)
// when only text or ruler settings changed. Match the reader's paragraph and run boundaries,
// never search/replace strings elsewhere in the package.
fn patch_text(source: &[u8], old: &Document, doc: &Document) -> Option<String> {
    if doc.footnotes.iter().any(|p| p.format.numbered_note)
        || old.sections.len() != doc.sections.len()
        || old
            .sections
            .iter()
            .zip(&doc.sections)
            .any(|((i, a), (j, b))| {
                i != j || !a.same_columns(b) || !a.same_numbering(b) || a.rtl != b.rtl
            })
        || old.blocks.len() != doc.blocks.len()
    {
        return None;
    }
    let tree = package::xml(source).ok()?;
    let mut nodes = tree.descendants().filter(|n| {
        matches!(n.tag_name().name(), "p" | "h")
            && !n.ancestors().skip(1).any(|a| {
                matches!(
                    a.tag_name().name(),
                    "annotation" | "note" | "tracked-changes" | "p" | "h"
                )
            })
    });
    let mut result = String::new();
    let xml = tree.input_text();
    // New space and line-break elements must use a bound prefix.
    tree.root_element().lookup_namespace_uri(Some("text"))?;
    let mut at = 0;
    let styles: std::collections::HashMap<_, _> = tree
        .descendants()
        .filter(|n| n.tag_name().name() == "style")
        .filter_map(|n| Some((n.attributes().find(|v| v.name() == "name")?.value(), n)))
        .collect();
    let mut added = String::new();
    let mut paragraph = |a: &Paragraph, b: &Paragraph| -> Option<()> {
        let node = nodes.next()?;
        if a.format.list != b.format.list
            || a.format.level != b.format.level
            || a.format.heading != b.format.heading
            || a.format.bidi != b.format.bidi
            || a.format.anchors != b.format.anchors
            || a.format.bookmarks != b.format.bookmarks
        {
            return None;
        }
        let mut updated = a.format.clone();
        updated.indent = b.format.indent;
        updated.tab_stops.clone_from(&b.format.tab_stops);
        if paragraph_properties(&updated, false) != paragraph_properties(&b.format, false) {
            return None;
        }
        if updated.indent != a.format.indent || updated.tab_stops != a.format.tab_stops {
            // Give only this paragraph a new automatic style. Retain the original
            // style for all other users, including untouched spans and fields.
            let name = format!("NososRuler{}", node.range().start);
            if styles.contains_key(name.as_str()) {
                return None;
            }
            let old_style = node.attributes().find(|v| v.name() == "style-name");
            let parent = old_style.as_ref().map_or("", |v| v.value());
            let rtl = updated.bidi.or(doc.section.rtl) == Some(true);
            let mut props = paragraph_properties(&updated, rtl);
            for (i, key) in indent_keys(rtl).into_iter().enumerate() {
                if updated.indent[i] == 0. && a.format.indent[i] != 0. {
                    props.insert_str(
                        "<style:paragraph-properties".len(),
                        &format!(r#" fo:{key}="0pt""#),
                    );
                }
            }
            if updated.tab_stops.is_none() && a.format.tab_stops.is_some() {
                props.truncate(props.len() - 2);
                props.push_str("><style:tab-stops/></style:paragraph-properties>");
            }
            let base = styles.get(parent).copied();
            let inherited = base
                .and_then(|n| n.attributes().find(|v| v.name() == "parent-style-name"))
                .map_or(if base.is_some() { "" } else { parent }, |v| v.value());
            write!(added,r#"<style:style xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" style:name="{name}" style:family="paragraph""#).unwrap();
            if !inherited.is_empty() {
                write!(added, r#" style:parent-style-name="{}""#, attr(inherited)).unwrap();
            }
            added.push('>');
            added.push_str(&props);
            if let Some(base) = base {
                for child in base
                    .children()
                    .filter(|n| n.is_element() && n.tag_name().name() != "paragraph-properties")
                {
                    added.push_str(xml.get(child.range())?);
                }
            }
            added.push_str("</style:style>");
            if let Some(style) = old_style {
                let range = style.range_value();
                result.push_str(xml.get(at..range.start)?);
                result.push_str(&name);
                at = range.end;
            } else {
                let start = node.range().start;
                let end = start
                    + xml
                        .get(node.range())?
                        .find([' ', '\t', '\r', '\n', '/', '>'])?;
                result.push_str(xml.get(at..end)?);
                write!(result, r#" text:style-name="{name}""#).unwrap();
                at = end;
            }
        }
        let normalized = |p: &Paragraph| {
            // Authorship of untracked typing is editor state, not formatting.
            let mut runs = p.runs.clone();
            for r in &mut runs {
                if r.format.change.is_none() {
                    r.format.change_author = None
                }
            }
            crate::edit::coalesce_runs(runs)
        };
        let before = normalized(a);
        let after = normalized(b);
        if before.len() != after.len() {
            return None;
        }
        let mut leaves = node
            .descendants()
            .filter(|n| {
                n.is_text()
                    || matches!(
                        n.tag_name().name(),
                        "s" | "tab"
                            | "line-break"
                            | "note"
                            | "image"
                            | "annotation"
                            | "object"
                            | "math"
                    )
            })
            .filter(|n| {
                !n.ancestors().skip(1).take_while(|a| *a != node).any(|a| {
                    matches!(
                        a.tag_name().name(),
                        "note" | "annotation" | "desc" | "title" | "object" | "math"
                    )
                })
            });
        for (one, two) in before.iter().zip(&after) {
            if !crate::edit::formats_match(&one.format, &two.format) || one.picture != two.picture {
                return None;
            }
            // Deleted words live in the tracked-changes part of content.xml.
            // The body has only a marker, so consume no body text for them.
            if one.format.change == Some(Change::Deletion) {
                if one.text != two.text {
                    return None;
                }
                continue;
            }
            if one.format.generated_marker {
                continue;
            }
            let mut len = 0;
            // Leave unchanged text in its original span, even where the editor
            // coalesced neighbouring spans into one run.
            let prefix = one
                .text
                .chars()
                .zip(two.text.chars())
                .take_while(|(x, y)| x == y)
                .map(|(x, _)| x.len_utf8())
                .sum::<usize>();
            let suffix = one.text[prefix..]
                .chars()
                .rev()
                .zip(two.text[prefix..].chars().rev())
                .take_while(|(x, y)| x == y)
                .map(|(x, _)| x.len_utf8())
                .sum::<usize>();
            let end = one.text.len() - suffix;
            let mut inserted = false;
            while len < one.text.len() {
                let leaf = leaves.next()?;
                if one.format.object != 0 {
                    if one.text != two.text
                        || !matches!(
                            leaf.tag_name().name(),
                            "note" | "image" | "annotation" | "math" | "object"
                        )
                    {
                        return None;
                    }
                    break;
                }
                let value = match leaf.tag_name().name() {
                    "s" => " ".repeat(
                        leaf.attributes()
                            .find(|a| a.name() == "c")
                            .and_then(|a| a.value().parse::<usize>().ok())
                            .unwrap_or(1)
                            .min(256),
                    ),
                    "tab" => "\t".into(),
                    "line-break" => "\n".into(),
                    _ => leaf.text()?.to_owned(),
                };
                if !one.text.get(len..)?.starts_with(&value) {
                    return None;
                }
                let start = len;
                len += value.len();
                if one.text != two.text
                    && (len > prefix || len == one.text.len())
                    && (start < end || !inserted)
                {
                    let range = leaf.range();
                    result.push_str(xml.get(at..range.start)?);
                    if !inserted {
                        words(two.text.get(start..two.text.len() - suffix)?, &mut result);
                        inserted = true;
                    }
                    if len > end {
                        words(one.text.get(end..len)?, &mut result)
                    }
                    at = range.end;
                }
            }
        }
        if leaves.next().is_some() {
            return None;
        }
        Some(())
    };
    for (a, b) in old.blocks.iter().zip(&doc.blocks) {
        match (a, b) {
            (Block::Paragraph(p), Block::Paragraph(q)) => paragraph(p, q)?,
            (Block::Table(rows), Block::Table(other)) if rows.len() == other.len() => {
                for (r, s) in rows.iter().zip(other) {
                    if r.len() != s.len() {
                        return None;
                    }
                    for (x, y) in r.iter().zip(s) {
                        if x.origin.turn != y.origin.turn
                            || x.origin.vertical != y.origin.vertical
                            || x.mirrored != y.mirrored
                            || x.span != y.span
                            || x.rows != y.rows
                            || x.width != y.width
                            || x.fill != y.fill
                            || x.border != y.border
                            || x.sides != y.sides
                            || x.continuation != y.continuation
                            || x.paragraphs.len() != y.paragraphs.len()
                        {
                            return None;
                        }
                        for (p, q) in x.paragraphs.iter().zip(&y.paragraphs) {
                            paragraph(p, q)?
                        }
                    }
                }
            }
            _ => return None,
        }
    }
    if nodes.next().is_some() {
        return None;
    }
    result.push_str(xml.get(at..)?);
    if !added.is_empty() {
        if let Some(end) = result.find("</office:automatic-styles>") {
            result.insert_str(end, &added);
        } else {
            let body = result.find("<office:body")?;
            result.insert_str(
                body,
                &format!("<office:automatic-styles>{added}</office:automatic-styles>"),
            );
        }
    }
    Some(result)
}

/// List the parts of a package that is a file of the type `kind`.
pub(crate) fn manifest(parts: &Parts, kind: &str) -> Result<String> {
    let mut s = format!(
        r#"{XML}<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">"#
    );
    let mut known = std::collections::HashSet::new();
    if let Some(data) = parts.get(MANIFEST) {
        let tree = package::xml(data)?;
        let root = tree.root_element();
        // Retain extension namespaces and attributes on existing entries.
        if let Some(end) = tree.input_text()[root.range()].find('>') {
            let start = root.range().start;
            let tag = &tree.input_text()[start..=start + end];
            if tag.starts_with("<manifest:manifest") && !tag.ends_with("/>") {
                s = tag.to_owned()
            }
        }
        for n in root.children().filter(|n| n.is_element()) {
            let path = n.attributes().find(|a| a.name() == "full-path");
            if let Some(path) = path {
                known.insert(path.value().to_owned());
            }
            let text = &tree.input_text()[n.range()];
            // A template that is saved as a document becomes one, and the
            // other way round.
            let own = n
                .attributes()
                .find(|a| a.name() == "media-type")
                .filter(|a| path.is_some_and(|p| p.value() == "/") && a.value() != kind);
            if let Some(own) = own {
                let value = own.range_value();
                let start = n.range().start;
                s.push_str(&text[..value.start - start]);
                s.push_str(kind);
                s.push_str(&text[value.end - start..])
            } else {
                s.push_str(text)
            }
        }
    }
    if !known.contains("/") {
        write!(s,r#"<manifest:file-entry manifest:full-path="/" manifest:version="1.3" manifest:media-type="{kind}"/>"#).unwrap()
    }
    for (name, data) in parts {
        if known.contains(name)
            || name == "mimetype"
            || name.starts_with("META-INF/")
            || name.ends_with('/')
        {
            continue;
        }
        let mime = if name.ends_with(".xml") {
            "text/xml"
        } else {
            crate::drawing::kind(data).map_or("application/octet-stream", |k| k.1)
        };
        write!(
            s,
            r#"<manifest:file-entry manifest:full-path="{}" manifest:media-type="{mime}"/>"#,
            attr(name)
        )
        .unwrap();
    }
    s.push_str("</manifest:manifest>");
    package::xml(s.as_bytes())?;
    Ok(s)
}

/// Put parts into a package of the type `kind`.
pub(crate) fn pack(mut parts: Parts, kind: &str) -> Result<Vec<u8>> {
    parts.remove("mimetype");
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file("mimetype", opts)
        .map_err(|_| "failed to start zip entry")?;
    zip.write_all(kind.as_bytes())
        .map_err(|_| "failed to write zip entry")?;
    if parts.len() >= 1024 {
        return Err("directory limit");
    }
    let mut total = 0;
    for (name, data) in parts {
        total += data.len();
        if data.len() > MAX_XML_ENTRY_BYTES || total > 64 * 1024 * 1024 {
            return Err(LIMIT);
        }
        zip.start_file(name, opts)
            .map_err(|_| "failed to start zip entry")?;
        zip.write_all(&data)
            .map_err(|_| "failed to write zip entry")?;
    }
    Ok(zip
        .finish()
        .map_err(|_| "failed to finish zip archive")?
        .into_inner())
}

/// Serialize an editable OpenDocument Text package. The destination is only
/// replaced by the caller after the complete package passes the reader's limits.
pub fn write_odt(doc: &Document) -> Result<Vec<u8>> {
    write_package(doc, MIME)
}

/// Serialize a document as an OpenDocument Text template.
pub fn write_ott(doc: &Document) -> Result<Vec<u8>> {
    write_package(doc, &format!("{MIME}-template"))
}

/// What there is of a new package before its text is written.
struct Prepared {
    /// The parts of the file the document came in, with the pages it has now.
    parts: Parts,
    writer: Writer,
    /// The text of that file with the changes in it, when they fit there.
    content: Option<String>,
}
/// The parts and the text of a save that changes the file the document came in.
/// Nothing when that file has to be written anew.
pub(super) fn prepared_patch(doc: &Document) -> Option<(Parts, String)> {
    if doc.odt_origin.is_none() || doc.incomplete() {
        return None;
    }
    let Prepared { parts, content, .. } = prepare(doc).ok()?;
    Some((parts, content?))
}
fn prepare(doc: &Document) -> Result<Prepared> {
    let mut parts = Parts::new();
    let mut old = None;
    if let Some(origin) = &doc.odt_origin {
        parts = package::unpack(origin.bytes())?;
        old = Some(crate::parse(origin.bytes())?);
    }
    let mut writer = Writer::default();
    writer.pictures.extend(
        parts
            .iter()
            .filter(|(k, _)| k.starts_with("Pictures/"))
            .map(|(k, v)| (k.clone(), v.clone())),
    );
    let mut original = Writer {
        pictures: writer.pictures.clone(),
        ..Default::default()
    };
    let styles = writer.page_styles(doc)?;
    let same_pages = old
        .as_ref()
        .is_some_and(|d| original.page_styles(d).as_ref() == Ok(&styles));
    let margins = old
        .as_ref()
        .and_then(|d| patch_margins(parts.get("styles.xml")?, d, doc, &styles));
    let keep_content = same_pages || margins.is_some();
    if let Some(xml) = margins {
        parts.insert("styles.xml".into(), Arc::from(xml.into_bytes()));
    } else if !same_pages || !parts.contains_key("styles.xml") {
        parts.insert("styles.xml".into(), Arc::from(styles.into_bytes()));
    }
    writer.page = false;
    writer.names.clear();
    writer.fonts.clear();
    writer.styles.clear();
    let content = old
        .as_ref()
        .filter(|_| keep_content)
        .and_then(|d| patch_text(parts.get("content.xml")?, d, doc));
    Ok(Prepared {
        parts,
        writer,
        content,
    })
}

fn write_package(doc: &Document, kind: &str) -> Result<Vec<u8>> {
    if doc.incomplete() {
        return Err("refusing to serialize truncated document");
    }
    let controls = doc.content_control_count();
    if controls > 0 {
        tracing::info!(controls, "content controls are written as ordinary text");
    }
    let Prepared {
        mut parts,
        mut writer,
        content,
    } = prepare(doc)?;
    let content = if let Some(xml) = content {
        xml
    } else {
        tracing::info!(
            event = "document.save.rebuild",
            blocks = doc.blocks.len(),
            objects = doc.preserved_objects.len(),
            "writing the text of an OpenDocument file anew"
        );
        if let Some((_, reason)) = issues(doc).first() {
            return Err(reason);
        }
        // From here on every paragraph and every object has a place of its own.
        let expected = objects::kept(doc, false);
        let parted = marks::parted(doc).or_else(|_| no_changes())?;
        let doc = parted.as_ref().unwrap_or(doc);
        let placed = objects::place(doc);
        let doc = placed.as_ref().unwrap_or(doc);
        objects::reserve(doc, &mut writer.pictures);
        writer.marks = marks::Marks::of(doc, false);
        for (name, source) in &doc.bookmarks {
            if doc.inline_names.contains(&name.to_lowercase()) {
                continue;
            }
            writer
                .source_marks
                .entry(*source)
                .or_default()
                .push(name.clone());
        }
        let body = writer.body(doc)?;
        if !writer.marks.whole() {
            return no_notes();
        }
        if expected != Some(writer.objects.len()) {
            return Err(OBJECTS);
        }
        let mut declarations = String::new();
        if doc.track_changes || !writer.regions.is_empty() {
            write!(
                declarations,
                r#"<text:tracked-changes xmlns:dc="{DC}" xmlns:nr="urn:nosos:review:1" text:track-changes="{}">{}</text:tracked-changes>"#,
                doc.track_changes, writer.regions
            )
            .unwrap();
        }
        if !writer.sequences.is_empty() {
            declarations.push_str("<text:sequence-decls>");
            for name in &writer.sequences {
                write!(
                    declarations,
                    r#"<text:sequence-decl text:display-outline-level="0" text:name="{name}"/>"#
                )
                .unwrap();
            }
            declarations.push_str("</text:sequence-decls>");
        }
        let xml = format!(
            r#"{XML}<office:document-content {NS} xmlns:math="http://www.w3.org/1998/Math/MathML" xmlns:ooow="http://openoffice.org/2004/writer">{}<office:automatic-styles>{}{}</office:automatic-styles><office:body><office:text>{declarations}{body}</office:text></office:body></office:document-content>"#,
            writer.font_faces(),
            writer.styles,
            list_styles()
        );
        let all = &doc.preserved_objects;
        objects::prune(all, &writer.objects, &mut parts, &mut writer.pictures, &xml);
        xml
    };
    let changes = writer.regions.matches("<text:changed-region ").count();
    parts.extend(writer.pictures);
    objects::insert(&writer.objects, &mut parts)?;
    parts.insert("content.xml".into(), Arc::from(content.into_bytes()));
    parts.entry("meta.xml".into()).or_insert_with(|| {
        Arc::from(
            format!(r#"{XML}<office:document-meta {NS}><office:meta/></office:document-meta>"#)
                .into_bytes(),
        )
    });
    crate::properties::odt(&mut parts, doc)?;
    parts.insert(
        MANIFEST.into(),
        Arc::from(manifest(&parts, kind)?.into_bytes()),
    );
    let bytes = pack(parts, kind)?;
    if crate::parse(&bytes)?.incomplete() {
        return Err(LIMIT);
    }
    tracing::info!(
        event = "document.save.verify",
        bytes = bytes.len(),
        "read a new OpenDocument file back"
    );
    tracing::info!(
        blocks = doc.blocks.len(),
        changes,
        comments = doc.comment_info.len(),
        template = kind != MIME,
        "wrote an OpenDocument text package"
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{DocPos, EditSession};

    fn fixture(body: &str, styles: &str) -> Vec<u8> {
        let mut parts = Parts::new();
        let content = format!(
            r#"{XML}<office:document-content {NS}><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
        );
        let styles =
            format!(r#"{XML}<office:document-styles {NS}>{styles}</office:document-styles>"#);
        parts.insert("content.xml".into(), Arc::from(content.as_bytes()));
        parts.insert("styles.xml".into(), Arc::from(styles.as_bytes()));
        pack(parts, MIME).unwrap()
    }

    #[test]
    fn margin_edit_keeps_named_styles_and_body() {
        use crate::edit::PageSetup;
        let styles = r#"<office:styles><style:style style:name="Body" style:family="paragraph"/></office:styles><office:automatic-styles><style:page-layout style:name="A"><style:page-layout-properties fo:page-width="600pt" fo:page-height="800pt" fo:margin="72pt"/></style:page-layout></office:automatic-styles>"#;
        let bytes = fixture(r#"<text:p text:style-name="Body">One</text:p>"#, styles);
        let mut edit = EditSession::open(&bytes).unwrap();
        let mut setup = PageSetup::of(edit.section(0));
        setup.margins = [84., 60., 48., 72.];
        edit.set_page_setup(0..=0, setup).unwrap();
        let saved = write_odt(edit.document()).unwrap();
        let parts = package::unpack(&saved).unwrap();
        assert_eq!(
            parts["content.xml"],
            package::unpack(&bytes).unwrap()["content.xml"]
        );
        assert!(std::str::from_utf8(&parts["styles.xml"])
            .unwrap()
            .contains(r#"style:name="Body""#));
        assert_eq!(
            crate::parse(&saved).unwrap().section.margins,
            [84., 60., 48., 72.]
        );
    }

    #[test]
    fn clearing_rtl_start_indent_keeps_the_left_margin() {
        let bytes = fixture(
            r#"<text:p text:style-name="Body">Text</text:p>"#,
            r#"<office:styles><style:style style:name="Body" style:family="paragraph"><style:paragraph-properties style:writing-mode="rl-tb" fo:margin-right="36pt" fo:margin-left="12pt"/></style:style></office:styles>"#,
        );
        let mut edit = EditSession::open(&bytes).unwrap();
        edit.apply_paragraph_format(
            0,
            0,
            &crate::edit::ParaFormatPatch {
                start_by: Some(-36.),
                ..Default::default()
            },
        )
        .unwrap();
        let saved = write_odt(edit.document()).unwrap();
        let doc = crate::parse(&saved).unwrap();
        let Block::Paragraph(p) = &doc.blocks[0] else {
            panic!()
        };
        assert_eq!(p.format.indent, [0., 12., 0.]);
    }

    #[test]
    fn ruler_stops_keep_the_other_paragraph_verbatim() {
        use crate::edit::{ParaFormatPatch, TabEdit};
        use nosos_text::{TabAlignment, TabLeader, TabStop};
        let other = r#"<text:p xml:id="stay">Unchanged</text:p>"#;
        let bytes = fixture(&format!("<text:p>Text</text:p>{other}"), "");
        let mut edit = EditSession::open(&bytes).unwrap();
        for (i, alignment) in [
            TabAlignment::Left,
            TabAlignment::Right,
            TabAlignment::Center,
            TabAlignment::Decimal,
            TabAlignment::Bar,
        ]
        .into_iter()
        .enumerate()
        {
            let stop = TabStop {
                position: (i + 1) as f32 * 36.,
                alignment,
                leader: [
                    None,
                    Some(TabLeader::Dot),
                    Some(TabLeader::Hyphen),
                    Some(TabLeader::Solid),
                    None,
                ][i],
            };
            edit.apply_paragraph_format(
                0,
                0,
                &ParaFormatPatch {
                    tab: Some(TabEdit::Set {
                        previous: None,
                        stop,
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let saved = write_odt(edit.document()).unwrap();
        let parts = package::unpack(&saved).unwrap();
        assert!(std::str::from_utf8(&parts["content.xml"])
            .unwrap()
            .contains(other));
        let doc = crate::parse(&saved).unwrap();
        let Block::Paragraph(p) = &doc.blocks[0] else {
            panic!()
        };
        let Block::Paragraph(old) = &edit.document().blocks[0] else {
            panic!()
        };
        assert_eq!(p.format.tab_stops, old.format.tab_stops);
    }

    #[test]
    fn local_links_and_range_boundaries_survive_rebuild() {
        let bytes = fixture(
            r##"<text:p><text:a xlink:href="#باب">هنا</text:a></text:p><text:p>قبل<text:bookmark-start text:name="باب"/>نص<text:bookmark-end text:name="باب"/>بعد</text:p>"##,
            "",
        );
        let mut edit = EditSession::open(&bytes).unwrap();
        assert_eq!(edit.link_at((0, None), 0).unwrap().1.as_ref(), "#باب");
        let at = Some(((1, None), "قبل".len()));
        assert_eq!(edit.link_position("باب"), at);
        edit.set_bookmark("Other", Some(((0, None), 0))).unwrap();
        let again = EditSession::open(&write_odt(edit.document()).unwrap()).unwrap();
        assert_eq!(again.link_position("باب"), at);
        assert_eq!(again.link_position("Other"), Some(((0, None), 0)));
    }

    #[test]
    fn hidden_spans_remain_in_the_original_package() {
        let bytes = fixture(
            r#"<text:p>left<text:span text:style-name="Hidden">inside</text:span>right</text:p>"#,
            r#"<office:styles><style:style style:name="Hidden" style:family="text"><style:text-properties text:display="none"/></style:style></office:styles>"#,
        );
        let edit = EditSession::open(&bytes).unwrap();
        assert_eq!(edit.full_text(), "leftright");
        let saved = write_odt(edit.document()).unwrap();
        assert_eq!(
            package::unpack(&bytes).unwrap()["content.xml"],
            package::unpack(&saved).unwrap()["content.xml"]
        );
    }

    #[test]
    fn indexes_keep_every_block_after_edit_and_word_save() {
        for kind in [
            "table-of-content",
            "alphabetical-index",
            "illustration-index",
            "table-index",
            "object-index",
            "user-index",
            "bibliography",
        ] {
            let bytes = fixture(
                &format!(
                    r##"<text:p>Before</text:p><text:{kind}><text:{kind}-source><text:index-title-template>Template</text:index-title-template></text:{kind}-source><text:index-body><text:index-title><text:p>الفهرس</text:p></text:index-title><text:p text:style-name="Entry"><text:a xlink:href="#dest">الباب<text:tab/>١٢</text:a></text:p></text:index-body></text:{kind}><text:h text:outline-level="2"><text:bookmark-start text:name="dest"/>After</text:h>"##
                ),
                r#"<office:styles><style:style style:name="Entry" style:family="paragraph"><style:paragraph-properties style:writing-mode="rl-tb"><style:tab-stops><style:tab-stop style:position="180pt" style:type="right" style:leader-text="."/></style:tab-stops></style:paragraph-properties></style:style></office:styles>"#,
            );
            let mut edit = EditSession::open(&bytes).unwrap();
            edit.insert_text(DocPos::new(0, 6), "!", None, false)
                .unwrap();
            let saved = crate::write::write_docx(edit.document()).unwrap();
            let reopened = crate::parse(&saved).unwrap();
            for doc in [edit.document(), &reopened] {
                let paragraphs: Vec<_> = doc
                    .blocks
                    .iter()
                    .map(|b| match b {
                        Block::Paragraph(p) => p,
                        _ => panic!(),
                    })
                    .collect();
                let words: Vec<String> = paragraphs
                    .iter()
                    .map(|p| p.runs.iter().map(|r| r.text.as_str()).collect())
                    .collect();
                assert_eq!(words, ["Before!", "الفهرس", "الباب\t١٢", "After"], "{kind}");
                let entry = paragraphs[2];
                assert_eq!(entry.format.bidi, Some(true));
                let stop = entry.format.tab_stops.as_ref().unwrap()[0];
                assert_eq!(stop.position, 180.);
                assert_eq!(stop.alignment, nosos_text::TabAlignment::Right);
                assert_eq!(stop.leader, Some(nosos_text::TabLeader::Dot));
                assert_eq!(entry.runs[0].format.link.as_deref(), Some("#dest"));
                assert_eq!(paragraphs[3].format.heading, 2);
            }
            assert!(reopened.bookmarks.iter().any(|(name, _)| &**name == "dest"));
        }
    }

    #[test]
    fn word_conversion_keeps_named_styles_and_page_layout() {
        let bytes = fixture(
            r#"<text:p text:style-name="Quote"><text:span text:style-name="Accent">word</text:span></text:p>"#,
            r##"<office:styles>
        <style:style style:name="Quote" style:family="paragraph"><style:paragraph-properties fo:text-align="center" fo:margin-top="6pt" fo:line-height="150%" fo:border="1pt solid #112233" fo:background-color="#abcdef"/></style:style>
        <style:style style:name="Accent" style:family="text"><style:text-properties fo:letter-spacing="1.5pt" style:text-underline-style="solid" style:text-underline-type="double" fo:background-color="#123456"/></style:style>
        </office:styles><office:automatic-styles><style:page-layout style:name="page"><style:page-layout-properties><style:columns fo:column-count="2" fo:column-gap="18pt"/></style:page-layout-properties></style:page-layout></office:automatic-styles>"##,
        );
        let doc = crate::parse(&bytes).unwrap();
        let saved = crate::write::write_docx(&doc).unwrap();
        let parts = package::unpack(&saved).unwrap();
        let styles = std::str::from_utf8(&parts["word/styles.xml"]).unwrap();
        for name in ["Quote", "Accent"] {
            assert!(styles.contains(name))
        }
        let doc = crate::parse(&saved).unwrap();
        assert_eq!(doc.section.columns, Some(2));
        assert_eq!(doc.section.column_gap, Some(18.));
        let Block::Paragraph(p) = &doc.blocks[0] else {
            panic!()
        };
        assert_eq!(&*p.format.align, "center");
        assert_eq!(p.format.spacing[0], Some(6.));
        assert_eq!(p.format.spacing[2], Some(-1.5));
        let frame = p.format.frame.as_ref().unwrap();
        assert_eq!(frame.fill, Some([171, 205, 239]));
        assert_eq!(frame.borders[0].unwrap().color, [17, 34, 51]);
        let f = &p.runs[0].format;
        assert!(!p.format.style_id.is_empty() && !f.char_style.is_empty());
        assert_eq!(f.letter_spacing, 1.5);
        assert_eq!(f.underline_kind.as_deref(), Some("double"));
        assert_eq!(f.shade, Some([18, 52, 86]));
    }

    #[test]
    fn word_lists_restart_and_keep_arabic_digits() {
        let bytes = fixture(
            r#"<text:list text:style-name="Numbers"><text:list-item text:start-value="3"><text:p>A</text:p></text:list-item><text:list-item><text:p>B</text:p></text:list-item></text:list><text:list text:style-name="Numbers"><text:list-item><text:p>C</text:p></text:list-item></text:list>"#,
            r#"<office:styles><text:list-style style:name="Numbers"><text:list-level-style-number text:level="1" style:num-format="١" style:num-suffix=")"/></text:list-style></office:styles>"#,
        );
        let doc = crate::parse(&bytes).unwrap();
        let word = crate::parse(&crate::write::write_docx(&doc).unwrap()).unwrap();
        for d in [&doc, &word] {
            let labels: Vec<_> = d
                .blocks
                .iter()
                .map(|b| match b {
                    Block::Paragraph(p) => p.runs[0].text.trim(),
                    _ => panic!(),
                })
                .collect();
            assert_eq!(labels, ["٣)", "٤)", "١)"]);
        }
    }

    #[test]
    fn section_columns_do_not_change_surrounding_paragraphs() {
        let bytes = fixture(
            r#"<text:p>one</text:p><text:section text:style-name="Pair"><text:p>two</text:p></text:section><text:p>three</text:p>"#,
            r#"<office:styles><style:style style:name="Pair" style:family="section"><style:section-properties><style:columns fo:column-count="2" fo:column-gap="12pt"/></style:section-properties></style:style></office:styles>"#,
        );
        let doc = crate::parse(&bytes).unwrap();
        let word = crate::parse(&crate::write::write_docx(&doc).unwrap()).unwrap();
        for d in [&doc, &word] {
            assert_eq!(d.blocks.len(), 3);
            assert_eq!(d.sections.len(), 2);
            assert_eq!(d.sections[0].1.columns, None);
            assert_eq!(d.sections[1].1.columns, Some(2));
            assert!(d.sections[1].1.continuous);
            assert_eq!(d.section.columns, None);
        }
    }

    #[test]
    fn section_master_pages_keep_geometry_and_numbering() {
        let bytes = fixture("<text:p>one</text:p><text:p>two</text:p>", "");
        let mut doc = crate::parse(&bytes).unwrap();
        doc.sections.push((1, doc.section.clone()));
        doc.section.width = 792.;
        doc.section.height = 612.;
        doc.section.parity = Some(false);
        doc.section.page_start = Some(7);
        doc.section.page_format = Some("upperRoman");
        doc.section.vertical = "bottom";
        let saved = write_odt(&doc).unwrap();
        let read = crate::parse(&saved).unwrap();
        assert_eq!(read.sections.len(), 1);
        assert!(read.sections[0].1.height > read.sections[0].1.width);
        assert!(read.section.height < read.section.width);
        assert_eq!(read.section.page_start, Some(7));
        assert_eq!(read.section.parity, Some(false));
        assert_eq!(read.section.page_format, Some("upperRoman"));
        assert_eq!(read.section.vertical, "bottom");
    }
    #[test]
    fn unequal_section_columns_survive_odt_regeneration() {
        let bytes = fixture(
            r#"<text:section text:style-name="Pair"><text:p>inside</text:p></text:section><text:p>outside</text:p>"#,
            r#"<office:styles><style:style style:name="Pair" style:family="section"><style:section-properties style:writing-mode="rl-tb"><style:columns fo:column-count="2"><style:column-sep style:style="solid"/><style:column style:rel-width="1*" fo:end-indent="12pt"/><style:column style:rel-width="2*" fo:start-indent="6pt"/></style:columns></style:section-properties></style:style></office:styles>"#,
        );
        let mut doc = crate::parse(&bytes).unwrap();
        doc.odt_origin = None;
        let saved = write_odt(&doc).unwrap();
        let read = crate::parse(&saved).unwrap();
        let section = &read.sections[0].1;
        assert_eq!(section.rtl, Some(true));
        assert!(section.column_separator);
        assert_eq!(section.column_sizes[0].1, 18.);
        assert!((section.column_sizes[1].0 / section.column_sizes[0].0 - 2.).abs() < 0.01);
        assert_eq!(read.section.columns, None);
    }
    #[test]
    fn unseen_blocks_do_not_silently_disappear() {
        for body in [
            "<text:table-of-content/>",
            "<text:unknown><text:p>unread</text:p></text:unknown>",
        ] {
            let doc = crate::parse(&fixture(body, "")).unwrap();
            assert!(doc.incomplete());
            assert!(crate::write::write_docx(&doc).is_err());
        }
    }

    #[test]
    fn word_conversion_keeps_list_picture_and_footer_field() {
        let mut doc = Document::default();
        let mut item = paragraph("item");
        item.format.list = "bullet".into();
        let data: Arc<[u8]> = Arc::from(&b"\x89PNG\r\n\x1a\n"[..]);
        item.runs.push(Run {
            text: String::new(),
            format: Format::default(),
            picture: Some(Picture {
                data: Some(data.clone()),
                alt: "A & B".into(),
                width: 32.,
                height: 21.,
                ..Default::default()
            }),
        });
        doc.blocks.push(Block::Paragraph(Box::new(item)));
        let mut page = paragraph("1");
        page.runs[0].format.field = Some(crate::PageField::Page);
        doc.footer.push(page);
        let doc = crate::parse(&write_odt(&doc).unwrap()).unwrap();
        let reopened = crate::parse(&crate::write::write_docx(&doc).unwrap()).unwrap();
        let Block::Paragraph(p) = &reopened.blocks[0] else {
            panic!()
        };
        assert!(p.runs[0].format.generated_marker);
        assert_eq!(p.runs[1].text, "item");
        let picture = p.runs.last().unwrap().picture.as_ref().unwrap();
        assert_eq!(picture.data.as_ref(), Some(&data));
        assert_eq!(&*picture.alt, "A & B");
        assert_eq!(
            reopened.running["word/footer1.xml"][0].runs[0].format.field,
            Some(crate::PageField::Page)
        );
    }

    fn paragraph(text: &str) -> Paragraph {
        Paragraph {
            runs: vec![Run {
                text: text.into(),
                format: Format::default(),
                picture: None,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn inline_mathml_keeps_semantics_and_annotation_on_repeated_saves() {
        let math = r#"<math xmlns="http://www.w3.org/1998/Math/MathML"><semantics><msup><mi>x</mi><mn>2</mn></msup><annotation encoding="StarMath 5.0">x^2</annotation></semantics></math>"#;
        let mut bytes = fixture(&format!("<text:p>abc{math}def</text:p>"), "");
        for _ in 0..2 {
            let mut edit = EditSession::open(&bytes).unwrap();
            assert_eq!(edit.full_text().matches('\u{fffc}').count(), 1);
            edit.insert_text(DocPos::new(0, 1), "Z", None, false)
                .unwrap();
            bytes = write_odt(edit.document()).unwrap();
            let parts = package::unpack(&bytes).unwrap();
            assert!(std::str::from_utf8(&parts["content.xml"])
                .unwrap()
                .contains(math));
        }
    }

    #[test]
    fn packaged_math_survives_edit_beside_it() {
        let mut parts = Parts::new();
        let math = r#"<math xmlns="http://www.w3.org/1998/Math/MathML" dir="rtl"><msqrt><mn>4</mn></msqrt></math>"#;
        let frame = r#"<draw:frame><draw:object xlink:href="./Object 1"/></draw:frame>"#;
        let content = format!(
            "{XML}<office:document-content {NS}><office:body><office:text><text:p>abc{frame}</text:p></office:text></office:body></office:document-content>"
        );
        parts.insert("content.xml".into(), Arc::from(content.as_bytes()));
        parts.insert("Object 1/content.xml".into(), Arc::from(math.as_bytes()));
        let mut edit = EditSession::open(&pack(parts, MIME).unwrap()).unwrap();
        assert_eq!(edit.full_text(), "abc\u{fffc}");
        assert!(crate::write::write_docx(edit.document()).is_err());
        edit.insert_text(DocPos::new(0, 1), "Z", None, false)
            .unwrap();
        let saved = write_odt(edit.document()).unwrap();
        let parts = package::unpack(&saved).unwrap();
        assert_eq!(&*parts["Object 1/content.xml"], math.as_bytes());
        assert!(std::str::from_utf8(&parts["content.xml"])
            .unwrap()
            .contains(frame));
        assert_eq!(
            EditSession::open(&saved).unwrap().full_text(),
            "aZbc\u{fffc}"
        );
    }

    #[test]
    fn text_edit_keeps_unknown_elements_and_original_style_definitions() {
        let mut parts = Parts::new();
        let content = format!(
            r#"{XML}<office:document-content {NS} xmlns:custom="urn:custom"><office:body><office:text><text:p text:style-name="Original">abc<custom:anchor custom:id="42"/>def</text:p></office:text></office:body></office:document-content>"#
        );
        let styles = format!(
            r#"{XML}<office:document-styles {NS}><office:styles><style:style style:name="Original" style:family="paragraph"><style:text-properties fo:font-weight="bold"/></style:style></office:styles></office:document-styles>"#
        );
        parts.insert("content.xml".into(), Arc::from(content.as_bytes()));
        parts.insert("styles.xml".into(), Arc::from(styles.as_bytes()));
        let mut edit = EditSession::open(&pack(parts, MIME).unwrap()).unwrap();
        edit.insert_text(DocPos::new(0, 1), "&", None, false)
            .unwrap();
        let saved = write_odt(edit.document()).unwrap();
        let parts = package::unpack(&saved).unwrap();
        assert_eq!(&*parts["styles.xml"], styles.as_bytes());
        assert_eq!(
            &*parts["content.xml"],
            content.replace("abc", "a&amp;bc").as_bytes()
        );
        assert_eq!(EditSession::open(&saved).unwrap().full_text(), "a&bcdef");
    }

    #[test]
    fn formatting_edits_rebuild_the_automatic_styles() {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "first", None, false)
            .unwrap();
        let mut edit = EditSession::open(&write_odt(edit.document()).unwrap()).unwrap();
        let look = Format {
            italic: true,
            underline: true,
            cs_font: "Amiri".into(),
            ..Default::default()
        };
        edit.insert_text(DocPos::new(0, 5), "ثان", Some(&look), false)
            .unwrap();
        let saved = write_odt(edit.document()).unwrap();
        let doc = crate::parse(&saved).unwrap();
        let Block::Paragraph(p) = &doc.blocks[0] else {
            panic!()
        };
        assert_eq!(p.runs[1].text, "ثان");
        assert!(p.runs[1].format.italic && p.runs[1].format.underline);
        assert!(!p.runs[0].format.italic);
        assert_eq!(&*p.runs[1].format.cs_font, "Amiri");
    }

    #[test]
    fn arabic_edit_preserves_package_and_stories() {
        let mut doc = EditSession::new_blank(true).document().clone();
        let mut p = paragraph("أهلا  & <عالم>\t!");
        p.format.bidi = Some(true);
        p.format.heading = 2;
        let f = &mut p.runs[0].format;
        f.bold = true;
        f.cs_font = "Amiri".into();
        f.cs_size = Some(17.);
        f.italic = true;
        f.color = Some([11, 22, 33]);
        doc.blocks[0] = Block::Paragraph(Box::new(p));
        doc.blocks.push(Block::Table(vec![vec![Cell {
            span: 2,
            rows: 1,
            fill: Some([10, 20, 30]),
            paragraphs: vec![paragraph("خلية")],
            ..Default::default()
        }]]));
        doc.header.push(paragraph("رأس"));
        doc.footer.push(paragraph("ذيل"));
        let mut parts = package::unpack(&write_odt(&doc).unwrap()).unwrap();
        parts.insert("Private/data.bin".into(), Arc::from(&b"opaque"[..]));
        let mut edit = EditSession::open(&pack(parts, MIME).unwrap()).unwrap();
        edit.insert_text(DocPos::new(0, 0), "مرحبا ", None, false)
            .unwrap();
        let saved = write_odt(edit.document()).unwrap();
        assert_eq!(&saved[8..10], &[0, 0]);
        assert_eq!(&saved[28..30], &[0, 0]);
        assert!(saved[30..].starts_with(format!("mimetype{MIME}").as_bytes()));
        let parts = package::unpack(&saved).unwrap();
        assert_eq!(&*parts["Private/data.bin"], b"opaque");
        let xml = std::str::from_utf8(&parts["content.xml"]).unwrap();
        assert!(xml.contains(r#"style:writing-mode="rl-tb""#));
        assert!(xml.contains(r#"style:font-name-complex="Amiri""#));
        for part in [
            "content.xml",
            "styles.xml",
            "meta.xml",
            "META-INF/manifest.xml",
        ] {
            package::xml(&parts[part]).unwrap();
        }
        let d = crate::parse(&saved).unwrap();
        let Block::Paragraph(p) = &d.blocks[0] else {
            panic!()
        };
        assert_eq!(p.format.bidi, Some(true));
        assert_eq!(p.format.heading, 2);
        assert_eq!(
            p.runs.iter().map(|r| r.text.as_str()).collect::<String>(),
            "مرحبا أهلا  & <عالم>\t!"
        );
        let f = &p
            .runs
            .iter()
            .find(|r| r.text.contains("أهلا"))
            .unwrap()
            .format;
        assert!(f.bold && f.italic);
        assert_eq!(&*f.cs_font, "Amiri");
        assert_eq!(f.cs_size, Some(17.));
        assert_eq!(f.color, Some([11, 22, 33]));
        let Block::Table(rows) = &d.blocks[1] else {
            panic!()
        };
        assert_eq!(rows[0][0].span, 2);
        assert_eq!(rows[0][0].fill, Some([10, 20, 30]));
        assert_eq!(rows[0][0].paragraphs[0].runs[0].text, "خلية");
        assert_eq!(d.header[0].runs[0].text, "رأس");
        assert_eq!(d.footer[0].runs[0].text, "ذيل");
        let word = crate::parse(&crate::write::write_docx(&d).unwrap()).unwrap();
        assert_eq!(word.running["word/header1.xml"][0].runs[0].text, "رأس");
        assert_eq!(word.running["word/footer1.xml"][0].runs[0].text, "ذيل");
        let Block::Table(rows) = &word.blocks[1] else {
            panic!()
        };
        assert_eq!(rows[0][0].span, 2);
        assert_eq!(rows[0][0].fill, Some([10, 20, 30]));
        assert_eq!(rows[0][0].paragraphs[0].runs[0].text, "خلية");
    }

    #[test]
    fn list_picture_and_both_note_classes_survive_two_saves() {
        let mut doc = Document::default();
        let mut p = paragraph("item");
        p.format.list = "bullet".into();
        for (id, body) in [("1", "foot"), ("end:1", "end")] {
            let mut n = paragraph(body);
            n.format.note = Some(id.into());
            p.runs.push(Run {
                text: "[1]".into(),
                format: n.format.clone(),
                picture: None,
            });
            if id == "1" {
                doc.footnotes.push(n)
            } else {
                doc.endnotes.push(n)
            }
        }
        let data: Arc<[u8]> = Arc::from(&b"\x89PNG\r\n\x1a\n"[..]);
        p.runs.push(Run {
            text: "".into(),
            format: Format::default(),
            picture: Some(Picture {
                data: Some(data.clone()),
                width: 32.,
                height: 21.,
                alt: "A & B".into(),
                ..Default::default()
            }),
        });
        doc.blocks.push(Block::Paragraph(Box::new(p)));
        for _ in 0..2 {
            let bytes = write_odt(&doc).unwrap();
            let parts = package::unpack(&bytes).unwrap();
            assert!(parts.keys().any(|s| s.starts_with("Pictures/")));
            doc = crate::parse(&bytes).unwrap();
            let Block::Paragraph(p) = &doc.blocks[0] else {
                panic!()
            };
            assert!(p.runs[0].format.generated_marker);
            assert_eq!(doc.footnotes[0].runs[0].text, "foot");
            assert_eq!(doc.endnotes[0].runs[0].text, "end");
            let image = p.runs.last().unwrap().picture.as_ref().unwrap();
            assert_eq!(image.data.as_ref(), Some(&data));
            assert_eq!(&*image.alt, "A & B");
        }
    }

    #[test]
    fn vector_part_and_image_reference_survive_odt_save() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"/>"#;
        let mut doc = Document::default();
        let mut p = paragraph("label");
        p.runs.push(Run {
            text: "\u{fffc}".into(),
            format: Format::default(),
            picture: Some(Picture {
                data: Some(Arc::from(&svg[..])),
                width: 20.,
                height: 20.,
                alt: "Logo".into(),
                ..Default::default()
            }),
        });
        doc.blocks.push(Block::Paragraph(Box::new(p)));
        let first = write_odt(&doc).unwrap();
        let mut session = EditSession::open(&first).unwrap();
        session
            .insert_text(DocPos::new(0, 1), "Z", None, false)
            .unwrap();
        let next = write_odt(session.document()).unwrap();
        for bytes in [first, next] {
            let parts = package::unpack(&bytes).unwrap();
            assert_eq!(&*parts["Pictures/Nosos1.svg"], svg);
            assert!(std::str::from_utf8(&parts["content.xml"])
                .unwrap()
                .contains(r#"xlink:href="Pictures/Nosos1.svg""#));
        }
    }
}

// SPDX-License-Identifier: MPL-2.0
//! Saving into the package a document was read from.
//!
//! The package is read again and compared with the edited document. Only the
//! paragraphs that differ are written anew, from their own markup: text keeps
//! its run, its wrappers (links, tracked changes, content controls) and every
//! property the engine does not know. What stands between the text, such as
//! bookmarks, fields and objects, keeps its place. Everything else in the
//! package is copied as it was, byte for byte.
use crate::{
    edit::{coalesce_runs, formats_match, links, waits},
    package::{unpack, xml, Parts},
    parse::{directory, link_target, main_part, parse_traced, part_rels, styles::Open, Trace},
    write::{
        abstract_list_xml, authored_levels, canonical_imported_num_id, clean_text, escape_xml_attr,
        escape_xml_text, half_points, heading_style_xml, highlight_name, infer_list_abstract_kind,
        is_safe_link, is_zero_list_id, script_name, sign_xml, table_xml, MAX_SAFE_RATIO,
        MAX_XML_ENTRY_BYTES, MAX_XML_NODES,
    },
    Block, Cell, Change, Document, Format, Origin, Paragraph, Picture, Result, Section, Sign,
    SymbolFont,
};
pub mod automation;
pub(crate) mod bookmarks;
pub mod compare;
pub mod controls;
pub(crate) mod definition;
pub(crate) mod design;
pub(crate) mod glossary;
pub(crate) mod odt_review;
pub mod organizer;
pub(crate) mod pages;
pub(crate) mod revisions;
pub mod scholar;
mod styled;
mod tables;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write as _,
    io::{Cursor, Write as _},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

type Node<'a> = roxmltree::Node<'a, 'a>;
type Rows = [Vec<Cell>];

const TRANSITIONAL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const TYPES: &str = "[Content_Types].xml";
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// Paragraph properties in schema order.
pub(crate) const PPR: [&str; 37] = [
    "pStyle",
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "framePr",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "kinsoku",
    "wordWrap",
    "overflowPunct",
    "topLinePunct",
    "autoSpaceDE",
    "autoSpaceDN",
    "bidi",
    "adjustRightInd",
    "snapToGrid",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "suppressOverlap",
    "jc",
    "textDirection",
    "textAlignment",
    "textboxTightWrap",
    "outlineLvl",
    "divId",
    "cnfStyle",
    "collapsed",
    "rPr",
    "sectPr",
    "pPrChange",
];
/// Run properties in schema order.
pub(crate) const RPR: [&str; 40] = [
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
    "rPrChange",
];

/// A change to one property element.
pub(crate) enum Op {
    /// The whole element.
    Put(&'static str, String),
    Remove(&'static str),
    /// Attributes to set and to take away, keeping the others.
    Attrs(&'static str, Vec<(&'static str, String)>, Vec<&'static str>),
}
pub(crate) const BORDER_ORDER: &[&str] = &["top", "left", "bottom", "right", "between", "bar"];
pub(crate) fn frame_ops(
    have: &Format,
    want: &Format,
    ops: &mut Vec<Op>,
    borders: impl FnOnce(Vec<Op>) -> String,
) {
    if have.frame != want.frame {
        let empty = crate::Frame::default();
        let a = have.frame.as_deref().unwrap_or(&empty);
        let b = want.frame.as_deref().unwrap_or(&empty);
        let mut changes = Vec::new();
        for (i, side) in ["top", "right", "bottom", "left", "between"]
            .into_iter()
            .enumerate()
        {
            if a.borders[i] != b.borders[i] {
                let alias = match i {
                    1 => Some("end"),
                    3 => Some("start"),
                    _ => None,
                };
                if let Some(name) = alias {
                    changes.push(Op::Remove(name))
                }
                changes.push(border_op(side, b.borders[i]));
            }
        }
        if !changes.is_empty() {
            ops.push(Op::Put("pBdr", borders(changes)));
        }
        if a.fill != b.fill || a.pattern != b.pattern {
            ops.push(shading_op(b.fill, b.pattern.as_deref()));
        }
    }
}
fn shading_op(fill: Option<crate::Color>, pattern: Option<&crate::Pattern>) -> Op {
    let (kind, ink, paper) = match pattern {
        Some(p) => (
            p.kind.to_string(),
            crate::write::hex_color(p.ink),
            crate::write::hex_color(p.paper),
        ),
        None => (
            "clear".into(),
            "auto".into(),
            fill.map_or_else(|| "auto".into(), crate::write::hex_color),
        ),
    };
    Op::Attrs(
        "shd",
        vec![("val", kind), ("color", ink), ("fill", paper)],
        vec![
            "themeColor",
            "themeTint",
            "themeShade",
            "themeFill",
            "themeFillTint",
            "themeFillShade",
        ],
    )
}
fn border_op(tag: &'static str, b: Option<crate::Border>) -> Op {
    use crate::write::{border_kind, border_size, hex_color};
    let Some(b) = b else {
        return Op::val(tag, "nil");
    };
    Op::Attrs(
        tag,
        vec![
            ("val", border_kind(&b).into()),
            ("sz", border_size(&b).to_string()),
            ("space", b.space.round().to_string()),
            ("color", hex_color(b.color)),
        ],
        vec!["themeColor", "themeTint", "themeShade"],
    )
}
impl Op {
    pub(crate) fn tag(&self) -> &'static str {
        match self {
            Op::Put(tag, _) | Op::Remove(tag) | Op::Attrs(tag, ..) => tag,
        }
    }
    pub(crate) fn val(tag: &'static str, value: &str) -> Self {
        Op::Put(tag, format!("<w:{tag} w:val=\"{value}\"/>"))
    }
    pub(crate) fn toggle(tag: &'static str, on: bool) -> Self {
        Op::Put(
            tag,
            if on {
                format!("<w:{tag}/>")
            } else {
                format!("<w:{tag} w:val=\"0\"/>")
            },
        )
    }
}

/// Merge property changes in schema order for both direct and named formatting.
fn property_list<'a>(
    raw: &str,
    namespace: &str,
    source: Option<Node<'a>>,
    tag: &str,
    order: &[&str],
    ops: Vec<Op>,
) -> String {
    if ops.is_empty() {
        return source.map_or(String::new(), |n| raw[n.range()].to_owned());
    }
    let rank = |tag: &str| order.iter().position(|t| *t == tag).unwrap_or(usize::MAX);
    let mut children: Vec<(Option<&str>, Node<'a>, String)> = vec![];
    for n in source
        .into_iter()
        .flat_map(|s| s.children())
        .filter(|n| n.is_element())
    {
        children.push((
            match n.tag_name().namespace() {
                Some(crate::typography::W14) => Some(if name(n) == "shadow" {
                    "w14:shadow"
                } else {
                    name(n)
                }),
                Some(ns) if ns == namespace => Some(name(n)),
                _ => None,
            },
            n,
            raw[n.range()].to_owned(),
        ))
    }
    let mut list: Vec<(usize, Option<String>, Option<Node<'a>>, String)> = children
        .into_iter()
        .map(|(tag, n, raw)| {
            (
                tag.map_or(usize::MAX - 1, rank),
                tag.map(str::to_owned),
                Some(n),
                raw,
            )
        })
        .collect();
    for op in ops {
        let tag = op.tag();
        let found = list.iter().position(|(_, t, ..)| t.as_deref() == Some(tag));
        let xml = match op {
            Op::Remove(_) => {
                if let Some(i) = found {
                    list.remove(i);
                }
                continue;
            }
            Op::Put(_, xml) => xml,
            Op::Attrs(_, set, gone) => {
                let old = found.and_then(|i| list[i].2);
                // Keep the original element and its namespace declarations, extension
                // children and unknown attributes, even on a changed property.
                let mut attributes = String::new();
                for (key, value) in &set {
                    let _ = write!(attributes, " w:{key}=\"");
                    escape_xml_attr(value, &mut attributes);
                    attributes.push('"')
                }
                if let Some(n) = old {
                    let source = &raw[n.range()];
                    let mut edits = vec![];
                    for a in n.attributes() {
                        if a.namespace() == Some(namespace)
                            && (gone.contains(&a.name()) || set.iter().any(|s| s.0 == a.name()))
                        {
                            let start = a.range().start - n.range().start;
                            let end = a.range().end - n.range().start;
                            edits.push((source[..start].trim_end().len()..end, String::new()));
                        }
                    }
                    let at = source[..element_head(source)]
                        .trim_end_matches(['>', '/'])
                        .len();
                    edits.push((at..at, attributes));
                    splice(source, edits)
                } else {
                    format!("<w:{tag}{attributes}/>")
                }
            }
        };
        match found {
            Some(i) => list[i].3 = xml,
            None => {
                let at = list
                    .iter()
                    .position(|(r, ..)| *r > rank(tag))
                    .unwrap_or(list.len());
                list.insert(at, (rank(tag), Some(tag.to_owned()), None, xml))
            }
        }
    }
    if list.is_empty() {
        return String::new();
    }
    let (mut out, close) = match source {
        Some(n) => (start_tag(&raw[n.range()]), end_tag(&raw[n.range()])),
        None => (format!("<w:{tag}>"), format!("</w:{tag}>")),
    };
    for (.., raw) in list {
        out.push_str(&raw)
    }
    out + &close
}

/// A body block, or a paragraph of a table cell.
#[derive(Clone, Copy)]
enum Piece<'b> {
    Paragraph(&'b Paragraph),
    Table(&'b Rows),
    Break,
}
fn pieces(blocks: &[Block]) -> Vec<Piece<'_>> {
    blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => Piece::Paragraph(p),
            Block::Table(rows) => Piece::Table(rows),
            Block::Break => Piece::Break,
        })
        .collect()
}

/// A paragraph or a table of the source, and what the reader made of it.
#[derive(Clone)]
struct Unit<'b> {
    range: Range<usize>,
    paragraph: u32,
    read: Vec<Piece<'b>>,
}

/// One step of a paragraph's content, for comparing the source and the edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    /// A character and the number of its run.
    Char(char, u32),
    /// The same for a sign the file names by its font and code: many that
    /// nobody knows look alike. Only [`by_sign`] makes these.
    Sign(u32, u32),
    PageBreak,
    Object(u32),
    /// A field without a result, by the number of the run it is to have.
    EmptyField(u32),
    /// The end of a paragraph, by its number.
    End(u32),
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Begin,
    Separate,
    End,
    Instruction,
    Start(&'static str),
    Stop(&'static str),
    /// Only a hint of the last program, such as a spelling mark.
    Hint,
    /// Source XML represented by one or more graphics in the parsed document.
    Graphic(usize),
    Other,
}

enum Kind {
    /// Characters of one text element, a tab or a line break.
    Text,
    Object,
    /// Not text: kept where it is.
    Mark(Mark),
    /// Keeps a content control in place once its text is gone, or a simple
    /// field that has none.
    Holder,
}
struct Item<'a> {
    path: Rc<Vec<usize>>,
    run: Option<Node<'a>>,
    node: Node<'a>,
    kind: Kind,
    /// Its first token, and how many it has.
    at: usize,
    len: usize,
    /// The items of its run.
    siblings: Range<usize>,
    /// The text leaf it was read from.
    leaf: usize,
    paragraph: u32,
}
/// An element around runs: a link, a tracked change, a content control.
struct Wrapper<'a> {
    open: &'a str,
    close: String,
    tag: &'a str,
    link: Option<Arc<str>>,
    /// What a simple field shows.
    field: &'a str,
}
#[derive(Clone, PartialEq)]
enum Around {
    Source(usize),
    Link(String),
    /// Text typed here, inside a tracked insertion of the source: it is an
    /// insertion of the one who typed it.
    Mine(Arc<str>),
}

/// Content on its way out, in the order it is written.
struct Out {
    art: Option<crate::typography::Warp>,
    around: Vec<Around>,
    /// Close a generated caption bookmark immediately after its SEQ field.
    end_caption: bool,
    /// Where the source run starts, and the run properties to write.
    run: Option<(Option<usize>, Rc<String>)>,
    /// The item of the source this was, if it was one.
    item: Option<usize>,
    /// How many of the item's tokens are in it.
    count: usize,
    /// Escaped characters of one text element, or markup.
    text: bool,
    xml: String,
}

#[derive(Clone, Copy)]
struct NewToken<'b> {
    token: Token,
    format: &'b Format,
    /// The result of a new page field.
    field: Option<&'b str>,
    picture: Option<&'b Picture>,
}
/// Blocks written as one paragraph.
struct Group<'b> {
    id: u32,
    format: Option<&'b Format>,
    tokens: Vec<NewToken<'b>>,
    /// The last block of it was a page break inside the paragraph.
    open: bool,
    sections: Vec<usize>,
}
enum Output<'b> {
    Group(Group<'b>),
    NewTable(&'b Rows, Vec<usize>),
    /// The table of the source this bucket starts with.
    Table(&'b Rows, Vec<usize>),
}

/// A field or a bookmark around text that is still there.
enum Kept {
    /// Its instruction, and the letters it shows.
    Field(String, String),
    Bookmark(String),
}

struct Saver<'a> {
    raw: &'a str,
    tree: &'a roxmltree::Document<'a>,
    namespace: &'a str,
    trace: &'a Trace,
    live_graphics: HashSet<usize>,
    read: &'a Document,
    doc: &'a Document,
    parts: &'a Parts,
    directory: String,
    rels: HashMap<String, Arc<str>>,
    elements: HashMap<usize, Node<'a>>,
    plain: Format,
    /// Paragraphs whose own start tag has been written.
    started: HashSet<u32>,
    reopened: HashSet<usize>,
    edits: Vec<(Range<usize>, String)>,
    links: Vec<(String, String)>,
    /// The pictures as they were read, by the number of their object.
    pictures: HashMap<u32, &'a Picture>,
    /// The fields without a result as they were read, by the number of their
    /// run. One that is not among them was never shown, so it is not deleted.
    waiting: HashSet<u32>,
    /// New images: the relationship, the part and what is in it.
    media: Vec<(String, String, Arc<[u8]>)>,
    art: Vec<crate::artwork::Part>,
    replacements: BTreeMap<String, Vec<u8>>,
    /// The last number given to a drawing; zero until one is needed.
    drawing: u32,
    strict: bool,
    /// The addresses links of the source lead to.
    known: HashSet<Arc<str>>,
    /// The fields and bookmarks that must be in the saved file.
    kept: Vec<Kept>,
    /// Rows and cells of the file that are still in their table, by where
    /// they start, and the marks that go with those that are not.
    placed: HashSet<usize>,
    unmarked: HashSet<usize>,
    /// The comments whose mark was in one of those that are not.
    uncommented: HashSet<&'a str>,
    lists: Vec<(String, String)>,
    abstracts: String,
    numbers: String,
    headings: [Option<String>; 7],
    styles: String,
    /// The styles of the document, to see what each says.
    sheet: RefCell<Open<'a>>,
    /// The ids of the styles that text was given here.
    used: HashSet<Arc<str>>,
    /// What the style of each paragraph being written says, for those that
    /// were given one.
    goals: Vec<Option<Rc<Format>>>,
    /// The names of the bookmarks written here, in small letters.
    bookmarked: HashSet<String>,
    /// A new cell of a table of the file is being written.
    in_cell: bool,
    /// The next free number for a tracked change; zero until it is needed.
    next_id: u64,
    /// The file asks that changes carry no name, as Word's "remove personal
    /// information from file properties on save" does.
    nameless: bool,
    /// The file asks that changes carry no time.
    timeless: bool,
}

/// The format of text that asks for nothing.
fn plain() -> &'static Format {
    static PLAIN: std::sync::OnceLock<Format> = std::sync::OnceLock::new();
    PLAIN.get_or_init(Format::default)
}
fn name<'a>(n: Node<'a>) -> &'a str {
    n.tag_name().name()
}
fn find<'a>(n: Node<'a>, tag: &str) -> Option<Node<'a>> {
    n.children().find(|c| name(*c) == tag)
}
fn attribute<'a>(n: Node<'a>, key: &str) -> &'a str {
    n.attributes()
        .find(|a| a.name() == key)
        .map_or("", |a| a.value())
}
/// Whether an element such as `w:keepNext` turns its setting on.
fn on(n: Node<'_>) -> bool {
    !matches!(attribute(n, "val"), "0" | "false" | "off")
}
/// The start tag at the beginning of `raw`, as one that has content.
pub(crate) fn start_tag(raw: &str) -> String {
    let mut quote = None;
    for (i, b) in raw.bytes().enumerate() {
        match (quote, b) {
            (None, b'"' | b'\'') => quote = Some(b),
            (Some(q), _) if q == b => quote = None,
            (None, b'>') => {
                let tag = raw[..i].trim_end_matches('/').trim_end();
                return format!("{tag}>");
            }
            _ => (),
        }
    }
    raw.to_owned()
}
/// The end tag that closes the element at the beginning of `raw`.
pub(crate) fn end_tag(raw: &str) -> String {
    let name = raw[1..]
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | '>'))
        .next()
        .unwrap_or_default();
    format!("</{name}>")
}

/// Whether two paragraph formats say the same of the paragraph itself.
pub(crate) fn same_paragraph_format(a: &Format, b: &Format) -> bool {
    a.frame == b.frame
        && a.text_frame == b.text_frame
        && a.heading == b.heading
        && a.keep == b.keep
        && a.keep_lines == b.keep_lines
        && a.suppress_line_numbers == b.suppress_line_numbers
        && a.suppress_auto_hyphens == b.suppress_auto_hyphens
        && a.auto_space_de == b.auto_space_de
        && a.auto_space_dn == b.auto_space_dn
        && widows(a) == widows(b)
        && a.page_break == b.page_break
        && (a.list == b.list || is_no_list(&a.list) && is_no_list(&b.list))
        && a.level == b.level
        && a.bidi == b.bidi
        && a.align == b.align
        && a.tab_stops == b.tab_stops
        && a.tab_clears == b.tab_clears
        && a.indent == b.indent
        && a.spacing == b.spacing
        && a.auto_spacing == b.auto_spacing
        && at_least(a) == at_least(b)
        && a.bookmarks == b.bookmarks
        && a.mark == b.mark
        && a.restyled == b.restyled
        && (!a.restyled || a.style_id == b.style_id)
}
/// Whether the first and last lines may not stand alone, as when nothing is said.
fn widows(f: &Format) -> bool {
    f.widow_control.unwrap_or(true)
}
/// Whether the height of a line is the least one, where it is in points.
fn at_least(f: &Format) -> bool {
    f.line_rule_at_least && f.spacing[2].is_some_and(|v| v >= 0.)
}
fn is_no_list(list: &str) -> bool {
    list.is_empty() || is_zero_list_id(list)
}
fn same_graphics(a: &Format, b: &Format) -> bool {
    let ga = a.graphics.as_deref().unwrap_or(&[]);
    let gb = b.graphics.as_deref().unwrap_or(&[]);
    ga.len() == gb.len()
        && ga.iter().zip(gb).all(|(x, y)| {
            x.source_id == y.source_id && x.placeholder.is_some() == y.placeholder.is_some()
        })
}
fn same_paragraph(a: &Paragraph, b: &Paragraph) -> bool {
    let written = |p: &Paragraph| {
        coalesce_runs(
            p.runs
                .iter()
                .filter(|r| !r.format.generated_marker)
                .cloned()
                .collect(),
        )
    };
    a.format.source == b.format.source
        && same_paragraph_format(&a.format, &b.format)
        && same_graphics(&a.format, &b.format)
        && {
            let (a, b) = (written(a), written(b));
            a.len() == b.len()
                && a.iter().zip(&b).all(|(a, b)| {
                    a.text == b.text
                        && a.picture == b.picture
                        && formats_match(&a.format, &b.format)
                })
        }
}
fn same_piece(a: &Piece<'_>, b: &Piece<'_>) -> bool {
    match (a, b) {
        (Piece::Paragraph(a), Piece::Paragraph(b)) => same_paragraph(a, b),
        (Piece::Break, Piece::Break) => true,
        (Piece::Table(a), Piece::Table(b)) => {
            same_table_layout(a, b)
                && a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| {
                    a.header_row == b.header_row
                        && a.paragraphs.len() == b.paragraphs.len()
                        && a.paragraphs
                            .iter()
                            .zip(&b.paragraphs)
                            .all(|(a, b)| same_paragraph(a, b))
                })
        }
        _ => false,
    }
}
fn same_table_layout(a: &Rows, b: &Rows) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.len() == b.len()
                && a.iter().zip(b).all(|(a, b)| {
                    a.origin.same(&b.origin)
                        && a.origin.tracks == b.origin.tracks
                        && a.origin.keep == b.origin.keep
                        && a.row_height == b.row_height
                        && a.origin.table_margins == b.origin.table_margins
                        && a.cell_margins == b.cell_margins
                        && a.origin.custom_margins == b.origin.custom_margins
                        && a.span == b.span
                        && a.rows == b.rows
                        && a.continuation == b.continuation
                        && a.width == b.width
                        && a.relative_width == b.relative_width
                        && a.table_width == b.table_width
                        && a.fill == b.fill
                        && a.border == b.border
                        && a.sides == b.sides
                        && a.mirrored == b.mirrored
                })
        })
}
fn text_of(paragraphs: &[Paragraph]) -> impl Iterator<Item = &str> {
    paragraphs
        .iter()
        .flat_map(|p| p.runs.iter().map(|r| r.text.as_str()).chain(["\n"]))
}
/// The document's text and structure, as the reader gives them back. A page
/// break ends the paragraph it is in, so the two ways to write one are alike.
/// `holders` adds the empty paragraphs a save needs to end a section after a
/// table, or a second one at the same place.
///
/// Text with a link is between marks that name the address, when it is one that
/// is written: `known` are the addresses the file had already.
fn outline(doc: &Document, holders: bool, known: &HashSet<Arc<str>>) -> String {
    let paragraph = |p: &Paragraph, out: &mut String| {
        let mut last = None;
        for r in p.runs.iter().filter(|r| !r.format.generated_marker) {
            let mut text = String::new();
            if let Some(id) = &r.format.note {
                text.push_str(&format!("[{id}]"));
            } else {
                clean_text(&r.text, &mut text);
            }
            let link = r.format.link.as_ref().filter(|l| writes_link(l, known));
            if !text.is_empty() && r.format.object == 0 && link != last {
                out.push('\u{5}');
                // A new link is written with these two letters escaped.
                out.push_str(&link.map_or("", |l| l).replace("{}", "%7B%7D"));
                out.push('\u{6}');
                last = link
            }
            out.push_str(&text)
        }
    };
    let mut out = String::new();
    for (i, block) in doc.blocks.iter().enumerate() {
        match block {
            Block::Paragraph(p) => {
                paragraph(p, &mut out);
                out.push('\u{1}')
            }
            Block::Break => out.push('\u{c}'),
            Block::Table(rows) => {
                for row in rows {
                    out.push('\u{2}');
                    for cell in row {
                        out.push('\u{3}');
                        for p in &cell.paragraphs {
                            paragraph(p, &mut out);
                            out.push('\u{1}')
                        }
                    }
                }
                out.push('\u{4}')
            }
        }
        if holders {
            let ends = doc.sections.iter().filter(|(end, _)| *end == i + 1);
            let carried = usize::from(!matches!(block, Block::Table(_)));
            for _ in 0..ends.count().saturating_sub(carried) {
                out.push('\u{1}')
            }
        }
    }
    out.replace("\u{1}\u{c}", "\u{c}")
}

/// Whether a link is written into the file: to a web or mail address, or to
/// whatever the file already leads to.
fn writes_link(url: &Arc<str>, known: &HashSet<Arc<str>>) -> bool {
    is_safe_link(url) || known.contains(url)
}
/// The addresses the text of a document leads to.
fn links_of(doc: &Document) -> HashSet<Arc<str>> {
    let out = std::cell::RefCell::new(HashSet::new());
    doc.any_paragraph(|p| {
        let links = p.runs.iter().filter_map(|r| r.format.link.clone());
        out.borrow_mut().extend(links);
        false
    });
    out.into_inner()
}

/// A character that stands for a sign, told apart from the other signs that
/// look the same and from the character itself.
fn by_sign<'s>(
    token: Token,
    sign: Option<&'s Sign>,
    numbers: &mut HashMap<&'s Sign, u32>,
) -> Token {
    match (token, sign) {
        (Token::Char(c, run), Some(sign)) if sign.shown == c => {
            let next = numbers.len() as u32;
            Token::Sign(*numbers.entry(sign).or_insert(next), run)
        }
        _ => token,
    }
}

/// Text of the result of a field, told apart from text typed beside it: that
/// has the number of the same run, but it is not what the file has there.
fn by_field(token: Token, format: &Format) -> Token {
    const RESULT: u32 = 1 << 31;
    let result = format.complex_field != 0 || format.simple_field != 0;
    match token {
        Token::Char(c, run) if result && run != 0 => Token::Char(c, run | RESULT),
        Token::Sign(sign, run) if result && run != 0 => Token::Sign(sign, run | RESULT),
        _ => token,
    }
}

/// The longest run of equal tokens, as the source token of each new one.
/// Shared ends are matched first. The rest is compared in full when it is not
/// too different, and piece by piece when it is: between the objects and the
/// ends of paragraphs, and there run by run.
fn align(old: &[Token], new: &[NewToken<'_>]) -> Vec<Option<usize>> {
    let mut out = vec![None; new.len()];
    if align_closely(old, new, 0, 0, &mut out) {
        return out;
    }
    let fixed = |t: &Token| matches!(t, Token::Object(_) | Token::EmptyField(_) | Token::End(_));
    let (mut at, mut from) = (0, 0);
    loop {
        // The next object or paragraph end that both have.
        let next = (from..new.len())
            .filter(|j| fixed(&new[*j].token))
            .find_map(|j| {
                let found = old[at..].iter().position(|t| *t == new[j].token)?;
                Some((at + found, j))
            });
        let (i, j) = next.unwrap_or((old.len(), new.len()));
        align_runs(&old[at..i], &new[from..j], at, from, &mut out);
        if next.is_none() {
            return out;
        }
        out[j] = Some(i);
        (at, from) = (i + 1, j + 1)
    }
}
/// Whether a token is of the new result of a field.
fn is_result(t: &NewToken<'_>) -> bool {
    t.format.stands_in
        && (t.format.complex_field != 0 || t.format.simple_field != 0)
        && matches!(t.token, Token::Char(..) | Token::Sign(..))
}
/// The run a token is text of; zero for a page break or typed text.
fn run_of(token: &Token) -> u32 {
    match token {
        Token::Char(_, run) | Token::Sign(_, run) | Token::EmptyField(run) => *run,
        _ => 0,
    }
}
/// [`align`] for text that changed in many places. What is left of a run is
/// compared with that run alone, so no change to one touches another.
fn align_runs(
    old: &[Token],
    new: &[NewToken<'_>],
    old_at: usize,
    new_at: usize,
    out: &mut [Option<usize>],
) {
    if align_closely(old, new, old_at, new_at, out) {
        return;
    }
    let mut at = 0;
    let mut j = 0;
    for part in new.chunk_by(|a, b| run_of(&a.token) == run_of(&b.token)) {
        let from = j;
        j += part.len();
        let run = run_of(&part[0].token);
        let same = |t: &Token| match run {
            0 => *t == part[0].token,
            _ => run_of(t) == run,
        };
        let Some(start) = old[at..].iter().position(same).map(|i| at + i) else {
            continue;
        };
        let end = start + old[start..].iter().take_while(|t| same(t)).count();
        if align_closely(&old[start..end], part, old_at + start, new_at + from, out) {
            at = end;
            continue;
        }
        // Text that stays is there as it was, between what was replaced.
        at = start;
        let mut k = from;
        for piece in part.chunk_by(|a, b| a.format.stands_in == b.format.stands_in) {
            let first = k;
            k += piece.len();
            if piece[0].format.stands_in {
                continue;
            }
            let found = old[at..end]
                .windows(piece.len())
                .position(|w| w.iter().zip(piece).all(|(a, b)| *a == b.token));
            let Some(found) = found else { break };
            for n in 0..piece.len() {
                out[new_at + first + n] = Some(old_at + at + found + n)
            }
            at += found + piece.len()
        }
        at = end
    }
}
/// Compare in full, after Myers. Gives false, with nothing noted, when the
/// two are too different for that.
fn align_closely(
    old: &[Token],
    new: &[NewToken<'_>],
    old_at: usize,
    new_at: usize,
    all: &mut [Option<usize>],
) -> bool {
    // The new result of a field is written in one piece, even where it has a
    // letter of the old one. A field that is an object stays that object.
    align_by(old, new, old_at, new_at, all, |a, b| {
        *a == b.token && !is_result(b)
    })
}

/// Bounded Myers alignment shared by package patches and document review.
fn align_by<A, B>(
    old: &[A],
    new: &[B],
    old_at: usize,
    new_at: usize,
    all: &mut [Option<usize>],
    equal: impl Fn(&A, &B) -> bool,
) -> bool {
    const MAX_DIFFERENCE: usize = 1500;
    let mut out = vec![None; new.len()];
    let done = |out: Vec<Option<usize>>, all: &mut [Option<usize>]| {
        for (to, i) in all[new_at..].iter_mut().zip(out) {
            *to = i.map(|i| old_at + i)
        }
        true
    };
    let mut head = 0;
    while head < old.len() && head < new.len() && equal(&old[head], &new[head]) {
        out[head] = Some(head);
        head += 1
    }
    let mut tail = 0;
    while tail < old.len() - head
        && tail < new.len() - head
        && equal(&old[old.len() - 1 - tail], &new[new.len() - 1 - tail])
    {
        out[new.len() - 1 - tail] = Some(old.len() - 1 - tail);
        tail += 1
    }
    let a = &old[head..old.len() - tail];
    let b = &new[head..new.len() - tail];
    if a.is_empty() || b.is_empty() {
        return done(out, all);
    }
    // Myers' greedy comparison, keeping each step's frontier to walk back.
    let (n, m) = (a.len() as isize, b.len() as isize);
    let max = (a.len() + b.len()).min(MAX_DIFFERENCE);
    let offset = max as isize + 1;
    let mut frontier = vec![0isize; 2 * max + 3];
    let mut steps: Vec<Vec<isize>> = vec![];
    let mut found = false;
    'search: for d in 0..=max as isize {
        steps.push(frontier[(offset - d - 1) as usize..=(offset + d + 1) as usize].to_vec());
        for k in (-d..=d).step_by(2) {
            let at = (k + offset) as usize;
            let mut x = if k == -d || k != d && frontier[at - 1] < frontier[at + 1] {
                frontier[at + 1]
            } else {
                frontier[at - 1] + 1
            };
            while x < n && x - k < m && equal(&a[x as usize], &b[(x - k) as usize]) {
                x += 1
            }
            frontier[at] = x;
            if x >= n && x - k >= m {
                found = true;
                break 'search;
            }
        }
    }
    if !found {
        return false;
    }
    let (mut x, mut y) = (n, m);
    for d in (0..steps.len() as isize).rev() {
        let step = &steps[d as usize];
        let get = |k: isize| step[(k + d + 1) as usize];
        let k = x - y;
        let previous = if k == -d || k != d && get(k - 1) < get(k + 1) {
            k + 1
        } else {
            k - 1
        };
        let (px, py) = if d == 0 {
            (0, 0)
        } else {
            (get(previous), get(previous) - previous)
        };
        while x > px && y > py {
            x -= 1;
            y -= 1;
            out[head + y as usize] = Some(head + x as usize)
        }
        (x, y) = (px, py)
    }
    done(out, all)
}

/// A fresh paragraph's tokens. An object is one, whatever text stands for it.
fn push_tokens<'b>(p: &'b Paragraph, out: &mut Vec<NewToken<'b>>) {
    let runs: Vec<_> = p
        .runs
        .iter()
        .filter(|r| !r.format.generated_marker)
        .filter(|r| !r.text.is_empty() || r.picture.is_some() || waits(r))
        .collect();
    for group in runs.chunk_by(|a, b| a.format.object != 0 && a.format.object == b.format.object) {
        let first = group[0];
        if first.format.object != 0 {
            out.push(NewToken {
                token: Token::Object(first.format.object),
                format: &first.format,
                field: (first.format.field.is_some() || first.format.field_code.is_some())
                    .then_some(first.text.as_str()),
                picture: group.iter().find_map(|r| r.picture.as_ref()),
            });
            continue;
        }
        if waits(first) {
            out.push(NewToken {
                token: Token::EmptyField(first.format.run),
                format: &first.format,
                field: None,
                picture: None,
            })
        }
        for c in first.text.chars() {
            out.push(NewToken {
                token: if c == '\u{c}' {
                    Token::PageBreak
                } else {
                    Token::Char(c, first.format.run)
                },
                format: &first.format,
                field: None,
                picture: None,
            })
        }
    }
}

impl<'a> Saver<'a> {
    fn slice(&self, n: Node<'_>) -> &'a str {
        &self.raw[n.range()]
    }
    fn is_main(&self, n: Node<'_>) -> bool {
        n.tag_name().namespace() == Some(self.namespace)
    }
    fn base(&self, paragraph: u32) -> &Format {
        (paragraph as usize)
            .checked_sub(1)
            .and_then(|i| self.trace.paragraphs.get(i))
            .map_or(&self.plain, |(_, f)| f)
    }
    fn paragraph_node(&self, paragraph: u32) -> Option<Node<'a>> {
        let (range, _) = self
            .trace
            .paragraphs
            .get((paragraph as usize).checked_sub(1)?)?;
        self.elements.get(&range.start).copied()
    }

    /// Compare a list of blocks with the source's, and write what differs.
    /// `ends` gives the sections of the source that end at each block.
    fn blocks(&mut self, units: &[Unit<'a>], new: &[Piece<'a>], ends: &[Vec<usize>]) -> Result<()> {
        if units.is_empty() {
            return if new.is_empty() {
                Ok(())
            } else {
                Err("the document uses markup that cannot be edited safely")
            };
        }
        let mut of = HashMap::new();
        // A table that kept none of its first cells has some that look so.
        let mut tables = HashMap::new();
        for (i, unit) in units.iter().enumerate() {
            if unit.paragraph != 0 {
                of.insert(unit.paragraph, i);
            }
            for piece in &unit.read {
                if let Piece::Table(rows) = piece {
                    for cell in rows.iter().flatten() {
                        tables.insert(cell.origin.cell, i);
                        for p in &cell.paragraphs {
                            of.insert(p.format.source, i);
                        }
                    }
                }
            }
        }
        let unit_of = |piece: &Piece<'_>| match piece {
            Piece::Paragraph(p) => of
                .get(&p.format.source)
                .copied()
                .filter(|u| units[*u].paragraph == p.format.source),
            Piece::Table(rows) => rows
                .iter()
                .flatten()
                .filter(|c| c.origin.cell != 0)
                .find_map(|c| tables.get(&c.origin.cell).copied())
                .filter(|u| units[*u].paragraph == 0),
            Piece::Break => None,
        };
        // A chapter move permutes source paragraphs and tables. Keep removed
        // units in their slots so the ordinary deletion logic still sees them.
        let reordered;
        let original = units;
        let moved = !new.iter().filter_map(unit_of).is_sorted();
        let units = if moved {
            let mut seen = HashSet::new();
            let order: Vec<_> = new
                .iter()
                .filter_map(unit_of)
                .filter(|i| seen.insert(*i))
                .collect();
            let mut next = order.into_iter();
            reordered = units
                .iter()
                .enumerate()
                .map(|(i, u)| {
                    if seen.contains(&i) {
                        units[next.next().unwrap()].clone()
                    } else {
                        u.clone()
                    }
                })
                .collect::<Vec<_>>();
            &reordered[..]
        } else {
            units
        };
        let positions: HashMap<_, _> = if moved {
            units
                .iter()
                .enumerate()
                .map(|(i, u)| (u.range.start, i))
                .collect()
        } else {
            HashMap::new()
        };
        let unit_of = |piece: &Piece<'_>| {
            let i = unit_of(piece)?;
            if moved {
                positions.get(&original[i].range.start).copied()
            } else {
                Some(i)
            }
        };
        // Blocks now follow the order of the source slots. A page break has no number, so
        // it takes the next unused one of the source, if one is due here.
        let mut upcoming = vec![units.len() - 1; new.len() + 1];
        for i in (0..new.len()).rev() {
            upcoming[i] = unit_of(&new[i]).unwrap_or(upcoming[i + 1])
        }
        let mut breaks: Vec<usize> = units
            .iter()
            .map(|u| u.read.iter().filter(|p| matches!(p, Piece::Break)).count())
            .collect();
        let mut slots: Vec<Option<usize>> = vec![];
        let mut own = vec![false; new.len()];
        let mut current: Option<usize> = None;
        for (i, piece) in new.iter().enumerate() {
            match piece {
                Piece::Paragraph(_) => {
                    if let Some(u) = unit_of(piece).filter(|u| current.is_none_or(|c| *u >= c)) {
                        current = Some(u);
                        own[i] = true
                    }
                }
                Piece::Table(_) => {
                    if let Some(u) = unit_of(piece).filter(|u| current.is_none_or(|c| *u > c)) {
                        current = Some(u);
                        own[i] = true
                    }
                }
                Piece::Break => {
                    let here = current.filter(|c| breaks[*c] > 0).or_else(|| {
                        let from = current.map_or(0, |c| c + 1);
                        (from..=upcoming[i].min(units.len() - 1)).find(|u| {
                            breaks[*u] > 0 && matches!(units[*u].read.first(), Some(Piece::Break))
                        })
                    });
                    if let Some(u) = here {
                        breaks[u] -= 1;
                        current = Some(u);
                        own[i] = true
                    }
                }
            }
            slots.push(current)
        }
        // Each used unit takes the blocks up to the next used one, and the
        // unused units after it. Those before the first go with the first.
        let mut used: Vec<usize> = slots.iter().copied().flatten().collect();
        used.dedup();
        let first = used.first().copied().unwrap_or(0);
        if used.is_empty() {
            used.push(0)
        }
        // If any paragraph holds a graphic whose source `<w:pict>` lives in
        // another unit, merge the spanning paragraph buckets so `place` sees both.
        let has_source_graphics = new.iter().any(|piece| {
            matches!(
                piece,
                Piece::Paragraph(p)
                    if p.format
                        .graphics
                        .as_deref()
                        .is_some_and(|gs| gs.iter().any(|g| g.source_id != 0))
            )
        });
        let mut merge = has_source_graphics;
        while merge {
            merge = false;
            let mut slot_pos = 0usize;
            for idx in 0..used.len() {
                let base = used[idx];
                let from = if idx == 0 { 0 } else { base };
                let to = used.get(idx + 1).copied().unwrap_or(units.len());
                let b_start = slot_pos;
                while slot_pos < slots.len() && slots[slot_pos].unwrap_or(first) == base {
                    slot_pos += 1;
                }
                for piece in &new[b_start..slot_pos] {
                    let Piece::Paragraph(p) = piece else {
                        continue;
                    };
                    for gr in p.format.graphics.as_deref().unwrap_or(&[]) {
                        if gr.source_id == 0 {
                            continue;
                        }
                        let source = original
                            .partition_point(|u| u.range.start <= gr.source_id)
                            .saturating_sub(1);
                        let cand = if moved {
                            positions[&original[source].range.start]
                        } else {
                            source
                        };
                        let owner_unit = if units
                            .get(cand)
                            .is_some_and(|u| u.range.contains(&gr.source_id))
                        {
                            cand
                        } else if let Some(found) =
                            units.iter().position(|u| u.range.contains(&gr.source_id))
                        {
                            found
                        } else {
                            continue;
                        };
                        if owner_unit < from || owner_unit >= to {
                            let target_idx =
                                used.partition_point(|&u| u <= owner_unit).saturating_sub(1);
                            let lo = idx.min(target_idx);
                            let hi = idx.max(target_idx);
                            let span_from = if lo == 0 { 0 } else { used[lo] };
                            let span_to = used.get(hi + 1).copied().unwrap_or(units.len());
                            if lo < hi && units[span_from..span_to].iter().all(|u| u.paragraph != 0)
                            {
                                let keep_base = used[lo];
                                let drop_bases: Vec<usize> = used.drain(lo + 1..=hi).collect();
                                for v in slots.iter_mut().flatten() {
                                    if drop_bases.contains(v) {
                                        *v = keep_base;
                                    }
                                }
                                merge = true;
                                break;
                            }
                        }
                    }
                    if merge {
                        break;
                    }
                }
                if merge {
                    break;
                }
            }
        }
        let mut slot_pos = 0usize;
        for (i, &base) in used.iter().enumerate() {
            let from = if i == 0 { 0 } else { base };
            let to = used.get(i + 1).copied().unwrap_or(units.len());
            let b_start = slot_pos;
            while slot_pos < slots.len() && slots[slot_pos].unwrap_or(first) == base {
                slot_pos += 1;
            }
            let blocks = b_start..slot_pos;
            let unit = &units[base];
            let sections = |b: usize| ends.get(b).map_or(&[][..], |v| v);
            let ended: Vec<usize> = (0..self.trace.sections.len())
                .filter(|s| unit.paragraph != 0 && self.trace.sections[*s] == unit.paragraph)
                .collect();
            let unchanged = from == base
                && to == base + 1
                && blocks.len() == unit.read.len()
                && new[blocks.clone()]
                    .iter()
                    .zip(&unit.read)
                    .all(|(a, b)| same_piece(a, b))
                && blocks.clone().all(|b| {
                    if b + 1 == blocks.end {
                        sections(b) == ended
                    } else {
                        sections(b).is_empty()
                    }
                });
            let edit_start = self.edits.len();
            if !unchanged {
                self.bucket(
                    units,
                    from..to,
                    base,
                    &new[blocks.clone()],
                    &own[blocks.clone()],
                    |b| sections(blocks.start + b).to_vec(),
                )?
            }
            if moved {
                // Apply edits locally before putting the complete XML into its
                // destination slot. Relationships and untouched runs stay intact.
                let mut changes = vec![Vec::new(); to - from];
                for (range, text) in self.edits.drain(edit_start..) {
                    let owner = if range.start >= unit.range.start && range.end <= unit.range.end {
                        base
                    } else {
                        (from..to)
                            .find(|&j| units[j].range == range)
                            .ok_or("invalid chapter move")?
                    };
                    let offset = units[owner].range.start;
                    changes[owner - from].push((range.start - offset..range.end - offset, text));
                }
                for (j, edits) in (from..to).zip(changes) {
                    let source = units[j].range.clone();
                    let dest = original[j].range.clone();
                    if source != dest || !edits.is_empty() {
                        self.edits.push((dest, splice(&self.raw[source], edits)));
                    }
                }
            }
        }
        Ok(())
    }

    fn bucket(
        &mut self,
        units: &[Unit<'a>],
        range: Range<usize>,
        base: usize,
        new: &[Piece<'a>],
        own: &[bool],
        sections: impl Fn(usize) -> Vec<usize>,
    ) -> Result<()> {
        let mut outputs: Vec<Output<'a>> = vec![];
        for (i, piece) in new.iter().enumerate() {
            let ends = sections(i);
            match piece {
                Piece::Paragraph(p) => {
                    let mut tokens = vec![];
                    push_tokens(p, &mut tokens);
                    if let Some(Output::Group(g)) = outputs.last_mut() {
                        if g.open
                            && own[i]
                            && g.id == p.format.source
                            && !tokens.is_empty()
                            && same_paragraph_format(g.format.unwrap_or(self.base(g.id)), &p.format)
                        {
                            g.open = false;
                            g.format.get_or_insert(&p.format);
                            g.tokens.append(&mut tokens);
                            g.sections = ends;
                            continue;
                        }
                    }
                    outputs.push(Output::Group(Group {
                        id: p.format.source,
                        format: Some(&p.format),
                        tokens,
                        open: false,
                        sections: ends,
                    }))
                }
                Piece::Break => {
                    let id = if own[i] { units[base].paragraph } else { 0 };
                    let token = NewToken {
                        token: Token::PageBreak,
                        format: plain(),
                        field: None,
                        picture: None,
                    };
                    if let Some(Output::Group(g)) = outputs.last_mut() {
                        if own[i] && g.id == id && !g.tokens.is_empty() && g.sections.is_empty() {
                            g.tokens.push(token);
                            g.open = ends.is_empty();
                            g.sections = ends;
                            continue;
                        }
                    }
                    outputs.push(Output::Group(Group {
                        id,
                        format: None,
                        tokens: vec![token],
                        open: own[i] && ends.is_empty(),
                        sections: ends,
                    }))
                }
                Piece::Table(rows) => outputs.push(if own[i] {
                    Output::Table(rows, ends)
                } else {
                    Output::NewTable(rows, ends)
                }),
            }
        }
        // The source's side: its paragraphs' content, in order.
        let mut items = vec![];
        let mut old = vec![];
        let mut wrappers = vec![];
        for unit in &units[range.clone()] {
            if unit.paragraph != 0 {
                self.items(unit.paragraph, &mut items, &mut old, &mut wrappers)?;
                old.push(Token::End(unit.paragraph))
            }
        }
        let kept_table = outputs.iter().any(|o| matches!(o, Output::Table(..)));
        for (i, unit) in units.iter().enumerate().take(range.end).skip(range.start) {
            if unit.paragraph == 0 && !(i == base && kept_table) {
                // A table that goes may not take half a field with it.
                let node = self.elements.get(&unit.range.start).copied();
                let mut depth = 0i32;
                for n in node.into_iter().flat_map(|n| n.descendants()) {
                    if name(n) == "fldChar" {
                        match attribute(n, "fldCharType") {
                            "begin" => depth += 1,
                            "end" => depth -= 1,
                            _ => (),
                        }
                        if depth < 0 {
                            break;
                        }
                    }
                }
                if depth != 0 {
                    return Err("this edit would split a field, such as a table of contents");
                }
            }
        }
        let mut fresh = vec![];
        for output in &mut outputs {
            if let Output::Group(g) = output {
                fresh.append(&mut g.tokens);
                fresh.push(NewToken {
                    token: Token::End(g.id),
                    format: plain(),
                    field: None,
                    picture: None,
                })
            }
        }
        let ids: Vec<u32> = outputs
            .iter()
            .filter_map(|o| match o {
                Output::Group(g) => Some(g.id),
                _ => None,
            })
            .collect();
        self.goals = outputs
            .iter()
            .filter_map(|o| match o {
                Output::Group(g) => Some(self.goal(g.id, g.format)),
                _ => None,
            })
            .collect::<Result<_>>()?;
        let (mut contents, mut rest) = self.place(&mut items, &old, &wrappers, &fresh, &ids)?;
        if !rest.is_empty() {
            // What was not deleted goes with the last paragraph that is left.
            match contents.last_mut() {
                Some(last) => last.append(&mut rest),
                None => return Err("this edit would delete an object the page does not show"),
            }
        }
        // Keep each graphic in the exact paragraph that owns it in `self.doc`,
        // so screen layout and saved+reopened layout always agree on drawing position.
        let mut target_para: HashMap<usize, usize> = HashMap::new();
        let mut g_idx = 0usize;
        for output in &outputs {
            if let Output::Group(g) = output {
                if let Some(fmt) = g.format {
                    for gr in fmt.graphics.as_deref().unwrap_or(&[]) {
                        if gr.source_id != 0 {
                            target_para.entry(gr.source_id).or_insert(g_idx);
                        }
                    }
                }
                g_idx += 1;
            }
        }
        if !target_para.is_empty() {
            let mut moved: Vec<Vec<Out>> = (0..contents.len()).map(|_| Vec::new()).collect();
            for (p_idx, para_out) in contents.iter_mut().enumerate() {
                let mut kept = Vec::with_capacity(para_out.len());
                for out in std::mem::take(para_out) {
                    let dst = out
                        .item
                        .and_then(|idx| match items[idx].kind {
                            Kind::Mark(Mark::Graphic(id)) => target_para.get(&id).copied(),
                            _ => None,
                        })
                        .filter(|&t| {
                            t != p_idx
                                && t < moved.len()
                                && !out.around.iter().any(
                                    |a| matches!(a, Around::Source(w) if wrappers[*w].tag == "sdt"),
                                )
                        });
                    if let Some(t) = dst {
                        moved[t].push(out);
                    } else {
                        kept.push(out);
                    }
                }
                *para_out = kept;
            }
            for (p_idx, mut extras) in moved.into_iter().enumerate() {
                if !extras.is_empty() {
                    contents[p_idx].append(&mut extras);
                }
            }
        }
        let mut contents = contents.into_iter();
        let mut before = None;
        let mut text = String::new();
        let mut table = None;
        for output in outputs {
            let ends = match output {
                Output::Group(g) => {
                    let mut ends = g.sections.into_iter();
                    let format = g.format.cloned();
                    let first = ends.next();
                    self.paragraph(
                        g.id,
                        format.as_ref(),
                        contents.next().unwrap_or_default(),
                        first,
                        &items,
                        &wrappers,
                        &mut text,
                    )?;
                    ends.collect()
                }
                Output::NewTable(rows, ends) => {
                    self.new_table(rows, &mut text)?;
                    ends
                }
                Output::Table(rows, ends) => {
                    before = Some(std::mem::take(&mut text));
                    table = Some(rows);
                    ends
                }
            };
            for section in ends {
                let _ = write!(
                    text,
                    "<w:p><w:pPr>{}</w:pPr></w:p>",
                    self.section_xml(section)?
                );
            }
        }
        let unit = &units[base];
        match (before, table) {
            (Some(before), Some(rows)) => {
                if !before.is_empty() {
                    self.edits
                        .push((unit.range.start..unit.range.start, before))
                }
                let Some(Piece::Table(read)) = unit.read.first().copied() else {
                    return Err("the document uses markup that cannot be edited safely");
                };
                self.table(unit, read, rows)?;
                if !text.is_empty() {
                    self.edits.push((unit.range.end..unit.range.end, text))
                }
            }
            _ => {
                text += &self.marks_of_table(unit);
                self.edits.push((unit.range.clone(), text))
            }
        }
        for (i, unit) in units.iter().enumerate().take(range.end).skip(range.start) {
            if i != base {
                let marks = self.marks_of_table(unit);
                self.edits.push((unit.range.clone(), marks))
            }
        }
        Ok(())
    }

    fn section_xml(&self, section: usize) -> Result<&'a str> {
        let paragraph = self.trace.sections.get(section).copied().unwrap_or(0);
        self.paragraph_node(paragraph)
            .and_then(|p| find(find(p, "pPr")?, "sectPr"))
            .map(|n| self.slice(n))
            .ok_or("the document uses markup that cannot be edited safely")
    }

    fn table(&mut self, unit: &Unit<'a>, read: &'a Rows, new: &'a Rows) -> Result<()> {
        if !same_table_layout(read, new) {
            return self.table_shape(unit, read, new);
        }
        let table = self.elements.get(&unit.range.start).copied();
        let table = table.ok_or("the document uses markup that cannot be edited safely")?;
        for (before, after) in read.iter().zip(new) {
            if let (Some(a), Some(b)) = (before.first(), after.first()) {
                if b.header_row != a.header_row {
                    self.mark_header(a, b.header_row)?;
                }
            }
        }
        for (old, new) in read.iter().flatten().zip(new.iter().flatten()) {
            self.cell_text(table, &old.paragraphs, &new.paragraphs)?
        }
        Ok(())
    }

    /// The paragraphs of a cell of the source, or of a table inside one.
    fn cell_text(
        &mut self,
        table: Node<'a>,
        old: &'a [Paragraph],
        new: &'a [Paragraph],
    ) -> Result<()> {
        let same = old.len() == new.len() && old.iter().zip(new).all(|(a, b)| same_paragraph(a, b));
        if same {
            return Ok(());
        }
        let units: Vec<Unit<'a>> = old
            .iter()
            .filter_map(|p| {
                let (range, _) = self.trace.paragraphs.get(p.format.source as usize - 1)?;
                Some(Unit {
                    range: range.clone(),
                    paragraph: p.format.source,
                    read: vec![Piece::Paragraph(p)],
                })
            })
            .collect();
        // Every table cell needs a paragraph of its own, so the last one
        // of a cell of a table inside this one may not go.
        if !units.is_empty() {
            let mut inner: Vec<(Node<'_>, bool)> = vec![];
            for u in &units {
                let Some(p) = self.elements.get(&u.range.start) else {
                    continue;
                };
                let mut around = p.ancestors().skip(1).take_while(|a| *a != table);
                // The cell of the table itself comes last.
                let own = around.clone().filter(|a| name(*a) == "tc").count() < 2;
                let Some(cell) = around.find(|a| name(*a) == "tc").filter(|_| !own) else {
                    continue;
                };
                let kept = new.iter().any(|p| p.format.source == u.paragraph);
                match inner.iter_mut().find(|(c, _)| *c == cell) {
                    Some((_, any)) => *any |= kept,
                    None => inner.push((cell, kept)),
                }
            }
            if inner.iter().any(|(_, kept)| !kept) {
                return Err("this edit would break a table inside a table cell");
            }
        }
        let pieces: Vec<_> = new.iter().map(Piece::Paragraph).collect();
        self.blocks(&units, &pieces, &[])
    }

    /// A table the source does not have.
    fn new_table(&mut self, rows: &'a Rows, out: &mut String) -> Result<()> {
        let mut failed = Ok(());
        table_xml(rows, out, &mut |p, out| {
            let result = self.new_paragraph(p, out);
            if failed.is_ok() {
                failed = result
            }
        });
        failed
    }

    /// A paragraph the source does not have.
    fn new_paragraph(&mut self, p: &'a Paragraph, out: &mut String) -> Result<()> {
        let mut tokens = vec![];
        push_tokens(p, &mut tokens);
        tokens.push(NewToken {
            token: Token::End(0),
            format: &p.format,
            field: None,
            picture: None,
        });
        self.goals = vec![self.goal(0, Some(&p.format))?];
        let (contents, _) = self.place(&mut [], &[], &[], &tokens, &[0])?;
        let content = contents.into_iter().next().unwrap_or_default();
        self.paragraph(0, Some(&p.format), content, None, &[], &[], out)
    }

    /// The content of a source paragraph: what holds text, and the marks
    /// between it, each with the elements around its run.
    fn items(
        &self,
        paragraph: u32,
        items: &mut Vec<Item<'a>>,
        tokens: &mut Vec<Token>,
        wrappers: &mut Vec<Wrapper<'a>>,
    ) -> Result<()> {
        let node = self
            .paragraph_node(paragraph)
            .ok_or("the document uses markup that cannot be edited safely")?;
        self.walk(
            node,
            &Rc::new(vec![]),
            None,
            paragraph,
            items,
            tokens,
            wrappers,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        parent: Node<'a>,
        path: &Rc<Vec<usize>>,
        run: Option<Node<'a>>,
        paragraph: u32,
        items: &mut Vec<Item<'a>>,
        tokens: &mut Vec<Token>,
        wrappers: &mut Vec<Wrapper<'a>>,
    ) -> Result<()> {
        let first = items.len();
        for n in parent.children().filter(|n| n.is_element()) {
            let tag = name(n);
            if tag == "rPr" && run.is_some() || tag == "pPr" && run.is_none() {
                continue;
            }
            if tag == "r" && run.is_none() {
                self.walk(n, path, Some(n), paragraph, items, tokens, wrappers)?;
                continue;
            }
            let range = n.range();
            let leaves = &self.trace.leaves;
            let from = leaves.partition_point(|l| l.at < range.start);
            let to = leaves.partition_point(|l| l.at < range.end);
            let mut item = Item {
                path: path.clone(),
                run,
                node: n,
                kind: Kind::Mark(Mark::Other),
                at: tokens.len(),
                len: 0,
                siblings: 0..0,
                leaf: from,
                paragraph,
            };
            // A page number is an object of its own, whatever is around it: a
            // simple field, a content control, a tracked change.
            // So is one of several things in a link or the like: each of them is
            // looked at, and a field without a result has no text to be seen by.
            let held = &leaves[from..to.max(from)];
            let object = held.first().map_or(0, |l| l.format.object);
            // A simple field without a result is a place for one, also where
            // no run is in it or in what is around it.
            let place = |d: &Node<'_>| self.trace.empty_fields.contains_key(&d.range().start);
            let run_in = |d: &Node<'_>| name(*d) == "r" && self.is_main(*d);
            let holds_more = || {
                held.iter()
                    .any(|l| l.format.field.is_some() || l.format.reference.is_some())
                    || n.descendants().any(|d| place(&d))
                    // An equation has no runs of text to look at.
                    || held.iter().any(|l| l.format.object != object)
                        && n.descendants().any(|d| run_in(&d))
            };
            if object != 0 && !(run.is_none() && holds_more()) {
                item.kind = Kind::Object;
                item.len = 1;
                tokens.push(Token::Object(object));
                items.push(item);
                continue;
            }
            if from == to && self.trace.graphics.contains(&range.start) {
                item.kind = Kind::Mark(Mark::Graphic(range.start));
                items.push(item);
                continue;
            }
            if run.is_some() {
                if from < to {
                    if to - from > 1 || leaves[from].at != range.start {
                        return Err("the document uses markup that cannot be edited safely");
                    }
                    item.kind = Kind::Text;
                    let number = leaves[from].format.run;
                    for c in leaves[from].text.chars() {
                        item.len += 1;
                        tokens.push(if c == '\u{c}' {
                            Token::PageBreak
                        } else {
                            Token::Char(c, number)
                        })
                    }
                } else {
                    item.kind = Kind::Mark(match tag {
                        "fldChar" => match attribute(n, "fldCharType") {
                            "begin" => Mark::Begin,
                            "separate" => Mark::Separate,
                            _ => Mark::End,
                        },
                        "instrText" | "delInstrText" => Mark::Instruction,
                        "lastRenderedPageBreak" => Mark::Hint,
                        "t" | "delText" if n.text().unwrap_or_default().is_empty() => Mark::Hint,
                        _ => Mark::Other,
                    });
                    self.hold_place(&mut item, tokens)
                }
                items.push(item);
                continue;
            }
            let empty = place(&n);
            if from < to || n.descendants().any(|d| run_in(&d) || place(&d)) {
                let raw = self.slice(n);
                let content = if tag == "sdt" {
                    find(n, "sdtContent")
                        .ok_or("the document uses markup that cannot be edited safely")?
                } else {
                    n
                };
                // The content starts after the start tag of its own element.
                let inner = content.range();
                let body = inner.start + element_head(&self.raw[inner.clone()]);
                let close = if empty && body == inner.end {
                    // It has no end tag of its own.
                    end_tag(raw)
                } else {
                    let end = self.raw[..inner.end]
                        .rfind("</")
                        .filter(|e| *e >= body)
                        .ok_or("the document uses markup that cannot be edited safely")?;
                    self.raw[end..range.end].to_owned()
                };
                wrappers.push(Wrapper {
                    open: &self.raw[range.start..body],
                    close,
                    tag,
                    link: (tag == "hyperlink")
                        .then(|| {
                            link_target(self.rels.get(attribute(n, "id")), attribute(n, "anchor"))
                        })
                        .flatten(),
                    field: match tag {
                        "fldSimple" => attribute(n, "instr"),
                        _ => "",
                    },
                });
                debug_assert!(raw.starts_with('<'));
                let mut inner_path = (**path).clone();
                inner_path.push(wrappers.len() - 1);
                let inner_path = Rc::new(inner_path);
                self.walk(
                    content,
                    &inner_path,
                    None,
                    paragraph,
                    items,
                    tokens,
                    wrappers,
                )?;
                if tag == "sdt" || empty {
                    if empty {
                        // The result is to look like the last run in it.
                        let runs = n.descendants().filter(run_in);
                        item.run = runs.max_by_key(|r| r.range().start)
                    }
                    item.path = inner_path;
                    item.kind = Kind::Holder;
                    item.at = tokens.len();
                    self.hold_place(&mut item, tokens);
                    items.push(item)
                }
                continue;
            }
            item.kind = Kind::Mark(match tag {
                "bookmarkStart" => Mark::Start("bookmark"),
                "bookmarkEnd" => Mark::Stop("bookmark"),
                "commentRangeStart" => Mark::Start("comment"),
                "commentRangeEnd" => Mark::Stop("comment"),
                "permStart" => Mark::Start("perm"),
                "permEnd" => Mark::Stop("perm"),
                "proofErr" => Mark::Hint,
                _ => Mark::Other,
            });
            items.push(item)
        }
        if run.is_some() {
            let siblings = first..items.len();
            for item in &mut items[first..] {
                item.siblings = siblings.clone()
            }
        }
        Ok(())
    }

    /// The end of a field without a result, or the holder of a simple one, is
    /// the token of that field.
    fn hold_place(&self, item: &mut Item<'_>, tokens: &mut Vec<Token>) {
        if let Some(run) = self.run_at(item).filter(|run| self.waiting.contains(run)) {
            item.len = 1;
            tokens.push(Token::EmptyField(run))
        }
    }

    /// The number of the run that the text of an item is of, or is to be of
    /// where a field without a result gets one.
    fn run_at(&self, item: &Item<'_>) -> Option<u32> {
        match item.kind {
            Kind::Text => Some(self.trace.leaves[item.leaf].format.run),
            Kind::Mark(Mark::End) | Kind::Holder => {
                let fields = &self.trace.empty_fields;
                fields.get(&item.node.range().start).copied()
            }
            _ => None,
        }
    }

    /// Which marks go with the text that was removed: a field whose whole
    /// result is gone, the range of a comment whose
    /// mark was deleted. Marks with a partner elsewhere always stay.
    fn dropped(
        &self,
        items: &[Item<'_>],
        old: &[Token],
        removed: &[bool],
        replaced: &HashSet<u32>,
    ) -> Vec<bool> {
        let mut out = vec![false; items.len()];
        let refilled = |between: &[Item<'_>]| {
            !replaced.is_empty()
                && between
                    .iter()
                    .any(|i| self.run_at(i).is_some_and(|run| replaced.contains(&run)))
        };
        let all_gone =
            |from: usize, to: usize| from < to && removed[from..to].iter().all(|gone| *gone);
        let mut fields: Vec<usize> = vec![];
        let mut open: HashMap<(&str, &str), usize> = HashMap::new();
        let gone_comments: HashSet<&str> = items
            .iter()
            .filter(|i| matches!(i.kind, Kind::Object) && removed[i.at])
            .filter(|i| name(i.node) == "commentReference")
            .map(|i| attribute(i.node, "id"))
            .collect();
        for (i, item) in items.iter().enumerate() {
            let id = attribute(item.node, "id");
            match item.kind {
                Kind::Mark(Mark::Begin) => fields.push(i),
                Kind::Mark(Mark::End) => {
                    if let Some(begin) = fields.pop() {
                        let to = item.at + item.len;
                        if all_gone(items[begin].at, to) && !refilled(&items[begin..=i]) {
                            for (j, inner) in items.iter().enumerate().take(i + 1).skip(begin) {
                                out[j] |= matches!(
                                    inner.kind,
                                    Kind::Mark(
                                        Mark::Begin
                                            | Mark::Separate
                                            | Mark::End
                                            | Mark::Instruction
                                    )
                                )
                            }
                        }
                    }
                }
                Kind::Mark(Mark::Start("comment") | Mark::Stop("comment")) => {
                    out[i] = gone_comments.contains(id) || self.uncommented.contains(id)
                }
                // An empty bookmark is still a valid destination.
                Kind::Mark(Mark::Start("bookmark") | Mark::Stop("bookmark")) => (),
                Kind::Mark(Mark::Start(kind)) => {
                    open.insert((kind, id), i);
                }
                Kind::Mark(Mark::Stop(kind)) => {
                    if let Some(start) = open.remove(&(kind, id)) {
                        if all_gone(items[start].at, item.at) && !refilled(&items[start..i]) {
                            out[start] = true;
                            out[i] = true
                        }
                    }
                }
                Kind::Mark(Mark::Hint) => {
                    out[i] = (item.at == 0 || removed[item.at - 1])
                        && removed.get(item.at).copied().unwrap_or(true)
                }
                Kind::Mark(Mark::Graphic(id)) => {
                    out[i] = !self.live_graphics.contains(&id);
                }
                Kind::Holder if item.len > 0 => {
                    // The place of a result goes with it.
                    out[i] = removed[item.at] && !refilled(&items[i..=i])
                }
                Kind::Holder => {
                    // It goes only with its paragraph.
                    out[i] = old
                        .iter()
                        .zip(removed)
                        .any(|(t, gone)| *gone && *t == Token::End(item.paragraph))
                }
                _ => (),
            }
        }
        out
    }

    /// Note the fields and the bookmarks around text that stays or was
    /// replaced where it stood, to look for them in the saved file.
    fn keep_track(
        &mut self,
        items: &[Item<'_>],
        wrappers: &[Wrapper<'_>],
        new: &[NewToken<'_>],
        home: &[Option<usize>],
    ) {
        // What each item is inside: a place in `found`.
        let mut found: Vec<(Kept, bool)> = vec![];
        let mut within: Vec<Vec<usize>> = vec![vec![]; items.len()];
        let mut simple: HashMap<usize, usize> = HashMap::new();
        for (i, item) in items.iter().enumerate() {
            for w in item.path.iter().filter(|w| !wrappers[**w].field.is_empty()) {
                let field = *simple.entry(*w).or_insert_with(|| {
                    let instruction = wrappers[*w].field.trim().to_owned();
                    found.push((Kept::Field(instruction, String::new()), false));
                    found.len() - 1
                });
                within[i].push(field)
            }
        }
        // Those that begin and end here.
        let mut fields: Vec<usize> = vec![];
        let mut marks: HashMap<&str, usize> = HashMap::new();
        for (i, item) in items.iter().enumerate() {
            let around = match item.kind {
                Kind::Mark(Mark::Begin) => {
                    fields.push(i);
                    continue;
                }
                Kind::Mark(Mark::End) => fields.pop().map(|begin| {
                    let mut instruction = String::new();
                    let mut depth = 0;
                    for inner in &items[begin..i] {
                        match inner.kind {
                            Kind::Mark(Mark::Begin) => depth += 1,
                            Kind::Mark(Mark::End) => depth -= 1,
                            Kind::Mark(Mark::Separate) if depth == 1 => break,
                            Kind::Mark(Mark::Instruction) if depth == 1 => {
                                instruction.push_str(inner.node.text().unwrap_or_default())
                            }
                            _ => (),
                        }
                    }
                    let instruction = instruction.trim().to_owned();
                    (begin, Kept::Field(instruction, String::new()))
                }),
                Kind::Mark(Mark::Start("bookmark")) => {
                    marks.insert(attribute(item.node, "id"), i);
                    continue;
                }
                Kind::Mark(Mark::Stop("bookmark")) => {
                    marks.remove(attribute(item.node, "id")).map(|start| {
                        let name = attribute(items[start].node, "name").to_owned();
                        (start, Kept::Bookmark(name))
                    })
                }
                _ => continue,
            };
            if let Some((start, what)) = around {
                found.push((what, false));
                for inner in &mut within[start..=i] {
                    inner.push(found.len() - 1)
                }
            }
        }
        if found.is_empty() {
            return;
        }
        for (token, i) in new.iter().zip(home) {
            let (Token::Char(c, _), Some(i)) = (token.token, *i) else {
                continue;
            };
            for f in &within[i] {
                let (what, stays) = &mut found[*f];
                *stays = true;
                if let Kept::Field(_, text) = what {
                    if c.is_alphanumeric() && (token.format.stands_in || name(items[i].node) == "t")
                    {
                        text.push(c)
                    }
                }
            }
        }
        self.kept
            .extend(found.into_iter().filter(|f| f.1).map(|f| f.0))
    }

    /// Lay the edited text over the source's content. Gives the content of
    /// each paragraph, and what was left over after the last one. The items
    /// are no longer inside the simple fields that go.
    fn place(
        &mut self,
        items: &mut [Item<'a>],
        old: &[Token],
        wrappers: &[Wrapper<'a>],
        new: &[NewToken<'a>],
        ids: &[u32],
    ) -> Result<(Vec<Vec<Out>>, Vec<Out>)> {
        let matched = {
            // The format of each token of text: it says what sign the token
            // stands for, if any, and whether it is of a result.
            let mut formats: Vec<Option<&Format>> = vec![None; old.len()];
            for item in items.iter().filter(|i| matches!(i.kind, Kind::Text)) {
                let format = &self.trace.leaves[item.leaf].format;
                formats[item.at..item.at + item.len].fill(Some(format))
            }
            let mut numbers = HashMap::new();
            let old: Vec<_> = old
                .iter()
                .zip(formats)
                .map(|(t, format)| match format {
                    Some(f) => by_field(by_sign(*t, f.symbol.as_deref(), &mut numbers), f),
                    None => *t,
                })
                .collect();
            let new: Vec<_> = new
                .iter()
                .map(|t| {
                    let token = by_sign(t.token, t.format.symbol.as_deref(), &mut numbers);
                    NewToken {
                        token: by_field(token, t.format),
                        ..*t
                    }
                })
                .collect();
            align(&old, &new)
        };
        let mut removed = vec![true; old.len()];
        for m in matched.iter().flatten() {
            removed[*m] = false
        }
        // The runs whose text was replaced where it stood.
        let replaced: HashSet<u32> = new
            .iter()
            .zip(&matched)
            .filter(|(t, m)| m.is_none() && t.format.stands_in)
            .filter_map(|(t, _)| match t.token {
                Token::Char(_, run) if run != 0 => Some(run),
                _ => None,
            })
            .collect();
        // Those of them that are the result of a field.
        let results: HashSet<u32> = new
            .iter()
            .filter(|t| is_result(t))
            .map(|t| run_of(&t.token))
            .collect();
        let dropped = self.dropped(items, old, &removed, &replaced);
        // A simple field goes with all of its result. What else is in it, such
        // as a bookmark, stays without it.
        let mut stays: HashMap<usize, bool> = HashMap::new();
        for item in items.iter().filter(|i| i.len > 0) {
            let here = removed[item.at..item.at + item.len]
                .iter()
                .any(|gone| !gone)
                || self.run_at(item).is_some_and(|run| replaced.contains(&run));
            for w in item
                .path
                .iter()
                .filter(|w| wrappers[**w].tag == "fldSimple")
            {
                *stays.entry(*w).or_default() |= here
            }
        }
        if stays.values().any(|here| !here) {
            for item in items.iter_mut() {
                let gone = |w: &usize| stays.get(w) == Some(&false);
                if item.path.iter().any(gone) {
                    let path = item.path.iter().copied().filter(|w| !gone(w));
                    item.path = Rc::new(path.collect())
                }
            }
        }
        let items: &[Item<'a>] = items;
        // The item of each source token, and the runs by number.
        let mut item_of = vec![usize::MAX; old.len()];
        let mut runs: HashMap<u32, usize> = HashMap::new();
        // The ends of fields without a mark that a result begins.
        let mut bare: HashSet<usize> = HashSet::new();
        let mut open: Vec<bool> = vec![];
        for (i, item) in items.iter().enumerate() {
            item_of[item.at..item.at + item.len].fill(i);
            if let Some(run) = self.run_at(item) {
                runs.entry(run).or_insert(i);
            }
            match item.kind {
                Kind::Mark(Mark::Begin) => open.push(false),
                Kind::Mark(Mark::Separate) => {
                    if let Some(begun) = open.last_mut() {
                        *begun = true
                    }
                }
                Kind::Mark(Mark::End) if open.pop() == Some(false) => {
                    bare.insert(i);
                }
                _ => (),
            }
        }
        let marks: Vec<usize> = (0..items.len())
            .filter(|i| matches!(items[*i].kind, Kind::Mark(_) | Kind::Holder))
            .collect();
        let mut state = Placing {
            items,
            wrappers,
            runs,
            ids,
            done: vec![],
            line: vec![],
            styles: HashMap::new(),
        };
        // The text of the source that each new token is, or stands in for.
        let home: Vec<Option<usize>> = new
            .iter()
            .zip(&matched)
            .map(|(t, m)| match (m, t.token) {
                // The end of a paragraph is in none.
                (Some(m), _) => Some(item_of[*m]).filter(|i| *i < items.len()),
                (None, Token::Char(_, run)) if t.format.stands_in => state.runs.get(&run).copied(),
                _ => None,
            })
            .collect();
        self.keep_track(items, wrappers, new, &home);
        // What the next of these is inside.
        let mut inside: Vec<Option<&[usize]>> = vec![None; new.len() + 1];
        for j in (0..new.len()).rev() {
            inside[j] = match home[j] {
                Some(i) => Some(&items[i].path),
                None => inside[j + 1],
            }
        }
        // How many fields are open before each of these marks and after them.
        let depths = |marks: &[usize]| {
            let mut depth = 0;
            let mut out = vec![0];
            for i in marks {
                match items[*i].kind {
                    Kind::Mark(Mark::Begin) => depth += 1,
                    Kind::Mark(Mark::End) => depth -= 1,
                    _ => (),
                }
                out.push(depth)
            }
            let low = out.iter().min().copied().unwrap_or(0);
            (out, low)
        };
        // Whether both are in one simple field, other than these.
        let simple = |a: usize, b: usize, but: &[usize]| {
            items[a].path.iter().any(|w| {
                wrappers[*w].tag == "fldSimple" && items[b].path.contains(w) && !but.contains(w)
            })
        };
        let mut next_mark = 0;
        let mut at = 0;
        let mut j = 0;
        loop {
            let k = (j..new.len())
                .find(|k| matched[*k].is_some())
                .unwrap_or(new.len());
            let to = matched.get(k).copied().flatten().unwrap_or(old.len());
            let from = next_mark;
            while next_mark < marks.len() && items[marks[next_mark]].at <= to {
                next_mark += 1
            }
            let gap: Vec<usize> = marks[from..next_mark]
                .iter()
                .copied()
                .filter(|i| !dropped[*i])
                .collect();
            let spot = if j == k {
                gap.len()
            } else if to > at {
                gap.iter().filter(|i| items[**i].at == at).count()
            } else {
                // Typed text goes outside a field it stands beside, so that
                // updating the field does not take the text away.
                let (depths, low) = depths(&gap);
                let run = |t: Option<&Token>| match t {
                    Some(Token::Char(_, run)) => *run,
                    _ => 0,
                };
                let typed = run(Some(&new[j].token));
                let follows = typed != 0 && typed == run(at.checked_sub(1).map(|i| &old[i]));
                let precedes = typed != 0 && typed == run(old.get(at));
                // A field without a result comes after text typed at it.
                let fields = &self.trace.empty_fields;
                let empty = |i: &usize| fields.contains_key(&items[*i].node.range().start);
                if precedes && !follows && !gap.iter().any(empty) {
                    depths.iter().rposition(|d| *d == low)
                } else {
                    depths.iter().position(|d| *d == low)
                }
                .unwrap_or(0)
            };
            // Marks inside a control or a simple field stay with its text, on
            // the side of new text or a new paragraph that the text is on:
            // it cannot be opened twice. One that both sides are in stays open.
            let open: Vec<usize> = state.line.last().map_or(vec![], |o| {
                o.around
                    .iter()
                    .filter_map(|a| match a {
                        Around::Source(w) => Some(*w),
                        _ => None,
                    })
                    .collect()
            });
            let next: &[usize] = item_of
                .get(to)
                .filter(|i| k < new.len() && **i != usize::MAX)
                .map_or(&[], |i| &items[*i].path);
            let bound = |i: usize, side: &[usize], other: &[usize]| {
                items[i]
                    .path
                    .iter()
                    .any(|w| !reopens(wrappers[*w].tag) && side.contains(w) && !other.contains(w))
            };
            let lead = gap.iter().take_while(|i| bound(**i, &open, next)).count();
            let trail = gap
                .iter()
                .rev()
                .take_while(|i| bound(**i, next, &open))
                .count();
            let mut spot = spot.min(gap.len() - trail).max(lead);
            // Text that replaced other text goes between the marks that text
            // was between. What is typed beside the result of a field only
            // looks like that result.
            let home = |state: &Placing<'_, 'a>, t: &NewToken<'_>| match t.token {
                Token::Char(_, run)
                    if replaced.contains(&run)
                        && (t.format.stands_in || !results.contains(&run)) =>
                {
                    state.runs.get(&run).copied()
                }
                _ => None,
            };
            let first = new[j..k]
                .iter()
                .find_map(|t| home(&state, t).map(|i| (is_result(t), i)));
            if let Some((result, first)) = first {
                let before = gap.iter().take_while(|i| **i < first).count();
                spot = match home(&state, &new[j]) {
                    Some(_) => before,
                    // Text typed in front of a result goes before its field.
                    None if result => {
                        let front = &gap[..before];
                        let (depths, low) = depths(front);
                        let begins = depths.iter().rposition(|d| *d == low);
                        let enters = front.iter().position(|i| simple(first, *i, &open));
                        spot.min(begins.unwrap_or(before))
                            .min(enters.unwrap_or(before))
                    }
                    None => spot.min(before),
                };
            }
            for i in &gap[..spot] {
                state.keep(self, *i)
            }
            if j < k {
                let item_at = |spot: usize| {
                    let next = || item_of.get(to).copied().filter(|i| *i != usize::MAX);
                    gap.get(spot).copied().or_else(next)
                };
                let mut after = item_at(spot);
                // Where the result just written had its place.
                let mut filled: Option<usize> = None;
                // Looked for once: a long text has too many letters to look from each.
                let last = (j..k).rev().find(|n| home(&state, &new[*n]).is_some());
                for (n, token) in (j..).zip(&new[j..k]) {
                    let own = home(&state, token);
                    if let Some(field) = filled.take().filter(|_| own.is_none()) {
                        // The field ends before what comes after its result,
                        // or the next update would take that away.
                        let later = new[n + 1..k].iter().find_map(|t| home(&state, t));
                        let until = later.map_or(gap.len(), |later| {
                            gap.iter().take_while(|i| **i < later).count()
                        });
                        let rest = &gap[spot..until.max(spot)];
                        let (depths, low) = depths(rest);
                        let mut ends = depths.iter().position(|d| *d == low).unwrap_or(0);
                        while rest.get(ends).is_some_and(|i| simple(field, *i, &[])) {
                            ends += 1
                        }
                        for i in &rest[..ends] {
                            state.keep(self, *i)
                        }
                        spot += ends;
                        after = item_at(spot)
                    }
                    if is_result(token) {
                        filled = own
                    }
                    if first.is_some() {
                        while let (Some(i), Some(own)) = (gap.get(spot), own) {
                            // A field without a result gets it before its end.
                            if *i >= own {
                                break;
                            }
                            state.keep(self, *i);
                            spot += 1;
                        }
                    }
                    if let Some(end) = own.filter(|i| bare.remove(i)) {
                        state.begin_result(self, end)
                    }
                    // A mark that comes next is in what it is in; text further
                    // on that took the place of other text, in what that was.
                    let next = last
                        .is_some_and(|last| last > n)
                        .then_some(inside[n + 1])
                        .flatten()
                        .or_else(|| after.map(|i| &items[i].path[..]))
                        .unwrap_or(&[]);
                    state.insert(self, token, next)?
                }
            }
            for i in &gap[spot..] {
                state.keep(self, *i)
            }
            if k == new.len() {
                break;
            }
            match new[k].token {
                Token::End(_) => state.end(),
                // Its marks were kept with those before this place.
                Token::EmptyField(_) => (),
                _ => state.matched(self, &new[k], item_of[to], to - items[item_of[to]].at)?,
            }
            at = to + 1;
            j = k + 1;
        }
        Ok((state.done, state.line))
    }

    /// The run properties for text that should read as `want`, written from
    /// the ones it had. `have` is how it reads now, `from` and `to` are the
    /// formats of the paragraph it was in and the one it goes to.
    fn run_xml(
        &self,
        run: Option<Node<'a>>,
        have: &Format,
        want: &Format,
        from: u32,
        to: u32,
    ) -> String {
        let moved = (from != to).then(|| (self.base(from), self.base(to)));
        let ops = text_ops(have, want, moved);
        self.properties(run.and_then(|r| find(r, "rPr")), "rPr", &RPR, ops)
    }

    /// A property list with some of its elements changed, in schema order.
    fn properties(
        &self,
        source: Option<Node<'a>>,
        tag: &str,
        order: &[&str],
        ops: Vec<Op>,
    ) -> String {
        property_list(self.raw, self.namespace, source, tag, order, ops)
    }

    fn paragraph_xml(
        &mut self,
        id: u32,
        want: Option<&Format>,
        copy: bool,
        section: Option<usize>,
    ) -> Result<String> {
        let source = self.paragraph_node(id).and_then(|p| find(p, "pPr"));
        let mut have = self.base(id).clone();
        let mut ops = vec![];
        if let Some((want, goal)) = want.zip(self.goal(id, want)?) {
            have = self.restyled(id, want, &goal, &mut ops)
        }
        if let Some(want) = want {
            frame_ops(&have, want, &mut ops, |changes| {
                self.properties(
                    source.and_then(|n| find(n, "pBdr")),
                    "pBdr",
                    BORDER_ORDER,
                    changes,
                )
            });
            let mut kept = have.keep;
            if have.heading != want.heading {
                // What the new style says of it counts now, not the old one.
                let own = source.and_then(|s| find(s, "keepNext"));
                kept = match (own, want.heading) {
                    (Some(own), _) => on(own),
                    (None, level @ 1..=6) => self.heading_keeps(level)?,
                    _ => false,
                };
                ops.push(Op::Remove("outlineLvl"));
                ops.push(match want.heading {
                    level @ 1..=6 => {
                        let mut style = String::new();
                        escape_xml_attr(&self.heading_style(level)?, &mut style);
                        Op::val("pStyle", &style)
                    }
                    _ => Op::Remove("pStyle"),
                })
            }
            if kept != want.keep {
                ops.push(Op::toggle("keepNext", want.keep))
            }
            paragraph_ops(&have, want, &mut ops);
            let (listed, lists) = (!is_no_list(&have.list), !is_no_list(&want.list));
            if lists && (have.list != want.list || have.level != want.level) {
                let number = self.list_number(want)?;
                ops.push(Op::Put(
                    "numPr",
                    format!(
                        "<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{number}\"/></w:numPr>",
                        want.level.min(8)
                    ),
                ))
            } else if listed && !lists {
                // The style may number it too, so this says "no list".
                ops.push(Op::Put(
                    "numPr",
                    "<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"0\"/></w:numPr>".into(),
                ))
            }
            if have.mark != want.mark {
                let look = |f: &Format| f.mark.as_deref().cloned().unwrap_or_default();
                let (old_look, mut new_look) = (look(&have), look(want));
                let mut changed = vec![];
                if old_look.style != new_look.style {
                    // The look of another style is written without its name.
                    new_look = new_look.flat();
                    changed.push(Op::Remove("rStyle"))
                }
                for ((tag, old), (_, new)) in
                    old_look.elements().into_iter().zip(new_look.elements())
                {
                    if old != new {
                        changed.push(
                            new.map_or(Op::Remove(tag), |v| Op::Put(tag, format!("<w:{tag}{v}/>"))),
                        )
                    }
                }
                let (mut set, mut gone) = (vec![], vec![]);
                for (i, (key, theme)) in [
                    ("ascii", "asciiTheme"),
                    ("hAnsi", "hAnsiTheme"),
                    ("cs", "cstheme"),
                ]
                .into_iter()
                .enumerate()
                {
                    let [old, new] =
                        [&old_look, &new_look].map(|look| (&look.fonts[i], &look.theme_fonts[i]));
                    if old == new {
                        continue;
                    }
                    match new {
                        (Some(_), Some(name)) => {
                            set.push((theme, name.to_string()));
                            gone.push(key)
                        }
                        (Some(font), None) => {
                            set.push((key, font.to_string()));
                            gone.push(theme)
                        }
                        (None, _) => gone.extend([key, theme]),
                    }
                }
                if !gone.is_empty() {
                    changed.push(Op::Attrs("rFonts", set, gone))
                }
                // What a tracked change did to the paragraph mark goes first.
                let mut order = vec!["ins", "del", "moveFrom", "moveTo"];
                order.extend(RPR);
                let source = source.and_then(|s| find(s, "rPr"));
                let xml = self.properties(source, "rPr", &order, changed);
                ops.push(if xml.is_empty() {
                    Op::Remove("rPr")
                } else {
                    Op::Put("rPr", xml)
                })
            }
        }
        if copy {
            // The first one keeps the record of the tracked change.
            ops.push(Op::Remove("pPrChange"))
        }
        let held = source.and_then(|s| find(s, "sectPr"));
        match section {
            Some(section) => {
                let xml = self.section_xml(section)?;
                if held.map(|n| self.slice(n)) != Some(xml) {
                    ops.push(Op::Put("sectPr", xml.to_owned()))
                }
            }
            None if held.is_some() => ops.push(Op::Remove("sectPr")),
            None => (),
        }
        let has = |tag: &str| source.is_some_and(|s| find(s, tag).is_some());
        ops.retain(|op| !matches!(op, Op::Remove(tag) if !has(tag)));
        Ok(self.properties(source, "pPr", &PPR, ops))
    }

    #[allow(clippy::too_many_arguments)]
    fn paragraph(
        &mut self,
        id: u32,
        format: Option<&Format>,
        content: Vec<Out>,
        section: Option<usize>,
        items: &[Item<'a>],
        wrappers: &[Wrapper<'a>],
        out: &mut String,
    ) -> Result<()> {
        let node = self.paragraph_node(id);
        // The paragraph's own identifiers belong to one paragraph only.
        let first = id != 0 && self.started.insert(id);
        let properties = self.paragraph_xml(id, format, !first, section)?;
        let close = match node.filter(|_| first) {
            Some(n) => {
                out.push_str(&start_tag(self.slice(n)));
                end_tag(self.slice(n))
            }
            None => {
                out.push_str("<w:p>");
                "</w:p>".into()
            }
        };
        out.push_str(&properties);
        let mut ends = String::new();
        let mut caption_end = String::new();
        let mut note_marks = HashMap::new();
        let mut marker = 0;
        for name in format.and_then(|f| f.bookmarks.as_deref()).unwrap_or(&[]) {
            // Both halves of a split paragraph have its names.
            if self.bookmarked.insert(name.to_lowercase()) {
                let id = self.fresh_id();
                if let Some(index) = crate::edit::note_index(name) {
                    note_marks.insert(index, (name, id));
                    continue;
                }
                crate::write::bookmark_xml(
                    name,
                    id,
                    out,
                    if name.starts_with("_NososCaption") {
                        &mut caption_end
                    } else {
                        &mut ends
                    },
                )
            }
        }
        let wrap_contents = format.is_some_and(|f| f.contents)
            && !content.iter().any(|o| o.xml.contains("fldChar"));
        if wrap_contents {
            out.push_str(crate::edit::references::BEGIN);
        }
        let mut stack: Vec<Around> = vec![];
        for group in content.chunk_by(|a, b| {
            a.art == b.art
                && !a.end_caption
                && a.around == b.around
                && a.run.is_some()
                && a.run == b.run
        }) {
            let around = &group[0].around;
            let shared = stack.iter().zip(around).take_while(|(a, b)| a == b).count();
            for open in stack.drain(shared..).rev() {
                out.push_str(match &open {
                    Around::Source(i) => &wrappers[*i].close,
                    Around::Link(_) => "</w:hyperlink>",
                    Around::Mine(_) => "</w:ins>",
                })
            }
            for open in &around[shared..] {
                match open {
                    Around::Source(i) => {
                        let wrapper = &wrappers[*i];
                        let key = wrapper.open.as_ptr() as usize;
                        if self.reopened.insert(key) {
                            match wrapper.open.strip_suffix("/>") {
                                Some(open) => {
                                    out.push_str(open);
                                    out.push('>')
                                }
                                None => out.push_str(wrapper.open),
                            }
                        } else {
                            match wrapper.tag {
                                // Each part of a tracked change is a change
                                // of its own, with a number of its own.
                                "ins" | "del" | "moveFrom" | "moveTo" => {
                                    let id = self.fresh_id();
                                    out.push_str(&with_id(wrapper.open, id))
                                }
                                tag if reopens(tag) => out.push_str(wrapper.open),
                                "fldSimple" => {
                                    return Err(
                                        "this edit would split a field, such as a table of contents",
                                    );
                                }
                                _ => {
                                    return Err(
                                        "this edit would split a content control, such as a form field",
                                    );
                                }
                            }
                        }
                    }
                    Around::Link(target) => {
                        let _ = write!(out, "<w:hyperlink {target}>");
                    }
                    Around::Mine(who) => {
                        let id = self.fresh_id();
                        let mut author = String::new();
                        let name: &str = match self.nameless {
                            true => crate::edit::NO_AUTHOR,
                            false => who.as_ref(),
                        };
                        escape_xml_attr(name, &mut author);
                        let _ = write!(out, "<w:ins w:id=\"{id}\" w:author=\"{author}\"");
                        if let Some(date) = now().filter(|_| !self.timeless) {
                            let _ = write!(out, " w:date=\"{date}\"");
                        }
                        out.push('>')
                    }
                }
                stack.push(open.clone())
            }
            let Some((start, properties)) = &group[0].run else {
                for piece in group {
                    out.push_str(&piece.xml)
                }
                continue;
            };
            let mut note_end = String::new();
            if !note_marks.is_empty() {
                for piece in group {
                    if piece.item.is_some_and(|i| {
                        matches!(
                            name(items[i].node),
                            "footnoteReference" | "endnoteReference"
                        )
                    }) {
                        marker += 1;
                        if let Some((target, id)) = note_marks.remove(&marker) {
                            crate::write::bookmark_xml(target, id, out, &mut note_end);
                        }
                    }
                }
            }
            let run = start.and_then(|s| self.elements.get(&s).copied());
            // A run that is all there is copied as it was.
            let whole = run.filter(|r| {
                group[0].item.is_some_and(|first| {
                    let siblings = &items[first].siblings;
                    siblings.len() == group.len()
                        && siblings.clone().zip(group).all(|(i, piece)| {
                            piece.item == Some(i)
                                && piece.count == items[i].len
                                && (!piece.text
                                    || piece.art == self.trace.leaves[items[i].leaf].format.art)
                        })
                }) && find(*r, "rPr").map_or("", |p| self.slice(p)) == properties.as_str()
            });
            if let Some(run) = whole {
                out.push_str(self.slice(run));
                out.push_str(&note_end);
                continue;
            }
            out.push_str(&run.map_or("<w:r>".into(), |r| start_tag(self.slice(r))));
            out.push_str(properties);
            // A ruby base can share the source run with ordinary text.
            // Preserve the complete subtree even when its neighbour changed.
            let guided = |piece: &Out| piece.item.is_some_and(|i| name(items[i].node) == "ruby");
            for part in group.chunk_by(|a, b| a.text && b.text && !guided(a) && !guided(b)) {
                if part[0].text {
                    if let Some(i) = part[0]
                        .item
                        .filter(|&i| name(items[i].node) == "ruby" && part[0].count == items[i].len)
                    {
                        out.push_str(self.slice(items[i].node));
                        continue;
                    }
                    if let Some(warp) = part[0].art {
                        let text: String = part.iter().map(|p| p.xml.as_str()).collect();
                        let id = self.drawing_id();
                        out.push_str(&crate::typography::drawing(warp, &text, id));
                        continue;
                    }
                    let deleted = around
                        .iter()
                        .any(|a| matches!(a, Around::Source(i) if wrappers[*i].tag == "del"));
                    let tag = if deleted { "w:delText" } else { "w:t" };
                    let _ = write!(out, "<{tag} xml:space=\"preserve\">");
                    for piece in part {
                        out.push_str(&piece.xml)
                    }
                    let _ = write!(out, "</{tag}>");
                } else {
                    out.push_str(&part[0].xml)
                }
            }
            out.push_str(&run.map_or("</w:r>".into(), |r| end_tag(self.slice(r))));
            out.push_str(&note_end);
            if group.last().is_some_and(|piece| piece.end_caption) {
                out.push_str(&caption_end);
                caption_end.clear();
            }
        }
        for open in stack.into_iter().rev() {
            out.push_str(match &open {
                Around::Source(i) => &wrappers[*i].close,
                Around::Link(_) => "</w:hyperlink>",
                Around::Mine(_) => "</w:ins>",
            })
        }
        out.push_str(&caption_end);
        out.push_str(&ends);
        if wrap_contents {
            out.push_str(crate::edit::references::END);
        }
        out.push_str(&close);
        Ok(())
    }

    /// A number no tracked change, comment or bookmark of the part has yet.
    fn fresh_id(&mut self) -> u64 {
        if self.next_id == 0 {
            let namespace = self.namespace;
            self.next_id = self
                .tree
                .descendants()
                .flat_map(|n| n.attributes())
                .filter(|a| a.name() == "id" && a.namespace() == Some(namespace))
                .filter_map(|a| a.value().parse::<u64>().ok())
                .max()
                .map_or(1, |max| max.saturating_add(1));
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    /// Whether the style of a heading keeps it with the next paragraph.
    fn heading_keeps(&mut self, level: u8) -> Result<bool> {
        let id = self.heading_style(level)?;
        let Some(data) = self.parts.get("word/styles.xml") else {
            return Ok(true);
        };
        let tree = xml(data)?;
        let style = tree
            .descendants()
            .find(|n| name(*n) == "style" && attribute(*n, "styleId") == id);
        // The style this adds to a file without one does.
        Ok(style.is_none_or(|style| {
            find(style, "pPr")
                .and_then(|p| find(p, "keepNext"))
                .is_some_and(on)
        }))
    }

    /// The id of a heading style, adding the style when the file has none.
    fn heading_style(&mut self, level: u8) -> Result<String> {
        if let Some(id) = &self.headings[usize::from(level)] {
            return Ok(id.clone());
        }
        let mut taken = HashSet::new();
        let mut found = self.added_heading(level);
        if let Some(data) = self.parts.get("word/styles.xml") {
            let tree = xml(data)?;
            for style in tree.descendants().filter(|n| name(*n) == "style") {
                let id = attribute(style, "styleId");
                taken.insert(id.to_ascii_lowercase());
                if attribute(style, "type") == "paragraph"
                    && find(style, "name").is_some_and(|n| {
                        attribute(n, "val").eq_ignore_ascii_case(&format!("heading {level}"))
                    })
                {
                    found.get_or_insert(id.to_owned());
                }
            }
        }
        let id = found.unwrap_or_else(|| {
            let mut id = format!("Heading{level}");
            while taken.contains(&id.to_ascii_lowercase()) {
                id.push('a')
            }
            self.styles
                .push_str(&heading_style_xml(&id, usize::from(level)));
            id
        });
        self.headings[usize::from(level)] = Some(id.clone());
        Ok(id)
    }

    /// The numbering instance for a paragraph's list: the source's own, or a
    /// new one for a list the source does not have.
    fn list_number(&mut self, format: &Format) -> Result<String> {
        let key = format.list.to_string();
        let style = self.doc.lists.get(&format.list);
        if style.is_some() && style == self.lists_of_file(&format.list).get(&format.list) {
            return Ok(key);
        }
        let paragraph = Paragraph {
            format: format.clone(),
            runs: vec![],
        };
        let kind = infer_list_abstract_kind(&paragraph, &self.doc.lists);
        let cached = if style.is_some() {
            format!("list {key}")
        } else {
            format!("kind {kind}")
        };
        if let Some((_, id)) = self.lists.iter().find(|(k, _)| *k == cached) {
            return Ok(id.clone());
        }
        // An id of its own is kept, unless the file uses it already.
        let mut own = canonical_imported_num_id(&key);
        let (mut number, mut definition) = (0u32, 0u32);
        if let Some(data) = self.parts.get("word/numbering.xml") {
            let tree = xml(data)?;
            for n in tree.root_element().children() {
                let id = |key| attribute(n, key).parse::<u32>().unwrap_or(0);
                match name(n) {
                    "num" if style.is_none() && attribute(n, "numId") == key => return Ok(key),
                    "num" => {
                        number = number.max(id("numId"));
                        if own.as_deref() == Some(attribute(n, "numId")) {
                            own = None
                        }
                    }
                    "abstractNum" => definition = definition.max(id("abstractNumId") + 1),
                    _ => (),
                }
            }
        }
        own = own.filter(|own| self.lists.iter().all(|(_, id)| id != own));
        let mut next = number.saturating_add(1);
        while self.lists.iter().any(|(_, id)| *id == next.to_string()) {
            next = next.saturating_add(1)
        }
        let number = own.unwrap_or_else(|| next.to_string());
        let definition = definition + self.lists.len() as u32;
        match style {
            Some(style) => abstract_list_xml(definition as usize, style, &mut self.abstracts),
            None => {
                let _ = write!(
                    self.abstracts,
                    "<w:abstractNum w:abstractNumId=\"{definition}\">\
                     <w:multiLevelType w:val=\"hybridMultilevel\"/>"
                );
                authored_levels(kind, &mut self.abstracts);
                self.abstracts.push_str("</w:abstractNum>")
            }
        }
        let _ = write!(
            self.numbers,
            "<w:num w:numId=\"{number}\"><w:abstractNumId w:val=\"{definition}\"/></w:num>"
        );
        self.lists.push((cached, number.clone()));
        Ok(number)
    }

    /// The attribute that says where a new link leads.
    fn link(&mut self, url: &str) -> String {
        if let Some(name) = url.strip_prefix('#') {
            let mut target = "w:anchor=\"".to_owned();
            escape_xml_attr(name, &mut target);
            return target + "\"";
        }
        format!("r:id=\"{}\"", self.link_id(url))
    }

    fn link_id(&mut self, url: &str) -> String {
        if let Some((id, _)) = self.links.iter().find(|(_, u)| u == url) {
            return id.clone();
        }
        let id = self.relationship();
        self.links.push((id.clone(), url.to_owned()));
        id
    }

    /// An id no relationship of the part has yet.
    fn relationship(&self) -> String {
        let mut n = self.rels.len() + self.links.len() + self.media.len() + 1;
        loop {
            let id = format!("rId{n}");
            if !self.rels.contains_key(&id)
                && !self.links.iter().any(|(l, _)| *l == id)
                && !self.media.iter().any(|(m, ..)| *m == id)
            {
                return id;
            }
            n += 1
        }
    }

    /// The relationship to an image that is new to the file.
    fn image(&mut self, picture: &Picture) -> Result<String> {
        const BAD: &str = "this edit would damage an object in the text";
        let data = picture.data.as_ref().ok_or(BAD)?;
        if let Some((id, ..)) = self.media.iter().find(|(.., d)| d == data) {
            return Ok(id.clone());
        }
        let (extension, _) = crate::drawing::kind(data).ok_or(BAD)?;
        let part = (1..)
            .map(|n| format!("word/media/picture{n}.{extension}"))
            .find(|part| {
                !self.parts.keys().any(|p| p.eq_ignore_ascii_case(part))
                    && !self.media.iter().any(|(_, p, _)| p == part)
            })
            .ok_or(BAD)?;
        let id = self.relationship();
        self.media.push((id.clone(), part, data.clone()));
        Ok(id)
    }

    fn new_drawing(&mut self, picture: &Picture) -> Result<String> {
        if picture.locked {
            return Err("this edit would damage an object in the text");
        }
        let id = if picture.art.is_some() {
            let mut number = self.art.len() + 1;
            loop {
                let id = format!("rIdArtwork{number}");
                let parts = picture.art_parts(&id);
                if parts.iter().all(|p| {
                    !self.rels.contains_key(&p.id)
                        && !self.parts.keys().any(|k| k.eq_ignore_ascii_case(&p.path))
                        && !self.art.iter().any(|a| a.id == p.id)
                }) {
                    self.art.extend(parts);
                    break id;
                }
                number += 1;
            }
        } else {
            self.image(picture)?
        };
        let number = self.drawing_id();
        Ok(crate::drawing::new(picture, &id, number, self.strict))
    }
    fn drawing_id(&mut self) -> u32 {
        if self.drawing == 0 {
            self.drawing = self
                .tree
                .descendants()
                .filter(|n| name(*n) == "docPr")
                .filter_map(|n| attribute(n, "id").parse::<u32>().ok())
                .filter(|id| *id < 1 << 30)
                .max()
                .unwrap_or(0)
        }
        self.drawing += 1;
        self.drawing
    }

    /// The drawing of the source, changed to this picture.
    fn changed_drawing(&mut self, n: Node<'a>, was: &Picture, now: &Picture) -> Result<String> {
        use crate::artwork::Artwork;
        if let (Some(Artwork::Diagram(before)), Some(Artwork::Diagram(after))) =
            (was.art.as_deref(), now.art.as_deref())
        {
            self.replacements.extend(after.changes(before, self.parts)?);
            if (was.width, was.height, was.anchor, &was.floating, was.side)
                == (now.width, now.height, now.anchor, &now.floating, now.side)
            {
                return Ok(self.slice(n).to_owned());
            }
        } else if now.art.is_some()
            && (now.art != was.art || matches!(now.art.as_deref(), Some(Artwork::Ink(_))))
        {
            return self.new_drawing(now);
        }
        if now.compressed && was.data != now.data {
            let data = now.data.as_deref().ok_or("invalid selection")?;
            let path = crate::package::part_path(&self.directory, &was.source);
            if self
                .parts
                .get(&path)
                .is_some_and(|old| crate::drawing::kind(old) == crate::drawing::kind(data))
                && !self.doc.any_paragraph(|p| {
                    p.runs.iter().any(|r| {
                        r.picture
                            .as_ref()
                            .is_some_and(|p| p.source == was.source && p.data != now.data)
                    })
                })
            {
                self.replacements.insert(path, data.into());
                if was.effects == now.effects
                    && was.width == now.width
                    && was.height == now.height
                    && was.anchor == now.anchor
                    && was.alt == now.alt
                    && was.floating == now.floating
                {
                    return Ok(self.slice(n).to_owned());
                }
            }
        }
        if was.effects != now.effects {
            let id = if was.data == now.data {
                n.descendants()
                    .find(|v| name(*v) == "blip")
                    .map(|v| attribute(v, "embed").to_owned())
                    .ok_or("invalid selection")?
            } else {
                self.image(now)?
            };
            let number = n
                .descendants()
                .find(|v| name(*v) == "docPr")
                .and_then(|v| attribute(v, "id").parse().ok())
                .unwrap_or(1);
            let mut safe = String::new();
            escape_xml_attr(&id, &mut safe);
            return Ok(crate::drawing::new(now, &safe, number, self.strict));
        }
        let id = match was.data == now.data {
            true => None,
            false => Some(self.image(now)?),
        };
        let range = n.range();
        let edits = crate::drawing::changed(self.raw, n, was, now, id.as_deref(), self.strict)
            .filter(|_| !was.locked)
            .ok_or("this edit would damage an object in the text")?
            .into_iter()
            .map(|(r, text)| (r.start - range.start..r.end - range.start, text))
            .collect();
        Ok(splice(self.slice(n), edits))
    }
}

/// How long the start tag at the beginning of `raw` is.
fn element_head(raw: &str) -> usize {
    let mut quote = None;
    for (i, b) in raw.bytes().enumerate() {
        match (quote, b) {
            (None, b'"' | b'\'') => quote = Some(b),
            (Some(q), _) if q == b => quote = None,
            (None, b'>') => return i + 1,
            _ => (),
        }
    }
    raw.len()
}

/// The content placed so far.
struct Placing<'p, 'a> {
    items: &'p [Item<'a>],
    wrappers: &'p [Wrapper<'a>],
    /// An item of each run, by the run's number: its first text, or the end of
    /// a field that had no result.
    runs: HashMap<u32, usize>,
    /// The paragraphs being written.
    ids: &'p [u32],
    done: Vec<Vec<Out>>,
    line: Vec<Out>,
    /// Run properties by the source leaf, the wanted format and the paragraph.
    styles: HashMap<(usize, usize, u32), Rc<String>>,
}
impl<'a> Placing<'_, 'a> {
    fn paragraph(&self) -> u32 {
        self.ids.get(self.done.len()).copied().unwrap_or(0)
    }
    fn end(&mut self) {
        self.done.push(std::mem::take(&mut self.line))
    }
    fn source(path: &[usize]) -> Vec<Around> {
        path.iter().map(|i| Around::Source(*i)).collect()
    }
    /// A mark of the source, as it was.
    fn keep(&mut self, saver: &Saver<'a>, i: usize) {
        let item = &self.items[i];
        let holder = matches!(item.kind, Kind::Holder);
        self.line.push(Out {
            art: None,
            end_caption: false,
            around: Self::source(&item.path),
            run: item.run.map(|r| {
                (
                    Some(r.range().start),
                    Rc::new(find(r, "rPr").map_or(String::new(), |p| saver.slice(p).to_owned())),
                )
            }),
            item: Some(i),
            count: item.len,
            text: false,
            xml: if holder {
                String::new()
            } else {
                saver.slice(item.node).to_owned()
            },
        })
    }
    /// The mark that a result begins, for a field that ends at item `i` and
    /// had none.
    fn begin_result(&mut self, saver: &Saver<'a>, i: usize) {
        self.keep(saver, i);
        if let Some(mark) = self.line.last_mut() {
            mark.item = None;
            mark.xml = r#"<w:fldChar w:fldCharType="separate"/>"#.into()
        }
    }
    /// The wrappers for text that has this link, starting from a path.
    fn around(
        &self,
        saver: &mut Saver<'a>,
        path: &[usize],
        link: Option<&Arc<str>>,
    ) -> Vec<Around> {
        let linked = path
            .iter()
            .position(|i| self.wrappers[*i].tag == "hyperlink");
        let has = linked.and_then(|at| self.wrappers[path[at]].link.as_ref());
        if has == link {
            return Self::source(path);
        }
        let (before, inside) = path.split_at(linked.unwrap_or(path.len()));
        // What was inside the old link stays around the text, but for a form
        // field: that is written with the link it was in.
        let mut kept = before.to_vec();
        kept.extend(inside.iter().filter(|i| {
            let tag = self.wrappers[**i].tag;
            tag != "hyperlink" && reopens(tag)
        }));
        let mut out = Self::source(&kept);
        if let Some(url) = link.filter(|url| writes_link(url, &saver.known)) {
            // A tracked change holds text only: the link goes around it.
            let at = kept
                .iter()
                .position(|i| {
                    matches!(self.wrappers[*i].tag, "ins" | "del" | "moveFrom" | "moveTo")
                })
                .unwrap_or(kept.len());
            out.insert(at, Around::Link(saver.link(url)))
        }
        out
    }
    /// A token of the source that is still there, perhaps formatted anew.
    fn matched(
        &mut self,
        saver: &mut Saver<'a>,
        new: &NewToken<'a>,
        i: usize,
        offset: usize,
    ) -> Result<()> {
        let item = &self.items[i];
        let have = &saver.trace.leaves[item.leaf].format;
        let to = self.paragraph();
        let want = if new.token == Token::PageBreak {
            have
        } else {
            new.format
        };
        let key = (item.leaf + 1, want as *const Format as usize, to);
        let properties = match self.styles.get(&key) {
            Some(p) => p.clone(),
            None => {
                let xml = Rc::new(if new.token == Token::PageBreak {
                    saver.run_xml(item.run, have, want, have.source, to)
                } else {
                    saver.text_xml(item.run, have, want, (have.source, to), self.done.len())?
                });
                self.styles.insert(key, xml.clone());
                xml
            }
        };
        let object = matches!(item.kind, Kind::Object);
        let around = if object {
            Self::source(&item.path)
        } else {
            self.around(saver, &item.path, want.link.as_ref())
        };
        let run = item.run.map(|r| (Some(r.range().start), properties));
        let special = have.art.is_some() || want.art.is_some() || have.ruby.is_some();
        if object || (item.len == 1 && !special) {
            let changed = match (new.token, new.picture) {
                (Token::Object(id), Some(now)) => {
                    let was = saver.pictures.get(&id).copied().filter(|was| *was != now);
                    was.map(|was| saver.changed_drawing(item.node, was, now))
                        .transpose()?
                }
                (Token::Object(_), None) => new
                    .field
                    .filter(|_| {
                        (have.field.is_some() || have.reference.is_some()) && name(item.node) == "t"
                    })
                    .filter(|text| **text != saver.trace.leaves[item.leaf].text)
                    .map(|text| {
                        let raw = saver.slice(item.node);
                        let mut xml = start_tag(raw);
                        escape_xml_text(text, &mut xml);
                        xml + &end_tag(raw)
                    }),
                _ => None,
            };
            self.line.push(Out {
                art: None,
                end_caption: false,
                around,
                run,
                item: changed.is_none().then_some(i),
                count: 1,
                text: false,
                xml: changed.unwrap_or_else(|| saver.slice(item.node).to_owned()),
            });
            return Ok(());
        }
        let Token::Char(c, _) = new.token else {
            return Err("the document uses markup that cannot be edited safely");
        };
        // Characters of one element are written together, and an element that
        // is all there is copied as it was.
        let mut text = String::new();
        escape_xml_text(c.encode_utf8(&mut [0; 4]), &mut text);
        if let Some(last) = self.line.last_mut() {
            if offset > 0
                && last.text
                && last.art == want.art
                && last.item == Some(i)
                && last.run == run
                && last.around == around
            {
                last.xml.push_str(&text);
                last.count += 1;
                return Ok(());
            }
        }
        self.line.push(Out {
            art: want.art,
            end_caption: false,
            around,
            run,
            item: Some(i),
            count: 1,
            text: true,
            xml: text,
        });
        Ok(())
    }
    /// New text. It takes the run of the text it was typed beside.
    fn insert(&mut self, saver: &mut Saver<'a>, new: &NewToken<'a>, after: &[usize]) -> Result<()> {
        let c = match new.token {
            Token::End(_) => {
                self.end();
                return Ok(());
            }
            Token::Object(_)
                if new.picture.is_some() || new.field.is_some() || new.format.numbered_note =>
            {
                '\u{fffc}'
            }
            Token::Object(_) => return Err("this edit would damage an object in the text"),
            // It came from elsewhere, so it is written anew below.
            Token::EmptyField(_) => '\u{fffc}',
            Token::PageBreak => '\u{c}',
            Token::Char(c, _) => c,
            // Written below by its font and code.
            Token::Sign(..) => new.format.symbol.as_ref().ok_or("invalid selection")?.shown,
        };
        let to = self.paragraph();
        let home = self
            .runs
            .get(&new.format.run)
            .filter(|_| new.format.run != 0)
            .map(|i| &self.items[*i]);
        let key = (
            home.map_or(0, |h| h.leaf + 1),
            new.format as *const Format as usize,
            to,
        );
        let properties = match self.styles.get(&key) {
            Some(p) => p.clone(),
            None => {
                let xml = match home {
                    Some(home) => {
                        let have = saver.trace.runs[new.format.run as usize - 1].clone();
                        let ids = (have.source, to);
                        saver.text_xml(home.run, &have, new.format, ids, self.done.len())?
                    }
                    None => {
                        let from = new.format.source;
                        let have = saver.base(from).clone();
                        // A page break of its own has no format to keep.
                        if c == '\u{c}' && new.format.run == 0 {
                            String::new()
                        } else {
                            saver.text_xml(None, &have, new.format, (from, to), self.done.len())?
                        }
                    }
                };
                let xml = Rc::new(xml);
                self.styles.insert(key, xml.clone());
                xml
            }
        };
        // Stay inside what is around both neighbours, or with the own run.
        let before: Vec<usize> = self
            .line
            .last()
            .map(|o| {
                o.around
                    .iter()
                    .filter_map(|a| match a {
                        Around::Source(i) => Some(*i),
                        Around::Link(_) | Around::Mine(_) => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let shared = before.iter().zip(after).take_while(|(a, b)| a == b).count();
        // What took the place of other text stays inside all that text was in.
        let stands_in = new.format.stands_in && home.is_some();
        let mut path = match home {
            Some(h) if stands_in || *h.path == before || *h.path == after => (*h.path).clone(),
            _ => before[..shared].to_vec(),
        };
        // Typed text that reads as inserted is an insertion of its own: of
        // the one who typed it, not of whoever inserted the text around it.
        // Inside a control inside the insertion, it stays in that insertion:
        // the control cannot be written twice.
        let in_ins = path
            .iter()
            .position(|w| matches!(self.wrappers[*w].tag, "ins" | "moveTo"));
        let mut mine = new.format.change == Some(Change::Insertion) || in_ins.is_some();
        if let Some(at) = in_ins {
            mine &= path[at..].iter().all(|w| reopens(self.wrappers[*w].tag));
        }
        if stands_in {
            path.retain(|w| match self.wrappers[*w].tag {
                "del" | "moveFrom" => false,
                "ins" | "moveTo" => !mine,
                _ => true,
            })
        } else if let Some(cut) = path.iter().enumerate().position(|(i, w)| {
            match self.wrappers[*w].tag {
                // A field would take it away, and it was not deleted.
                "fldSimple" => i >= shared,
                "del" | "moveFrom" => true,
                "ins" | "moveTo" => mine,
                _ => false,
            }
        }) {
            path.truncate(cut)
        }
        let mut around = self.around(saver, &path, new.format.link.as_ref());
        if mine {
            let who = new
                .format
                .change_author
                .clone()
                .unwrap_or_else(crate::edit::author);
            around.push(Around::Mine(who))
        }
        let start = home.and_then(|h| h.run).map(|r| r.range().start);
        let run = Some((start, properties));
        let sign = sign_xml(new.format, c)
            .filter(|_| matches!(new.token, Token::Char(..) | Token::Sign(..)));
        let (text, xml) = match c {
            _ if sign.is_some() => (false, sign.unwrap_or_default()),
            '\t' => (false, "<w:tab/>".to_owned()),
            '\u{2011}' => (false, "<w:noBreakHyphen/>".to_owned()),
            '\u{ad}' => (false, "<w:softHyphen/>".to_owned()),
            '\n' | '\r' => (false, "<w:br/>".to_owned()),
            '\u{b}' => (false, r#"<w:br w:type="column"/>"#.to_owned()),
            '\u{c}' => (false, "<w:br w:type=\"page\"/>".to_owned()),
            _ if new.format.numbered_note => {
                let id = new
                    .format
                    .note
                    .as_deref()
                    .and_then(|id| id.parse::<i32>().ok())
                    .ok_or("invalid selection")?;
                (false, format!(r#"<w:footnoteReference w:id="{id}"/>"#))
            }
            _ if new.field.is_some() => (false, cached_field(new.format, new.field)),
            _ if matches!(new.token, Token::EmptyField(_)) => {
                (false, cached_field(new.format, Some("")))
            }
            _ if matches!(new.token, Token::Object(_)) => {
                let picture = new.picture.ok_or("invalid selection")?;
                (false, saver.new_drawing(picture)?)
            }
            c => {
                let mut xml = String::new();
                escape_xml_text(c.encode_utf8(&mut [0; 4]), &mut xml);
                (true, xml)
            }
        };
        if let Some(last) = self.line.last_mut() {
            if text
                && last.text
                && last.art == new.format.art
                && last.item.is_none()
                && last.run == run
                && last.around == around
            {
                last.xml.push_str(&xml);
                return Ok(());
            }
        }
        self.line.push(Out {
            art: new.format.art,
            end_caption: matches!(new.format.reference, Some(crate::Reference::Sequence(_))),
            around,
            run,
            item: None,
            count: 0,
            text,
            xml,
        });
        Ok(())
    }
}

/// A newly inserted Word field and its cached result.
fn cached_field(format: &Format, result: Option<&str>) -> String {
    let mut escaped = String::new();
    if let Some(code) = &format.field_code {
        escape_xml_text(code, &mut escaped);
    }
    let instruction = match format.field {
        None => escaped.as_str(),
        Some(crate::PageField::NumPages) => "NUMPAGES",
        Some(crate::PageField::SectionPages) => "SECTIONPAGES",
        _ => "PAGE",
    };
    let mut text = String::new();
    escape_xml_text(result.unwrap_or("1"), &mut text);
    format!(
        "<w:fldChar w:fldCharType=\"begin\"/>\
         <w:instrText xml:space=\"preserve\"> {instruction} </w:instrText>\
         <w:fldChar w:fldCharType=\"separate\"/><w:t>{text}</w:t>\
         <w:fldChar w:fldCharType=\"end\"/>"
    )
}

/// What to change so that text that reads as `have` reads as `want`. `moved`
/// are the paragraph it was in and the one it goes to, if they are not one.
pub(crate) fn text_ops(have: &Format, want: &Format, moved: Option<(&Format, &Format)>) -> Vec<Op> {
    let mut ops = vec![];
    crate::typography::properties(have, want, |tag, xml| {
        let key = if tag == "shadow" { "w14:shadow" } else { tag };
        if key == "textFill" {
            ops.push(Op::Remove("gradFill"));
        }
        ops.push(xml.map_or(Op::Remove(key), |xml| Op::Put(key, xml)));
    });
    // Where the two paragraphs differ, the text says for itself what it is:
    // a style of its own may turn the paragraph's property the other way.
    macro_rules! set {
        ($field:ident) => {
            have.$field != want.$field || moved.is_some_and(|(a, b)| a.$field != b.$field)
        };
    }
    let mut fonts = vec![];
    let mut gone = vec![];
    // Without a font of its own, text that is no longer in a font of signs
    // needs a name to leave it: what Word uses where nothing is said.
    let real: Arc<str> = "Times New Roman".into();
    let named = |have: &str, want: &Arc<str>| {
        if want.is_empty() && SymbolFont::named(have).is_some() {
            real.clone()
        } else {
            want.clone()
        }
    };
    for (script, (changed, font, key, theme)) in [
        (
            set!(font),
            named(&have.font, &want.font),
            "ascii",
            "asciiTheme",
        ),
        (
            set!(western_font),
            named(&have.western_font, &want.western_font),
            "hAnsi",
            "hAnsiTheme",
        ),
        (
            set!(cs_font),
            named(&have.cs_font, &want.cs_font),
            "cs",
            "cstheme",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if !changed || font.is_empty() {
            continue;
        }
        // A font the text still has from the theme keeps its name there.
        match want.theme.as_ref().and_then(|t| t.font(script, &font)) {
            Some(name) => {
                fonts.push((theme, name.to_owned()));
                gone.push(key)
            }
            None => {
                fonts.push((key, font.to_string()));
                gone.push(theme)
            }
        }
    }
    if !fonts.is_empty() {
        ops.push(Op::Attrs("rFonts", fonts, gone))
    }
    for (changed, on, tag) in [
        (set!(bold), want.bold, "b"),
        (set!(italic), want.italic, "i"),
        (set!(strike), want.strike, "strike"),
        (set!(double_strike), want.double_strike, "dstrike"),
        (set!(caps), want.caps, "caps"),
        (set!(small_caps), want.small_caps, "smallCaps"),
        (set!(hidden), want.hidden, "vanish"),
        (set!(rtl), want.rtl, "rtl"),
    ] {
        if changed {
            ops.push(Op::toggle(tag, on))
        }
    }
    for (changed, on, tag) in [
        (set!(cs_bold), want.cs_bold, "bCs"),
        (set!(cs_italic), want.cs_italic, "iCs"),
    ] {
        if changed {
            ops.push(on.map_or(Op::Remove(tag), |on| Op::toggle(tag, on)))
        }
    }
    if set!(script) {
        ops.push(Op::val("vertAlign", script_name(want.script)))
    }
    if set!(raised) {
        ops.push(Op::val("position", &half_points(want.raised)))
    }
    if set!(letter_spacing) && want.letter_spacing.is_finite() {
        let twips = (want.letter_spacing.clamp(-1584., 1584.) * 20.).round() as i64;
        ops.push(Op::val("spacing", &twips.to_string()))
    }
    if set!(text_scale) {
        ops.push(Op::val("w", &want.text_scale.unwrap_or(100).to_string()))
    }
    if set!(kern) {
        ops.push(Op::val("kern", &want.kern.unwrap_or(0).to_string()))
    }
    if set!(underline) || set!(underline_kind) || set!(underline_color) {
        ops.push(Op::Put("u", crate::write::underline_xml(want)))
    }
    if set!(color) || have.color_in_theme() != want.color_in_theme() {
        let named = want.theme.as_ref().and_then(|t| t.color.as_ref());
        ops.push(match want.color {
            Some(c) if crate::theme::written(named, c).is_some() => Op::Put(
                "color",
                format!(
                    "<w:color{}/>",
                    crate::theme::written(named, c).unwrap_or_default()
                ),
            ),
            Some([r, g, b]) => Op::val("color", &format!("{r:02X}{g:02X}{b:02X}")),
            None => Op::val("color", "auto"),
        })
    }
    if set!(highlight) {
        match want.highlight {
            None => ops.push(Op::val("highlight", "none")),
            Some(c) => {
                if let Some(name) = highlight_name(c) {
                    ops.push(Op::val("highlight", name))
                }
            }
        }
    }
    if set!(run_border) {
        ops.push(border_op("bdr", want.run_border))
    }
    if set!(shade) || set!(pattern) {
        let named = want.theme.as_ref().and_then(|t| t.shade.as_ref());
        if let Some(attributes) = want.shade.and_then(|c| crate::theme::written(named, c)) {
            ops.push(Op::Put("shd", format!("<w:shd{attributes}/>")))
        } else {
            ops.push(shading_op(want.shade, want.pattern.as_deref()))
        }
    }
    for (changed, size, tag) in [
        (set!(size), want.size, "sz"),
        (set!(cs_size), want.cs_size, "szCs"),
    ] {
        if let Some(size) = size.filter(|s| changed && s.is_finite()) {
            let half = (size.clamp(crate::SIZES[0], crate::SIZES[1]) * 2.).round() as u32;
            ops.push(Op::val(tag, &half.to_string()))
        }
    }
    let mut languages = vec![];
    if have.proofing != want.proofing {
        let had = have.proofing.as_deref().cloned().unwrap_or_default();
        let proof = want.proofing.as_deref().cloned().unwrap_or_default();
        if had.off != proof.off {
            ops.push(Op::toggle("noProof", proof.off))
        }
        for (name, old, new) in [
            ("val", had.latin, proof.latin),
            ("bidi", had.complex, proof.complex),
            ("eastAsia", had.east_asia, proof.east_asia),
        ] {
            if let Some(new) = new.filter(|new| old.as_ref() != Some(new)) {
                let mut value = String::new();
                escape_xml_attr(&new, &mut value);
                languages.push((name, value))
            }
        }
    }
    if have.language != want.language && !languages.iter().any(|(name, _)| *name == "bidi") {
        if let Some(language) = want.language {
            languages.push(("bidi", language.into()))
        }
    }
    if !languages.is_empty() {
        ops.push(Op::Attrs("lang", languages, vec![]))
    }
    ops
}

/// Paragraph properties other than the style, list, frame and mark.
/// Callers use `frame_ops` separately to preserve untouched border and shading XML.
pub(crate) fn paragraph_ops(have: &Format, want: &Format, ops: &mut Vec<Op>) {
    if want.contents {
        if let Some(stop) = want.tab_stops.as_deref().and_then(|v| v.first()) {
            let side = if want.bidi == Some(true) {
                "left"
            } else {
                "right"
            };
            ops.push(Op::Put(
                "tabs",
                format!(
                    r#"<w:tabs><w:tab w:val="{side}" w:leader="dot" w:pos="{}"/></w:tabs>"#,
                    (stop.position * 20.).round() as i64
                ),
            ));
        }
    }
    for (tag, from, to) in [
        (
            "suppressLineNumbers",
            have.suppress_line_numbers,
            want.suppress_line_numbers,
        ),
        (
            "suppressAutoHyphens",
            have.suppress_auto_hyphens,
            want.suppress_auto_hyphens,
        ),
        ("autoSpaceDE", have.auto_space_de, want.auto_space_de),
        ("autoSpaceDN", have.auto_space_dn, want.auto_space_dn),
    ] {
        if from != to {
            ops.push(to.map_or(Op::Remove(tag), |on| Op::toggle(tag, on)));
        }
    }
    if have.text_frame != want.text_frame {
        ops.push(
            want.text_frame
                .as_ref()
                .map_or(Op::Remove("framePr"), |f| Op::Put("framePr", f.xml())),
        );
    }
    if have.page_break != want.page_break {
        ops.push(Op::toggle("pageBreakBefore", want.page_break))
    }
    if have.keep_lines != want.keep_lines {
        ops.push(Op::toggle("keepLines", want.keep_lines))
    }
    if widows(have) != widows(want) {
        ops.push(Op::toggle("widowControl", widows(want)))
    }
    if have.bidi != want.bidi {
        ops.push(
            want.bidi
                .map_or(Op::Remove("bidi"), |on| Op::toggle("bidi", on)),
        )
    }
    if have.spacing != want.spacing
        || have.auto_spacing != want.auto_spacing
        || at_least(have) != at_least(want)
    {
        let (mut set, mut gone) = (vec![], vec![]);
        for (i, key, automatic) in [
            (0, "before", "beforeAutospacing"),
            (1, "after", "afterAutospacing"),
            (2, "line", "lineRule"),
        ] {
            if i < 2 && have.auto_spacing[i] != want.auto_spacing[i] {
                // The style may ask for it too, so this says "no".
                let on = u8::from(want.auto_spacing[i]);
                set.push((automatic, on.to_string()))
            } else if have.spacing[i] == want.spacing[i]
                && (i < 2 || at_least(have) == at_least(want))
            {
                continue;
            } else if i == 2 {
                gone.push(automatic)
            }
            // An attribute that says "no" to the automatic space of the
            // style stays.
            match want.spacing[i].filter(|v| v.is_finite()) {
                None => gone.push(key),
                Some(v) if i == 2 => {
                    let (value, rule) = if v < 0. {
                        ((-v).clamp(0.1, 10.) * 240., "auto")
                    } else {
                        let rule = if at_least(want) { "atLeast" } else { "exact" };
                        (v.clamp(0., 1000.) * 20., rule)
                    };
                    set.push((key, format!("{}", value.round() as i64)));
                    set.push(("lineRule", rule.into()))
                }
                Some(v) => {
                    gone.push(if i == 0 { "beforeLines" } else { "afterLines" });
                    set.push((key, format!("{}", (v.max(0.) * 20.).round() as i64)))
                }
            }
        }
        ops.push(Op::Attrs("spacing", set, gone))
    }
    if have.tab_stops != want.tab_stops || have.tab_clears != want.tab_clears {
        let mut xml = String::new();
        crate::write::write_tabs(want, &mut xml);
        ops.push(if xml.is_empty() {
            Op::Remove("tabs")
        } else {
            Op::Put("tabs", xml)
        });
    }
    if have.indent != want.indent {
        let (mut set, mut gone) = (vec![], vec![]);
        let twips = |v: f32| format!("{}", (v * 20.).round() as i64);
        let [left, right, first] = want.indent;
        if have.indent[0] != left {
            let rtl = want.bidi.unwrap_or(want.rtl);
            gone.extend([
                if rtl { "left" } else { "start" },
                "leftChars",
                "startChars",
            ]);
            set.push((if rtl { "start" } else { "left" }, twips(left)))
        }
        if have.indent[1] != right {
            let rtl = want.bidi.unwrap_or(want.rtl);
            gone.extend([if rtl { "right" } else { "end" }, "rightChars", "endChars"]);
            set.push((if rtl { "end" } else { "right" }, twips(right)))
        }
        if have.indent[2] != first {
            gone.extend(["firstLineChars", "hangingChars"]);
            if first < 0. {
                gone.push("firstLine");
                set.push(("hanging", twips(-first)))
            } else {
                gone.push("hanging");
                set.push(("firstLine", twips(first)))
            }
        }
        ops.push(Op::Attrs("ind", set, gone))
    }
    if have.align != want.align {
        ops.push(if want.align.is_empty() {
            Op::Remove("jc")
        } else {
            Op::val(
                "jc",
                match &*want.align {
                    "physical-right" | "right" | "end" => "right",
                    "center" => "center",
                    "both" | "justify" => "both",
                    "distribute" | "kashida" => "distribute",
                    _ => "left",
                },
            )
        })
    }
}

/// Add elements at the end of a part's root. `{}` in them is the prefix the
/// root itself uses.
pub(crate) fn append(data: &[u8], elements: &str) -> Result<String> {
    let tree = xml(data)?;
    let raw = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
    let range = tree.root_element().range();
    let root = &raw[range.clone()];
    let close = end_tag(root);
    let prefix = close[2..]
        .split_once(':')
        .map_or(String::new(), |(p, _)| format!("{p}:"));
    let elements = elements.replace("{}", &prefix);
    let body = element_head(root);
    let (head, rest) = match root.rfind("</").filter(|e| *e >= body) {
        Some(end) => (root[..end].to_owned(), &root[end..]),
        None => (start_tag(root), close.as_str()),
    };
    Ok(format!(
        "{}{head}{elements}{rest}{}",
        &raw[..range.start],
        &raw[range.end..]
    ))
}
/// A part that names its own namespace `w`, whatever else it calls it.
fn with_prefix(data: &[u8]) -> Result<String> {
    let tree = xml(data)?;
    let root = tree.root_element();
    let mut text = String::from_utf8_lossy(data).into_owned();
    let own = root.tag_name().namespace();
    match (root.lookup_namespace_uri(Some("w")), own) {
        (Some(w), Some(own)) if w == own => (),
        (None, Some(own)) => {
            let start = root.range().start;
            let head = element_head(&text[start..]);
            let at = start + text[start..start + head].trim_end_matches(['>', '/']).len();
            text.insert_str(at, &format!(" xmlns:w=\"{own}\""))
        }
        _ => return Err("the document uses markup that cannot be edited safely"),
    }
    Ok(text)
}
fn insert_numbering(data: &[u8], abstracts: &str, numbers: &str) -> Result<String> {
    let tree = xml(data)?;
    let raw = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
    let root = tree.root_element();
    let mut edits = vec![];
    let children = || root.children().filter(|n| n.is_element());
    let Some(last) = children().rfind(|n| name(*n) == "num") else {
        // Definitions come before instances, and both before what may follow.
        return match children().rfind(|n| name(*n) == "abstractNum") {
            Some(n) => {
                let at = n.range().end;
                Ok(format!("{}{abstracts}{numbers}{}", &raw[..at], &raw[at..]))
            }
            None => append(data, &format!("{abstracts}{numbers}")),
        };
    };
    if let Some(first) = children().find(|n| name(*n) == "num") {
        edits.push((
            first.range().start..first.range().start,
            abstracts.to_owned(),
        ))
    }
    edits.push((last.range().end..last.range().end, numbers.to_owned()));
    Ok(splice(raw, edits))
}
pub(crate) fn splice(raw: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(raw.len() + 1024);
    let mut at = 0;
    for (range, text) in edits {
        out.push_str(&raw[at..range.start]);
        out.push_str(&text);
        at = range.end
    }
    out + &raw[at..]
}

/// Whether the package holds macros.
pub(crate) fn has_macros(bytes: &[u8]) -> bool {
    zip::ZipArchive::new(Cursor::new(bytes)).is_ok_and(|archive| {
        archive
            .file_names()
            .flatten()
            .any(|name| name.to_ascii_lowercase().ends_with("vbaproject.bin"))
    })
}

/// The package carries a digital signature, which any change makes void.
pub(crate) fn has_signature(bytes: &[u8]) -> bool {
    zip::ZipArchive::new(Cursor::new(bytes)).is_ok_and(|archive| {
        archive
            .file_names()
            .flatten()
            .any(|name| name.to_ascii_lowercase().starts_with(SIGNATURES))
    })
}
const SIGNATURES: &str = "_xmlsignatures/";

/// Word's "Restrict editing" is on: the document may be read, or only filled
/// in, commented or changed with tracking, which this editor cannot do.
pub(crate) fn editing_restricted(bytes: &[u8]) -> bool {
    restriction(bytes).is_some()
}

pub(crate) fn restriction(bytes: &[u8]) -> Option<&'static str> {
    let parts = unpack(bytes).ok()?;
    let tree = xml(settings(&parts)?).ok()?;
    let n = tree.descendants().find(|n| {
        name(*n) == "documentProtection"
            && matches!(attribute(*n, "enforcement"), "1" | "true" | "on")
            && !matches!(attribute(*n, "edit"), "" | "none")
    })?;
    Some(match attribute(n, "edit") {
        "comments" => "comments",
        "forms" => "forms",
        "trackedChanges" => "trackedChanges",
        _ => "readOnly",
    })
}

/// The settings part of the package (resolved via the main document's
/// relationships when present, falling back to `word/settings.xml`).
pub(crate) fn settings(parts: &Parts) -> Option<&[u8]> {
    settings_part(parts).map(|(_, data)| data.as_ref())
}

fn settings_part(parts: &Parts) -> Option<(&String, &Arc<[u8]>)> {
    let resolved = (|| {
        let doc = main_part(parts).ok()??;
        let rels_data = parts.get(&part_rels(&doc))?;
        let rels = xml(rels_data).ok()?;
        let rel = rels.descendants().find(|n| {
            name(*n) == "Relationship"
                && attribute(*n, "Type").ends_with("/relationships/settings")
                && !attribute(*n, "TargetMode").eq_ignore_ascii_case("External")
        })?;
        let raw = attribute(rel, "Target");
        if raw.is_empty() {
            return None;
        }
        let combined = raw
            .strip_prefix('/')
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{}{raw}", directory(&doc)));
        let mut norm = Vec::new();
        for seg in combined.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    norm.pop();
                }
                s => norm.push(s),
            }
        }
        Some(norm.join("/"))
    })();
    if let Some(path) = resolved {
        if let Some(found) = parts.iter().find(|(n, _)| n.eq_ignore_ascii_case(&path)) {
            return Some(found);
        }
    }
    parts
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("word/settings.xml"))
}

/// Whether the settings of the package turn on the setting `tag`.
fn setting_on(parts: &Parts, tag: &str) -> bool {
    let Some(Ok(settings)) = settings(parts).map(xml) else {
        return false;
    };
    let on = settings
        .root_element()
        .children()
        .find(|n| name(*n) == tag)
        .map(|n| !matches!(attribute(n, "val"), "0" | "false" | "off"));
    on.unwrap_or(false)
}

/// The package without its digital signature: the parts of the signature,
/// the relationship that leads to them and their content types.
pub(crate) fn unsign(parts: &Parts, changed: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    for (part, keep) in [
        (
            "_rels/.rels",
            (|n: roxmltree::Node<'_, '_>| {
                name(n) != "Relationship"
                    || !attribute(n, "Type").ends_with("/digital-signature/origin")
            }) as fn(roxmltree::Node<'_, '_>) -> bool,
        ),
        (TYPES, |n| match name(n) {
            "Override" => !attribute(n, "PartName")
                .to_ascii_lowercase()
                .starts_with("/_xmlsignatures/"),
            "Default" => !attribute(n, "Extension").eq_ignore_ascii_case("sigs"),
            _ => true,
        }),
    ] {
        let data: Vec<u8> = match changed.get(part) {
            Some(data) => data.clone(),
            None => match parts.get(part) {
                Some(data) => data.to_vec(),
                None => continue,
            },
        };
        let text = std::str::from_utf8(&data).map_err(|_| "XML encoding")?;
        let tree = xml(&data)?;
        let gone: Vec<(Range<usize>, String)> = tree
            .root_element()
            .children()
            .filter(|n| n.is_element() && !keep(*n))
            .map(|n| (n.range(), String::new()))
            .collect();
        if !gone.is_empty() {
            changed.insert(part.to_owned(), splice(text, gone).into_bytes());
        }
    }
    Ok(())
}

/// The time now, as tracked changes record it. None where the system has no
/// clock to ask, as in a browser.
#[cfg(target_arch = "wasm32")]
fn now() -> Option<String> {
    None
}
/// The time now, as tracked changes record it.
#[cfg(not(target_arch = "wasm32"))]
fn now() -> Option<String> {
    {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
        // Days to a civil date, after Howard Hinnant.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        Some(format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
            rest / 3600,
            rest / 60 % 60,
            rest % 60
        ))
    }
}

/// An element around text that may be written as two, one on each side of
/// something new: a link, a tracked change. A content control or a simple
/// field may not: they would be two fields.
fn reopens(tag: &str) -> bool {
    matches!(
        tag,
        "hyperlink"
            | "ins"
            | "del"
            | "moveFrom"
            | "moveTo"
            | "smartTag"
            | "customXml"
            | "dir"
            | "bdo"
    )
}

/// The start tag of a tracked change with another number.
fn with_id(open: &str, id: u64) -> String {
    let mut from = 0;
    while let Some(found) = open[from..].find("id=") {
        let at = from + found;
        let name_start = open[..at]
            .rfind(|c: char| c.is_whitespace())
            .map_or(0, |p| p + 1);
        let prefix = &open[name_start..at];
        let quote = open[at + 3..].chars().next();
        if (prefix.is_empty() || prefix.ends_with(':') && !prefix.contains(['"', '\'', '=']))
            && matches!(quote, Some('"' | '\''))
        {
            let value = at + 4;
            if let Some(len) = open[value..].find(quote.unwrap_or('"')) {
                return format!("{}{id}{}", &open[..value], &open[value + len..]);
            }
        }
        from = at + 3;
    }
    open.to_owned()
}

/// The content types of a document, for a package that was a template. What is
/// made from a template is not one.
fn no_template(parts: &Parts) -> Option<String> {
    let types = std::str::from_utf8(parts.get(TYPES)?).ok()?;
    let macro_document = if parts
        .keys()
        .any(|name| name.to_ascii_lowercase().ends_with("vbaproject.bin"))
    {
        "application/vnd.ms-word.document.macroEnabled.main+xml"
    } else {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
    };
    let out = types
        .replace(
            "wordprocessingml.template.main+xml",
            "wordprocessingml.document.main+xml",
        )
        .replace(
            "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
            macro_document,
        );
    (out != types).then_some(out)
}

/// Write `doc` back into the package it came from.
pub(crate) fn save(doc: &Document, origin: &Origin) -> Result<Vec<u8>> {
    if doc.sections.iter().any(|(_, s)| s.added) {
        let mut text = doc.clone();
        text.sections.retain(|(_, s)| !s.added);
        return pages::finish(save_text(&text, origin, false)?.0, doc);
    }
    let (bytes, setup) = save_text(doc, origin, false)?;
    match setup {
        Setup::Same => Ok(bytes),
        Setup::Changed => pages::finish(bytes, doc),
        // The headers of a section that is gone were those of the next too.
        Setup::Fewer => Ok(pages::finish(bytes.clone(), doc).unwrap_or(bytes)),
    }
}
/// How the page setup of a document compares with that of its file.
enum Setup {
    Same,
    Fewer,
    Changed,
}

/// Write the text of `doc` into the package. A header or footer (`story`) is
/// saved on its own, as the body of the package.
fn save_text(doc: &Document, origin: &Origin, story: bool) -> Result<(Vec<u8>, Setup)> {
    let (mut read, mut trace) = parse_traced(&origin.0)?;
    tables::settle_places(&mut read, &mut trace, doc)?;
    let dropped = read
        .sections
        .len()
        .checked_sub(doc.sections.len())
        .ok_or("page setup changes cannot be saved into this file yet")?;
    let changed = (dropped > 0 && !doc.running.is_empty())
        || !doc.stories.is_empty()
        || doc.compat != read.compat
        || doc.hyphenation != read.hyphenation
        || !pages::same(&doc.section, &read.section)
        || doc
            .sections
            .iter()
            .zip(&read.sections[dropped..])
            .any(|((_, a), (_, b))| !pages::same(a, b));
    let setup = match (changed && !story, dropped) {
        (true, _) => Setup::Changed,
        (false, 0) => Setup::Same,
        (false, _) => Setup::Fewer,
    };
    let side = |d: &Document| {
        // The headers that were edited are saved after this.
        let mut names: Vec<_> = d
            .running
            .iter()
            .filter(|(name, _)| !doc.stories.contains_key(*name))
            .collect();
        names.sort_by_key(|(name, _)| name.as_str());
        let mut out = String::new();
        for (_, paragraphs) in names {
            out.extend(text_of(paragraphs))
        }
        // The first run of a note is its number, which follows its reference.
        let body = |p: &Paragraph| {
            let mut p = p.clone();
            p.runs.drain(..p.runs.len().min(1));
            p
        };
        for p in d.footnotes.iter().filter(|p| !p.format.numbered_note) {
            out.extend(text_of(&[body(p)]));
        }
        out.push('\u{1}');
        let endnotes: Vec<_> = d.endnotes.iter().map(body).collect();
        out.extend(text_of(&endnotes));
        for paragraphs in [&d.comments, &d.header, &d.footer] {
            out.push('\u{1}');
            out.extend(text_of(paragraphs))
        }
        out
    };
    if !story && side(doc) != side(&read) {
        return Err("header, footer, note or comment changes cannot be saved into this file yet");
    }
    // Paragraphs number themselves by lists the file defines.
    if read.lists.iter().any(|(id, style)| {
        doc.lists.get(id) != Some(style) && doc.any_paragraph(|p| p.format.list == *id)
    }) {
        return Err("list definition changes cannot be saved into this file yet");
    }
    let parts = unpack(&origin.0)?;
    let path = main_part(&parts)?.unwrap_or_else(|| "word/document.xml".to_owned());
    let data = parts.get(&path).ok_or("missing document")?;
    let source = std::str::from_utf8(data).map_err(|_| "XML encoding")?;
    let (marked, said) = scholar::Said::of(source)?;
    let raw: &str = &marked;
    let tree = xml(raw.as_bytes())?;
    let root = tree.root_element();
    let namespace = root
        .tag_name()
        .namespace()
        .ok_or("the document uses markup that cannot be edited safely")?;
    let strict = namespace.starts_with("http://purl.oclc.org/");
    let rels_path = part_rels(&path);
    let mut rels = HashMap::new();
    let (mut styled, mut numbered) = (false, false);
    if let Some(data) = parts.get(&rels_path) {
        for n in xml(data)?
            .descendants()
            .filter(|n| name(*n) == "Relationship")
        {
            let kind = attribute(n, "Type");
            styled |= kind.ends_with("/styles");
            numbered |= kind.ends_with("/numbering");
            rels.insert(attribute(n, "Id").to_owned(), attribute(n, "Target").into());
        }
    }
    let mut elements = HashMap::new();
    for n in tree.descendants().filter(|n| n.is_element()) {
        if matches!(name(n), "p" | "r" | "tbl" | "tr" | "tc") {
            elements.insert(n.range().start, n);
        }
    }
    let mut live_graphics = HashSet::new();
    let mut record = |p: &Paragraph| {
        for g in p.format.graphics.as_deref().unwrap_or_default() {
            live_graphics.insert(g.source_id);
        }
    };
    for block in &doc.blocks {
        match block {
            Block::Paragraph(p) => record(p),
            Block::Table(rows) => {
                for cell in rows.iter().flatten() {
                    cell.paragraphs.iter().for_each(&mut record);
                }
            }
            Block::Break => {}
        }
    }
    let sheet = doc
        .styles
        .clone()
        .unwrap_or_else(crate::Styles::new_document);
    let sheet_tree = sheet.tree()?;
    let mut saver = Saver {
        sheet: RefCell::new(Open::new(&sheet, &sheet_tree)),
        used: HashSet::new(),
        goals: vec![],
        live_graphics,
        raw,
        tree: &tree,
        namespace,
        trace: &trace,
        read: &read,
        doc,
        parts: &parts,
        directory: directory(&path),
        rels,
        elements,
        plain: Format::default(),
        started: HashSet::new(),
        reopened: HashSet::new(),
        edits: vec![],
        links: vec![],
        pictures: read
            .blocks
            .iter()
            .flat_map(|block| {
                let (one, rows) = match block {
                    Block::Paragraph(p) => (Some(p.as_ref()), None),
                    Block::Table(rows) => (None, Some(rows)),
                    Block::Break => (None, None),
                };
                let cells = rows.into_iter().flatten().flatten();
                one.into_iter().chain(cells.flat_map(|c| &c.paragraphs))
            })
            .flat_map(|p| &p.runs)
            .filter_map(|r| Some((r.format.object, r.picture.as_ref()?)))
            .collect(),
        waiting: links::paragraphs(&read)
            .flat_map(|(_, p)| &p.runs)
            .filter(|r| waits(r))
            .map(|r| r.format.run)
            .collect(),
        media: vec![],
        drawing: 0,
        art: vec![],
        replacements: BTreeMap::new(),
        strict,
        known: links_of(&read),
        kept: vec![],
        placed: HashSet::new(),
        unmarked: HashSet::new(),
        uncommented: HashSet::new(),
        lists: vec![],
        abstracts: String::new(),
        numbers: String::new(),
        headings: Default::default(),
        styles: String::new(),
        bookmarked: read
            .bookmarks
            .iter()
            .map(|(name, _)| name.to_lowercase())
            .collect(),
        next_id: 0,
        in_cell: false,
        nameless: setting_on(&parts, "removePersonalInformation"),
        timeless: setting_on(&parts, "removeDateAndTime"),
    };
    let blocks = pieces(&read.blocks);
    let units: Vec<Unit<'_>> = trace
        .units
        .iter()
        .filter(|u| !u.blocks.is_empty())
        .map(|u| Unit {
            range: u.range.clone(),
            paragraph: u.paragraph,
            read: blocks[u.blocks.clone()].to_vec(),
        })
        .collect();
    let new = pieces(&doc.blocks);
    let mut ends = vec![vec![]; new.len()];
    for (i, (end, section)) in doc.sections.iter().enumerate() {
        ends.get_mut(end.wrapping_sub(1))
            .ok_or("page setup changes cannot be saved into this file yet")?
            .push(
                section
                    .source_section
                    .filter(|&idx| idx < read.sections.len())
                    .unwrap_or(dropped + i),
            )
    }
    if units.is_empty() {
        // A body with nothing in it yet.
        let body = find(root, "body").ok_or("missing body")?;
        let mut text = String::new();
        for (piece, ends) in new.iter().zip(&ends) {
            if !ends.is_empty() {
                return Err("page setup changes cannot be saved into this file yet");
            }
            saver.lone_piece(piece, &mut text)?
        }
        let blank = matches!(&new[..], [Piece::Paragraph(p)] if p.runs.is_empty() && p.format.anchors.is_none()
            && same_paragraph_format(&p.format, &Format::default()));
        if !blank {
            let range = body.range();
            let inner = &raw[range.clone()];
            match find(body, "sectPr") {
                Some(s) => saver.edits.push((s.range().start..s.range().start, text)),
                None => saver.edits.push((
                    range.clone(),
                    format!("{}{text}{}", start_tag(inner), end_tag(inner)),
                )),
            }
        }
    } else {
        saver.blocks(&units, &new, &ends)?
    }
    let types = no_template(&parts);
    // Boundary edits are applied after the ordinary paragraph patches.
    if saver.edits.is_empty() && bookmarks::unchanged(&read, doc) {
        let Some(types) = types else {
            return Ok((origin.0.to_vec(), setup));
        };
        // A template saved as a document is no longer the file that was
        // signed: its signature would only fail, so it goes.
        let mut changed = BTreeMap::from([(TYPES.to_owned(), types.into_bytes())]);
        let unsigned = has_signature(&origin.0);
        if unsigned {
            unsign(&parts, &mut changed)?
        }
        return Ok((repack(&origin.0, changed, unsigned)?, setup));
    }
    let mut declared = String::new();
    let relationships = if strict { STRICT } else { TRANSITIONAL };
    match root.lookup_namespace_uri(Some("w")) {
        Some(uri) if uri == namespace => (),
        None => {
            let _ = write!(declared, " xmlns:w=\"{namespace}\"");
        }
        Some(_) => return Err("the document uses markup that cannot be edited safely"),
    }
    if !saver.links.is_empty() && root.lookup_namespace_uri(Some("r")).is_none() {
        let _ = write!(declared, " xmlns:r=\"{relationships}\"");
    }
    if !declared.is_empty() {
        let start = root.range().start;
        let head = element_head(&raw[start..]);
        let at = start + raw[start..start + head].trim_end_matches(['>', '/']).len();
        saver.edits.push((at..at, declared))
    }
    let empty = saver.emptied_wrappers();
    saver.edits.extend(empty);
    let Saver {
        edits,
        links,
        media,
        art,
        replacements,
        known,
        kept,
        abstracts,
        numbers,
        mut styles,
        directory,
        ..
    } = saver;
    let mut changed: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let main = splice(raw, outermost(edits));
    let main = said.settle(main, &parts, &mut changed)?;
    if main.len() > MAX_XML_ENTRY_BYTES {
        return Err("serialized document.xml exceeds reader 24 MiB part limit");
    }
    let limited = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_XML_NODES,
        ..Default::default()
    };
    match roxmltree::Document::parse_with_options(&main, limited) {
        Ok(tree) if has_kept(&tree, kept) => (),
        Ok(_) => return Err("the saved file would not read back as the edited document"),
        Err(roxmltree::Error::NodesLimitReached) => {
            return Err("serialized document.xml exceeds reader XML node limit");
        }
        Err(_) => return Err("the saved file would not read back as the edited document"),
    }
    let main = bookmarks::sync(main, Some((&read, &tree)), doc)?;
    changed.insert(path.clone(), main.into_bytes());
    let existing = parts
        .get("word/styles.xml")
        .map(|data| xml(data))
        .transpose()?;
    styles += &crate::write::gallery_styles(doc, |id| {
        existing.as_ref().is_some_and(|tree| {
            tree.descendants()
                .any(|n| name(n) == "style" && attribute(n, "styleId") == id)
        })
    });
    // Parts the new text needs: link targets, lists, heading styles.
    let mut new_rels = String::new();
    let mut new_types = String::new();
    let mut next = 1usize;
    for (id, url) in &links {
        let _ = write!(
            new_rels,
            "<{{}}Relationship Id=\"{id}\" Type=\"{relationships}/hyperlink\" Target=\""
        );
        // `{}` stands for the prefix, so a link may not hold one.
        let mut target = String::new();
        escape_xml_attr(url, &mut target);
        new_rels.push_str(&target.replace("{}", "%7B%7D"));
        new_rels.push_str("\" TargetMode=\"External\"/>")
    }
    changed.extend(replacements);
    for part in art {
        let rel = if part.relationship.starts_with("http") {
            part.relationship.to_owned()
        } else {
            format!("{relationships}/{}", part.relationship)
        };
        let _ = write!(
            new_rels,
            r#"<{{}}Relationship Id="{}" Type="{rel}" Target="/{}"/>"#,
            part.id, part.path
        );
        let _ = write!(
            new_types,
            r#"<{{}}Override PartName="/{}" ContentType="{}"/>"#,
            part.path, part.mime
        );
        changed.insert(part.path, part.bytes);
    }
    for (id, part, data) in media {
        let target = match directory.as_str() {
            "word/" => part["word/".len()..].to_owned(),
            _ => format!("/{part}"),
        };
        let _ = write!(
            new_rels,
            "<{{}}Relationship Id=\"{id}\" Type=\"{relationships}/image\" Target=\"{target}\"/>"
        );
        let (extension, kind) = crate::drawing::kind(&data).ok_or("invalid selection")?;
        let known = parts.get(TYPES).map(|d| xml(d)).transpose()?;
        let default = known.as_ref().and_then(|t| {
            t.descendants()
                .find(|n| {
                    name(*n) == "Default"
                        && attribute(*n, "Extension").eq_ignore_ascii_case(extension)
                })
                .map(|n| attribute(n, "ContentType") == kind)
        });
        let own = format!("Extension=\"{extension}\" ContentType=\"{kind}\"");
        if default == Some(false) {
            let _ = write!(
                new_types,
                "<{{}}Override PartName=\"/{part}\" ContentType=\"{kind}\"/>"
            );
        } else if default.is_none() && !new_types.contains(&own) {
            let _ = write!(new_types, "<{{}}Default {own}/>");
        }
        changed.insert(part, data.to_vec());
    }
    for (wanted, named, file, content) in [
        (!numbers.is_empty(), numbered, "numbering.xml", "numbering"),
        (!styles.is_empty(), styled, "styles.xml", "styles"),
    ] {
        if !wanted {
            continue;
        }
        let part = format!("word/{file}");
        let w = if strict {
            namespace
        } else {
            crate::numbering::W_NS
        };
        let blank = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <w:{content} xmlns:w=\"{w}\"></w:{content}>"
        );
        let data = parts.get(&part).map_or(blank.as_bytes(), |d| d);
        let data = with_prefix(data)?;
        let data = data.as_bytes();
        let text = if content == "numbering" {
            insert_numbering(data, &abstracts, &numbers)?
        } else {
            append(data, &styles)?
        };
        changed.insert(part.clone(), text.into_bytes());
        if !parts.contains_key(&part) {
            let _ = write!(
                new_types,
                "<{{}}Override PartName=\"/{part}\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.{content}+xml\"/>"
            );
        }
        if !named {
            let id = loop {
                let id = format!("rIdNosos{next}");
                next += 1;
                let used = parts
                    .get(&rels_path)
                    .is_some_and(|d| String::from_utf8_lossy(d).contains(&format!("\"{id}\"")));
                if !used {
                    break id;
                }
            };
            let target = if directory == "word/" {
                file.to_owned()
            } else {
                format!("/{part}")
            };
            let _ = write!(
                new_rels,
                "<{{}}Relationship Id=\"{id}\" Type=\"{relationships}/{content}\" Target=\"{target}\"/>"
            );
        }
    }
    if !new_rels.is_empty() {
        let blank = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\
             <Relationships xmlns=\"{REL_NS}\"></Relationships>"
        );
        let data = parts.get(&rels_path).map_or(blank.as_bytes(), |d| d);
        changed.insert(rels_path.clone(), append(data, &new_rels)?.into_bytes());
    }
    if !new_types.is_empty() {
        let now = types
            .as_deref()
            .map(str::as_bytes)
            .or(parts.get(TYPES).map(|d| &**d));
        if let Some(data) = now {
            changed.insert(TYPES.into(), append(data, &new_types)?.into_bytes());
        }
    } else if let Some(types) = types {
        changed.insert(TYPES.into(), types.into_bytes());
    }
    // The signature was of the file as it was. Word takes it away on an edit.
    let unsigned = has_signature(&origin.0);
    if unsigned {
        unsign(&parts, &mut changed)?
    }
    let bytes = repack(&origin.0, changed, unsigned)?;
    // Read the result back. It must say what the edited document says.
    let reopened = crate::parse(&bytes)?;
    if reopened.incomplete() {
        return Err("serialized docx exceeds reader budgets");
    }
    if outline(&reopened, false, &known) != outline(doc, true, &known)
        || reopened.sections.len() != doc.sections.len()
        // A removed boundary may have carried the only explicit reference to
        // a shared header. finish restores it and verifies the visible stories.
        || !story && dropped==0 && side(&reopened) != side(doc)
    {
        return Err("the saved file would not read back as the edited document");
    }
    Ok((bytes, setup))
}

/// Whether a saved text has these fields, each around the letters it shows,
/// and these bookmarks.
fn has_kept(tree: &roxmltree::Document<'_>, kept: Vec<Kept>) -> bool {
    if kept.is_empty() {
        return true;
    }
    let mut names: HashSet<&str> = HashSet::new();
    let mut fields: HashMap<String, Vec<String>> = HashMap::new();
    let mut add = |instruction: &str, text: String| {
        let same = fields.entry(instruction.trim().to_owned()).or_default();
        same.push(text)
    };
    // The instruction, whether the result has begun, and the result.
    let mut open: Vec<(String, bool, String)> = vec![];
    for n in tree.descendants().filter(|n| n.is_element()) {
        match name(n) {
            "bookmarkStart" => {
                names.insert(attribute(n, "name"));
            }
            "fldSimple" => {
                let text = n
                    .descendants()
                    .filter(|t| name(*t) == "t")
                    .filter_map(|t| t.text())
                    .collect();
                add(attribute(n, "instr"), text)
            }
            "fldChar" => match attribute(n, "fldCharType") {
                "begin" => open.push(Default::default()),
                "separate" => {
                    if let Some(field) = open.last_mut() {
                        field.1 = true
                    }
                }
                _ => {
                    if let Some((instruction, _, text)) = open.pop() {
                        add(&instruction, text)
                    }
                }
            },
            "instrText" | "delInstrText" => {
                if let Some(field) = open.last_mut() {
                    field.0.push_str(n.text().unwrap_or_default())
                }
            }
            "t" | "delText" => {
                for field in &mut open {
                    field.2.push_str(n.text().unwrap_or_default())
                }
            }
            _ => (),
        }
    }
    // The file may show more than is known here, such as a page number.
    let shows = |have: &str, want: &str| {
        let mut have = have.chars();
        want.chars().all(|c| have.any(|h| h == c))
    };
    let mut seen: HashMap<String, usize> = HashMap::new();
    kept.into_iter().all(|kept| match kept {
        Kept::Bookmark(name) => names.contains(&*name),
        Kept::Field(instruction, text) => fields.get(&instruction).is_some_and(|all| {
            let count = seen.entry(instruction).or_default();
            *count += 1;
            *count <= all.len() && all.iter().any(|have| shows(have, &text))
        }),
    })
}

/// Edits without those inside a range that another one replaces.
fn outermost(mut edits: Vec<(Range<usize>, String)>) -> Vec<(Range<usize>, String)> {
    // Stable, so insertions at one place keep their order. They go before what
    // begins there, and that before what is in it.
    edits.sort_by_key(|(r, _)| (r.start, !r.is_empty(), std::cmp::Reverse(r.end)));
    let mut out: Vec<(Range<usize>, String)> = vec![];
    for (range, text) in edits {
        match out.last() {
            Some((last, _)) if range.start < last.end => {
                if range.end > last.end {
                    // Never happens: elements nest.
                    continue;
                }
            }
            _ => out.push((range, text)),
        }
    }
    out
}

impl<'a> Saver<'a> {
    /// Content controls around blocks that are all gone go with them.
    fn emptied_wrappers(&self) -> Vec<(Range<usize>, String)> {
        let gone: HashMap<usize, usize> = self
            .edits
            .iter()
            .filter(|(r, text)| !r.is_empty() && text.is_empty())
            .map(|(r, _)| (r.start, r.end))
            .collect();
        if gone.is_empty() {
            return vec![];
        }
        let written: Vec<usize> = self
            .edits
            .iter()
            .filter(|(_, text)| !text.is_empty())
            .map(|(r, _)| r.start)
            .collect();
        self.tree
            .descendants()
            .filter(|n| {
                matches!(name(*n), "sdt" | "customXml")
                    && n.parent_element()
                        .is_some_and(|p| matches!(name(p), "body" | "sdtContent" | "tc"))
            })
            .filter(|n| {
                let range = n.range();
                let mut any = false;
                let all = n
                    .descendants()
                    .filter(|d| {
                        matches!(name(*d), "p" | "tbl")
                            && !d
                                .ancestors()
                                .skip(1)
                                .take_while(|a| a != n)
                                .any(|a| matches!(name(a), "p" | "tbl"))
                    })
                    .all(|d| {
                        any = true;
                        gone.contains_key(&d.range().start)
                    });
                any && all && !written.iter().any(|at| range.contains(at))
            })
            .map(|n| (n.range(), String::new()))
            .collect()
    }

    /// A block for a body that had none.
    fn lone_piece(&mut self, piece: &Piece<'a>, out: &mut String) -> Result<()> {
        match piece {
            Piece::Table(rows) => self.new_table(rows, out),
            Piece::Break => {
                out.push_str("<w:p><w:r><w:br w:type=\"page\"/></w:r></w:p>");
                Ok(())
            }
            Piece::Paragraph(p) => self.new_paragraph(p, out),
        }
    }
}

/// Change the main content type after serializing all document edits.
pub(crate) fn template(bytes: &[u8], macros: bool) -> Result<Vec<u8>> {
    let parts = crate::package::unpack(bytes)?;
    let mut changed = BTreeMap::new();
    let unsigned = has_signature(bytes);
    if unsigned {
        unsign(&parts, &mut changed)?;
    }
    let raw = changed
        .get(TYPES)
        .map(Vec::as_slice)
        .or_else(|| parts.get(TYPES).map(AsRef::as_ref))
        .ok_or("invalid XML")?;
    let types = std::str::from_utf8(raw).map_err(|_| "invalid XML")?;
    let target = if macros {
        "application/vnd.ms-word.template.macroEnabledTemplate.main+xml"
    } else {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml"
    };
    let out = types
        .replace(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
            target,
        )
        .replace(
            "application/vnd.ms-word.document.macroEnabled.main+xml",
            target,
        );
    if !out.contains(target) {
        return Err("invalid XML");
    }
    changed.insert(TYPES.into(), out.into_bytes());
    repack(bytes, changed, unsigned)
}

/// The package with some parts replaced or added. The others keep their
/// compressed bytes, names, order and dates.
pub(crate) fn repack(
    source: &[u8],
    changed: BTreeMap<String, Vec<u8>>,
    unsigned: bool,
) -> Result<Vec<u8>> {
    repack_filtered(source, changed, unsigned, |_| false)
}

fn repack_filtered(
    source: &[u8],
    mut changed: BTreeMap<String, Vec<u8>>,
    unsigned: bool,
    omit: impl Fn(&str) -> bool,
) -> Result<Vec<u8>> {
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};
    let mut archive = ZipArchive::new(Cursor::new(source)).map_err(|_| "invalid zip")?;
    let mut zip = ZipWriter::new(Cursor::new(Vec::with_capacity(source.len() + 4096)));
    let options = |data: &[u8]| -> Result<SimpleFileOptions> {
        // The reader refuses a part that expands too much.
        let mut probe = ZipWriter::new(Cursor::new(vec![]));
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        probe
            .start_file("x", deflated)
            .map_err(|_| "failed to start zip entry")?;
        probe
            .write_all(data)
            .map_err(|_| "failed to write zip entry")?;
        let packed = probe
            .finish()
            .map_err(|_| "failed to finish zip archive")?
            .into_inner()
            .len() as u64;
        Ok(
            if data.len() as u64 > packed.saturating_mul(MAX_SAFE_RATIO) / 2 {
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
            } else {
                deflated
            },
        )
    };
    for i in 0..archive.len() {
        let entry = archive
            .by_index_raw(i)
            .map_err(|_| "failed to inspect docx zip entry")?;
        let name = entry.name().map_err(|_| "invalid entry name")?.into_owned();
        if omit(&name) || unsigned && name.to_ascii_lowercase().starts_with(SIGNATURES) {
            continue;
        }
        let key = match name.len().checked_sub(5) {
            Some(at)
                if name
                    .get(at..)
                    .is_some_and(|e| e.eq_ignore_ascii_case(".rels")) =>
            {
                format!("{}.rels", &name[..at])
            }
            _ => name.clone(),
        };
        match changed.remove(&key) {
            Some(data) => {
                zip.start_file(name, options(&data)?)
                    .map_err(|_| "failed to start zip entry")?;
                zip.write_all(&data)
                    .map_err(|_| "failed to write zip entry")?
            }
            None => zip
                .raw_copy_file(entry)
                .map_err(|_| "failed to write zip entry")?,
        }
    }
    for (name, data) in changed {
        zip.start_file(name, options(&data)?)
            .map_err(|_| "failed to start zip entry")?;
        zip.write_all(&data)
            .map_err(|_| "failed to write zip entry")?
    }
    Ok(zip
        .finish()
        .map_err(|_| "failed to finish zip archive")?
        .into_inner())
}

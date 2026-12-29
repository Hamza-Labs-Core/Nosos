// SPDX-License-Identifier: MPL-2.0
//! Markdown as a format to work in: CommonMark with the tables, tasks and
//! struck text of GitHub. What has no place in a document, such as HTML,
//! stays in it as inert text and is written back as it was. Nothing is
//! fetched, and only web and mail addresses become links.
mod block;
mod inline;
mod write;

use crate::{
    drawing,
    edit::{
        self, EditSession, MAX_BLOCKS, MAX_DOC_BYTES, MAX_ONE_PICTURE, MAX_PARAGRAPH_BYTES,
        MAX_PICTURE_BYTES, NEW_DOCUMENT_SPACING,
    },
    format::{self, DocumentFormat},
    mark, Block, Border, BorderStyle, Cell, Color, Document, Format, Frame, ListStyle, Origin,
    Paragraph, Picture, Result, Run, Script, Styles,
};
use base64::Engine as _;
use block::{Align, Blocks, List, Node, Refs};
use inline::{Kind, Span};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    sync::Arc,
};
pub use write::write_markdown;

/// The font of code.
const CODE_FONT: &str = "Courier New";
/// How far a quote and an item go in, in points.
const QUOTE_STEP: f32 = 18.;
const ITEM_STEP: f32 = 36.;
/// The space after the items of a list with space between them, which is how
/// a save knows one, and after the items of any other.
const LOOSE: f32 = 6.;
const TIGHT: f32 = 2.;
const GRAY: Color = [90, 98, 110];
/// Lists with numbers of their own, and different kinds of code.
const MAX_LISTS: usize = 2000;
const MAX_STYLES: usize = 256;
const RAW_TEXT: (&str, &str) = ("MarkdownText", "Markdown Source Text");

/// What a paragraph is in Markdown.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Role {
    Text,
    Heading(u8),
    /// A line of code, with the language its fence names.
    Code(String),
    /// A line that is kept as it is written.
    Raw,
    Rule,
}

/// The name of the style of a paragraph, which keeps its meaning when the
/// document is saved in another format, or changed by way of one. Empty for
/// text without a style.
fn style_name(quote: usize, role: &Role) -> String {
    let own = match role {
        Role::Text => String::new(),
        Role::Heading(level) => format!("Heading {level}"),
        Role::Code(language) if language.is_empty() => "Source Code".into(),
        Role::Code(language) => format!("Source Code: {language}"),
        Role::Raw => "Markdown Source".into(),
        Role::Rule => "Horizontal Line".into(),
    };
    let quotes = match quote {
        0 => return own,
        1 => "Block Text".to_owned(),
        depth => format!("Block Text {depth}"),
    };
    if own.is_empty() {
        quotes
    } else {
        format!("{quotes} - {own}")
    }
}

/// What a style with this name means: how deep in quotes, and what there.
fn role_named(name: &str) -> Option<(usize, Role)> {
    let name = name.split(" (Imported").next().unwrap_or_default();
    let (quote, rest) = match name.strip_prefix("Block Text") {
        Some(rest) => {
            let digits = rest.trim_start();
            let length = digits.bytes().take_while(u8::is_ascii_digit).count();
            let (depth, rest) = match digits[..length].parse::<usize>() {
                Ok(depth) => (depth.clamp(1, 9), &digits[length..]),
                Err(_) => (1, rest),
            };
            match rest.strip_prefix(" - ") {
                Some(rest) => (depth, rest),
                None if rest.is_empty() => return Some((depth, Role::Text)),
                None => return None,
            }
        }
        None => (0, name),
    };
    let role = match rest {
        "Source Code" => Role::Code(String::new()),
        "Markdown Source" => Role::Raw,
        "Horizontal Line" => Role::Rule,
        _ => {
            if let Some(language) = rest.strip_prefix("Source Code: ") {
                Role::Code(language.to_owned())
            } else if let Some(level) = rest.strip_prefix("Heading ").filter(|_| quote > 0) {
                Role::Heading(level.parse().ok().filter(|l| (1..=6).contains(l))?)
            } else {
                // The styles that other programs have for the same.
                return match rest.to_lowercase().as_str() {
                    "quote" | "intense quote" | "quotations" => Some((1, Role::Text)),
                    "html preformatted" | "preformatted text" => {
                        Some((0, Role::Code(String::new())))
                    }
                    _ => None,
                };
            }
        }
    };
    Some((quote, role))
}

fn is_code_font(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["courier", "consolas", "mono", "menlo", "monaco", "cascadia"]
        .iter()
        .any(|part| name.contains(part))
}

/// Read a Markdown file. The document keeps the file, so that a save changes
/// only what was edited.
pub fn parse_markdown(bytes: &[u8]) -> Result<Document> {
    let (text, mut file) = format::decode(bytes)?;
    let (mut doc, parts) = build(&text)?;
    file.source = Some(Origin(bytes.into()));
    doc.text_file = Some(Arc::new(file));
    tracing::info!(
        bytes = bytes.len(),
        parts = parts.len(),
        blocks = doc.blocks.len(),
        "read a Markdown file"
    );
    Ok(doc)
}

/// Where a block is in the text, and the blocks of the document it became.
type Part = (Range<usize>, Range<usize>);

/// The document in a text, and which part of the text each block is from.
fn build(text: &str) -> Result<(Document, Vec<Part>)> {
    let text = text.replace('\u{c}', " ");
    let mut blocks = Blocks::default();
    let nodes = blocks.file(&text)?;
    let mut builder = Builder {
        refs: &blocks.refs,
        blocks: vec![],
        lists: BTreeMap::new(),
        numbered: 0,
        counts: HashMap::new(),
        styles: vec![],
        looks: HashMap::new(),
        objects: 0,
        bytes: 0,
        pictures: 0,
        rtl: format::direction(&text).unwrap_or_default(),
        first: None,
    };
    let mut parts = vec![];
    for (node, range) in nodes {
        let from = builder.blocks.len();
        builder.node(&node, &Place::default())?;
        parts.push((range, from..builder.blocks.len()))
    }
    if !matches!(builder.blocks.last(), Some(Block::Paragraph(_))) {
        builder.empty(&Place::default())?
    }
    let mut doc = EditSession::new_blank(builder.first.unwrap_or(builder.rtl)).into_document();
    doc.format = DocumentFormat::Markdown;
    doc.blocks = builder.blocks;
    doc.lists = builder.lists;
    if !builder.styles.is_empty() {
        doc.styles = Some(Styles::new_document().with_imports(builder.styles)?)
    }
    Ok((doc, parts))
}

/// The quotes and the items that a block is in.
#[derive(Clone, Default)]
struct Place {
    quote: usize,
    /// Where text starts, in points.
    left: f32,
    /// How many lists it is in.
    level: usize,
    /// The list of bullets right around it.
    bullets: Option<Arc<str>>,
    /// The space after a paragraph of an item.
    after: Option<f32>,
}

struct Builder<'a> {
    refs: &'a Refs,
    blocks: Vec<Block>,
    lists: BTreeMap<Arc<str>, ListStyle>,
    numbered: usize,
    counts: HashMap<Arc<str>, [usize; 9]>,
    /// The styles that are used: the id and the element of each.
    styles: Vec<(Arc<str>, Arc<str>)>,
    looks: HashMap<String, Format>,
    objects: u32,
    bytes: usize,
    pictures: usize,
    /// The direction of the text before, for text that has none.
    rtl: bool,
    first: Option<bool>,
}

impl Builder<'_> {
    fn node(&mut self, node: &Node, place: &Place) -> Result<()> {
        match node {
            Node::Text(text) => self.words(text, &Role::Text, place, None),
            Node::Heading(level, text) => self.words(text, &Role::Heading(*level), place, None),
            Node::Rule => self.lines(&[String::new()], &Role::Rule, place),
            Node::Code(language, lines) => {
                let language = language.trim().chars().take(200).collect();
                let empty = [String::new()];
                let lines = if lines.is_empty() {
                    &empty[..]
                } else {
                    &lines[..]
                };
                self.lines(lines, &Role::Code(language), place)
            }
            Node::Raw(lines) => self.lines(lines, &Role::Raw, place),
            Node::Quote(nodes) => {
                let place = Place {
                    quote: place.quote + 1,
                    left: place.left + QUOTE_STEP,
                    bullets: None,
                    after: None,
                    ..place.clone()
                };
                nodes.iter().try_for_each(|node| self.node(node, &place))
            }
            Node::List(list) => self.list(list, place),
            Node::Table(columns, rows) => self.table(columns, rows),
        }
    }

    fn list(&mut self, list: &List, place: &Place) -> Result<()> {
        let level = place.level.min(8);
        let shared = place.bullets.clone().filter(|_| list.start.is_none());
        let id = match shared {
            Some(id) => id,
            None => {
                self.numbered += 1;
                if self.numbered > MAX_LISTS && list.start.is_some() {
                    return Err("document work limit");
                }
                // A file with very many lists of bullets shares some.
                let id: Arc<str> = if self.numbered > MAX_LISTS {
                    "bullets".into()
                } else {
                    format!("list{}", self.numbered).into()
                };
                let mut style = edit::lists::style(list.start.is_none());
                if let Some(start) = list.start {
                    style.levels[level].start = start
                }
                self.lists.insert(id.clone(), style);
                id
            }
        };
        let inner = Place {
            quote: place.quote,
            left: place.left + ITEM_STEP,
            level: place.level + 1,
            bullets: list.start.is_none().then(|| id.clone()),
            after: Some(if list.loose { LOOSE } else { TIGHT }),
        };
        for item in &list.items {
            let own = Some((&id, level));
            let rest = match item.first() {
                Some(Node::Text(text)) => {
                    let task = [("[ ]", '☐'), ("[x]", '☑'), ("[X]", '☑')];
                    let task = task.into_iter().find_map(|(mark, sign)| {
                        let rest = text.strip_prefix(mark)?;
                        (rest.is_empty() || rest.starts_with([' ', '\n']))
                            .then(|| format!("{sign} {}", rest.trim_start()))
                    });
                    self.words(task.as_ref().unwrap_or(text), &Role::Text, &inner, own)?;
                    &item[1..]
                }
                Some(Node::Heading(level, text)) => {
                    self.words(text, &Role::Heading(*level), &inner, own)?;
                    &item[1..]
                }
                // The mark stands before text: here there is none.
                _ => {
                    self.words("", &Role::Text, &inner, own)?;
                    &item[..]
                }
            };
            for node in rest {
                self.node(node, &inner)?
            }
        }
        Ok(())
    }

    /// The look of paragraphs of a kind.
    fn look(&mut self, quote: usize, role: &Role) -> Result<Format> {
        let name = match (quote, role) {
            (0, Role::Heading(level)) => format!("+{level}"),
            _ => style_name(quote, role),
        };
        if let Some(known) = self.looks.get(&name) {
            return Ok(known.clone());
        }
        let base = match role {
            Role::Heading(level) => format!("Heading{level}"),
            _ => String::new(),
        };
        let mut f = if name.is_empty() {
            Format {
                spacing: NEW_DOCUMENT_SPACING,
                ..Default::default()
            }
        } else {
            let mut f = Styles::new_document().open(|open| open.look(None, &base))?;
            f.restyled = true;
            f
        };
        if quote > 0 || !matches!(role, Role::Text | Role::Heading(_)) {
            if self.styles.len() >= MAX_STYLES {
                return Err("document work limit");
            }
            let id: Arc<str> = format!("Markdown{}", self.styles.len() + 1).into();
            let line = |width, space| {
                Some(Border {
                    color: [190, 196, 204],
                    width,
                    space,
                    style: BorderStyle::Single,
                })
            };
            let mut frame = Frame::default();
            match role {
                Role::Code(_) | Role::Raw => {
                    set_font(&mut f);
                    f.size = Some(10.);
                    f.cs_size = f.size;
                    f.spacing = [Some(0.), Some(8.), Some(-1.)];
                    f.contextual_spacing = true;
                    if *role == Role::Raw {
                        f.color = Some(GRAY)
                    } else {
                        frame.fill = Some([244, 246, 248])
                    }
                }
                Role::Rule => {
                    f.spacing = [Some(0.), Some(12.), Some(-1.)];
                    frame.borders[2] = line(0.75, 1.)
                }
                _ => (),
            }
            if quote > 0 {
                frame.borders[3] = line(2.25, 8.);
                f.indent[0] = QUOTE_STEP * quote.min(9) as f32
            }
            if frame != Frame::default() {
                f.frame = Some(Arc::new(frame))
            }
            let xml = crate::write::imported_style(&id, &name, false, &f)?;
            f.style_id = id.clone();
            self.styles.push((id, xml.into()))
        }
        self.looks.insert(name, f.clone());
        Ok(f)
    }

    fn format(&mut self, role: &Role, place: &Place, rtl: bool) -> Result<Format> {
        let mut f = self.look(place.quote.min(9), role)?;
        f.bidi = Some(rtl);
        f.rtl = rtl;
        f.indent[0] = place.left.min(ITEM_STEP * 14.);
        if let Some(after) = place.after.filter(|_| *role == Role::Text) {
            f.spacing[1] = Some(after)
        }
        if rtl && place.quote > 0 {
            if let Some(frame) = &mut f.frame {
                Arc::make_mut(frame).borders.swap(1, 3)
            }
        }
        Ok(f)
    }

    fn push(&mut self, paragraph: Paragraph) -> Result<()> {
        let bytes: usize = paragraph.runs.iter().map(|r| r.text.len()).sum();
        if bytes > MAX_PARAGRAPH_BYTES {
            return Err("paragraph text exceeds 128 KiB layout limit");
        }
        self.block(Block::Paragraph(Box::new(paragraph)), bytes)
    }

    fn block(&mut self, block: Block, bytes: usize) -> Result<()> {
        self.bytes += bytes;
        if self.bytes > MAX_DOC_BYTES {
            return Err("document text exceeds size limit");
        }
        if self.blocks.len() >= MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        self.blocks.push(block);
        Ok(())
    }

    fn empty(&mut self, place: &Place) -> Result<()> {
        let format = self.format(&Role::Text, place, self.rtl)?;
        self.push(Paragraph {
            format,
            runs: vec![],
        })
    }

    /// Text with marks in it, as an item of a list if it is the first of one.
    fn words(
        &mut self,
        text: &str,
        role: &Role,
        place: &Place,
        item: Option<(&Arc<str>, usize)>,
    ) -> Result<()> {
        let spans = self.spans(text);
        let rtl = self.direction(&spans);
        let mut f = self.format(role, place, rtl)?;
        let mut runs = vec![];
        if let Some((id, level)) = item {
            f.list = id.clone();
            f.level = level;
            f.indent[2] = -18.;
            let style = &self.lists[id];
            let counts = self.counts.entry(id.clone()).or_default();
            runs.push(Run {
                text: style.next_label(counts, level).0,
                format: mark::mark_format(&f, style.levels.get(level)),
                picture: None,
            })
        }
        self.runs(spans, &f, &mut runs)?;
        self.push(Paragraph { format: f, runs })
    }

    /// Lines of code, or of what is kept as it is: a paragraph for each.
    fn lines(&mut self, lines: &[String], role: &Role, place: &Place) -> Result<()> {
        let f = self.format(role, place, false)?;
        let follows = matches!(self.blocks.last(), Some(Block::Paragraph(p))
            if p.format.style_id == f.style_id && p.format.indent[0] == f.indent[0]);
        match role {
            // Two blocks stay two.
            Role::Raw if follows => self.push(Paragraph {
                format: f.clone(),
                runs: vec![],
            })?,
            Role::Code(_) if follows => self.empty(place)?,
            _ => (),
        }
        for line in lines {
            let runs = if line.is_empty() {
                vec![]
            } else {
                vec![Run {
                    text: line.clone(),
                    format: f.clone(),
                    picture: None,
                }]
            };
            self.push(Paragraph {
                format: f.clone(),
                runs,
            })?
        }
        Ok(())
    }

    fn table(&mut self, columns: &[Align], rows: &[Vec<String>]) -> Result<()> {
        // Two tables without a paragraph between them become one.
        if matches!(self.blocks.last(), Some(Block::Table(_))) {
            self.empty(&Place::default())?
        }
        let rows: Vec<Vec<Vec<Span>>> = rows
            .iter()
            .map(|row| row.iter().map(|cell| self.spans(cell)).collect())
            .collect();
        let rtl = rows
            .iter()
            .flatten()
            .find_map(|spans| direction(spans))
            .unwrap_or(self.rtl);
        self.rtl = rtl;
        self.first = self.first.or(Some(rtl));
        let side = Some(Border {
            color: [180; 3],
            width: 0.5,
            space: 0.,
            style: BorderStyle::Single,
        });
        let mut bytes = 0;
        let mut table = vec![];
        for (at, row) in rows.into_iter().enumerate() {
            let head = at == 0;
            let mut cells = vec![];
            for (column, (spans, align)) in row.into_iter().zip(columns).enumerate() {
                let own = direction(&spans).unwrap_or(rtl);
                // The sides are those of the page. In a document they are the
                // start and the end of the line.
                let align = match (align, own) {
                    (Align::None, _) => "",
                    (Align::Center, _) => "center",
                    (Align::Left, false) | (Align::Right, true) => "left",
                    (Align::Right, false) | (Align::Left, true) => "right",
                };
                let format = Format {
                    bidi: Some(own),
                    rtl: own,
                    align: align.into(),
                    ..Default::default()
                };
                let mut runs = vec![];
                self.runs(spans, &format, &mut runs)?;
                for run in &mut runs {
                    bytes += run.text.len();
                    if head {
                        set_bold(&mut run.format)
                    }
                }
                cells.push(Cell {
                    column,
                    mirrored: rtl,
                    span: 1,
                    rows: 1,
                    border: Some([180; 3]),
                    sides: [side; 4],
                    fill: head.then_some([244, 246, 248]),
                    header_row: head,
                    paragraphs: vec![Paragraph { format, runs }],
                    ..Default::default()
                })
            }
            table.push(cells)
        }
        self.block(Block::Table(table), bytes)
    }

    fn spans(&mut self, text: &str) -> Vec<Span> {
        let pictures = &mut self.pictures;
        inline::read(text, self.refs, &mut |url| {
            let picture = picture(url)?;
            *pictures += picture.data.as_ref().map_or(0, |data| data.len());
            (*pictures <= MAX_PICTURE_BYTES).then_some(picture)
        })
    }

    fn direction(&mut self, spans: &[Span]) -> bool {
        if let Some(rtl) = direction(spans) {
            self.rtl = rtl;
            self.first = self.first.or(Some(rtl))
        }
        self.rtl
    }

    fn runs(&mut self, spans: Vec<Span>, f: &Format, out: &mut Vec<Run>) -> Result<()> {
        for span in spans {
            let mut own = f.clone();
            let rtl = span.text.chars().any(format::is_rtl);
            let other = span
                .text
                .chars()
                .any(|c| c.is_alphabetic() && !format::is_rtl(c));
            own.rtl = if f.rtl { rtl || !other } else { rtl && !other };
            let looks = span.looks;
            if looks[inline::BOLD] {
                set_bold(&mut own)
            }
            if looks[inline::ITALIC] {
                own.italic = true;
                own.cs_italic = Some(true)
            }
            own.strike |= looks[inline::STRIKE];
            own.underline |= looks[inline::UNDERLINE];
            if looks[inline::ABOVE] {
                own.script = Script::Above
            } else if looks[inline::BELOW] {
                own.script = Script::Below
            }
            if let Some(link) = span.link {
                own.link = Some(link);
                own.underline = true;
                own.color = Some(edit::links::LINK_COLOR)
            }
            let mut picture = None;
            match span.kind {
                Kind::Text => (),
                Kind::Code => {
                    set_font(&mut own);
                    own.shade = Some([240, 242, 245])
                }
                Kind::Raw => {
                    set_font(&mut own);
                    own.color = Some(GRAY);
                    own.char_style = RAW_TEXT.0.into();
                    own.restyled = true;
                    self.raw_text()?
                }
                Kind::Picture(own_picture) => {
                    self.objects += 1;
                    own.object = self.objects;
                    let mut own_picture = *own_picture;
                    own_picture.source = format!("word/media/image{}", self.objects).into();
                    picture = Some(own_picture)
                }
            }
            out.push(Run {
                text: span.text,
                format: own,
                picture,
            })
        }
        Ok(())
    }

    /// The style of text that is kept as it is.
    fn raw_text(&mut self) -> Result<()> {
        let (id, name) = RAW_TEXT;
        if !self.styles.iter().any(|(own, _)| &**own == id) {
            let mut look = Format {
                color: Some(GRAY),
                ..Default::default()
            };
            set_font(&mut look);
            let xml = crate::write::imported_style(id, name, true, &look)?;
            self.styles.push((id.into(), xml.into()))
        }
        Ok(())
    }
}

fn set_font(f: &mut Format) {
    let font: Arc<str> = CODE_FONT.into();
    f.font = font.clone();
    f.western_font = font.clone();
    f.cs_font = font
}

fn set_bold(f: &mut Format) {
    f.bold = true;
    f.cs_bold = Some(true);
    f.bold_set = true
}

/// The direction of a paragraph is that of its words. Code counts only where
/// there is nothing else.
fn direction(spans: &[Span]) -> Option<bool> {
    let of = |code: bool| {
        spans
            .iter()
            .filter(|s| matches!(s.kind, Kind::Code | Kind::Raw) == code)
            .find_map(|s| format::direction(&s.text))
    };
    of(false).or_else(|| of(true))
}

/// The picture in a `data:` address.
fn picture(url: &str) -> Option<Picture> {
    let (kind, data) = url.split_once(',')?;
    let kind = kind.to_ascii_lowercase();
    if !kind.starts_with("data:image/") || !kind.ends_with(";base64") {
        return None;
    }
    if data.len() / 4 * 3 > MAX_ONE_PICTURE {
        return None;
    }
    let data = base64::engine::general_purpose::STANDARD
        .decode(data)
        .ok()?;
    drawing::kind(&data)?;
    let [width, height] = drawing::pixels(&data).unwrap_or([200., 150.]);
    // A pixel is three quarters of a point. A page holds all of it.
    let scale = (451. / width).min(640. / height).min(0.75);
    Some(Picture {
        data: Some(data.into()),
        width: (width * scale).max(1.),
        height: (height * scale).max(1.),
        ..Default::default()
    })
}

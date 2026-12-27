// SPDX-License-Identifier: MPL-2.0
//! HTML and Unicode text travel together. Never read URLs or file paths in HTML.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use nosos_core::{Cell, Picture, Run};
use std::fmt::Write as _;

const LIMIT: usize = 16 * 1024 * 1024;
fn escape(s: &str) -> String {
    html_escape::encode_double_quoted_attribute(s).into_owned()
}
fn css(f: &Format) -> String {
    let mut s = String::new();
    for (on, rule) in [
        (f.bold, "font-weight:bold;"),
        (f.italic, "font-style:italic;"),
        (f.underline, "text-decoration:underline;"),
        (f.strike, "text-decoration:line-through;"),
        (f.rtl, "direction:rtl;"),
    ] {
        if on {
            s.push_str(rule)
        }
    }
    for (key, flag) in [
        ("mso-bidi-font-weight", f.cs_bold),
        ("mso-bidi-font-style", f.cs_italic),
    ] {
        if let Some(on) = flag {
            let value = if !on {
                "normal"
            } else if key.ends_with("weight") {
                "bold"
            } else {
                "italic"
            };
            let _ = write!(s, "{key}:{value};");
        }
    }
    if !f.align.is_empty() {
        let _ = write!(s, "text-align:{};", f.align);
    }
    match f.script {
        Script::Above => s.push_str("vertical-align:super;"),
        Script::Below => s.push_str("vertical-align:sub;"),
        _ => {}
    }
    for (key, value) in [
        ("font-family", &f.font),
        ("font-family", &f.western_font),
        ("mso-bidi-font-family", &f.cs_font),
    ] {
        if !value.is_empty() && !value.contains([';', '\'', '"']) {
            let _ = write!(s, "{key}:'{value}';");
        }
    }
    for (key, value) in [("font-size", f.size), ("mso-bidi-font-size", f.cs_size)] {
        if let Some(n) = value {
            let _ = write!(s, "{key}:{n}pt;");
        }
    }
    for (key, value) in [("color", f.color), ("background-color", f.highlight)] {
        if let Some([r, g, b]) = value {
            let _ = write!(s, "{key}:#{r:02x}{g:02x}{b:02x};");
        }
    }
    s
}
/// Project the selection into visible byte offsets for HTML, plain text
/// and symbol metadata. Never cut text omitted from the clipboard.
pub(super) fn selection(
    p: &Paragraph,
    range: Range<usize>,
    show_hidden: bool,
    cut: bool,
) -> Result<(std::borrow::Cow<'_, Paragraph>, Range<usize>)> {
    use std::borrow::Cow;
    if show_hidden || !p.runs.iter().any(|r| r.format.hidden) {
        return Ok((Cow::Borrowed(p), range));
    }
    let mut visible = range.clone();
    let mut at = 0;
    for run in &p.runs {
        let len = run.text.len();
        if run.format.hidden {
            let before = range.start.saturating_sub(at).min(len);
            let through = range.end.saturating_sub(at).min(len);
            if cut && through > before {
                return Err(HIDDEN_CUT);
            }
            visible.start -= before;
            visible.end -= through;
        }
        at += len;
    }
    let mut filtered = p.clone();
    filtered.runs.retain(|r| !r.format.hidden);
    Ok((Cow::Owned(filtered), visible))
}

pub(super) fn visible_rows(
    rows: &[Vec<Cell>],
    show_hidden: bool,
    cut: bool,
) -> Result<std::borrow::Cow<'_, [Vec<Cell>]>> {
    use std::borrow::Cow;
    if show_hidden
        || !rows
            .iter()
            .flatten()
            .flat_map(|c| &c.paragraphs)
            .flat_map(|p| &p.runs)
            .any(|r| r.format.hidden)
    {
        return Ok(Cow::Borrowed(rows));
    }
    if cut {
        return Err(HIDDEN_CUT);
    }
    let mut filtered = rows.to_vec();
    for p in filtered
        .iter_mut()
        .flatten()
        .flat_map(|c| &mut c.paragraphs)
    {
        p.runs.retain(|r| !r.format.hidden);
    }
    Ok(Cow::Owned(filtered))
}

pub(super) fn paragraph_html(out: &mut String, doc: &Document, p: &Paragraph, range: Range<usize>) {
    let kind = list_kind(doc, p);
    let tag = match kind {
        "bullet" => "ul",
        "decimal" => "ol",
        _ => "",
    };
    if !tag.is_empty() {
        let _ = write!(out, "<{tag}><li data-level=\"{}\">", p.format.level);
    }
    let dir = if p.format.bidi.unwrap_or(p.format.rtl) {
        "rtl"
    } else {
        "ltr"
    };
    let _ = write!(
        out,
        "<p dir=\"{dir}\" style=\"{}\">",
        escape(&css(&p.format))
    );
    let mut at = 0;
    for r in &p.runs {
        let lo = range.start.saturating_sub(at);
        let hi = range.end.saturating_sub(at).min(r.text.len());
        at += r.text.len();
        if lo >= hi || r.format.generated_marker {
            continue;
        }
        if let Some(pic) = &r.picture {
            if let Some(data) = &pic.data {
                let mime = if data.starts_with(&[255, 216]) {
                    "jpeg"
                } else {
                    "png"
                };
                let _ = write!(out,
                    "<img alt=\"{}\" width=\"{}\" height=\"{}\" src=\"data:image/{mime};base64,{}\">",
                    escape(&pic.alt),pic.width/0.75,pic.height/0.75,STANDARD.encode(data)
                );
            }
            continue;
        }
        if let Some(link) = &r.format.link {
            let _ = write!(out, "<a href=\"{}\">", escape(link));
        }
        let _ = write!(
            out,
            "<span style=\"{}\">{}</span>",
            escape(&css(&r.format)),
            escape(&r.text[lo..hi]).replace('\n', "<br>")
        );
        if r.format.link.is_some() {
            out.push_str("</a>")
        }
    }
    out.push_str("</p>");
    if !tag.is_empty() {
        let _ = write!(out, "</li></{tag}>");
    }
}
pub(super) fn table_html(doc: &Document, rows: &[Vec<Cell>]) -> String {
    let mut out = String::from("<table>");
    for row in rows {
        out.push_str("<tr>");
        for cell in row {
            out.push_str("<td>");
            for p in &cell.paragraphs {
                paragraph_html(&mut out, doc, p, 0..usize::MAX)
            }
            out.push_str("</td>");
        }
        out.push_str("</tr>");
    }
    out.push_str("</table>");
    out
}
fn attr(t: &tl::HTMLTag<'_>, key: &str) -> String {
    t.attributes()
        .get(key)
        .flatten()
        .map(|v| html_escape::decode_html_entities(&v.as_utf8_str()).into_owned())
        .unwrap_or_default()
}
fn color(s: &str) -> Option<[u8; 3]> {
    if let Some(hex) = s.strip_prefix('#').filter(|s| s.len() == 6) {
        let n = u32::from_str_radix(hex, 16).ok()?;
        return Some([(n >> 16) as u8, (n >> 8) as u8, n as u8]);
    }
    let mut rgb = s
        .strip_prefix("rgb(")?
        .strip_suffix(')')?
        .split(',')
        .map(|v| v.trim().parse().ok());
    Some([rgb.next()??, rgb.next()??, rgb.next()??])
}
fn points(s: &str) -> Option<f32> {
    let n = s
        .trim_end_matches("pt")
        .trim_end_matches("px")
        .parse::<f32>()
        .ok()?
        * if s.ends_with("px") { 0.75 } else { 1. };
    (1.0..=1638.).contains(&n).then_some(n)
}
fn style(f: &mut Format, name: &str, value: &str) {
    let v = value.trim();
    let font = v
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(['\'', '"']);
    match name.trim().to_ascii_lowercase().as_str() {
        "direction" if matches!(v, "rtl" | "ltr") => {
            f.rtl = v == "rtl";
            f.bidi = Some(f.rtl)
        }
        "font-family" => {
            f.font = font.into();
            f.western_font = font.into();
            f.cs_font = font.into()
        }
        "mso-bidi-font-family" => f.cs_font = font.into(),
        "font-size" => f.size = points(v),
        "mso-bidi-font-size" => f.cs_size = points(v),
        "font-weight" => f.bold = v == "bold" || v.parse::<u32>().is_ok_and(|n| n >= 600),
        "mso-bidi-font-weight" => f.cs_bold = Some(v == "bold"),
        "mso-bidi-font-style" => f.cs_italic = Some(v == "italic"),
        "vertical-align" if v == "super" => f.script = Script::Above,
        "vertical-align" if v == "sub" => f.script = Script::Below,
        "font-style" => f.italic = v == "italic",
        "text-decoration" | "text-decoration-line" => {
            f.underline |= v.contains("underline");
            f.strike |= v.contains("line-through")
        }
        "color" => f.color = color(v),
        "background-color" => f.highlight = color(v),
        "text-align" if matches!(v, "left" | "right" | "center" | "justify") => f.align = v.into(),
        "mso-list" if v != "none" && v != "Ignore" => f.list = "decimal".into(),
        _ => {}
    }
}
fn picture(t: &tl::HTMLTag<'_>) -> Option<Picture> {
    let src = attr(t, "src");
    let (mime, bytes) = src.split_once(";base64,")?;
    if !matches!(
        mime,
        "data:image/png" | "data:image/jpeg" | "data:image/gif" | "data:image/bmp"
    ) {
        return None;
    }
    let photo = crate::photo::prepare(STANDARD.decode(bytes).ok()?).ok()?;
    let dim = |key, px: u32| {
        attr(t, key)
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.)
            .unwrap_or(px as f32)
            * 0.75
    };
    let width = dim("width", photo.width);
    let height = dim("height", photo.height);
    let scale = (450. / width).min(650. / height).min(1.);
    Some(Picture {
        width: width * scale,
        height: height * scale,
        data: Some(photo.data),
        alt: attr(t, "alt").into(),
        ..Default::default()
    })
}

#[derive(Default)]
struct Import {
    blocks: Vec<Block>,
    current: Option<Paragraph>,
    rows: Vec<Vec<Cell>>,
    in_table: bool,
    count: usize,
}
impl Import {
    fn flush(&mut self) {
        if let Some(p) = self.current.take() {
            if let Some(cell) = self.rows.last_mut().and_then(|r| r.last_mut()) {
                cell.paragraphs.push(p)
            } else {
                self.blocks.push(Block::Paragraph(Box::new(p)))
            }
        }
    }
    fn run(&mut self, f: &Format, text: String, picture: Option<Picture>) {
        if text.is_empty() || (self.current.is_none() && text.trim().is_empty() && text != "\n") {
            return;
        }
        let p = self.current.get_or_insert_with(|| Paragraph {
            format: Format {
                rtl: f.rtl,
                bidi: f.bidi,
                list: f.list.clone(),
                level: f.level,
                ..Default::default()
            },
            runs: vec![],
        });
        let mut format = f.clone();
        format.list = "".into();
        p.runs.push(Run {
            text,
            format,
            picture,
        });
    }
    fn visit(
        &mut self,
        parser: &tl::Parser<'_>,
        node: tl::NodeHandle,
        parent: &Format,
        depth: usize,
    ) -> Option<()> {
        self.count += 1;
        if depth > 64 || self.count > 30000 {
            return None;
        }
        let t = match node.get(parser)? {
            tl::Node::Comment(_) => return Some(()),
            tl::Node::Raw(raw) => {
                let text =
                    html_escape::decode_html_entities(&raw.as_utf8_str()).replace("\r\n", "\n");
                if !text.trim().is_empty() || !text.contains('\n') {
                    self.run(parent, text, None)
                }
                return Some(());
            }
            tl::Node::Tag(t) => t,
        };
        let name = t.name().as_utf8_str().to_ascii_lowercase();
        let tag = name.as_str();
        let mut f = parent.clone();
        let css = attr(t, "style");
        if css.contains("mso-list:Ignore") {
            return Some(());
        }
        match tag {
            "head" | "style" | "script" | "iframe" | "object" | "template" | "noscript" => {
                return Some(())
            }
            "b" | "strong" => f.bold = true,
            "i" | "em" => f.italic = true,
            "u" => f.underline = true,
            "sup" => f.script = Script::Above,
            "sub" => f.script = Script::Below,
            "s" | "strike" | "del" => f.strike = true,
            "font" => {
                style(&mut f, "font-family", &attr(t, "face"));
                f.color = color(&attr(t, "color"))
            }
            "a" => {
                let link = attr(t, "href");
                if link.starts_with('#')
                    || url::Url::parse(&link)
                        .is_ok_and(|u| matches!(u.scheme(), "http" | "https" | "mailto"))
                {
                    f.link = Some(link.into())
                }
            }
            "br" => {
                self.run(&f, "\n".into(), None);
                return Some(());
            }
            "img" => {
                if let Some(pic) = picture(t) {
                    self.run(&f, "\u{fffc}".into(), Some(pic))
                } else {
                    self.run(&f, attr(t, "alt"), None)
                }
                return Some(());
            }
            "ul" | "ol" => {
                if !f.list.is_empty() {
                    f.level = (f.level + 1).min(8)
                }
                f.list = if tag == "ul" { "bullet" } else { "decimal" }.into()
            }
            "li" => {
                f.level = attr(t, "data-level")
                    .parse::<usize>()
                    .unwrap_or(f.level)
                    .min(8)
            }
            "table" => {
                if self.in_table {
                    return None;
                }
                self.flush();
                self.in_table = true
            }
            "tr" => {
                self.flush();
                self.rows.push(vec![])
            }
            "td" | "th" if self.in_table => {
                f.bold |= tag == "th";
                self.flush();
                let row = self.rows.last_mut()?;
                row.push(Cell {
                    column: row.len(),
                    span: 1,
                    rows: 1,
                    border: Some([180; 3]),
                    mirrored: f.rtl,
                    ..Default::default()
                });
            }
            _ => {}
        }
        style(&mut f, "direction", &attr(t, "dir"));
        for (k, v) in css.split(';').filter_map(|rule| rule.split_once(':')) {
            style(&mut f, k, v)
        }
        let block = matches!(
            tag,
            "p" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
        );
        if block {
            self.flush();
            if tag == "p" {
                self.current = Some(Paragraph {
                    format: f.clone(),
                    runs: vec![],
                })
            }
        }
        for child in t.children().top().iter() {
            self.visit(parser, *child, &f, depth + 1)?
        }
        if block || matches!(tag, "td" | "th" | "tr" | "table") {
            self.flush()
        }
        if matches!(tag, "td" | "th") {
            let cell = self.rows.last_mut()?.last_mut()?;
            if cell.paragraphs.is_empty() {
                cell.paragraphs.push(Paragraph::default())
            }
        }
        if tag == "table" {
            self.blocks
                .push(Block::Table(std::mem::take(&mut self.rows)));
            self.in_table = false;
        }
        Some(())
    }
}
fn parse(html: &str) -> Option<Vec<Block>> {
    if html.len() > LIMIT {
        return None;
    }
    let html = html
        .split_once("<!--StartFragment-->")
        .map_or(html, |(_, s)| {
            s.split("<!--EndFragment-->").next().unwrap_or(s)
        });
    let wrapped;
    let prefix = html
        .trim_start()
        .get(..3)
        .unwrap_or("")
        .to_ascii_lowercase();
    let html = if prefix == "<tr" {
        wrapped = format!("<table>{html}</table>");
        &wrapped
    } else if matches!(prefix.as_str(), "<td" | "<th") {
        wrapped = format!("<table><tr>{html}</tr></table>");
        &wrapped
    } else {
        html
    };
    let dom = tl::parse(html, Default::default()).ok()?;
    let mut import = Import::default();
    for node in dom.children() {
        import.visit(dom.parser(), *node, &Format::default(), 0)?
    }
    import.flush();
    (!import.blocks.is_empty()).then_some(import.blocks)
}

fn text_of(p: &Paragraph) -> String {
    p.runs
        .iter()
        .filter(|r| r.picture.is_none() && !r.format.generated_marker)
        .map(|r| r.text.as_str())
        .collect()
}
pub(super) fn grid_text(rows: &[Vec<Cell>]) -> String {
    rows.iter()
        .map(|row| {
            row.iter()
                .map(|c| {
                    c.paragraphs
                        .iter()
                        .map(text_of)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn plain(blocks: &[Block]) -> String {
    blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => text_of(p),
            Block::Table(rows) => grid_text(rows),
            Block::Break => String::new(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn match_style(blocks: &mut [Block], dest: &Format) {
    let apply = |p: &mut Paragraph| {
        for run in &mut p.runs {
            let f = &mut run.format;
            f.font = dest.font.clone();
            f.western_font = dest.western_font.clone();
            f.cs_font = dest.cs_font.clone();
            f.size = dest.size;
            f.cs_size = dest.cs_size;
            f.color = dest.color;
            f.highlight = dest.highlight;
            f.bold |= dest.bold;
            f.italic |= dest.italic;
        }
    };
    for block in blocks {
        match block {
            Block::Paragraph(p) => apply(p),
            Block::Table(rows) => {
                for c in rows.iter_mut().flatten() {
                    for p in &mut c.paragraphs {
                        apply(p)
                    }
                }
            }
            Block::Break => {}
        }
    }
}
#[derive(Clone)]
pub(super) struct Last {
    revision: u64,
    before: Cursor,
    typing: Option<Format>,
    text: String,
    blocks: Vec<Block>,
}
impl EditorController {
    /// Build a fresh fragment. Never put the original package (which can
    /// contain unselected text, headers and comments) on the clipboard.
    pub(super) fn fragment(&self, cut: bool) -> Result<Document> {
        let mut doc = Document::default();
        let mut previous = None;
        for piece in self.pieces().iter() {
            let p = self.selected_paragraph(piece.at)?;
            let (p, bytes) = selection(p, piece.bytes.clone(), self.show_hidden, cut)?;
            if cut && (p.format.undrawn || p.format.graphics.is_some()) {
                return Err(tables::NOT_CUT);
            }
            let mut selected = Paragraph {
                format: p.format.clone(),
                runs: Vec::new(),
            };
            let mut offset = 0;
            for run in &p.runs {
                let lo = bytes.start.saturating_sub(offset);
                let hi = bytes.end.saturating_sub(offset).min(run.text.len());
                offset += run.text.len();
                if lo >= hi {
                    continue;
                }
                if cut
                    && (run.format.note.is_some()
                        || run.picture.as_ref().is_some_and(|pic| pic.data.is_none())
                        || run.picture.is_none()
                            && (run.format.object != 0 && run.format.field.is_none()
                                || run.text.contains('\u{fffc}')))
                {
                    return Err(tables::NOT_CUT);
                }
                let mut part = run.clone();
                part.text = run.text.get(lo..hi).ok_or("invalid selection")?.into();
                selected.runs.push(part);
            }
            let (b, cell) = piece.at;
            if let Some((r, c, _)) = cell {
                if previous.map(|(block, _, _)| block) != Some(b) {
                    doc.blocks.push(Block::Table(Vec::new()));
                }
                let Some(Block::Table(rows)) = doc.blocks.last_mut() else {
                    return Err("invalid selection");
                };
                if previous.map(|(block, row, _)| (block, row)) != Some((b, r)) {
                    rows.push(vec![]);
                }
                let row = rows.last_mut().ok_or("invalid selection")?;
                if previous != Some((b, r, c)) {
                    let source = &self.edit.table(b).ok_or("invalid selection")?[r][c];
                    row.push(Cell {
                        column: row.len(),
                        mirrored: source.mirrored,
                        span: 1,
                        ..Default::default()
                    });
                }
                row.last_mut()
                    .ok_or("invalid selection")?
                    .paragraphs
                    .push(selected);
                previous = Some((b, r, c));
            } else {
                doc.blocks.push(Block::Paragraph(Box::new(selected)));
                previous = None;
            }
        }
        Ok(doc)
    }

    pub(super) fn copy_pieces(&mut self, cut: bool) -> Result<()> {
        let doc = self.fragment(cut)?;
        if doc.blocks.is_empty() {
            return Ok(());
        }
        let mut html = String::new();
        for block in &doc.blocks {
            match block {
                Block::Paragraph(p) => {
                    paragraph_html(&mut html, self.edit.document(), p, 0..usize::MAX)
                }
                Block::Table(rows) => html.push_str(&table_html(self.edit.document(), rows)),
                Block::Break => {}
            }
        }
        let text = plain(&doc.blocks);
        // Arboard exposes HTML and Unicode together. Keep a portable DOCX
        // fragment inside the HTML for readers that support it.
        if let Ok(bytes) = write_docx(&doc) {
            if html.len() + bytes.len().saturating_mul(4) / 3 + 64 < LIMIT {
                let _ = write!(html, "<!--nosos-docx:{}-->", STANDARD.encode(bytes));
            }
        }
        if cut {
            if html.len() > LIMIT {
                return Err(tables::NOT_CUT);
            }
            return self
                .clipboard()?
                .set_html(html, Some(text))
                .map_err(|_| "clipboard write failed");
        }
        self.write_clip(&html, &text)
    }

    pub(super) fn write_clip(&mut self, html: &str, text: &str) -> Result<()> {
        let board = self.clipboard()?;
        if html.len() <= LIMIT && board.set_html(html, Some(text)).is_ok() {
            return Ok(());
        }
        board.set_text(text).map_err(|_| "clipboard write failed")
    }
    pub(super) fn paste_clip(&mut self, ui: &EditorWindow, cmd: &str, arg: &str) -> Result<()> {
        let (mut last, mode) = if cmd == "paste-option" {
            let last = self
                .last_paste
                .clone()
                .filter(|p| p.revision == self.edit.revision())
                .ok_or("no recent paste")?;
            if arg == "plain" && last.text.is_empty() {
                return Err("no recent paste");
            }
            if !self.edit.undo() {
                return Err("no recent paste");
            }
            self.cursor = last.before;
            self.typing = last.typing.clone();
            (last, arg)
        } else {
            let board = self.clipboard()?;
            let mut text = board.get_text().unwrap_or_default();
            let mut blocks = if cmd == "paste-plain" && !text.is_empty() {
                vec![]
            } else {
                board
                    .get()
                    .html()
                    .ok()
                    .and_then(|s| parse(&s))
                    .unwrap_or_default()
            };
            if blocks
                .iter()
                .all(|b| matches!(b,Block::Paragraph(p) if p.runs.is_empty()))
            {
                blocks.clear();
            }
            if text.is_empty() {
                text = plain(&blocks)
            }
            if text.is_empty() && (blocks.is_empty() || cmd == "paste-plain") {
                return if cmd == "paste-plain" {
                    Ok(())
                } else {
                    self.paste_picture(ui)
                };
            }
            if !blocks.is_empty() && text.contains('\u{fffc}') {
                text = plain(&blocks);
            }
            let mode = match cmd {
                "paste-plain" => "plain",
                "paste-match" => "match",
                _ => "keep",
            };
            (
                Last {
                    revision: 0,
                    before: self.cursor,
                    typing: self.typing.clone(),
                    text,
                    blocks,
                },
                mode,
            )
        };
        let revision = self.edit.revision();
        self.apply_clip(&last, mode)?;
        if revision != self.edit.revision() && !last.blocks.is_empty() && cmd != "paste-plain" {
            last.revision = self.edit.revision();
            self.last_paste = Some(last);
            self.hint = Some("paste options");
        }
        Ok(())
    }
    fn apply_clip(&mut self, last: &Last, mode: &str) -> Result<()> {
        let range = self.cursor.range;
        let (a, b) = range.ordered();
        let mut blocks = if mode == "plain" {
            Vec::new()
        } else {
            last.blocks.clone()
        };
        if self.edit.document().has_revisions
            || self.paragraph().is_ok_and(|p| {
                p.format.graphics.is_some() || p.runs.iter().any(|r| r.format.control != 0)
            })
        {
            blocks.clear()
        }
        tracing::debug!(
            rich = !blocks.is_empty(),
            plain = mode == "plain",
            matched = mode == "match",
            table = self.cursor.cell.is_some(),
            "clipboard paste"
        );
        if mode == "match" && !blocks.is_empty() {
            match_style(&mut blocks, &self.run()?)
        }
        if let Some((r, c)) = self.paste_origin() {
            if !self.edit.document().has_revisions
                && blocks.is_empty()
                && mode != "plain"
                && last.text.contains('\t')
                && last.text.len() <= nosos_core::edit::MAX_INSERT_BYTES
            {
                if last.text.lines().count() > nosos_core::edit::MAX_TABLE_ROWS
                    || last
                        .text
                        .lines()
                        .any(|s| s.split('\t').count() > nosos_core::edit::MAX_TABLE_COLS)
                {
                    return Err("invalid table dimensions");
                }
                let rows = last
                    .text
                    .lines()
                    .map(|line| {
                        line.split('\t')
                            .enumerate()
                            .map(|(column, s)| Cell {
                                column,
                                span: 1,
                                rows: 1,
                                paragraphs: vec![Paragraph {
                                    runs: vec![Run {
                                        text: s.into(),
                                        format: Format::default(),
                                        picture: None,
                                    }],
                                    ..Default::default()
                                }],
                                ..Default::default()
                            })
                            .collect()
                    })
                    .collect();
                blocks.push(Block::Table(rows))
            }
            if mode != "plain" && matches!(blocks.as_slice(), [Block::Table(_)]) {
                let Some(Block::Table(rows)) = blocks.pop() else {
                    unreachable!()
                };
                self.edit.paste_cells(a.block, r, c, rows)?;
                self.cursor = Cursor::at(DocPos::new(a.block, 0));
                self.cursor.cell = Some((r, c, 0));
                self.typing = None;
                return Ok(());
            }
        }
        if mode == "plain"
            || blocks.is_empty()
            || self.has_cells()
            || (self.cursor.cell.is_some() && blocks.iter().any(|b| matches!(b, Block::Table(_))))
        {
            let (start, before) = self.typed_at();
            self.replace(range, &last.text)?;
            if mode != "plain" {
                self.put_signs(
                    start,
                    before,
                    self.cursor.range.focus,
                    &last.text,
                    &symbols::copied(&last.text),
                )
            }
        } else {
            let signs = symbols::copied(&last.text);
            if !signs.is_empty() && plain(&blocks) == last.text {
                let mut at = 0;
                for block in &mut blocks {
                    if let Block::Paragraph(p) = block {
                        for run in &mut p.runs {
                            if let Some((_, sign)) = signs.iter().find(|(pos, _)| *pos == at) {
                                run.format.symbol = Some(sign.clone())
                            }
                            at += run.text.len();
                        }
                        at += 1;
                    }
                }
            }
            if let Some((_, _, p)) = self.cursor.cell {
                let inner = DocRange::new(DocPos::new(p, a.offset), DocPos::new(p, b.offset));
                self.in_cell(|cell| cell.paste_blocks(inner, blocks))?;
            } else {
                self.cursor = Cursor::at(self.edit.paste_blocks(range, blocks)?);
            }
            self.typing = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn start() -> DocRange {
        DocRange::collapsed(DocPos::new(0, 0))
    }
    fn para(block: &Block) -> &Paragraph {
        let Block::Paragraph(p) = block else {
            panic!("expected paragraph")
        };
        p
    }
    #[test]
    fn invisible_runs_are_neither_copied_nor_cut() {
        let run = |text: &str, hidden| Run {
            text: text.into(),
            format: Format {
                hidden,
                ..Default::default()
            },
            picture: None,
        };
        let p = Paragraph {
            runs: vec![run("a", false), run("مخفي", true), run("b", false)],
            ..Default::default()
        };
        let end = "aمخفيb".len();
        let (visible, range) = selection(&p, 0..end, false, false).unwrap();
        assert_eq!(range, 0..2);
        assert_eq!(text_of(&visible), "ab");
        assert!(matches!(
            selection(&p, 0..end, false, true),
            Err(HIDDEN_CUT)
        ));
        assert_eq!(selection(&p, end - 1..end, false, true).unwrap().1, 1..2);
        assert_eq!(
            text_of(&selection(&p, 0..end, true, true).unwrap().0),
            "aمخفيb"
        );
        let rows = vec![vec![Cell {
            paragraphs: vec![p],
            ..Default::default()
        }]];
        let doc = EditSession::new_blank(false);
        let copied = visible_rows(&rows, false, false).unwrap();
        assert_eq!(grid_text(&copied), "ab");
        assert!(!table_html(doc.document(), &copied).contains("مخفي"));
        assert!(matches!(visible_rows(&rows, false, true), Err(HIDDEN_CUT)));
        let shown = visible_rows(&rows, true, true).unwrap();
        assert_eq!(grid_text(&shown), "aمخفيb");
        assert!(table_html(doc.document(), &shown).contains("مخفي"));
    }

    #[test]
    fn word_fragment_preserves_arabic_and_link_across_copy_and_docx() {
        let html = r#"Version:1.0
<!--StartFragment--><p dir="rtl"><b style="font-family:Arial;mso-bidi-font-family:'Amiri'">مرحباً</b> <a href="https://example.org/?a=1&amp;b=2">ABC</a></p><!--EndFragment-->ignored"#;
        let blocks = parse(html).unwrap();
        assert_eq!(plain(&blocks), "مرحباً ABC");
        let mut e = EditSession::new_blank(false);
        let end = e.paste_blocks(start(), blocks).unwrap();
        assert_eq!(end.offset, "مرحباً ABC".len());
        let p = para(&e.document().blocks[0]);
        assert!(p.format.rtl && p.runs[0].format.bold);
        assert_eq!(&*p.runs[0].format.cs_font, "Amiri");
        assert_eq!(
            p.runs.last().unwrap().format.link.as_deref(),
            Some("https://example.org/?a=1&b=2")
        );
        let mut copy = String::new();
        paragraph_html(&mut copy, e.document(), p, 0..end.offset);
        let again = parse(&copy).unwrap();
        assert_eq!(&*para(&again[0]).runs[0].format.cs_font, "Amiri");
        let reopened = EditSession::open(&write_docx(e.document()).unwrap()).unwrap();
        assert_eq!(reopened.paragraph_text(0).unwrap(), "مرحباً ABC");
        assert_eq!(para(&reopened.document().blocks[0]).format.bidi, Some(true));
    }
    #[test]
    fn lists_and_table_are_a_single_edit() {
        let blocks =
            parse("<ol><li>One</li><li>Two</li></ol><table><tr><th>A</th><td>B</td></tr></table>")
                .unwrap();
        let mut e = EditSession::new_blank(false);
        let end = e.paste_blocks(start(), blocks).unwrap();
        assert_eq!(end, DocPos::new(3, 0));
        assert_eq!(
            list_kind(e.document(), para(&e.document().blocks[0])),
            "decimal"
        );
        assert_eq!(grid_text(e.table(2).unwrap()), "A\tB");
        assert!(e.undo());
        assert_eq!(e.block_count(), 1);
        assert!(e.redo());
        let reopened = EditSession::open(&write_docx(e.document()).unwrap()).unwrap();
        assert_eq!(grid_text(reopened.table(2).unwrap()), "A\tB");
    }
    #[test]
    fn excel_grid_is_atomic_and_does_not_clear_other_cells() {
        let mut e = EditSession::new_blank(false);
        let index = e.insert_table(0, 2, 3).unwrap();
        let mut blocks =
            parse("<tr><td>A</td><td></td></tr><tr><td>ب</td><td><i>C</i></td></tr>").unwrap();
        let Block::Table(rows) = blocks.remove(0) else {
            panic!()
        };
        let before = e.revision();
        assert!(e.paste_cells(index, 1, 1, rows.clone()).is_err());
        assert_eq!(e.revision(), before);
        e.paste_cells(index, 0, 1, rows).unwrap();
        assert_eq!(grid_text(e.table(index).unwrap()), "\tA\t\n\tب\tC");
        assert!(
            e.table(index).unwrap()[1][2].paragraphs[0].runs[0]
                .format
                .italic
        );
        assert!(e.undo());
        assert_eq!(grid_text(e.table(index).unwrap()), "\t\t\n\t\t");
        assert!(e.redo());
        assert_eq!(grid_text(e.table(index).unwrap()), "\tA\t\n\tب\tC");
    }
    #[test]
    fn untrusted_markup_is_inert_and_plain_text_has_no_objects() {
        let blocks=parse(r#"<script>omit()</script><a href="javascript:alert()">safe</a><img src="file:///private" alt="description">"#).unwrap();
        assert_eq!(plain(&blocks), "safedescription");
        assert!(para(&blocks[0])
            .runs
            .iter()
            .all(|r| r.format.link.is_none() && r.picture.is_none()));
        assert!(parse(&"<div>".repeat(70)).is_none());
    }
    #[test]
    fn picture_survives_html_copy_and_docx() {
        let mut png = std::io::Cursor::new(vec![]);
        image::DynamicImage::new_rgb8(20, 10)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let html = format!(
            "<p>X<img alt=\"صورة\" src=\"data:image/png;base64,{}\">Y</p>",
            STANDARD.encode(png.into_inner())
        );
        let blocks = parse(&html).unwrap();
        assert_eq!(plain(&blocks), "XY");
        let mut e = EditSession::new_blank(false);
        e.paste_blocks(start(), blocks).unwrap();
        let mut copy = String::new();
        paragraph_html(
            &mut copy,
            e.document(),
            para(&e.document().blocks[0]),
            0..usize::MAX,
        );
        let again = parse(&copy).unwrap();
        assert_eq!(
            &*para(&again[0]).runs[1].picture.as_ref().unwrap().alt,
            "صورة"
        );
        let reopened = EditSession::open(&write_docx(e.document()).unwrap()).unwrap();
        assert!(para(&reopened.document().blocks[0])
            .runs
            .iter()
            .any(|r| r.picture.is_some()));
    }
    #[test]
    fn options_replay_the_original_clip_and_expire_after_typing() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = EditorWindow::new().unwrap();
        let mut editor = EditorController::new(EditSession::new_blank(false), None).unwrap();
        let mut last = Last {
            revision: 0,
            before: editor.cursor,
            typing: None,
            text: "abc".into(),
            blocks: parse("<strong>abc</strong>").unwrap(),
        };
        editor.transact(|e| e.apply_clip(&last, "keep")).unwrap();
        last.revision = editor.edit.revision();
        editor.last_paste = Some(last);
        editor
            .transact(|e| e.paste_clip(&ui, "paste-option", "plain"))
            .unwrap();
        assert_eq!(editor.text().unwrap(), "abc");
        assert!(!editor.paragraph().unwrap().runs[0].format.bold);
        editor
            .transact(|e| e.paste_clip(&ui, "paste-option", "keep"))
            .unwrap();
        assert!(editor.paragraph().unwrap().runs[0].format.bold);
        editor.transact(|e| e.replace(e.cursor.range, "!")).unwrap();
        assert_eq!(
            editor.transact(|e| e.paste_clip(&ui, "paste-option", "plain")),
            Err("no recent paste")
        );
        assert_eq!(editor.text().unwrap(), "abc!");
    }

    #[test]
    fn matching_and_plain_paste_replace_only_the_selection() {
        let mut e = EditSession::new_blank(false);
        e.insert_text(start().focus, "aXa", None, false).unwrap();
        let mut controller = EditorController::new(e, None).unwrap();
        controller.cursor.range = DocRange::new(DocPos::new(0, 1), DocPos::new(0, 2));
        controller.typing = Some(Format {
            font: "Destination".into(),
            ..Default::default()
        });
        let clip = Last {
            revision: 0,
            before: controller.cursor,
            typing: controller.typing.clone(),
            text: "B".into(),
            blocks: parse("<b style='font-family:Source'>B</b>").unwrap(),
        };
        controller.apply_clip(&clip, "match").unwrap();
        let p = controller.paragraph().unwrap();
        assert_eq!(text_of(p), "aBa");
        assert_eq!(&*p.runs[1].format.font, "Destination");
        assert!(p.runs[1].format.bold);
        assert!(controller.edit.undo());
        controller.cursor = clip.before;
        controller.apply_clip(&clip, "plain").unwrap();
        assert_eq!(controller.text().unwrap(), "aBa");
        assert!(controller
            .paragraph()
            .unwrap()
            .runs
            .iter()
            .all(|r| !r.format.bold));
    }
}

use super::*;
use package::{unpack, xml, Parts};
use std::collections::HashMap;
type Node<'a> = roxmltree::Node<'a, 'a>;
fn tag(n: Node<'_>) -> &str {
    n.tag_name().name()
}
fn attr<'a>(n: Node<'a>, k: &str) -> &'a str {
    n.attributes()
        .find(|a| a.name() == k)
        .map_or("", |a| a.value())
}
fn child<'a>(n: Node<'a>, k: &str) -> Option<Node<'a>> {
    n.children().find(|c| tag(*c) == k)
}
fn value<'a>(n: Node<'a>, k: &str) -> &'a str {
    child(n, k).map_or("", |c| attr(c, "val"))
}
fn on(s: &str) -> bool {
    !matches!(s, "false" | "0" | "off" | "none")
}
fn num(s: &str) -> Option<f32> {
    s.parse::<f32>()
        .ok()
        .filter(|x| x.is_finite() && x.abs() < 1e9)
}
fn length(s: &str) -> Option<f32> {
    for (unit, f) in [
        ("pt", 1.),
        ("in", 72.),
        ("cm", 72. / 2.54),
        ("mm", 72. / 25.4),
        ("px", 0.75),
    ] {
        if let Some(v) = s.strip_suffix(unit) {
            return num(v).map(|x| x * f);
        }
    }
    None
}
fn color(s: &str) -> Option<Color> {
    let s = s.trim_start_matches('#');
    let v = match s {
        "yellow" => 0xffff00,
        "green" => 0x00ff00,
        "red" => 0xff0000,
        "blue" => 0x0000ff,
        "cyan" => 0xffff,
        "black" => 0,
        "white" => 0xffffff,
        _ if s.len() == 6 => u32::from_str_radix(s, 16).ok()?,
        _ => return None,
    };
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}
fn properties(n: Node<'_>, f: &mut Format) {
    for prop in n.children().filter(|p| p.is_element()) {
        let v = attr(prop, "val");
        match tag(prop) {
            "rPr" | "pPr" => properties(prop, f),
            "b" | "bCs" => f.bold = on(v),
            "i" | "iCs" => f.italic = on(v),
            "u" => f.underline = on(v),
            "strike" => f.strike = on(v),
            "sz" | "szCs" => f.size = num(v).map(|s| (s / 2.).clamp(4., 144.)),
            "rFonts" => f.font = attr(prop, "ascii").into(),
            "color" => f.color = color(v),
            "highlight" => f.highlight = color(v),
            "bidi" => f.bidi = Some(on(v)),
            "rtl" => f.rtl = on(v),
            "jc" => f.align = v.into(),
            "keepNext" => f.keep = on(v),
            "pageBreakBefore" => f.page_break = on(v),
            "numPr" => f.list = value(prop, "numId").into(),
            "outlineLvl" => f.heading = v.parse::<u8>().unwrap_or(9).min(9) + 1,
            "text-properties" | "paragraph-properties" => {
                for a in prop.attributes() {
                    let v = a.value();
                    match a.name() {
                        "font-name" | "font-family" => f.font = v.trim_matches('\'').into(),
                        "font-size" => f.size = length(v).map(|s| s.clamp(4., 144.)),
                        "font-weight" => f.bold = v == "bold",
                        "font-style" => f.italic = v == "italic",
                        "text-underline-style" => f.underline = on(v),
                        "text-line-through-style" => f.strike = on(v),
                        "color" => f.color = color(v),
                        "background-color" => f.highlight = color(v),
                        "writing-mode" => f.bidi = Some(v.starts_with("rl")),
                        "text-align" => f.align = v.into(),
                        "keep-with-next" => f.keep = v == "always",
                        "break-before" => f.page_break = v == "page",
                        "break-after" => f.break_after = v == "page",
                        "hyphenate" => f.hyphenate = on(v),
                        "num-format" => f.eastern = v == "١",
                        _ => (),
                    }
                }
            }
            _ => (),
        }
    }
}
#[derive(Default)]
struct Reader<'a> {
    doc: Document,
    styles: HashMap<&'a str, Node<'a>>,
    rels: HashMap<&'a str, (&'a str, bool)>,
    bullets: HashMap<&'a str, bool>,
    definitions: HashMap<&'a str, bool>,
    revisions: HashMap<&'a str, Node<'a>>,
    insertion: bool,
    counts: HashMap<String, usize>,
    parts: Parts,
    word: bool,
    default: Format,
    work: usize,
}
impl<'a> Reader<'a> {
    fn charge(&mut self, n: usize) -> Result<()> {
        self.work += n;
        if self.work > 2_000_000 {
            Err("document work limit")
        } else {
            Ok(())
        }
    }
    fn style(&mut self, id: &str, f: &mut Format) -> Result<()> {
        let mut id = id;
        let mut stack = vec![];
        while !id.is_empty() {
            let Some(&n) = self.styles.get(id) else { break };
            if stack.len() == 24 || stack.contains(&n) {
                return Err("invalid style chain");
            }
            stack.push(n);
            id = if self.word {
                value(n, "basedOn")
            } else {
                attr(n, "parent-style-name")
            };
        }
        for n in stack.into_iter().rev() {
            for _ in n.descendants() {
                self.charge(1)?
            }
            properties(n, f)
        }
        Ok(())
    }
    fn metadata(&mut self, n: Node<'a>) {
        let section = &mut self.doc.section;
        match tag(n) {
            "style" => {
                let id = if self.word {
                    attr(n, "styleId")
                } else {
                    attr(n, "name")
                };
                self.styles.insert(id, n);
                if attr(n, "default") == "1" && attr(n, "type") == "paragraph" {
                    properties(n, &mut self.default)
                }
            }
            "default-style" | "rPrDefault" | "pPrDefault" => properties(n, &mut self.default),
            "changed-region" => {
                self.revisions.insert(attr(n, "id"), n);
            }
            "autoHyphenation" => self.default.hyphenate = on(attr(n, "val")),
            "numeral" | "arabicNumeral" => {
                self.default.eastern = matches!(attr(n, "val"), "hindi" | "easternArabic" | "1")
            }
            "Relationship" => {
                let target = attr(n, "Target");
                let external = attr(n, "TargetMode").eq_ignore_ascii_case("External")
                    || target.contains(':')
                    || target.starts_with("//");
                if external {
                    self.doc.external.push(target.into())
                }
                self.rels.insert(attr(n, "Id"), (target, external));
            }
            "abstractNum" => {
                let bullet = n
                    .descendants()
                    .find(|c| tag(*c) == "numFmt")
                    .is_some_and(|m| attr(m, "val") == "bullet");
                self.definitions.insert(attr(n, "abstractNumId"), bullet);
            }
            "num" => {
                let b = self
                    .definitions
                    .get(value(n, "abstractNumId"))
                    .copied()
                    .unwrap_or(false);
                self.bullets.insert(attr(n, "numId"), b);
            }
            "list-style" => {
                self.bullets.insert(
                    attr(n, "name"),
                    !n.children().any(|c| tag(c) == "list-level-style-number"),
                );
            }
            "sectPr" => {
                if let Some(b) = child(n, "bidi") {
                    section.rtl = Some(on(attr(b, "val")))
                }
            }
            "pgSz" | "page-layout-properties" | "pgMar" => {
                let get = |w: &str, o: &str| {
                    if self.word {
                        num(attr(n, w)).map(|x| x / 20.)
                    } else {
                        length(attr(n, o))
                    }
                };
                if let Some(w) = get("w", "page-width") {
                    section.width = w
                }
                if let Some(h) = get("h", "page-height") {
                    section.height = h
                }
                if let Some(m) = length(attr(n, "margin")) {
                    section.margins = [m; 4]
                }
                for (i, k) in ["top", "right", "bottom", "left"].iter().enumerate() {
                    if let Some(v) = get(k, &format!("margin-{k}")) {
                        section.margins[i] = v
                    }
                }
            }
            _ => (),
        }
    }
    fn inline(&mut self, n: Node<'_>, base: &Format, p: &mut Paragraph) -> Result<()> {
        self.charge(32)?;
        let mut f = base.clone();
        let mut picture = None;
        let mut text = String::new();
        if n.is_text() {
            if !self.word {
                text = n.text().unwrap_or_default().into()
            }
        } else {
            match tag(n) {
                "pPr" | "rPr" | "instrText" | "object" | "oleObject" | "control" | "script"
                | "scripts" | "binary-data" | "tracked-changes" | "annotation-end" => return Ok(()),
                "r" => {
                    if let Some(r) = child(n, "rPr") {
                        self.style(value(r, "rStyle"), &mut f)?;
                        properties(r, &mut f)
                    }
                }
                "change-start" => {
                    self.insertion = self
                        .revisions
                        .get(attr(n, "change-id"))
                        .is_some_and(|r| child(*r, "insertion").is_some());
                    return Ok(());
                }
                "change-end" => {
                    self.insertion = false;
                    return Ok(());
                }
                "change" => {
                    if let Some(deleted) = self
                        .revisions
                        .get(attr(n, "change-id"))
                        .and_then(|r| child(*r, "deletion"))
                    {
                        for node in deleted.descendants() {
                            self.charge(1)?;
                            if node.is_text() && node.ancestors().any(|a| tag(a) == "p") {
                                let s = node.text().unwrap_or_default();
                                self.charge(s.len())?;
                                text.push_str(s)
                            }
                        }
                        f.change = Some(Change::Deletion);
                        f.strike = true;
                        f.color = Some([180, 40, 40])
                    }
                }
                "span" => self.style(attr(n, "style-name"), &mut f)?,
                "t" | "delText" => text = n.text().unwrap_or_default().into(),
                "tab" => text.push('\t'),
                "s" => text = " ".repeat(attr(n, "c").parse::<usize>().unwrap_or(1).min(256)),
                "br" | "line-break" | "cr" => text.push(if attr(n, "type") == "page" {
                    '\u{c}'
                } else {
                    '\n'
                }),
                "ins" => {
                    f.change = Some(Change::Insertion);
                    f.underline = true;
                    f.color = Some([0, 115, 78])
                }
                "del" => {
                    f.change = Some(Change::Deletion);
                    f.strike = true;
                    f.color = Some([180, 40, 40])
                }
                "commentReference" | "footnoteReference" => {
                    text = format!("[{}]", attr(n, "id"));
                    f.size = Some(9.)
                }
                "annotation" | "note" => {
                    let comment = tag(n) == "annotation";
                    let mut note = Paragraph::default();
                    for c in n.descendants().filter(|c| tag(*c) == "p") {
                        if c.ancestors()
                            .skip(1)
                            .take_while(|a| *a != n)
                            .any(|a| matches!(tag(a), "annotation" | "note" | "p"))
                        {
                            continue;
                        }
                        for x in c.children() {
                            self.inline(x, &f, &mut note)?
                        }
                    }
                    if comment {
                        self.doc.comments.push(note);
                        text.push_str("[*]")
                    } else {
                        self.doc.footnotes.push(note);
                        text = format!("[{}]", self.doc.footnotes.len())
                    }
                }
                "hyperlink" | "a" => {
                    let href = if self.word {
                        self.rels.get(attr(n, "id")).map_or("", |r| r.0)
                    } else {
                        attr(n, "href")
                    };
                    if !href.is_empty() {
                        f.link = Some(href.into());
                        f.underline = true;
                        f.color = Some([23, 95, 174]);
                        if !self.word {
                            self.doc.external.push(href.into())
                        }
                    }
                }
                "drawing" | "image" | "pict" => {
                    let (target, external, w, h) = if self.word {
                        let Some(b) = n
                            .descendants()
                            .find(|x| matches!(tag(*x), "blip" | "imagedata"))
                        else {
                            return Ok(());
                        };
                        let id = ["embed", "link", "id"]
                            .iter()
                            .map(|k| attr(b, k))
                            .find(|s| !s.is_empty())
                            .unwrap_or("");
                        let (url, ext) = self.rels.get(id).copied().unwrap_or(("", true));
                        let size = n.descendants().find(|x| tag(*x) == "extent");
                        let dim = |k| size.and_then(|s| num(attr(s, k))).map(|x| x / 12700.);
                        (url, ext, dim("cx"), dim("cy"))
                    } else {
                        let url = attr(n, "href");
                        let ext =
                            url.contains(':') || url.starts_with('/') || url.starts_with("..");
                        if ext {
                            self.doc.external.push(url.into())
                        }
                        let parent = n.parent_element().unwrap_or(n);
                        (
                            url,
                            ext,
                            length(attr(parent, "width")),
                            length(attr(parent, "height")),
                        )
                    };
                    let path = if self.word && !target.starts_with('/') {
                        format!("word/{target}")
                    } else {
                        target
                            .trim_start_matches('/')
                            .trim_start_matches("./")
                            .to_string()
                    };
                    let data = if external || path.contains("..") {
                        None
                    } else {
                        self.parts.get(&path).cloned()
                    };
                    picture = Some(Picture {
                        source: target.into(),
                        data,
                        width: w.unwrap_or(72.).clamp(4., 1024.),
                        height: h.unwrap_or(48.).clamp(4., 1024.),
                    });
                    text.push('\u{fffc}')
                }
                _ => (),
            }
        }
        if !text.is_empty() {
            self.charge(text.len())?;
            if self.insertion && f.change.is_none() {
                f.change = Some(Change::Insertion);
                f.color = Some([0, 115, 78]);
                f.underline = true;
            }
            p.runs.push(Run {
                text,
                format: f,
                picture,
            })
        } else if n.is_element() && !matches!(tag(n), "t" | "delText") {
            for c in n.children() {
                self.inline(c, &f, p)?
            }
        }
        Ok(())
    }
    fn paragraph(&mut self, n: Node<'_>) -> Result<Paragraph> {
        self.charge(64)?;
        let mut f = self.default.clone();
        let prop = child(n, "pPr");
        let id = prop.map_or(attr(n, "style-name"), |p| value(p, "pStyle"));
        self.style(id, &mut f)?;
        if let Some(pr) = prop {
            properties(pr, &mut f)
        }
        if tag(n) == "h" || id.to_lowercase().starts_with("heading") {
            f.heading = attr(n, "outline-level").parse().unwrap_or_else(|_| {
                id.chars().last().and_then(|c| c.to_digit(10)).unwrap_or(1) as u8
            })
        }
        if f.heading > 0 && f.heading <= 9 {
            f.size.get_or_insert(22. - 2. * f.heading.min(5) as f32);
            f.bold = true;
            f.keep = true
        }
        if let Some(list) = n.ancestors().find(|x| tag(*x) == "list") {
            f.list = attr(list, "style-name").into();
            if f.list.is_empty() {
                f.list = "bullet".into()
            }
        }
        let mut p = Paragraph {
            format: f.clone(),
            runs: vec![],
        };
        if !f.list.is_empty() && &*f.list != "0" {
            let count = self.counts.entry(f.list.to_string()).or_default();
            *count += 1;
            let text = if self.bullets.get(&*f.list).copied().unwrap_or(!self.word) {
                "•  ".into()
            } else {
                format!("{count}.  ")
            };
            p.runs.push(Run {
                text,
                format: f.clone(),
                picture: None,
            })
        }
        for c in n.children() {
            self.inline(c, &f, &mut p)?
        }
        Ok(p)
    }
    fn table(&mut self, n: Node<'_>) -> Result<Block> {
        let mut rows: Vec<Vec<Cell>> = vec![];
        let grid: Vec<_> = n
            .children()
            .filter(|x| tag(*x) == "table-column")
            .map(|c| {
                self.styles
                    .get(attr(c, "style-name"))
                    .and_then(|s| child(*s, "table-column-properties"))
                    .and_then(|p| length(attr(p, "column-width")))
            })
            .collect();
        for tr in n.descendants().filter(|x| {
            matches!(tag(*x), "tr" | "table-row")
                && x.ancestors()
                    .skip(1)
                    .find(|a| matches!(tag(*a), "tbl" | "table"))
                    == Some(n)
        }) {
            self.charge(128)?;
            let mut row = vec![];
            let mut col = 0;
            for c in tr
                .children()
                .filter(|x| matches!(tag(*x), "tc" | "table-cell" | "covered-table-cell"))
            {
                if tag(c) == "covered-table-cell" {
                    continue;
                }
                let pr = child(c, "tcPr")
                    .or_else(|| {
                        self.styles
                            .get(attr(c, "style-name"))
                            .and_then(|s| child(*s, "table-cell-properties"))
                    })
                    .unwrap_or(c);
                let span = if self.word {
                    value(pr, "gridSpan")
                } else {
                    attr(c, "number-columns-spanned")
                }
                .parse::<usize>()
                .unwrap_or(1)
                .clamp(1, 64);
                self.charge(128)?;
                let mut cell = Cell {
                    span,
                    rows: attr(c, "number-rows-spanned")
                        .parse::<usize>()
                        .unwrap_or(1)
                        .clamp(1, 1024),
                    width: grid.get(col).copied().flatten(),
                    fill: color(attr(pr, "background-color")),
                    border: Some([165, 176, 184]),
                    ..Default::default()
                };
                if let Some(w) = child(pr, "tcW") {
                    cell.width = num(attr(w, "w")).map(|v| v / 20.)
                }
                if let Some(sh) = child(pr, "shd") {
                    cell.fill = color(attr(sh, "fill"))
                }
                if let Some(b) = child(pr, "tcBorders").and_then(|b| b.first_element_child()) {
                    cell.border = if on(attr(b, "val")) {
                        color(attr(b, "color")).or(cell.border)
                    } else {
                        None
                    }
                }
                let border = attr(pr, "border");
                if border == "none" {
                    cell.border = None
                } else if let Some(v) = border.split_whitespace().find_map(color) {
                    cell.border = Some(v)
                }
                if child(pr, "vMerge").is_some_and(|v| attr(v, "val") != "restart") {
                    cell.continuation = true;
                    for prev in rows.iter_mut().rev() {
                        self.charge(1)?;
                        if let Some(root) = prev.get_mut(row.len()) {
                            if !root.continuation {
                                root.rows += 1;
                                break;
                            }
                        }
                    }
                }
                for p in c.children().filter(|p| matches!(tag(*p), "p" | "h")) {
                    cell.paragraphs.push(self.paragraph(p)?)
                }
                row.push(cell);
                col += span;
                if col > 64 {
                    return Err("column limit");
                }
            }
            if !row.is_empty() {
                rows.push(row)
            }
        }
        Ok(Block::Table(rows))
    }
    fn body(&mut self, n: Node<'_>) -> Result<()> {
        for x in n.children().filter(|c| c.is_element()) {
            match tag(x) {
                "p" | "h" => {
                    let mut p = self.paragraph(x)?;
                    let runs = std::mem::take(&mut p.runs);
                    for r in runs {
                        if r.text == "\u{c}" {
                            if !p.runs.is_empty() {
                                self.doc.blocks.push(Block::Paragraph(p.clone()));
                                p.runs.clear()
                            }
                            self.doc.blocks.push(Block::Break)
                        } else {
                            p.runs.push(r)
                        }
                    }
                    if !p.runs.is_empty() || !matches!(self.doc.blocks.last(), Some(Block::Break)) {
                        self.doc.blocks.push(Block::Paragraph(p))
                    }
                }
                "tbl" | "table" => {
                    let t = self.table(x)?;
                    self.doc.blocks.push(t)
                }
                "text" | "list" | "list-item" | "section" | "sdt" | "sdtContent" | "ins"
                | "del" => self.body(x)?,
                _ => (),
            }
        }
        Ok(())
    }
}
pub fn parse(bytes: &[u8]) -> Result<Document> {
    let parts = unpack(bytes)?;
    let word = parts.contains_key("word/document.xml");
    let path = if word {
        "word/document.xml"
    } else {
        "content.xml"
    };
    let main = xml(parts.get(path).ok_or("missing document")?)?;
    if tag(main.root_element()) != if word { "document" } else { "document-content" } {
        return Err("wrong root");
    }
    let body = child(main.root_element(), "body").ok_or("missing body")?;
    let mut reader = Reader {
        word,
        parts: parts.clone(),
        ..Default::default()
    };
    let mut extras = vec![];
    for name in [
        "word/styles.xml",
        "word/settings.xml",
        "word/numbering.xml",
        "word/_rels/document.xml.rels",
        "styles.xml",
    ] {
        if word == name.starts_with("word/") {
            if let Some(data) = parts.get(name) {
                extras.push(xml(data)?)
            }
        }
    }
    for tree in extras.iter().chain(std::iter::once(&main)) {
        for n in tree.descendants().filter(|n| n.is_element()) {
            reader.metadata(n)
        }
    }
    if word {
        for (name, data) in &parts {
            if name.ends_with(".rels") && name != "word/_rels/document.xml.rels" {
                let rels = xml(data)?;
                for n in rels.descendants().filter(|n| tag(*n) == "Relationship") {
                    if attr(n, "TargetMode").eq_ignore_ascii_case("External") {
                        reader.doc.external.push(attr(n, "Target").into());
                    }
                }
            }
        }
    }
    reader.body(body)?;
    for (name, data) in &parts {
        let head = name.starts_with("word/header");
        let foot = name.starts_with("word/footer");
        let comments = name == "word/comments.xml";
        if word
            && name.ends_with(".xml")
            && (head || foot || comments || name == "word/footnotes.xml")
        {
            let tree = xml(data)?;
            for n in tree.descendants().filter(|n| tag(*n) == "p") {
                if n.ancestors()
                    .any(|a| matches!(attr(a, "type"), "separator" | "continuationSeparator"))
                {
                    continue;
                }
                let mut p = reader.paragraph(n)?;
                if comments || name == "word/footnotes.xml" {
                    let id = n
                        .ancestors()
                        .find(|a| matches!(tag(*a), "comment" | "footnote"))
                        .map_or("", |a| attr(a, "id"));
                    p.runs.insert(
                        0,
                        Run {
                            text: format!("[{id}] "),
                            format: Format::default(),
                            picture: None,
                        },
                    );
                }
                if head {
                    reader.doc.header.push(p)
                } else if foot {
                    reader.doc.footer.push(p)
                } else if comments {
                    reader.doc.comments.push(p)
                } else {
                    reader.doc.footnotes.push(p)
                }
            }
        }
    }
    if !word {
        for t in &extras {
            for n in t.descendants().filter(|n| tag(*n) == "p") {
                if let Some(a) = n
                    .ancestors()
                    .find(|a| matches!(tag(*a), "header" | "footer"))
                {
                    let p = reader.paragraph(n)?;
                    if tag(a) == "header" {
                        reader.doc.header.push(p)
                    } else {
                        reader.doc.footer.push(p)
                    }
                }
            }
        }
    }
    for p in &mut reader.doc.comments {
        for r in &mut p.runs {
            r.format.change = Some(Change::Comment);
            r.format.highlight = Some([255, 246, 187])
        }
    }
    Ok(reader.doc)
}

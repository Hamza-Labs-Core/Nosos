use super::*;
use nosos_text::{Font, Glyph, Line, Options, Span, Style};
use std::ops::Range;
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}
#[derive(Clone, Debug)]
pub enum Item {
    Glyphs {
        origin: [f32; 2],
        glyphs: Vec<Glyph>,
        color: Color,
    },
    Rect(Rect, Color),
    Line([f32; 2], [f32; 2], Color),
    Image(Rect, Option<Arc<[u8]>>),
    Link(Rect, Arc<str>),
}
#[derive(Debug)]
pub struct TextLine {
    pub bounds: Rect,
    pub line: Line,
    pub start: usize,
}
#[derive(Debug)]
pub struct Page {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Item>,
    pub lines: Vec<TextLine>,
    pub text: String,
}
impl Page {
    pub fn hit(&self, x: f32, y: f32) -> usize {
        let distance = |b: Rect| {
            (b.x - x)
                .max(x - b.x - b.w)
                .max(0.)
                .hypot((b.y - y).max(y - b.y - b.h).max(0.))
        };
        self.lines
            .iter()
            .min_by(|a, b| distance(a.bounds).total_cmp(&distance(b.bounds)))
            .map_or(0, |l| {
                l.start + l.line.hit(x - l.bounds.x) - l.line.range.start
            })
    }
    pub fn selection(&self, r: Range<usize>) -> Vec<Rect> {
        let mut out = vec![];
        for l in &self.lines {
            let offset =
                |i: usize| i.saturating_sub(l.start).min(l.line.range.len()) + l.line.range.start;
            for x in l.line.selection(offset(r.start)..offset(r.end)) {
                out.push(Rect {
                    x: l.bounds.x + x.start,
                    w: x.end - x.start,
                    ..l.bounds
                })
            }
        }
        out
    }
    pub fn link(&self, x: f32, y: f32) -> Option<&str> {
        self.items.iter().find_map(|item| match item {
            Item::Link(b, url) if b.contains(x, y) => Some(url.as_ref()),
            _ => None,
        })
    }
}
struct Row<'a> {
    line: Line,
    para: &'a Paragraph,
    text: String,
    h: f32,
    dx: f32,
}
fn lines(p: &Paragraph, width: f32, rtl: Option<bool>) -> Result<Vec<Row<'_>>> {
    let mut text = String::new();
    let mut spans = vec![];
    for r in &p.runs {
        let start = text.len();
        text.push_str(&r.text);
        let f = &r.format;
        spans.push(Span {
            range: start..text.len(),
            style: Style {
                font: Font::resolve(&f.font, f.bold, f.italic),
                size: f.size.unwrap_or(12.),
                rtl: f.rtl,
                object_width: r.picture.as_ref().map_or(0., |i| i.width.min(width)),
            },
        })
    }
    let f = &p.format;
    let options = Options {
        width,
        rtl: f.bidi.or(rtl),
        justify: matches!(&*f.align, "justify" | "both" | "distribute"),
        eastern_digits: f.eastern,
        hyphenate: f.hyphenate,
    };
    let mut out = vec![];
    for line in nosos_text::layout(&text, &spans, options)? {
        let mut h = 16.;
        for g in &line.glyphs {
            let r = &p.runs[g.span];
            h = f32::max(
                h,
                r.picture.as_ref().map_or(g.size * 1.65, |i| i.height + 4.),
            )
        }
        let space = (width - line.width).max(0.);
        let dx = match &*f.align {
            "center" => space / 2.,
            "right" => space,
            "left" => 0.,
            "end" if !line.rtl => space,
            "end" => 0.,
            _ if line.rtl => space,
            _ => 0.,
        };
        out.push(Row {
            text: text[line.range.clone()].to_owned(),
            line,
            h,
            dx,
            para: p,
        })
    }
    Ok(out)
}
struct Pager<'a> {
    pages: Vec<Page>,
    section: &'a Section,
    y: f32,
    bottom: f32,
    left: f32,
    width: f32,
    header: &'a [Paragraph],
    footer: &'a [Paragraph],
    budget: usize,
}
impl Pager<'_> {
    fn page(&mut self) -> &mut Page {
        self.pages.last_mut().expect("first page initialized")
    }
    fn draw(&mut self, row: Row<'_>, x: f32, y: f32) -> Result<()> {
        let Row {
            line,
            para,
            text,
            h,
            dx,
        } = row;
        let x = x + dx;
        let baseline = y + h * 0.69;
        self.budget += line.glyphs.len() + 10;
        if self.budget > 350_000 {
            return Err("layout limit");
        }
        let page = self.page();
        let start = page.text.len();
        page.text.push_str(&text);
        if line.range.end == para.runs.iter().map(|r| r.text.len()).sum::<usize>() {
            page.text.push('\n')
        }
        for group in line.glyphs.chunk_by(|a, b| a.span == b.span) {
            let run = &para.runs[group[0].span];
            let f = &run.format;
            let color = f.color.unwrap_or([30, 38, 48]);
            let w = group.iter().map(|g| g.advance).sum();
            let rect = Rect {
                x: x + group[0].x,
                y,
                w,
                h,
            };
            if let Some(img) = &run.picture {
                page.items.push(Item::Image(
                    Rect {
                        h: img.height,
                        ..rect
                    },
                    img.data.clone(),
                ));
                continue;
            }
            if let Some(bg) = f.highlight {
                page.items.push(Item::Rect(rect, bg))
            }
            if let Some(url) = &f.link {
                page.items.push(Item::Link(rect, url.clone()))
            }
            for (enabled, offset) in [(f.underline, 2.), (f.strike, -group[0].size * 0.3)] {
                if enabled {
                    page.items.push(Item::Line(
                        [rect.x, baseline + offset],
                        [rect.x + w, baseline + offset],
                        color,
                    ))
                }
            }
            page.items.push(Item::Glyphs {
                origin: [x, baseline],
                glyphs: group.to_vec(),
                color,
            })
        }
        page.lines.push(TextLine {
            bounds: Rect {
                x,
                y,
                w: line.width,
                h,
            },
            line,
            start,
        });
        Ok(())
    }
    fn new_page(&mut self) -> Result<()> {
        if self.pages.len() >= 512 {
            return Err("page limit");
        }
        let s = self.section;
        self.pages.push(Page {
            width: s.width,
            height: s.height,
            items: vec![],
            lines: vec![],
            text: String::new(),
        });
        self.y = s.margins[0];
        for (set, mut pos) in [(self.header, 8.), (self.footer, self.bottom + 4.)] {
            for p in set {
                for row in lines(p, self.width, s.rtl)? {
                    let h = row.h;
                    self.draw(row, self.left, pos)?;
                    pos += h
                }
            }
        }
        Ok(())
    }
    fn room(&mut self, h: f32) -> Result<()> {
        if self.y + h > self.bottom && self.y > self.section.margins[0] {
            self.new_page()?
        }
        Ok(())
    }
    fn paragraph(&mut self, p: &Paragraph) -> Result<()> {
        if p.format.page_break && self.y > self.section.margins[0] {
            self.new_page()?
        }
        let rows = lines(p, self.width, self.section.rtl)?;
        let n = rows.len();
        if p.format.keep {
            self.room(rows.iter().map(|r| r.h).sum::<f32>() + 26.)?
        }
        let mut rows = rows.into_iter().peekable();
        let mut i = 0;
        while let Some(row) = rows.next() {
            let mut h = row.h;
            if i == 0 || i + 2 == n {
                h += rows.peek().map_or(0., |r| r.h)
            }
            self.room(h)?;
            let y = self.y;
            self.y += row.h;
            self.draw(row, self.left, y)?;
            i += 1
        }
        self.y += 6.;
        if p.format.break_after {
            self.new_page()?
        }
        Ok(())
    }
    fn table(&mut self, rows: &[Vec<Cell>]) -> Result<()> {
        for cells in rows {
            let columns = cells.iter().map(|c| c.span).sum::<usize>().max(1);
            let natural = |c: &Cell| {
                c.width
                    .unwrap_or(self.width * c.span as f32 / columns as f32)
                    .max(1.)
            };
            let total = cells.iter().map(natural).sum::<f32>();
            self.budget += cells.len() * 4;
            if self.budget > 350_000 {
                return Err("table limit");
            }
            let mut parts = vec![];
            let mut pending = 0;
            let mut x = self.left;
            for c in cells {
                let w = self.width * natural(c) / total;
                let mut content = vec![];
                for p in &c.paragraphs {
                    let rows = lines(p, (w - 10.).max(1.), self.section.rtl)?;
                    pending += rows.iter().map(|r| r.line.glyphs.len() + 10).sum::<usize>();
                    if pending + self.budget > 350_000 {
                        return Err("table content limit");
                    }
                    content.extend(rows)
                }
                parts.push((x, w, c, content.into_iter().peekable()));
                x += w;
            }
            let mut first = true;
            loop {
                self.budget += parts.len() * 5;
                if self.budget > 350_000 {
                    return Err("table limit");
                }
                let h = parts
                    .iter_mut()
                    .filter_map(|(_, _, _, it)| it.peek().map(|r| r.h))
                    .fold(16., f32::max)
                    + 6.;
                self.room(h)?;
                let y = self.y;
                for (x, w, c, it) in &mut parts {
                    let (x, w) = (*x, *w);
                    let row = it.next();
                    let last = it.peek().is_none();
                    let page = self.page();
                    if let Some(fill) = c.fill {
                        page.items.push(Item::Rect(Rect { x, y, w, h }, fill))
                    }
                    if let Some(b) = c.border {
                        for xx in [x, x + w] {
                            page.items.push(Item::Line([xx, y], [xx, y + h], b))
                        }
                        if first && !c.continuation {
                            page.items.push(Item::Line([x, y], [x + w, y], b))
                        }
                        if last && c.rows == 1 && !c.continuation {
                            page.items.push(Item::Line([x, y + h], [x + w, y + h], b))
                        }
                    }
                    if let Some(r) = row {
                        self.draw(r, x + 5., y + 3.)?
                    }
                }
                first = false;
                self.y += h;
                if parts.iter_mut().all(|p| p.3.peek().is_none()) {
                    break;
                }
            }
        }
        self.y += 6.;
        Ok(())
    }
}
pub fn layout(doc: &Document) -> Result<Vec<Page>> {
    let s = &doc.section;
    let [top, right, bottom, left] = s.margins;
    let width = s.width - left - right;
    if !(72.0..=2400.).contains(&s.width)
        || !(72.0..=2400.).contains(&s.height)
        || s.margins.iter().any(|m| !m.is_finite() || *m < 0.)
        || width < 24.
        || s.height - top - bottom < 32.
    {
        return Err("invalid page geometry");
    }
    let mut pager = Pager {
        pages: vec![],
        section: s,
        y: top,
        bottom: s.height - bottom,
        left,
        width,
        header: &doc.header,
        footer: &doc.footer,
        budget: 0,
    };
    pager.new_page()?;
    for block in &doc.blocks {
        match block {
            Block::Paragraph(p) => pager.paragraph(p)?,
            Block::Break => pager.new_page()?,
            Block::Table(rows) => pager.table(rows)?,
        }
    }
    for note in doc.footnotes.iter().chain(&doc.comments) {
        pager.paragraph(note)?
    }
    Ok(pager.pages)
}

// SPDX-License-Identifier: MPL-2.0
//! Pictures at a side of the column, and the text beside them.
use super::*;
use crate::{drawing::GAP, Side};

/// Text does not go into a narrower space than this, as in Word.
const NARROWEST: f32 = 72.;
/// Line heights rarely change with the breaks, so this settles in two.
const ROUNDS: usize = 4;
/// How finely the hollows of an outline are looked for: about half a line.
const STRIP: f32 = 7.;

/// The part of the page a picture at a side takes from the text.
#[derive(Clone, Debug)]
pub(super) struct Band {
    contour: Option<(Rect, Arc<Float>, bool)>,
    side: Side,
    width: f32,
    top: f32,
    bottom: f32,
}

fn aligned(align: Option<&str>, offset: f32, space: f32) -> f32 {
    match align {
        Some("center") => space / 2.,
        Some("end" | "bottom" | "right" | "outside") => space,
        Some(_) => 0.,
        None => offset,
    }
}

impl Preset {
    pub(crate) fn outline(&self) -> Vec<[f32; 2]> {
        match self.geometry.as_ref() {
            "ellipse" => (0..=64)
                .map(|i| {
                    let angle = i as f32 * std::f32::consts::TAU / 64.;
                    [0.5 + 0.5 * angle.cos(), 0.5 + 0.5 * angle.sin()]
                })
                .collect(),
            "diamond" => vec![[0.5, 0.], [1., 0.5], [0.5, 1.], [0., 0.5], [0.5, 0.]],
            "triangle" => vec![[0.5, 0.], [1., 1.], [0., 1.], [0.5, 0.]],
            _ => vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.], [0., 0.]],
        }
    }
    fn item(&self, rect: Rect) -> Item {
        let mut commands = vec![];
        for [x, y] in self.outline() {
            let point = [rect.x + x * rect.w, rect.y + y * rect.h];
            commands.push(if commands.is_empty() {
                PathCommand::MoveTo(point)
            } else {
                PathCommand::LineTo(point)
            })
        }
        commands.push(PathCommand::Close);
        Item::Path {
            commands,
            fill: self.fill,
            stroke: self.stroke.clone(),
        }
    }
}

impl Band {
    fn edges(&self, left: f32, width: f32, y: f32, h: f32) -> Option<(f32, f32, WrapSide)> {
        let (rect, fl, rtl) = self.contour.as_ref()?;
        if y >= self.bottom - 0.01 || y + h <= self.top + 0.01 {
            return None;
        }
        let [t, r, b, l] = fl.distance;
        let mut lo = rect.x;
        let mut hi = rect.x + rect.w;
        if matches!(fl.wrap, WrapMode::Tight | WrapMode::Through) && fl.polygon.len() >= 3 {
            lo = f32::INFINITY;
            hi = f32::NEG_INFINITY;
            let mut prev = fl.polygon.last()?;
            for point in fl.polygon.iter() {
                let [ax, ay] = *prev;
                let [bx, by] = *point;
                prev = point;
                let (a, d) = (rect.y + ay * rect.h, rect.y + by * rect.h);
                if a.max(d) < y - b || a.min(d) > y + h + t {
                    continue;
                }
                for v in [y - b, y + h + t] {
                    let k = if a == d {
                        if v > y - b {
                            1.
                        } else {
                            0.
                        }
                    } else {
                        ((v - a) / (d - a)).clamp(0., 1.)
                    };
                    let x = rect.x + rect.w * (ax + k * (bx - ax));
                    lo = lo.min(x);
                    hi = hi.max(x)
                }
            }
        }
        let (lo, hi) = (lo - left - l, hi - left + r);
        if lo >= width || hi <= 0. || lo > hi {
            return None;
        }
        let side = match (rtl, fl.text) {
            (true, WrapSide::Left) => WrapSide::Right,
            (true, WrapSide::Right) => WrapSide::Left,
            (_, side) => side,
        };
        Some((lo, hi, side))
    }

    /// Whether text goes into the hollows of the outline, as into a "U". Tight
    /// text only follows its left and right sides.
    fn hollow(&self) -> bool {
        self.contour.as_ref().is_some_and(|(_, fl, _)| {
            fl.wrap == WrapMode::Through && fl.text == WrapSide::Both && fl.polygon.len() >= 3
        })
    }

    /// The parts of a line that the outline takes, from left to right. Those
    /// that a hollow is between are apart.
    fn intervals(&self, left: f32, width: f32, y: f32, h: f32) -> Vec<[f32; 2]> {
        let Some((rect, fl, _)) = self.contour.as_ref().filter(|_| self.hollow()) else {
            return vec![];
        };
        if y >= self.bottom - 0.01 || y + h <= self.top + 0.01 {
            return vec![];
        }
        let [t, r, b, l] = fl.distance;
        // What only touches the line takes nothing of it.
        let (from, to) = (y - b + 0.01, y + h + t - 0.01);
        let place = |[x, y]: [f32; 2]| [rect.x + x * rect.w, rect.y + y * rect.h];
        let Some(mut prev) = fl.polygon.last().map(|p| place(*p)) else {
            return vec![];
        };
        let mut parts = vec![];
        // Where the outline crosses the top and the bottom of the line. With
        // the sides between them, that is all of the edge of what is taken.
        let mut cuts = [vec![], vec![]];
        for point in fl.polygon.iter() {
            let a = prev;
            let d = place(*point);
            prev = d;
            let x = |v: f32| a[0] + (d[0] - a[0]) * ((v - a[1]) / (d[1] - a[1])).clamp(0., 1.);
            for (v, cut) in [from, to].into_iter().zip(&mut cuts) {
                if (a[1] <= v) != (d[1] <= v) {
                    cut.push(x(v))
                }
            }
            let (top, bottom) = (a[1].min(d[1]), a[1].max(d[1]));
            if bottom <= from || top >= to {
                continue;
            }
            let ends = if bottom - top < 0.001 {
                [a[0], d[0]]
            } else {
                [x(from.max(top)), x(to.min(bottom))]
            };
            parts.push([ends[0].min(ends[1]), ends[0].max(ends[1])])
        }
        for cut in &mut cuts {
            cut.sort_by(f32::total_cmp);
            parts.extend_from_slice(cut.as_chunks::<2>().0)
        }
        let parts = parts.into_iter().map(|[a, d]| [a - left - l, d - left + r]);
        united(parts.collect(), width)
    }
}

/// Parts of a line in order, with those that meet made one.
fn united(mut parts: Vec<[f32; 2]>, width: f32) -> Vec<[f32; 2]> {
    parts.retain(|[a, b]| *a < width && *b > 0.);
    parts.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<[f32; 2]> = vec![];
    for [a, b] in parts {
        match out.last_mut() {
            Some(last) if a <= last[1] => last[1] = last[1].max(b),
            _ => out.push([a, b]),
        }
    }
    out
}

/// Whether a picture at a side belongs to this paragraph.
pub(super) fn sided(p: &Paragraph) -> bool {
    p.runs.iter().any(|r| {
        r.picture
            .as_ref()
            .is_some_and(|i| i.side.is_some() || i.floating.is_some())
    })
}

impl Pager<'_> {
    /// A text frame owns real shaped rows (including editing hit targets).
    /// Only the exclusion band participates in the surrounding text flow.
    pub(super) fn positioned_text(&mut self, p: &Paragraph, f: &TextFrame) -> Result<()> {
        let rtl = p.format.bidi.or(self.section.rtl).unwrap_or(false);
        let cap = f.is_cap();
        let margin = f.drop_cap == "margin";
        let twips = |v: u32| v.min(31680) as f32 / 20.;
        let gap = twips(f.h_space);
        let pad = twips(f.v_space);
        let mut content = p.clone();
        let mut width = if f.width == 0 {
            self.width
        } else {
            twips(f.width).max(1.)
        };
        if cap {
            let next = self.block.and_then(|i| self.doc.blocks.get(i + 1));
            let base = match next {
                Some(Block::Paragraph(body)) => body
                    .runs
                    .first()
                    .and_then(|r| r.format.size)
                    .or(body.format.size),
                _ => None,
            }
            .unwrap_or(12.);
            let size = (base * f32::from(f.lines.clamp(2, 10))).min(300.);
            content.format.indent = [0.; 3];
            content.format.spacing = [None; 3];
            content.format.align = "physical-left".into();
            for run in &mut content.runs {
                run.format.size = Some(size);
                run.format.cs_size = Some(size);
            }
        }
        let mut rows = self.flow(&content, width, [0.; 2], usize::MAX)?;
        if cap {
            let available = if margin {
                (if rtl {
                    self.section.width - self.left - self.width
                } else {
                    self.left
                }) - gap
            } else {
                self.width - NARROWEST - gap
            }
            .max(1.);
            let measured = rows.iter().map(|r| r.line.width).fold(1., f32::max);
            if measured > available || rows.len() > 1 {
                let scale = (available / (measured * rows.len() as f32)).min(1.);
                for run in &mut content.runs {
                    run.format.size = run.format.size.map(|s| (s * scale).max(1.));
                    run.format.cs_size = run.format.size;
                }
                rows = self.flow(&content, width, [0.; 2], usize::MAX)?;
            }
            width = rows.iter().map(|r| r.line.width).fold(1., f32::max);
        }
        let height = rows.iter().map(|r| r.h).sum::<f32>().max(twips(f.height));
        self.room(height.min(self.bottom - self.top))?;
        self.in_clean_block_start = false;
        let (base, span) = match f.h_anchor.as_str() {
            "page" => (0., self.section.width),
            "margin" => (
                self.section.margins[3],
                self.section.width - self.section.margins[3] - self.section.margins[1],
            ),
            _ => (self.left, self.width),
        };
        let x = if cap {
            match (rtl, margin) {
                (false, false) => self.left,
                (true, false) => self.left + self.width - width,
                (false, true) => self.left - width - gap,
                (true, true) => self.left + self.width + gap,
            }
        } else {
            base + aligned(
                (!f.x_align.is_empty()).then_some(f.x_align.as_str()),
                f.x.clamp(-31680, 31680) as f32 / 20.,
                span - width,
            )
        };
        let (top, bottom) = match f.v_anchor.as_str() {
            "page" => (0., self.section.height),
            "margin" => (self.top, self.bottom),
            _ => (self.y, self.bottom),
        };
        let y = if cap {
            self.y
        } else {
            top + aligned(
                (!f.y_align.is_empty()).then_some(f.y_align.as_str()),
                f.y.clamp(-31680, 31680) as f32 / 20.,
                bottom - top - height,
            )
        };
        let mut line_y = y;
        for row in rows {
            let h = row.h;
            self.crowded(row.line.glyphs.len())?;
            self.draw(row, &content, x, line_y)?;
            self.record(None);
            line_y += h;
        }
        self.placed = true;
        if !margin && f.wrap != "none" {
            if self.bands.len() + self.exclusions.len() >= PAGE_FLOATS {
                return Err("layout limit");
            }
            if f.wrap == "notBeside" {
                self.exclusions.push((y - pad, y + height + pad));
            } else {
                let left = x + width + gap - self.left;
                let right = self.left + self.width - x + gap;
                let (side, width) = if left <= right {
                    (Side::Left, left)
                } else {
                    (Side::Right, right)
                };
                self.bands.push(Band {
                    side,
                    width,
                    top: y - pad,
                    bottom: y + height + pad,
                    contour: None,
                });
            }
        }
        Ok(())
    }

    /// What is taken from the left and the right of a line here.
    fn taken(&self, y: f32, h: f32) -> [f32; 2] {
        let of = |side| {
            self.bands
                .iter()
                .filter(|b| {
                    b.contour.is_none()
                        && b.side == side
                        && y < b.bottom - 0.01
                        && y + h > b.top + 0.01
                })
                .map(|b| b.width)
                .fold(0., f32::max)
        };
        let mut room = [of(Side::Left), of(Side::Right)];
        for band in &self.bands {
            if let Some((l, r, side)) = band.edges(self.left, self.width, y, h) {
                if side == WrapSide::Right || (side != WrapSide::Left && l < self.width - r) {
                    room[0] = room[0].max(r)
                } else {
                    room[1] = room[1].max(self.width - l)
                }
            }
        }
        room
    }

    /// How wide the text of a paragraph is where this is taken from the left
    /// and the right of a line.
    fn usable(&self, p: &Paragraph, [left, right]: [f32; 2]) -> f32 {
        let f = &p.format;
        let lead = f.indent[0].max(0.) + f.indent[2].max(0.);
        let end = f.indent[1].max(0.);
        let ltr = self.width - left.max(lead) - right.max(end);
        let rtl = self.width - left.max(end) - right.max(lead);
        match f.bidi {
            Some(true) => rtl,
            Some(false) => ltr,
            None => ltr.min(rtl),
        }
    }

    /// The parts of a line that have room for text, from left to right: what
    /// is taken from its left and its right for each.
    fn segments(&self, p: &Paragraph, y: f32, h: f32) -> Vec<[f32; 2]> {
        let mut taken = vec![];
        for band in &self.bands {
            if band.hollow() {
                taken.extend(band.intervals(self.left, self.width, y, h));
                continue;
            }
            if let Some((l, r, side)) = band.edges(self.left, self.width, y, h) {
                taken.push(match side {
                    WrapSide::Both => [l, r],
                    WrapSide::Left => [l, self.width],
                    WrapSide::Right => [0., r],
                    WrapSide::Largest if l < self.width - r => [0., r],
                    WrapSide::Largest => [l, self.width],
                })
            }
            if band.contour.is_none() && y < band.bottom - 0.01 && y + h > band.top + 0.01 {
                taken.push(match band.side {
                    Side::Left => [0., band.width],
                    Side::Right => [self.width - band.width, self.width],
                })
            }
        }
        let mut out = vec![];
        let mut from = 0f32;
        for [a, b] in united(taken, self.width) {
            out.push([from, self.width - a]);
            from = b
        }
        out.push([from, 0.]);
        out.retain(|part| self.usable(p, *part) >= NARROWEST);
        out
    }

    /// Whether a line here has a hollow of an outline in it.
    fn hollowed(&self, y: f32, h: f32) -> bool {
        self.bands
            .iter()
            .any(|b| b.intervals(self.left, self.width, y, h).len() > 1)
    }

    /// Whether an outline divides a line here, or what is at its sides leaves
    /// no room while there is some in a hollow further up or down.
    fn divided(&self, p: &Paragraph, y: f32, h: f32) -> bool {
        let taken = self.taken(y, h);
        self.hollowed(y, h) || taken != [0.; 2] && self.usable(p, taken) < NARROWEST
    }

    /// Whether some line of text between these heights has room where a hollow
    /// of an outline is, beside all else that stands there.
    fn channel(&self, p: &Paragraph, top: f32, bottom: f32) -> bool {
        let first = top.max(self.y);
        if bottom <= first || !self.bands.iter().any(Band::hollow) {
            return false;
        }
        // One strip at least, for what is lower than a line.
        let count = ((bottom - first) / STRIP).clamp(1., 512.) as usize;
        (0..count).any(|i| {
            let y = first + i as f32 * STRIP;
            self.hollowed(y, 2. * STRIP) && !self.segments(p, y, 2. * STRIP).is_empty()
        })
    }

    /// Go below the pictures at the sides: a table does not stand beside one.
    pub(super) fn below_bands(&mut self) {
        let y = self.y;
        let under = self.bands.drain(..).map(|b| b.bottom);
        self.y = under.fold(y, f32::max)
    }

    /// Place the pictures at the sides that belong to a paragraph.
    fn side_pictures(&mut self, p: &Paragraph) -> Result<()> {
        let mut next = 0;
        for run in &p.runs {
            let offset = next;
            next += run.text.len();
            let Some(i) = &run.picture else { continue };
            if let Some(fl) = &i.floating {
                if self.layers.len() >= PAGE_FLOATS {
                    self.clipped = true;
                    break;
                }
                let rtl = p.format.bidi.or(self.section.rtl).unwrap_or(false);
                let [t, r, b, l] = self.section.margins;
                let (x, w) = match fl.horizontal {
                    AnchorRef::Page => (0., self.section.width),
                    AnchorRef::Margin => (l, self.section.width - l - r),
                    AnchorRef::Line | AnchorRef::Paragraph => (self.left, self.width),
                };
                let (y, h) = match fl.vertical {
                    AnchorRef::Page => (0., self.section.height),
                    AnchorRef::Margin => (t, self.section.height - t - b),
                    AnchorRef::Line | AnchorRef::Paragraph => (self.y, self.bottom - self.y),
                };
                let [dx, dy] = i.anchor.unwrap_or_default();
                let dx = aligned(fl.align[0].as_deref(), dx, w - i.width);
                let dy = aligned(fl.align[1].as_deref(), dy, h - i.height);
                let x = x + if rtl && fl.horizontal != AnchorRef::Page {
                    w - i.width - dx
                } else {
                    dx
                };
                let rect = Rect {
                    x,
                    y: y + dy,
                    w: i.width,
                    h: i.height,
                };
                let Some(visible) = rect.visible_on(self.section) else {
                    continue;
                };
                if !self.picture(visible.w * visible.h, i.data.is_some()) {
                    continue;
                }
                self.budget += 10;
                if self.over_budget() {
                    return Err("layout limit");
                }
                let frame = if i.data.is_some() || i.art.is_some() {
                    rect
                } else {
                    visible
                };
                let item = fl
                    .shape
                    .as_ref()
                    .map_or_else(|| i.item(frame), |shape| shape.item(rect));
                let top = rect.y - fl.distance[0];
                self.layers.push(Layer {
                    follows_text: fl.vertical == AnchorRef::Paragraph,
                    wrap_top: (fl.wrap != WrapMode::None).then_some(top),
                    behind: fl.behind,
                    z: fl.z,
                    item,
                    hit: (self.block.unwrap_or_default(), offset, rect, self.y),
                });
                self.in_clean_block_start = false;
                let bottom = rect.y + rect.h + fl.distance[2];
                if matches!(
                    fl.wrap,
                    WrapMode::TopAndBottom | WrapMode::Square | WrapMode::Tight
                ) && self.legacy_wrap(p, fl.vertical, dy, bottom)
                {
                    continue;
                }
                match fl.wrap {
                    WrapMode::None => (),
                    WrapMode::TopAndBottom => self.exclusions.push((top, bottom)),
                    _ => self.bands.push(Band {
                        top,
                        bottom,
                        side: Side::Left,
                        width: 0.,
                        contour: Some((rect, fl.clone(), rtl)),
                    }),
                }
                continue;
            }
            let Some(side) = i.side else { continue };
            let scale = (self.width / i.width.max(1.))
                .min((self.bottom - self.top) / i.height.max(1.))
                .clamp(0.01, 1.);
            let (w, h) = (i.width * scale, i.height * scale);
            let down = i.anchor.map_or(0., |[_, y]| y).max(0.);
            // Two at one side stand under each other.
            let over = self
                .bands
                .iter()
                .filter(|b| b.side == side && b.bottom > self.y + down)
                .map(|b| b.bottom)
                .fold(self.y + down, f32::max);
            let mut top = over;
            if top + h > self.bottom && self.y > self.top {
                let pages = self.pages.len();
                if self.in_clean_block_start {
                    self.room(top - self.y + h)?;
                }
                if self.pages.len() != pages {
                    self.clean_page()?;
                    top = self.y + down;
                }
            }
            top = top.min((self.bottom - h).max(self.top));
            if self.behind.len() - self.moved >= PAGE_FLOATS {
                self.clipped = true;
                break;
            }
            if !self.picture(w * h, i.data.is_some()) {
                continue;
            }
            self.budget += 10;
            if self.over_budget() {
                return Err("layout limit");
            }
            self.in_clean_block_start = false;
            let x = match side {
                Side::Left => self.left,
                Side::Right => self.left + self.width - w,
            };
            let rect = Rect { x, y: top, w, h };
            self.behind.push(i.item(rect));
            let others: f32 = self.taken(top, h).iter().sum();
            self.bands.push(Band {
                side,
                contour: None,
                width: w + GAP,
                top,
                bottom: top + h,
            });
            if self.width - others - w - GAP < NARROWEST && !self.channel(p, top, top + h) {
                self.bands.pop();
                self.exclusions.push((top, top + h));
            }
        }
        Ok(())
    }

    /// A paragraph with deep indents may have too little room beside a picture
    /// that others stand beside. Its text goes under that picture.
    fn clear_narrow(&mut self, p: &Paragraph) {
        let narrow: Vec<bool> = self
            .bands
            .iter()
            .map(|b| {
                self.usable(p, self.taken(b.top, b.bottom - b.top)) < NARROWEST
                    && !self.channel(p, b.top, b.bottom)
            })
            .collect();
        let mut narrow = narrow.into_iter();
        let mut under = vec![];
        self.bands.retain(|b| {
            let goes = narrow.next().unwrap_or(false);
            if goes {
                under.push((b.top, b.bottom))
            }
            !goes
        });
        self.exclusions.extend(under)
    }

    /// Leave out a strip of the page from `y` on that has no room for the text
    /// of a paragraph. The strips of a paragraph begin at `base`.
    fn pass_over(&mut self, y: f32, base: usize) {
        match self.exclusions[base..].last_mut() {
            Some((top, bottom)) if *top <= y && (*bottom - y).abs() < 0.01 => *bottom = y + STRIP,
            _ => self.exclusions.push((y, y + STRIP)),
        }
    }

    /// Place a paragraph's pictures at the sides, and break its lines again
    /// where one stands beside them. `rows` are its lines in the full column,
    /// and the lines given back, if any, take their place. The exclusions from
    /// the number given back on are strips that only this paragraph passes over.
    pub(super) fn wrapped(
        &mut self,
        p: &Paragraph,
        rows: &[OwnedRow],
        paired: &mut Vec<bool>,
    ) -> Result<(Option<Vec<OwnedRow>>, usize)> {
        if sided(p) {
            self.side_pictures(p)?;
        }
        self.bands.retain(|b| b.bottom > self.y);
        // Charge contour intersection work, including repeated line fitting.
        let edges: usize = self
            .bands
            .iter()
            .filter_map(|b| b.contour.as_ref())
            .map(|(_, fl, _)| fl.polygon.len())
            .sum();
        let looks = if self.bands.iter().any(Band::hollow) {
            9
        } else {
            1
        };
        self.budget += edges.saturating_mul(self.bands.len() * looks);
        if self.over_budget() {
            return Err("layout limit");
        }
        self.clear_narrow(p);
        let base = self.exclusions.len();
        if self.bands.is_empty() {
            return Ok((None, base));
        }
        let end = self
            .bands
            .iter()
            .map(|b| b.bottom)
            .fold(0., f32::max)
            .min(self.bottom);
        let hollow = self.bands.iter().any(Band::hollow);
        let mut heights: Vec<f32> = rows.iter().map(|r| r.h).collect();
        let mut fresh = None;
        let mut now: Vec<[f32; 2]> = vec![];
        for _ in 0..ROUNDS {
            // Lines of another height pass over other strips.
            self.exclusions.truncate(base);
            let mut next = vec![];
            paired.clear();
            let mut y = self.y;
            let last = heights.last().copied().unwrap_or(14.).max(1.);
            // A narrower column has more lines than this one.
            while next.len() < 4096 {
                self.budget += edges;
                if self.over_budget() {
                    return Err("layout limit");
                }
                let h = heights.get(next.len()).copied().unwrap_or(last);
                if y >= end {
                    break;
                }
                if let Some((_, bottom)) = self
                    .exclusions
                    .iter()
                    .find(|(a, b)| y < *b - 0.01 && y + h > *a + 0.01)
                {
                    y = *bottom;
                    continue;
                }
                if hollow && self.divided(p, y, h) {
                    self.budget += edges.saturating_mul(3);
                    let mut parts = self.segments(p, y, h);
                    // They stand side by side, so the tallest one counts.
                    let tall = heights.iter().skip(next.len()).take(parts.len());
                    let tall = tall.copied().fold(h, f32::max);
                    if tall > h {
                        parts = self.segments(p, y, tall)
                    }
                    if parts.is_empty() {
                        self.pass_over(y, base);
                        continue;
                    }
                    if p.format.bidi.or(self.section.rtl) == Some(true) {
                        parts.reverse()
                    }
                    tracing::trace!(parts = parts.len(), "text on more sides of an outline");
                    paired.extend((1..=parts.len()).map(|i| i < parts.len()));
                    next.extend(parts);
                    y += tall;
                    continue;
                }
                if let [band] = self.bands.as_slice() {
                    let tall = h.max(heights.get(next.len() + 1).copied().unwrap_or(h));
                    if let Some((l, r, WrapSide::Both)) = band.edges(self.left, self.width, y, tall)
                    {
                        if l >= NARROWEST && self.width - r >= NARROWEST {
                            let mut pair = [[0., self.width - l], [r, 0.]];
                            if p.format.bidi.or(self.section.rtl) == Some(true) {
                                pair.reverse()
                            }
                            next.extend(pair);
                            paired.extend([true, false]);
                            y += tall;
                            continue;
                        }
                    }
                }
                next.push(self.taken(y, h));
                paired.push(false);
                y += h
            }
            while next.last() == Some(&[0.; 2]) {
                next.pop();
            }
            if next == now {
                break;
            }
            self.insets = next.clone();
            let flowed = self.flow(p, self.width, self.bleed(), usize::MAX);
            self.insets.clear();
            let flowed = flowed?;
            heights = flowed.iter().map(|r| r.h).collect();
            fresh = Some(flowed);
            now = next;
        }
        Ok((fresh, base))
    }
}

#[cfg(all(test, feature = "bundled-fonts"))]
mod tests {
    use super::*;
    use crate::{layout, Picture};

    fn document(side: Side, rtl: bool, height: f32) -> Document {
        let text = if rtl { "كلمة " } else { "word " };
        let run = |text: String, picture| Run {
            text,
            format: Format::default(),
            picture,
        };
        let paragraph = |runs| {
            Block::Paragraph(Box::new(Paragraph {
                format: Format {
                    bidi: Some(rtl),
                    ..Default::default()
                },
                runs,
            }))
        };
        let picture = Picture {
            side: Some(side),
            anchor: Some([0., 0.]),
            width: 150.,
            height,
            ..Default::default()
        };
        let mut doc = crate::edit::EditSession::new_blank(rtl).document().clone();
        doc.blocks = vec![
            paragraph(vec![
                run("\u{fffc}".into(), Some(picture)),
                run(text.repeat(40), None),
            ]),
            paragraph(vec![run(text.repeat(200), None)]),
        ];
        doc
    }
    fn picture(page: &Page) -> Rect {
        let mut all = page.items.iter().filter_map(|i| match i {
            Item::Image(r, _) => Some(*r),
            _ => None,
        });
        all.next().expect("a picture")
    }

    #[test]
    fn wrapping_crosses_a_continuous_break_but_stops_at_a_page_boundary() {
        let mut doc = document(Side::Left, false, 180.);
        let Block::Paragraph(first) = &mut doc.blocks[0] else {
            unreachable!()
        };
        first.runs[1].text = "First".into();
        let image = first.runs[0].picture.as_mut().unwrap();
        image.side = None;
        image.floating = Some(Arc::new(Float {
            wrap: WrapMode::Square,
            ..Default::default()
        }));
        let Block::Paragraph(second) = &mut doc.blocks[1] else {
            unreachable!()
        };
        second.runs[0].text = "Second".into();
        doc.sections.push((1, doc.section.clone()));
        for continuous in [true, false] {
            doc.section.continuous = continuous;
            let pages = layout(&doc).unwrap();
            assert_eq!(pages.len(), if continuous { 1 } else { 2 });
            let page = pages.last().unwrap();
            let line = page
                .lines
                .iter()
                .find(|l| page.text[l.start..].starts_with("Second"))
                .unwrap();
            let rect = picture(&pages[0]);
            if continuous {
                assert!(line.bounds.x >= rect.x + rect.w - 0.1);
            } else {
                assert!(page.floating.is_empty());
                assert!(line.bounds.x < rect.x + rect.w);
            }
        }
    }

    #[test]
    fn vertical_alignment_moves_the_anchor_and_only_paragraph_relative_pictures() {
        for vertical in [AnchorRef::Paragraph, AnchorRef::Page] {
            let mut doc = document(Side::Left, false, 60.);
            doc.blocks.truncate(1);
            let Block::Paragraph(p) = &mut doc.blocks[0] else {
                unreachable!()
            };
            let image = p.runs[0].picture.as_mut().unwrap();
            image.side = None;
            image.floating = Some(Arc::new(Float {
                vertical,
                wrap: WrapMode::Square,
                ..Default::default()
            }));
            let before = layout(&doc).unwrap();
            doc.section.vertical = "center";
            let after = layout(&doc).unwrap();
            let dy = after[0].lines[0].bounds.y - before[0].lines[0].bounds.y;
            assert!(dy > 0.);
            let (_, _, hit, anchor) = after[0].floating[0];
            assert!((anchor - before[0].floating[0].3 - dy).abs() < 0.01);
            let moved = if vertical == AnchorRef::Paragraph {
                dy
            } else {
                0.
            };
            assert!((hit.y - before[0].floating[0].2.y - moved).abs() < 0.01);
            assert_eq!(picture(&after[0]).y, hit.y);
        }
    }

    #[test]

    fn word_97_can_keep_a_negative_line_anchor_on_the_preceding_page() {
        let mut doc = document(Side::Left, false, 120.);
        doc.section.height = 200.;
        doc.section.margins = [40.; 4];
        let Block::Paragraph(p) = &mut doc.blocks[0] else {
            panic!()
        };
        let image = p.runs[0].picture.as_mut().unwrap();
        image.side = None;
        image.anchor = Some([0., -5.]);
        image.floating = Some(Arc::new(Float {
            vertical: AnchorRef::Line,
            wrap: WrapMode::TopAndBottom,
            ..Default::default()
        }));
        p.runs[1].text = "Second".into();
        doc.blocks.truncate(1);
        doc.blocks.insert(
            0,
            Block::Paragraph(Box::new(Paragraph {
                runs: vec![Run {
                    text: "First".into(),
                    format: Format::default(),
                    picture: None,
                }],
                ..Default::default()
            })),
        );
        let normal = layout(&doc).unwrap();
        doc.compat.shape_layout_like_ww8 = true;
        let legacy = layout(&doc).unwrap();
        assert!(!normal[0].text.contains("Second"));
        assert!(legacy[0].text.contains("Second"));
        assert_eq!(picture(&legacy[0]).y, picture(&normal[0]).y);
    }

    #[test]
    fn contour_tracks_the_line_and_mirrors_the_allowed_side() {
        for wrap in [WrapMode::Tight, WrapMode::Through] {
            let rect = Rect {
                x: 100.,
                y: 20.,
                w: 100.,
                h: 100.,
            };
            let fl = Arc::new(Float {
                wrap,
                text: WrapSide::Left,
                distance: [0., 4., 0., 3.],
                polygon: vec![[0., 0.], [1., 1.], [0., 1.]].into(),
                ..Default::default()
            });
            let band = Band {
                side: Side::Left,
                width: 0.,
                top: 20.,
                bottom: 120.,
                contour: Some((rect, fl, true)),
            };
            assert_eq!(
                band.edges(0., 400., 20., 25.),
                Some((97., 129., WrapSide::Right))
            );
            assert_eq!(
                band.edges(0., 400., 70., 25.),
                Some((97., 179., WrapSide::Right))
            );
            assert_eq!(band.edges(0., 400., 120., 10.), None);
        }
    }

    #[test]
    fn middle_square_uses_both_sides_in_reading_order() {
        for rtl in [false, true] {
            let mut doc = document(Side::Left, rtl, 100.);
            let Block::Paragraph(p) = &mut doc.blocks[0] else {
                unreachable!()
            };
            let image = p.runs[0].picture.as_mut().unwrap();
            image.side = None;
            image.floating = Some(Arc::new(Float {
                wrap: WrapMode::Square,
                align: [Some("center".into()), None],
                ..Default::default()
            }));
            let pages = layout(&doc).unwrap();
            let lines = &pages[0].lines;
            assert_eq!(lines[0].bounds.y, lines[1].bounds.y);
            assert_eq!(lines[0].bounds.x > lines[1].bounds.x, rtl);
        }
    }

    #[test]
    fn lines_stand_beside_the_picture_and_then_under_it() {
        for (side, rtl) in [
            (Side::Left, false),
            (Side::Right, false),
            (Side::Left, true),
            (Side::Right, true),
        ] {
            let pages = layout(&document(side, rtl, 120.)).unwrap();
            let rect = picture(&pages[0]);
            let (mut beside, mut under) = (0, 0);
            for line in &pages[0].lines {
                let b = line.bounds;
                if b.y + b.h > rect.y + 0.1 && b.y < rect.y + rect.h - 0.1 {
                    beside += 1;
                    match side {
                        Side::Left => assert!(b.x >= rect.x + rect.w + GAP - 0.1, "{b:?}"),
                        Side::Right => assert!(b.x + b.w <= rect.x - GAP + 0.1, "{b:?}"),
                    }
                } else {
                    under += usize::from(b.w > rect.w + 200.)
                }
            }
            assert!(
                beside >= 4 && under >= 2,
                "{side:?} {rtl}: {beside} {under}"
            );
        }
    }

    #[test]
    fn deep_indents_put_the_text_under_the_picture() {
        for (side, rtl) in [
            (Side::Left, false),
            (Side::Right, false),
            (Side::Left, true),
        ] {
            let mut doc = document(side, rtl, 100.);
            let room = doc.section.width - doc.section.margins[1] - doc.section.margins[3];
            for block in &mut doc.blocks {
                if let Block::Paragraph(p) = block {
                    // The indent across from the picture takes the room beside it.
                    p.format.indent = if (side == Side::Right) != rtl {
                        [room - 200., 0., 0.]
                    } else {
                        [0., room - 200., 0.]
                    };
                }
            }
            let pages = layout(&doc).unwrap();
            let rect = picture(&pages[0]);
            for line in &pages[0].lines {
                let b = line.bounds;
                assert!(b.y >= rect.y + rect.h - 0.1, "{side:?} {rtl}: {b:?}");
            }
        }
    }

    #[test]
    fn a_picture_with_no_room_beside_it_has_the_text_under_it() {
        let mut doc = document(Side::Left, false, 100.);
        if let Block::Paragraph(p) = &mut doc.blocks[0] {
            p.runs[0].picture.as_mut().unwrap().width = 5000.;
        }
        let pages = layout(&doc).unwrap();
        let rect = picture(&pages[0]);
        assert!(pages[0].lines[0].bounds.y >= rect.y + rect.h - 0.1);
    }
}

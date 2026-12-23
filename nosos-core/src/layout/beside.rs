// SPDX-License-Identifier: MPL-2.0
//! Pictures at a side of the column, and the text beside them.
use super::*;
use crate::{drawing::GAP, Side};

/// Text does not go into a narrower space than this, as in Word.
const NARROWEST: f32 = 72.;
/// Line heights rarely change with the breaks, so this settles in two.
const ROUNDS: usize = 4;

/// The part of the page a picture at a side takes from the text.
#[derive(Clone, Copy, Debug)]
pub(super) struct Band {
    side: Side,
    width: f32,
    top: f32,
    bottom: f32,
}

/// Whether a picture at a side belongs to this paragraph.
pub(super) fn sided(p: &Paragraph) -> bool {
    p.runs
        .iter()
        .any(|r| r.picture.as_ref().is_some_and(|i| i.side.is_some()))
}

impl Pager<'_> {
    /// What is taken from the left and the right of a line here.
    fn taken(&self, y: f32, h: f32) -> [f32; 2] {
        let of = |side| {
            self.bands
                .iter()
                .filter(|b| b.side == side && y < b.bottom - 0.01 && y + h > b.top + 0.01)
                .map(|b| b.width)
                .fold(0., f32::max)
        };
        [of(Side::Left), of(Side::Right)]
    }

    /// Go below the pictures at the sides: a table does not stand beside one.
    pub(super) fn below_bands(&mut self) {
        let y = self.y;
        let under = self.bands.drain(..).map(|b| b.bottom);
        self.y = under.fold(y, f32::max)
    }

    /// Place the pictures at the sides that belong to a paragraph.
    fn side_pictures(&mut self, p: &Paragraph) -> Result<()> {
        for i in p.runs.iter().filter_map(|r| r.picture.as_ref()) {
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
                    self.maybe_stop_at_clean_page()?;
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
            self.behind.push(Item::Image(rect, i.data.clone()));
            let others: f32 = self.taken(top, h).iter().sum();
            if self.width - others - w - GAP < NARROWEST {
                self.exclusions.push((top, top + h));
            } else {
                self.bands.push(Band {
                    side,
                    width: w + GAP,
                    top,
                    bottom: top + h,
                });
            }
        }
        Ok(())
    }

    /// A paragraph with deep indents may have too little room beside a picture
    /// that others stand beside. Its text goes under that picture.
    fn clear_narrow(&mut self, p: &Paragraph) {
        let f = &p.format;
        let lead = f.indent[0].max(0.) + f.indent[2].max(0.);
        let end = f.indent[1].max(0.);
        let room = |[left, right]: [f32; 2]| {
            let ltr = self.width - left.max(lead) - right.max(end);
            let rtl = self.width - left.max(end) - right.max(lead);
            match f.bidi {
                Some(true) => rtl,
                Some(false) => ltr,
                None => ltr.min(rtl),
            }
        };
        let narrow: Vec<bool> = self
            .bands
            .iter()
            .map(|b| room(self.taken(b.top, b.bottom - b.top)) < NARROWEST)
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

    /// Place a paragraph's pictures at the sides, and break its lines again
    /// where one stands beside them. `rows` are its lines in the full column,
    /// and the lines given back, if any, take their place.
    pub(super) fn wrapped(
        &mut self,
        p: &Paragraph,
        rows: &[OwnedRow],
    ) -> Result<Option<Vec<OwnedRow>>> {
        if sided(p) {
            self.side_pictures(p)?;
        }
        self.clear_narrow(p);
        if self.bands.is_empty() {
            return Ok(None);
        }
        let end = self
            .bands
            .iter()
            .map(|b| b.bottom)
            .fold(0., f32::max)
            .min(self.bottom);
        let mut heights: Vec<f32> = rows.iter().map(|r| r.h).collect();
        let mut fresh = None;
        let mut now: Vec<[f32; 2]> = vec![];
        for _ in 0..ROUNDS {
            let mut next = vec![];
            let mut y = self.y;
            let last = heights.last().copied().unwrap_or(14.).max(1.);
            // A narrower column has more lines than this one.
            for h in heights.iter().copied().chain(std::iter::repeat(last)) {
                if y >= end || next.len() >= 4096 {
                    break;
                }
                next.push(self.taken(y, h));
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
        Ok(fresh)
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

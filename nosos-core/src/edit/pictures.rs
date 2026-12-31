// SPDX-License-Identifier: MPL-2.0
//! Pictures: put in, changed and taken out, each as one undo step.
use super::replace::{paragraph_at, paragraph_at_mut};
use super::*;
use crate::Picture;

/// The insertion point does not accept this picture.
pub const NO_PICTURE_HERE: &str = "a picture cannot stand here";
/// The file is none of the kinds of picture a document can hold.
pub const NOT_A_PICTURE: &str = "the picture cannot be read";
/// The picture came with markup that cannot be written anew.
pub const PICTURE_LOCKED: &str = "this picture cannot be changed";
/// All pictures of a document, with room left for the rest of the file.
pub const MAX_PICTURE_BYTES: usize = 48 * 1024 * 1024;
/// One picture. A file with a larger part does not open again.
pub const MAX_ONE_PICTURE: usize = 20 * 1024 * 1024;

/// Objects put in here are numbered from here on: above any the reader gives.
const FIRST_OBJECT: u32 = 1 << 24;
/// The character that stands for a picture in the text.
const MARK: &str = "\u{fffc}";

fn runs(doc: &Document) -> impl Iterator<Item = &Run> {
    doc.blocks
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
}

/// A number no object of the document has.
pub(super) fn next_object(doc: &Document) -> u32 {
    runs(doc)
        .map(|r| r.format.object)
        .max()
        .unwrap_or(0)
        .max(FIRST_OBJECT)
        + 1
}

impl EditSession {
    fn check_picture(&self, picture: &Picture, but: Option<&Picture>) -> Result<()> {
        if picture.art.is_some()
            && picture.data.is_none()
            && (1. ..=crate::LONGEST_SIDE).contains(&picture.width)
            && (1. ..=crate::LONGEST_SIDE).contains(&picture.height)
        {
            return Ok(());
        }
        let data = picture.data.as_ref().ok_or(NOT_A_PICTURE)?;
        if crate::drawing::kind(data).is_none() {
            return Err(NOT_A_PICTURE);
        }
        let sound = |v: f32| (1. ..=crate::LONGEST_SIDE).contains(&v);
        if !sound(picture.width) || !sound(picture.height) {
            return Err("invalid selection");
        }
        let mut seen: Vec<*const u8> = vec![data.as_ptr()];
        let mut bytes = data.len();
        let skip = but.and_then(|p| p.data.as_ref()).map(|d| d.as_ptr());
        for other in runs(&self.doc).filter_map(|r| r.picture.as_ref()?.data.as_ref()) {
            if Some(other.as_ptr()) != skip && !seen.contains(&other.as_ptr()) {
                seen.push(other.as_ptr());
                bytes += other.len()
            }
        }
        if data.len() > MAX_ONE_PICTURE || bytes > MAX_PICTURE_BYTES {
            return Err("the pictures exceed the size limit of a document");
        }
        Ok(())
    }

    /// The picture whose mark is at this place in a paragraph.
    pub fn picture_at(&self, at: ParagraphAt, offset: usize) -> Option<&Picture> {
        let mut pos = 0;
        for run in &paragraph_at(&self.doc, at)?.runs {
            if pos == offset && run.picture.is_some() {
                return run.picture.as_ref();
            }
            if pos > offset {
                break;
            }
            pos += run.text.len()
        }
        None
    }

    /// Put a picture in the text. Gives the place of its mark.
    pub fn insert_picture(&mut self, pos: DocPos, picture: Picture) -> Result<DocPos> {
        self.insert_picture_at((pos.block, None), pos.offset, picture)
    }

    /// Insert inline in a body or cell paragraph. Object IDs and byte limits
    /// are shared by all cells and the surrounding document.
    pub fn insert_picture_at(
        &mut self,
        at: ParagraphAt,
        offset: usize,
        mut picture: Picture,
    ) -> Result<DocPos> {
        self.ensure_editable()?;
        self.check_picture(&picture, None)?;
        picture.locked = false;
        if at.1.is_some() && (picture.side.is_some() || picture.anchor.is_some()) {
            return Err(NO_PICTURE_HERE);
        }
        let para = paragraph_at(&self.doc, at).ok_or(NO_PICTURE_HERE)?;
        let flat: String = para.runs.iter().map(|r| r.text.as_str()).collect();
        let offset = nosos_text::clamp_grapheme_boundary(&flat, offset).max(marker_len(para));
        let pos = DocPos::new(at.0, cells::clear_of_objects(para, offset, true));
        if locks::touches(para, pos.offset..pos.offset) {
            return Err(locks::LOCKED);
        }
        let (left, right) = split_runs_at(para, pos.offset);
        let control = |r: Option<&Run>| r.map_or(0, |r| r.format.control);
        let inside = control(left.last());
        if inside != 0 && inside == control(right.first()) {
            return Err(NO_PICTURE_HERE);
        }
        let mut format = inherited([left.last(), right.first()], (&left, &right), &para.format);
        format = links::unlinked(format, &para.format);
        format.object = next_object(&self.doc);
        format.run = 0;
        format.control = 0;
        format.field = None;
        format.field_continuation = false;
        format.highlight = None;
        let mut next = para.clone();
        next.runs = left;
        next.runs.push(Run {
            text: MARK.into(),
            format,
            picture: Some(picture),
        });
        next.runs.extend(right);
        shift_graphics(&mut next, pos.offset, MARK.len());
        if paragraph_text_bytes(&next) > MAX_PARAGRAPH_BYTES {
            return Err("paragraph text exceeds 128 KiB layout limit");
        }
        let text_bytes = self.text_bytes + MARK.len();
        if text_bytes > MAX_DOC_BYTES {
            return Err("document text exceeds size limit");
        }
        let word_count = (self.word_count + paragraph_word_count(&next))
            .saturating_sub(paragraph_word_count(para));
        self.put_paragraphs(vec![(at, next)], text_bytes, word_count);
        Ok(pos)
    }

    /// Give the picture at this place another size, place, description or
    /// image.
    pub fn change_picture(
        &mut self,
        at: ParagraphAt,
        offset: usize,
        mut picture: Picture,
    ) -> Result<()> {
        self.ensure_editable()?;
        let old = self.picture_at(at, offset).ok_or("invalid selection")?;
        if old.locked {
            return Err(PICTURE_LOCKED);
        }
        let part = offset..offset + MARK.len();
        if paragraph_at(&self.doc, at).is_some_and(|p| locks::touches(p, part)) {
            return Err(locks::LOCKED);
        }
        if old.floating.as_ref().is_some_and(|fl| fl.shape.is_some())
            && (picture.floating.is_none() || picture.data.is_some())
        {
            return Err(PICTURE_LOCKED);
        }
        if picture.anchor.is_none() {
            picture.floating = None
        }
        if *old == picture {
            return Ok(());
        }
        if old.data != picture.data {
            self.check_picture(&picture, Some(old))?;
            if !picture.compressed {
                picture.effects = Default::default();
            }
        }
        if old.effects != picture.effects || old.data != picture.data {
            picture.cropped = picture.effects.crop != [0; 4];
        }
        if at.1.is_some() && picture.side.is_some() && old.side != picture.side {
            return Err(NO_PICTURE_HERE);
        }
        picture.locked = false;
        let mut para = paragraph_at(&self.doc, at)
            .ok_or("invalid selection")?
            .clone();
        let mut pos = 0;
        for run in &mut para.runs {
            if pos == offset && run.picture.is_some() {
                run.picture = Some(picture);
                break;
            }
            pos += run.text.len()
        }
        self.put_paragraphs(vec![(at, para)], self.text_bytes, self.word_count);
        Ok(())
    }

    /// Assign consecutive stacking indices to the drawings of one layer in
    /// paint order. All affected paragraphs belong to the same undo record.
    pub fn order_pictures(&mut self, order: &[(usize, usize)]) -> Result<()> {
        self.ensure_editable()?;
        let mut changes = std::collections::BTreeMap::new();
        for (index, &(block, offset)) in order.iter().enumerate() {
            let at = (block, None);
            let old = self.picture_at(at, offset).ok_or(NO_PICTURE_HERE)?;
            if old.locked {
                return Err(PICTURE_LOCKED);
            }
            let mut picture = old.clone();
            let fl = picture.floating.as_mut().ok_or(NO_PICTURE_HERE)?;
            if fl.z == index as u32 {
                continue;
            }
            Arc::make_mut(fl).z = index as u32;
            let source = paragraph_at(&self.doc, at).ok_or(NO_PICTURE_HERE)?;
            let paragraph = changes.entry(at).or_insert_with(|| source.clone());
            let mut pos = 0;
            for run in &mut paragraph.runs {
                if pos == offset && run.picture.is_some() {
                    run.picture = Some(picture);
                    break;
                }
                pos += run.text.len()
            }
        }
        if !changes.is_empty() {
            self.put_paragraphs(
                changes.into_iter().collect(),
                self.text_bytes,
                self.word_count,
            )
        }
        Ok(())
    }

    /// Take the picture at this place out.
    pub fn remove_picture(&mut self, at: ParagraphAt, offset: usize) -> Result<()> {
        self.ensure_editable()?;
        self.picture_at(at, offset).ok_or("invalid selection")?;
        if at.1.is_none() {
            let start = DocPos::new(at.0, offset);
            let end = self.clear_of_objects(DocPos::new(at.0, offset + MARK.len()), true);
            return self.delete_range(DocRange::new(start, end)).map(|_| ());
        }
        let mut para = paragraph_at(&self.doc, at)
            .ok_or("invalid selection")?
            .clone();
        if locks::touches(&para, offset..offset + MARK.len()) {
            return Err(locks::LOCKED);
        }
        let mut pos = 0;
        let mut gone = 0;
        para.runs.retain(|run| {
            let here = pos == offset && run.picture.is_some();
            pos += run.text.len();
            if here {
                gone = run.text.len()
            }
            !here
        });
        let words = paragraph_word_count(&para) + self.word_count;
        let was = paragraph_at_mut(&mut self.doc, at).map_or(0, |p| paragraph_word_count(p));
        self.put_paragraphs(
            vec![(at, para)],
            self.text_bytes.saturating_sub(gone),
            words.saturating_sub(was),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{write::write_docx, Side};

    /// Enough of a PNG for everything but drawing it.
    fn png(mark: u8) -> Arc<[u8]> {
        [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR", &[mark; 9][..]]
            .concat()
            .into()
    }
    fn picture(mark: u8) -> Picture {
        Picture {
            data: Some(png(mark)),
            width: 100.,
            height: 50.,
            alt: "قطة \"cat\"".into(),
            ..Default::default()
        }
    }
    fn session() -> EditSession {
        let mut s = EditSession::new_blank(true);
        s.insert_text(DocPos::new(0, 0), "ab", None, false).unwrap();
        s
    }
    fn pictures(s: &EditSession) -> Vec<Picture> {
        runs(s.document())
            .filter_map(|r| r.picture.clone())
            .collect()
    }
    fn reopened(s: &EditSession) -> EditSession {
        EditSession::open(&write_docx(s.document()).unwrap()).unwrap()
    }

    #[test]
    fn checker_describes_a_picture_in_a_table_cell() {
        let mut s = session();
        let block = s.insert_table(0, 2, 2).unwrap();
        let at = (block, Some((0, 1, 0)));
        let mut pic = picture(3);
        pic.alt = " ".into();
        s.insert_picture_at(at, 0, pic).unwrap();
        let mut s = reopened(&s);
        let item = s
            .accessibility()
            .into_iter()
            .find(|f| f.problem == Problem::Description)
            .unwrap();
        assert_eq!(item.at, at);
        assert!(s.fix_accessibility(&item, "  ").is_err());
        let words = "قطة & <cat>";
        s.fix_accessibility(&item, words).unwrap();
        assert_eq!(reopened(&s).picture_at(at, 0).unwrap().alt.as_ref(), words);
    }

    #[test]
    fn a_picture_is_kept_through_saves_and_changes() {
        let mut s = session();
        let at = s.insert_picture(DocPos::new(0, 1), picture(1)).unwrap();
        assert_eq!(at, DocPos::new(0, 1));
        assert_eq!(s.paragraph_text(0).unwrap(), "a\u{fffc}b");
        assert!(s.undo() && s.paragraph_text(0).unwrap() == "ab" && s.redo());

        // Into a new file, and then into that file again.
        let mut s = reopened(&s);
        let found = pictures(&s);
        assert_eq!(found.len(), 1);
        assert!(!found[0].locked, "{found:?}");
        assert_eq!((found[0].width, found[0].height), (100., 50.));
        assert_eq!(&*found[0].alt, "قطة \"cat\"");
        assert_eq!(found[0].data, Some(png(1)));

        s.insert_picture(DocPos::new(0, 0), picture(2)).unwrap();
        let mut next = found[0].clone();
        (next.side, next.anchor) = (Some(Side::Left), Some([0., 0.]));
        next.width = 60.;
        next.data = Some(png(3));
        s.change_picture((0, None), 4, next).unwrap();
        let mut s = reopened(&s);
        assert_eq!(s.paragraph_text(0).unwrap(), "\u{fffc}a\u{fffc}b");
        let found = pictures(&s);
        assert_eq!(found[0].data, Some(png(2)));
        assert_eq!(found[1].data, Some(png(3)));
        assert_eq!(found[1].side, Some(Side::Left));
        assert_eq!((found[1].width, found[1].height), (60., 50.));

        // Back into the line, and out.
        let mut next = found[1].clone();
        (next.side, next.anchor) = (None, None);
        s.change_picture((0, None), 4, next).unwrap();
        s.remove_picture((0, None), 0).unwrap();
        let s = reopened(&s);
        assert_eq!(s.paragraph_text(0).unwrap(), "a\u{fffc}b");
        assert_eq!(pictures(&s)[0].side, None);
    }

    #[test]
    fn floating_positions_and_layers_survive_edits_and_both_formats() {
        use crate::{AnchorRef, Float, WrapMode, WrapSide};
        let mut s = session();
        let mut first = picture(1);
        first.anchor = Some([90., 120.]);
        first.floating = Some(Arc::new(Float {
            horizontal: AnchorRef::Page,
            vertical: AnchorRef::Page,
            wrap: WrapMode::Square,
            distance: [1., 2., 3., 4.],
            text: WrapSide::Largest,
            z: 7,
            ..Default::default()
        }));
        s.insert_picture(DocPos::new(0, 1), first).unwrap();
        let mut s = reopened(&s);
        let mut next = pictures(&s).remove(0);
        assert_eq!(next.floating.as_ref().unwrap().distance, [1., 2., 3., 4.]);
        next.anchor = Some([105., 130.]);
        let fl = Arc::make_mut(next.floating.as_mut().unwrap());
        fl.z = 12;
        fl.wrap = WrapMode::TopAndBottom;
        s.change_picture((0, None), 1, next).unwrap();
        for bytes in [
            write_docx(s.document()).unwrap(),
            crate::write::write_odt(s.document()).unwrap(),
        ] {
            let opened = EditSession::open(&bytes).unwrap();
            let found = pictures(&opened).remove(0);
            let fl = found.floating.unwrap();
            assert_eq!(found.anchor, Some([105., 130.]));
            assert_eq!(
                (fl.wrap, fl.z, fl.vertical),
                (WrapMode::TopAndBottom, 12, AnchorRef::Page)
            );
        }
    }

    #[test]
    fn layer_changes_form_one_history_entry() {
        let mut s = session();
        for i in 1..=2 {
            let mut p = picture(i);
            p.anchor = Some([10., 20.]);
            p.floating = Some(Arc::new(crate::Float::default()));
            s.insert_picture(DocPos::new(0, 1), p).unwrap();
        }
        s.order_pictures(&[(0, 4), (0, 1)]).unwrap();
        let order = |s: &EditSession| {
            pictures(s)
                .iter()
                .map(|p| p.floating.as_ref().unwrap().z)
                .collect::<Vec<_>>()
        };
        assert_eq!(order(&s), [1, 0]);
        assert!(s.undo());
        assert_eq!(order(&s), [0, 0]);
        assert!(s.redo());
        assert_eq!(order(&s), [1, 0]);
    }

    #[test]
    fn what_cannot_be_kept_is_refused() {
        let mut s = session();
        let mut bad = picture(1);
        bad.data = Some(b"%PDF-1.7"[..].into());
        assert_eq!(s.insert_picture(DocPos::new(0, 1), bad), Err(NOT_A_PICTURE));
        let mut big = png(1).to_vec();
        big.resize(MAX_ONE_PICTURE + 1, 0);
        let big = Picture {
            data: Some(big.into()),
            ..picture(1)
        };
        assert!(s.insert_picture(DocPos::new(0, 1), big).is_err());
        assert!(pictures(&s).is_empty());
    }

    #[test]
    fn a_picture_can_fill_the_largest_page() {
        let mut s = session();
        let large = Picture {
            width: 1500.,
            height: 1100.,
            ..picture(1)
        };
        s.insert_picture(DocPos::new(0, 1), large).unwrap();
        let mut s = reopened(&s);
        let found = pictures(&s).remove(0);
        assert_eq!((found.width, found.height), (1500., 1100.));
        assert!(!found.locked);
        let next = Picture {
            data: Some(png(2)),
            ..found
        };
        s.change_picture((0, None), 1, next).unwrap();
    }

    #[test]
    fn a_deleted_picture_does_not_come_back_in_a_new_one() {
        let mut s = session();
        s.insert_picture(DocPos::new(0, 1), picture(1)).unwrap();
        let mut s = reopened(&s);
        s.remove_picture((0, None), 1).unwrap();
        s.insert_picture(DocPos::new(0, 1), picture(2)).unwrap();
        let s = reopened(&s);
        assert_eq!(pictures(&s)[0].data, Some(png(2)));
    }
}

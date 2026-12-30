// SPDX-License-Identifier: MPL-2.0
//! Cached contents and footnotes share the editor's package undo step.
use super::replace::paragraph_at;
use super::*;
use std::collections::{HashMap, HashSet};

pub(crate) const TOC: &str = r#"TOC \o "1-3" \h \z \u"#;
pub(crate) const BEGIN: &str = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" \h \z \u </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
pub(crate) const END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;

fn run(text: String, format: Format) -> Run {
    Run {
        text,
        format,
        picture: None,
    }
}

impl EditSession {
    fn direction(&self, block: usize) -> bool {
        paragraph_at(&self.doc, (block, None)).is_some_and(|p| {
            p.format
                .bidi
                .unwrap_or(p.format.rtl || self.section_rtl_at(block))
        })
    }

    /// Insert before the selected paragraph, or refresh the existing index.
    pub fn table_of_contents(&mut self, block: usize, insert: bool) -> Result<DocPos> {
        self.ensure_editable()?;
        let mut doc = self.doc.clone();
        let at = if let Some(i) = doc
            .blocks
            .iter()
            .position(|b| matches!(b,Block::Paragraph(p) if p.format.contents))
        {
            i
        } else {
            if !insert || block >= doc.blocks.len() {
                return Err("invalid selection");
            }
            if doc.blocks.len() + 2 > MAX_BLOCKS {
                return Err("document block limit exceeded");
            }
            let rtl = self.direction(block);
            let mut title = Paragraph::default();
            title.format.bidi = Some(rtl);
            title.format.rtl = rtl;
            title.format.keep = true;
            title.runs.push(run(
                if rtl {
                    "المحتويات"
                } else {
                    "Contents"
                }
                .into(),
                Format {
                    bold: true,
                    size: Some(16.),
                    rtl,
                    ..Default::default()
                },
            ));
            let mut index = Paragraph::default();
            index.format.bidi = Some(rtl);
            index.format.rtl = rtl;
            index.format.contents = true;
            doc.blocks.splice(
                block..block,
                [
                    Block::Paragraph(Box::new(title)),
                    Block::Paragraph(Box::new(index)),
                ],
            );
            rebase_sections_insert(&mut doc.sections, block, 2);
            block + 1
        };
        let section = doc
            .sections
            .iter()
            .find(|(end, _)| at < *end)
            .map_or(&doc.section, |(_, s)| s);
        let columns = section.columns.unwrap_or(1).max(1) as f32;
        let width = (crate::layout::validate_section(section)?
            - (columns - 1.) * section.column_gap.unwrap_or(36.))
            / columns;
        // Resolve live boundaries first. A paragraph can move or split after import,
        // and its original source ID no longer identifies the destination.
        let positions = doc.bookmark_positions();
        let mut used: HashSet<_> = positions
            .keys()
            .cloned()
            .chain(doc.bookmarks.iter().map(|(name, _)| name.to_lowercase()))
            .collect();
        let mut headings = vec![];
        let mut existing = HashMap::new();
        for (at, p) in links::paragraphs(&doc) {
            for name in p.format.bookmarks.iter().flat_map(|v| v.iter()).chain(
                p.format
                    .anchors
                    .iter()
                    .flat_map(|v| v.iter().map(|m| &m.name)),
            ) {
                if name.starts_with("_NososToc")
                    && positions
                        .get(&name.to_lowercase())
                        .is_some_and(|(place, _)| *place == at)
                {
                    existing.entry(at).or_insert_with(|| name.clone());
                }
            }
        }
        let mut serial = 0;
        let mut size = 0;
        for (i, b) in doc.blocks.iter_mut().enumerate() {
            let Block::Paragraph(p) = b else { continue };
            if !(1..=3).contains(&p.format.heading) || p.format.contents {
                continue;
            }
            let text: String = p
                .runs
                .iter()
                .filter(|r| r.format.change != Some(crate::Change::Deletion) && r.picture.is_none())
                .map(|r| r.text.as_str())
                .collect();
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if text.is_empty() {
                continue;
            }
            size += text.len() + 32;
            if size > MAX_PARAGRAPH_BYTES {
                return Err("paragraph text exceeds 128 KiB layout limit");
            }
            let mut marks = p.format.bookmarks.as_deref().unwrap_or_default().to_vec();
            let target = existing.remove(&(i, None)).unwrap_or_else(|| loop {
                serial += 1;
                let name = format!("_NososToc{serial}");
                if used.insert(name.to_lowercase()) {
                    let name: Arc<str> = name.into();
                    marks.push(name.clone());
                    p.format.bookmarks = Some(marks.into());
                    break name;
                }
            });
            headings.push((i, target, text, p.format.heading));
        }
        // Include the index itself in pagination. Reflow when a changed page number
        // wraps an entry and moves a heading onto another page.
        let mut pages = vec![1; headings.len()];
        for _ in 0..8 {
            let Block::Paragraph(p) = &mut doc.blocks[at] else {
                return Err("invalid selection");
            };
            let rtl = p.format.bidi.unwrap_or(p.format.rtl);
            p.format.tab_stops = Some(
                vec![nosos_text::TabStop {
                    position: width,
                    alignment: if rtl {
                        nosos_text::TabAlignment::Left
                    } else {
                        nosos_text::TabAlignment::Right
                    },
                    leader: Some(nosos_text::TabLeader::Dot),
                }]
                .into(),
            );
            p.runs.clear();
            for (j, (_, name, text, level)) in headings.iter().enumerate() {
                let indent = " ".repeat(usize::from(*level - 1));
                let prefix = if j == 0 { "" } else { "\n" };
                let number = digits(&pages[j].to_string(), rtl);
                p.runs.push(run(
                    format!("{prefix}{indent}{text}\t{number}"),
                    Format {
                        rtl,
                        link: Some(format!("#{name}").into()),
                        ..Default::default()
                    },
                ));
            }
            if headings.is_empty() {
                p.runs.push(run("—".into(), Format::default()));
            }
            if document_text_bytes(&doc) > MAX_DOC_BYTES {
                return Err("document text exceeds size limit");
            }
            let mut layout = crate::DocumentLayout::new(&doc, true)?;
            layout.ensure_all(&doc)?;
            let mut next = vec![0; doc.blocks.len()];
            for l in layout.all_lines() {
                if l.block < next.len() && next[l.block] == 0 {
                    next[l.block] = l.page + 1;
                }
            }
            let fresh: Vec<_> = headings.iter().map(|(i, ..)| next[*i].max(1)).collect();
            if fresh == pages {
                self.commit_package(Self::from_document(doc))?;
                return Ok(DocPos::new(at, 0));
            }
            pages = fresh;
        }
        Err("layout limit")
    }

    pub(super) fn refresh_note_numbers(&mut self) {
        if renumber(&mut self.doc) {
            self.text_bytes = document_text_bytes(&self.doc);
            self.word_count = document_word_count(&self.doc);
            self.last_change = None;
        }
    }

    /// Return the note at either edge of the caret.
    pub fn footnote_at(&self, pos: DocPos) -> Option<(Arc<str>, String)> {
        let p = paragraph_at(&self.doc, (pos.block, None))?;
        let mut offset = 0;
        for r in &p.runs {
            let start = offset;
            offset += r.text.len();
            if (start..=offset).contains(&pos.offset) && r.format.numbered_note {
                let id = r.format.note.clone()?;
                let note = self
                    .doc
                    .footnotes
                    .iter()
                    .find(|p| p.format.note.as_ref() == Some(&id))?;
                return Some((
                    id,
                    note.runs.iter().skip(1).map(|r| r.text.as_str()).collect(),
                ));
            }
        }
        None
    }

    pub fn footnote(&mut self, pos: DocPos, text: &str, edit: bool) -> Result<DocPos> {
        self.ensure_editable()?;
        if text.trim().is_empty() || text.len() > 65536 || text.contains(['\n', '\r']) {
            return Err("invalid selection");
        }
        let pos = self.clear_of_objects(self.clamp_pos(pos)?, true);
        let rtl = self.direction(pos.block);
        let mut doc = self.doc.clone();
        let id: Arc<str> = if edit {
            self.footnote_at(pos).ok_or("invalid selection")?.0
        } else {
            let id = doc
                .footnotes
                .iter()
                .filter_map(|p| p.format.note.as_deref()?.parse::<i32>().ok())
                .chain(links::paragraphs(&doc).flat_map(|(_, p)| {
                    p.runs
                        .iter()
                        .filter_map(|r| r.format.note.as_deref()?.parse::<i32>().ok())
                }))
                .max()
                .unwrap_or(0)
                .max(0)
                .checked_add(1)
                .ok_or("invalid selection")?;
            let id: Arc<str> = id.to_string().into();
            let object = pictures::next_object(&doc);
            let Block::Paragraph(p) = &mut doc.blocks[pos.block] else {
                return Err("invalid selection");
            };
            let (mut left, right) = split_runs_at(p, pos.offset);
            left.push(run(
                "1".into(),
                Format {
                    note: Some(id.clone()),
                    numbered_note: true,
                    object,
                    rtl,
                    script: Script::Above,
                    ..Default::default()
                },
            ));
            left.extend(right);
            p.runs = left;
            shift_graphics(p, pos.offset, 1);
            id
        };
        let mut note = Paragraph::default();
        note.format.note = Some(id.clone());
        note.format.numbered_note = true;
        note.format.bidi = Some(rtl);
        note.format.rtl = rtl;
        note.runs.push(run(
            String::new(),
            Format {
                script: Script::Above,
                rtl,
                ..Default::default()
            },
        ));
        note.runs.push(run(
            text.into(),
            Format {
                rtl,
                size: Some(10.),
                ..Default::default()
            },
        ));
        if let Some(old) = doc
            .footnotes
            .iter_mut()
            .find(|n| n.format.note.as_ref() == Some(&id))
        {
            *old = note;
        } else {
            doc.footnotes.push(note);
        }
        renumber(&mut doc);
        if doc
            .sections
            .iter()
            .map(|(_, s)| s)
            .chain([&doc.section])
            .any(|s| s.notes[0].restart == "eachPage")
        {
            crate::scholar::renumber(&mut doc, &mut crate::parse::Trace::default());
        }
        if document_text_bytes(&doc) > MAX_DOC_BYTES
            || doc
                .footnotes
                .iter()
                .map(paragraph_text_bytes)
                .sum::<usize>()
                > MAX_DOC_BYTES
        {
            return Err("document text exceeds size limit");
        }
        if paragraph_at(&doc, (pos.block, None))
            .is_some_and(|p| paragraph_text_bytes(p) > MAX_PARAGRAPH_BYTES)
        {
            return Err("paragraph text exceeds 128 KiB layout limit");
        }
        self.commit_package(Self::from_document(doc))?;
        Ok(pos)
    }
}

/// The label both kinds of footnote command show for a note.
pub(crate) fn note_label(opt: &crate::scholar::NoteOptions, n: usize, arabic: bool) -> String {
    if arabic && opt.format == "decimal" {
        digits(&n.to_string(), true)
    } else {
        opt.label(n)
    }
}

/// The authored notes whose decimal labels use Arabic digits.
pub(crate) fn arabic_notes(doc: &Document) -> HashSet<Arc<str>> {
    doc.footnotes
        .iter()
        .map(|p| &p.format)
        .filter(|f| f.numbered_note && f.bidi.unwrap_or(f.rtl))
        .filter_map(|f| f.note.clone())
        .collect()
}

/// Move the bookmarks after labels that changed length. Each change has the
/// old end of a run and the bytes added up to there.
pub(crate) fn shift_anchors(p: &mut Paragraph, changes: &[(usize, isize)]) {
    if changes.is_empty() {
        return;
    }
    if let Some(marks) = &mut p.format.anchors {
        for m in Arc::make_mut(marks) {
            let n = changes.partition_point(|(end, _)| *end <= m.offset);
            if n > 0 {
                m.offset = m.offset.saturating_add_signed(changes[n - 1].1);
            }
        }
    }
}

// Keep unreferenced bodies for undo. Layout and export use live IDs only.
// Notes of other programs count and are labelled too, by the same options.
// Restarting on each page needs the layout: `scholar::renumber` does that.
pub(crate) fn renumber(doc: &mut Document) -> bool {
    if !doc.footnotes.iter().any(|p| p.format.numbered_note) {
        return false;
    }
    let arabic = arabic_notes(doc);
    let mut labels: HashMap<_, _> = doc
        .footnotes
        .iter()
        .filter_map(|p| {
            Some((
                p.format.note.clone()?,
                (p.format.numbered_note, String::new()),
            ))
        })
        .collect();
    let mut number = 0;
    let mut previous = None;
    let mut changed = false;
    let mut visit = |section: usize, opt: &crate::scholar::NoteOptions, p: &mut Paragraph| {
        let mut old_end = 0;
        let mut shift = 0isize;
        let mut changes = Vec::new();
        for r in &mut p.runs {
            old_end += r.text.len();
            let Some(id) = &r.format.note else { continue };
            if id.starts_with("end:") || r.format.change == Some(crate::Change::Deletion) {
                continue;
            }
            let group = if opt.restart == "eachSect" {
                section
            } else {
                0
            };
            if previous.is_none() || opt.restart != "continuous" && previous != Some(group) {
                number = opt.start;
            }
            previous = Some(group);
            let shown = number;
            number += 1;
            if let Some((authored, label)) = labels.get_mut(id) {
                *label = if opt.restart == "eachPage" {
                    r.text.clone()
                } else {
                    note_label(opt, shown, arabic.contains(id))
                };
                changed |= r.text != *label;
                if label.len() != r.text.len() && p.format.anchors.is_some() {
                    shift += label.len() as isize - r.text.len() as isize;
                    changes.push((old_end, shift));
                }
                r.text.clone_from(label);
                if *authored {
                    r.format.numbered_note = true;
                    r.format.script = Script::Above;
                }
            }
        }
        shift_anchors(p, &changes);
    };
    for (i, b) in doc.blocks.iter_mut().enumerate() {
        let section = doc.sections.partition_point(|(end, _)| *end <= i);
        let options = doc.sections.get(section).map_or(&doc.section, |(_, s)| s);
        let opt = &options.notes[0];
        match b {
            Block::Paragraph(p) => visit(section, opt, p),
            Block::Table(rows) => {
                for p in rows.iter_mut().flatten().flat_map(|c| &mut c.paragraphs) {
                    visit(section, opt, p)
                }
            }
            _ => (),
        }
    }
    let mut seen = HashSet::new();
    let numbered = doc.directed_runs;
    for p in &mut doc.footnotes {
        let first_part = p
            .format
            .note
            .as_ref()
            .is_some_and(|id| seen.insert(id.clone()));
        if let Some((authored, label)) = p.format.note.as_ref().and_then(|id| labels.get(id)) {
            // Notes of OpenDocument text have no run for their number: the
            // first one is what they say.
            if !authored && (label.is_empty() || !first_part || !numbered) {
                continue;
            }
            if let Some(first) = p.runs.first_mut() {
                let text = if label.is_empty() {
                    String::new()
                } else {
                    format!("{label} ")
                };
                changed |= first.text != text;
                first.text = text;
                if *authored {
                    first.format.script = Script::Above;
                }
            }
        }
    }
    changed
}

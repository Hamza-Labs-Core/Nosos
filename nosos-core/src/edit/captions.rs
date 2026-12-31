// SPDX-License-Identifier: MPL-2.0
//! Caption counters are independent per label. Resolve links after counting,
//! so forward references see exactly the same numbers as backward ones.
use super::*;
use crate::Reference;
use std::collections::HashMap;

/// One-based position among the note markers in this paragraph. A suffix
/// after the underscore disambiguates identical positions in other paragraphs.
pub(crate) fn note_index(name: &str) -> Option<usize> {
    name.strip_prefix("_NososNote")?
        .split('_')
        .next()?
        .parse::<usize>()
        .ok()
        .filter(|i| *i > 0)
}

pub(super) fn caption_title(p: &Paragraph) -> Option<String> {
    let r = p
        .runs
        .iter()
        .find(|r| matches!(r.format.reference, Some(Reference::Sequence(_))))?;
    let Reference::Sequence(label) = r.format.reference.as_ref()? else {
        return None;
    };
    Some(format!("{label} {}", r.text))
}

fn visible(p: &Paragraph) -> String {
    p.runs
        .iter()
        .filter(|r| r.format.change != Some(crate::Change::Deletion) && !r.format.generated_marker)
        .map(|r| r.text.as_str())
        .collect()
}

impl EditSession {
    /// Insert a numbered caption beside a body block, including a whole table.
    pub fn caption(&mut self, block: usize, above: bool, label: &str) -> Result<DocPos> {
        self.insert_reference(block, above, label, false)
    }

    /// Insert a Word TOC filtered by sequence label.
    pub fn figure_list(&mut self, block: usize, label: &str) -> Result<DocPos> {
        self.insert_reference(block, false, label, true)
    }

    fn insert_reference(
        &mut self,
        block: usize,
        above: bool,
        label: &str,
        list: bool,
    ) -> Result<DocPos> {
        self.ensure_editable()?;
        if block >= self.block_count()
            || !Reference::valid(label)
            || !label.starts_with(char::is_alphabetic)
        {
            return Err("invalid selection");
        }
        if self.block_count() >= MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        self.unlocked_between(block + usize::from(!above))?;
        let rtl =
            self.section_rtl_at(block) || label.chars().any(|c| matches!(c, '\u{600}'..='\u{6ff}'));
        let mut p = Paragraph::default();
        p.format.bidi = Some(rtl);
        p.format.rtl = rtl;
        if !list {
            p.format.bookmarks = Some(vec![self.fresh_name("NososCaption")].into());
            p.runs.push(Run {
                text: format!("{label} "),
                format: Format {
                    rtl,
                    ..Default::default()
                },
                picture: None,
            });
        }
        let reference = if list {
            Reference::Figures(label.into())
        } else {
            Reference::Sequence(label.into())
        };
        p.runs.push(Run {
            text: "1".into(),
            picture: None,
            format: Format {
                field_code: Some(reference.instruction().into()),
                reference: Some(reference),
                object: pictures::next_object(&self.doc),
                rtl,
                ..Default::default()
            },
        });
        let at = block + usize::from(!above);
        let old_sections = (!self.doc.sections.is_empty()).then(|| self.doc.sections.clone());
        let undo = UndoPayload::Blocks {
            start: at,
            old_blocks: vec![],
            new_len: 1,
            old_sections,
            old_text_bytes: self.text_bytes,
            old_word_count: self.word_count,
            markers: vec![],
        };
        let bytes = paragraph_text_bytes(&p);
        let words = paragraph_word_count(&p);
        self.doc_mut()
            .blocks
            .insert(at, Block::Paragraph(Box::new(p)));
        self.text_bytes += bytes;
        self.word_count += words;
        let changes = match self.reference_changes() {
            Ok(changes) => changes,
            Err(e) => {
                self.doc_mut().blocks.remove(at);
                self.text_bytes -= bytes;
                self.word_count -= words;
                return Err(e);
            }
        };
        rebase_sections_insert(&mut self.doc_mut().sections, at, 1);
        self.break_typing_coalesce();
        self.record_change(undo, true);
        let (fresh, bytes, words) = changes;
        if !fresh.is_empty() {
            self.put_paragraphs(fresh, bytes, words);
            self.join_steps();
        }
        Ok(DocPos::new(
            at,
            self.paragraph_text(at).unwrap_or_default().len(),
        ))
    }

    /// Refresh the cached field results together as one undo step.
    pub fn update_references(&mut self) -> Result<()> {
        self.ensure_editable()?;
        let (fresh, bytes, words) = self.reference_changes()?;
        if !fresh.is_empty() {
            self.put_paragraphs(fresh, bytes, words)
        }
        Ok(())
    }

    fn reference_changes(&self) -> Result<Changes> {
        let mut counters = HashMap::<String, usize>::new();
        let mut lists = HashMap::<String, String>::new();
        let mut targets = HashMap::new();
        let referenced: std::collections::HashSet<_> = links::paragraphs(&self.doc)
            .flat_map(|(_, p)| p.runs.iter())
            .filter_map(|r| match &r.format.reference {
                Some(Reference::Target(name)) => Some(name.to_lowercase()),
                _ => None,
            })
            .collect();
        let mut notes = HashMap::new();
        let mut marks = HashMap::new();
        for (name, source) in &self.doc.bookmarks {
            if self.doc.inline_names.contains(&name.to_lowercase()) {
                continue;
            }
            marks.entry(*source).or_insert_with(Vec::new).push(name);
        }
        let mut numbered = HashMap::new();
        for (at, p) in links::paragraphs(&self.doc) {
            let mut copy = None;
            for (i, r) in p.runs.iter().enumerate() {
                let Some(Reference::Sequence(label)) = &r.format.reference else {
                    continue;
                };
                if r.format.change == Some(crate::Change::Deletion) {
                    continue;
                }
                let key = label.to_lowercase();
                let n = counters.entry(key).or_default();
                *n += 1;
                let arabic = label.chars().any(|c| matches!(c, '\u{600}'..='\u{6ff}'))
                    || r.text.chars().any(|c| matches!(c, '٠'..='٩'));
                copy.get_or_insert_with(|| p.clone()).runs[i].text = digits(&n.to_string(), arabic);
            }
            let current = copy.as_ref().unwrap_or(p);
            let title = caption_title(current);
            if let Some(label) = current.runs.iter().find_map(|r| match &r.format.reference {
                Some(Reference::Sequence(s)) => Some(s),
                _ => None,
            }) {
                let entries = lists.entry(label.to_lowercase()).or_default();
                if !entries.is_empty() {
                    entries.push_str(" • ")
                }
                entries.push_str(&visible(current));
            }
            let names = p
                .format
                .bookmarks
                .iter()
                .flat_map(|v| v.iter())
                .chain(
                    p.format
                        .anchors
                        .iter()
                        .flat_map(|v| v.iter())
                        .filter(|m| m.start != Some(false))
                        .map(|m| &m.name),
                )
                .chain(marks.get(&p.format.source).into_iter().flatten().copied());
            let mut value = None;
            let markers: Vec<_> = current
                .runs
                .iter()
                .filter(|r| r.format.note.is_some())
                .collect();
            for name in names {
                if let Some(note) = markers.get(note_index(name).unwrap_or(1) - 1) {
                    notes
                        .entry(name.to_lowercase())
                        .or_insert(note.text.clone());
                }
                let key = name.to_lowercase();
                if !referenced.contains(&key) {
                    continue;
                }
                // Word bookmarks may cover only part of a paragraph. Use the
                // same run boundaries as the selected-field command.
                let bounds = self.doc.bookmark_runs.get(&key).filter(|_| title.is_none());
                let text = if let Some(&(start, end)) = bounds {
                    let mut text = String::new();
                    for r in current
                        .runs
                        .iter()
                        .filter(|r| r.format.run > start && r.format.run <= end)
                    {
                        if text.len() + r.text.len() > 4096 {
                            text.clear();
                            break;
                        }
                        text.push_str(&r.text);
                    }
                    Arc::<str>::from(text)
                } else {
                    value
                        .get_or_insert_with(|| {
                            Arc::<str>::from(title.clone().unwrap_or_else(|| visible(current)))
                        })
                        .clone()
                };
                targets.entry(key).or_insert((at, text));
            }
            if let Some(copy) = copy {
                numbered.insert(at, copy);
            }
        }
        let (mut fresh, mut bytes, mut words) = (vec![], self.text_bytes, self.word_count);
        for (at, p) in links::paragraphs(&self.doc) {
            let mut copy = numbered.remove(&at);
            let mut projected = paragraph_text_bytes(p);
            for (i, r) in p.runs.iter().enumerate() {
                let result: &str = match &r.format.reference {
                    Some(Reference::Note(name)) => match notes.get(&name.to_lowercase()) {
                        Some(t) => t,
                        None => continue,
                    },
                    Some(Reference::Target(name)) => match targets.get(&name.to_lowercase()) {
                        Some((dest, t)) if *dest != at && !t.is_empty() => t,
                        _ => continue,
                    },
                    Some(Reference::Figures(label)) => {
                        lists.get(&label.to_lowercase()).map_or("—", String::as_str)
                    }
                    _ => continue,
                };
                if result != r.text {
                    projected = projected
                        .saturating_sub(r.text.len())
                        .saturating_add(result.len());
                    if projected > MAX_PARAGRAPH_BYTES
                        || bytes.saturating_add(result.len()) > MAX_DOC_BYTES + r.text.len()
                    {
                        return Err("document text exceeds size limit");
                    }
                    let run = &mut copy.get_or_insert_with(|| p.clone()).runs[i];
                    run.text = result.to_owned();
                    if run.format.object == 0 {
                        run.format.stands_in = true;
                    }
                }
            }
            if let Some(q) = copy {
                if q.runs.iter().zip(&p.runs).all(|(a, b)| a.text == b.text) {
                    continue;
                }
                let size = paragraph_text_bytes(&q);
                if size > MAX_PARAGRAPH_BYTES {
                    return Err("paragraph text exceeds 128 KiB layout limit");
                }
                bytes = bytes.saturating_sub(paragraph_text_bytes(p)) + size;
                words = words.saturating_sub(paragraph_word_count(p)) + paragraph_word_count(&q);
                fresh.push((at, q));
            }
        }
        if bytes > MAX_DOC_BYTES {
            return Err("document text exceeds size limit");
        }
        Ok((fresh, bytes, words))
    }
}
type Changes = (Vec<(ParagraphAt, Paragraph)>, usize, usize);

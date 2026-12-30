// SPDX-License-Identifier: MPL-2.0
//! Read-only projections. Only the source document is used for editing or saving.
use crate::{Block, Color, Document, Paragraph};
use std::{collections::HashMap, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Insertion,
    Deletion,
    From,
    To,
    Formatting,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub(crate) source: usize,
    pub kind: Kind,
    pub author: Arc<str>,
    pub date: Arc<str>,
}
/// What a piece of text has to do with comments, and what stands before it that
/// has no text of its own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Commented {
    /// The comments whose range the text is in, in the order they start. Pieces
    /// of text in the same comments share it.
    pub ids: Arc<[Arc<str>]>,
    /// The comment this is the mark of, or the words of.
    pub reference: Option<Arc<str>>,
    /// The end of a paragraph that was deleted right before this text.
    pub joined: Option<Arc<DeletedBreak>>,
    /// The place in the source of the undrawn object that this picture is shown
    /// for, or zero. It says nothing of comments.
    pub preview: usize,
    /// The undrawn object this stands for, while a file is written.
    pub object: Option<Arc<crate::write::PreservedObject>>,
}
/// The deleted end of a paragraph, whose text goes on in the same paragraph
/// until the change is rejected.
#[derive(Clone, Debug)]
pub struct DeletedBreak {
    pub info: Arc<Info>,
    /// The look of the paragraph that was joined to the one before it.
    pub next: Arc<crate::Format>,
}
impl PartialEq for DeletedBreak {
    fn eq(&self, other: &Self) -> bool {
        self.info == other.info
            && (Arc::ptr_eq(&self.next, &other.next)
                || (self.next.style_id == other.next.style_id
                    && crate::edit::formats_match(&self.next, &other.next)))
    }
}
/// What a comment says beside its words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommentInfo {
    pub author: Arc<str>,
    pub date: Arc<str>,
    pub initials: Arc<str>,
    /// The comment this one answers.
    pub parent: Option<Arc<str>>,
    pub resolved: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    All,
    Simple,
    Final,
    Original,
}
pub struct Entry {
    pub info: Arc<Info>,
    pub color: Color,
    pub sample: String,
}
pub struct Review {
    pub entries: Vec<Entry>,
    pub document: Document,
}

impl Review {
    pub fn new(doc: &Document, view: View) -> Self {
        let mut document = doc.clone();
        let mut entries: Vec<Entry> = Vec::new();
        let mut indices = HashMap::new();
        let mut authors = HashMap::new();
        let mut paragraph = |part: usize, p: &mut Paragraph| {
            let para = p.format.format_revision.clone();
            if p.runs.is_empty() {
                if let Some(info) = &para {
                    indices.entry((part, info.source)).or_insert_with(|| {
                        let n = authors.len();
                        let color = *authors
                            .entry(info.author.clone())
                            .or_insert_with(|| author_color(n));
                        entries.push(Entry {
                            info: info.clone(),
                            color,
                            sample: "¶".into(),
                        });
                        entries.len() - 1
                    });
                }
            }
            if view == View::Original {
                if let Some(old) = &p.format.original_style {
                    p.format = (**old).clone();
                }
            }
            p.runs.retain_mut(|run| {
                let f = &mut run.format;
                // A private layout uses link rectangles as hit targets. No URL from
                // the document participates in review navigation.
                f.link = None;
                let mut target = None;
                let mut links = String::new();
                for info in [
                    f.revision_info.as_ref(),
                    para.as_ref(),
                    f.format_revision
                        .as_ref()
                        .filter(|v| Some(*v) != para.as_ref()),
                ]
                .into_iter()
                .flatten()
                {
                    let index = *indices.entry((part, info.source)).or_insert_with(|| {
                        let n = authors.len();
                        let color = *authors
                            .entry(info.author.clone())
                            .or_insert_with(|| author_color(n));
                        entries.push(Entry {
                            info: info.clone(),
                            color,
                            sample: String::new(),
                        });
                        entries.len() - 1
                    });
                    let e = &mut entries[index];
                    if e.sample.len() < 96 {
                        e.sample.extend(run.text.chars().take(96 - e.sample.len()));
                    }
                    target.get_or_insert(index);
                    use std::fmt::Write;
                    let _ = write!(links, ":{index}");
                }
                let Some(index) = target else { return true };
                let deleted = matches!(
                    f.revision_info.as_deref().map(|v| v.kind),
                    Some(Kind::Deletion | Kind::From)
                );
                let added = matches!(
                    f.revision_info.as_deref().map(|v| v.kind),
                    Some(Kind::Insertion | Kind::To)
                );
                if (view == View::Original && added)
                    || (matches!(view, View::Simple | View::Final) && deleted)
                {
                    return false;
                }
                // Keep revision decorations off the editable and serialized runs.
                if view == View::All {
                    f.color = Some(entries[index].color);
                    f.strike |= deleted;
                    f.underline |= !deleted;
                } else if view == View::Original && f.format_revision != para {
                    if let Some(old) = &f.original_style {
                        *f = (**old).clone();
                    }
                }
                if view == View::Simple {
                    f.highlight = Some(entries[index].color.map(|c| 204 + c / 5));
                }
                f.link = Some(format!("review{links}").into());
                true
            });
        };
        // Source offsets are local to a package part. Identical offsets in
        // two notes or running stories do not identify the same revision.
        let mut blocks = |part, blocks: &mut [Block]| {
            for block in blocks {
                match block {
                    Block::Paragraph(p) => paragraph(part, p),
                    Block::Table(rows) => {
                        for p in rows.iter_mut().flatten().flat_map(|c| &mut c.paragraphs) {
                            paragraph(part, p)
                        }
                    }
                    Block::Break => (),
                }
            }
        };
        blocks(0, &mut document.blocks);
        let mut names: Vec<_> = document.running_blocks.keys().cloned().collect();
        names.sort();
        for (i, key) in names.iter().enumerate() {
            if let Some(story) = document.running_blocks.get_mut(key) {
                blocks(i + 5, Arc::make_mut(story));
            }
        }
        for (i, story) in [
            &mut document.footnotes,
            &mut document.endnotes,
            &mut document.header,
            &mut document.footer,
        ]
        .into_iter()
        .enumerate()
        {
            for p in story {
                paragraph(i + 1, p)
            }
        }
        let mut stories: Vec<_> = document.running.iter_mut().collect();
        stories.sort_by_key(|(key, _)| *key);
        for (i, (key, story)) in stories.into_iter().enumerate() {
            if !document.running_blocks.contains_key(key) {
                for p in story {
                    paragraph(i + 5 + names.len(), p)
                }
            }
        }
        Self { entries, document }
    }
}

// Begin with distinct dark inks, then vary the shade on subsequent cycles.
fn author_color(index: usize) -> Color {
    const INKS: [Color; 8] = [
        [0, 91, 165],
        [164, 44, 80],
        [0, 110, 76],
        [117, 61, 166],
        [157, 74, 0],
        [0, 105, 122],
        [107, 100, 0],
        [86, 66, 160],
    ];
    let step = (index / INKS.len()).wrapping_mul(37);
    let mut ink = INKS[index % INKS.len()];
    for (i, c) in ink.iter_mut().enumerate() {
        *c = c.saturating_add(((step >> (i * 6)) & 63) as u8);
    }
    ink
}

#[cfg(test)]
mod tests {
    #[test]
    fn distinct_inks_for_large_review_groups() {
        let colors: std::collections::HashSet<_> = (0..64).map(super::author_color).collect();
        assert_eq!(colors.len(), 64);
    }
}

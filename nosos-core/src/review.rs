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
        let mut paragraph = |p: &mut Paragraph| {
            let para = p.format.format_revision.clone();
            if p.runs.is_empty() {
                if let Some(info) = &para {
                    indices.entry(info.source).or_insert_with(|| {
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
                    let index = *indices.entry(info.source).or_insert_with(|| {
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
        for block in &mut document.blocks {
            match block {
                Block::Paragraph(p) => paragraph(p),
                Block::Table(rows) => {
                    for p in rows.iter_mut().flatten().flat_map(|c| &mut c.paragraphs) {
                        paragraph(p)
                    }
                }
                Block::Break => (),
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

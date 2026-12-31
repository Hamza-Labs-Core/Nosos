// SPDX-License-Identifier: MPL-2.0
//! Signs that a file names by font and code, carried along when text is copied.
use super::*;
use crate::Sign;

/// The signs in a part of a paragraph, each by its place in that part.
pub fn signs_in(para: &Paragraph, part: std::ops::Range<usize>) -> Vec<(usize, Arc<Sign>)> {
    let mut found = vec![];
    let mut at = 0;
    for run in &para.runs {
        if let Some(sign) = &run.format.symbol {
            let places = run.text.char_indices().filter(|(_, c)| *c == sign.shown);
            let places = places.map(|(i, _)| at + i).filter(|i| part.contains(i));
            found.extend(places.map(|i| (i - part.start, sign.clone())));
        }
        at += run.text.len();
    }
    found
}

impl EditSession {
    /// Say what signs the text just put in is made of. It belongs to that
    /// edit: there is no step of its own to undo. A place where the text does
    /// not have the sign is left alone.
    pub fn mark_signs(
        &mut self,
        block: usize,
        cell: Option<(usize, usize, usize)>,
        signs: &[(usize, Arc<Sign>)],
    ) {
        if signs.is_empty() {
            return;
        }
        let para = match (self.doc_mut().blocks.get_mut(block), cell) {
            (Some(Block::Paragraph(p)), None) => p.as_mut(),
            (Some(Block::Table(rows)), Some((r, c, p))) => {
                let cell = rows.get_mut(r).and_then(|row| row.get_mut(c));
                match cell.and_then(|cell| cell.paragraphs.get_mut(p)) {
                    Some(para) => para,
                    None => return,
                }
            }
            _ => return,
        };
        let mut at = 0;
        let mut runs = vec![];
        for run in std::mem::take(&mut para.runs) {
            let end = at + run.text.len();
            let mut from = 0;
            let plain = run.picture.is_none() && lends_format(&run.format);
            for (place, sign) in signs.iter().filter(|(p, _)| plain && (at..end).contains(p)) {
                let i = place - at;
                if i < from || !run.text.get(i..).is_some_and(|t| t.starts_with(sign.shown)) {
                    continue;
                }
                let mut push = |text: &str, symbol: Option<Arc<Sign>>| {
                    if text.is_empty() {
                        return;
                    }
                    let mut format = run.format.clone();
                    format.symbol = symbol;
                    runs.push(Run {
                        text: text.to_owned(),
                        format,
                        picture: None,
                    })
                };
                push(&run.text[from..i], run.format.symbol.clone());
                from = i + sign.shown.len_utf8();
                push(&run.text[i..from], Some(sign.clone()));
            }
            if from == 0 {
                runs.push(run)
            } else if from < run.text.len() {
                runs.push(Run {
                    text: run.text[from..].to_owned(),
                    ..run
                })
            }
            at = end;
        }
        para.runs = coalesce_runs(runs);
    }
}

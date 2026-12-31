// SPDX-License-Identifier: MPL-2.0
//! Paragraph and cell operations in logical (reading) order.
use super::*;
use chrono::NaiveDate;
use std::cmp::Ordering;
use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub enum SortKind {
    Text,
    Number,
    Date,
}

#[derive(Clone, Copy, Debug)]
pub struct SortKey {
    /// Zero-based, from the start of the row (right in a mirrored table).
    pub column: usize,
    pub kind: SortKind,
    pub descending: bool,
}

fn normalized(s: &str, ignore_article: bool) -> String {
    let mut text = String::new();
    for c in s.trim().chars().flat_map(char::to_lowercase) {
        text.push(match c {
            'ـ'
            | '\u{610}'..='\u{61a}'
            | '\u{64b}'..='\u{65f}'
            | '\u{670}'
            | '\u{6d6}'..='\u{6ed}' => continue,
            'آ' | 'إ' | 'أ' | 'ٱ' => 'ا',
            'ى' | 'ئ' => 'ي',
            'ؤ' => 'و',
            '٠'..='٩' => char::from(b'0' + (c as u32 - 0x660) as u8),
            '۰'..='۹' => char::from(b'0' + (c as u32 - 0x6f0) as u8),
            '٫' => '.',
            '٬' => ',',
            _ => c,
        });
    }
    if ignore_article && text.starts_with("ال") && text.len() > "ال".len() {
        text.drain(.."ال".len());
    }
    text
}

fn number(s: &str) -> Option<f64> {
    s.replace([',', '\u{a0}'], "")
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
}

enum Value {
    Text(String),
    Number(f64),
    Date(NaiveDate),
    Empty,
}

impl SortKey {
    fn value(self, s: &str, ignore: bool) -> Value {
        let s = normalized(s, ignore && matches!(self.kind, SortKind::Text));
        match self.kind {
            SortKind::Text if !s.is_empty() => Value::Text(s),
            SortKind::Text => Value::Empty,
            SortKind::Number => number(&s).map_or(Value::Empty, Value::Number),
            SortKind::Date => ["%Y-%m-%d", "%d/%m/%Y", "%Y/%m/%d", "%d-%m-%Y", "%m/%d/%Y"]
                .iter()
                .find_map(|fmt| NaiveDate::parse_from_str(&s, fmt).ok())
                .map_or(Value::Empty, Value::Date),
        }
    }
    fn compare(self, a: &Value, b: &Value) -> Ordering {
        use Value::*;
        let order = match (a, b) {
            (Text(x), Text(y)) => x.cmp(y),
            (Number(x), Number(y)) => x.total_cmp(y),
            (Date(x), Date(y)) => x.cmp(y),
            (Empty, Empty) => return Ordering::Equal,
            (Empty, _) => return Ordering::Greater,
            _ => return Ordering::Less,
        };
        if self.descending {
            order.reverse()
        } else {
            order
        }
    }
}

fn sort<T: Clone>(items: &mut [T], keys: &[SortKey], values: impl Fn(&T) -> Vec<Value>) {
    let mut order: Vec<_> = items
        .iter()
        .map(|item| (values(item), item.clone()))
        .collect();
    order.sort_by(|(a, _), (b, _)| {
        keys.iter()
            .enumerate()
            .map(|(i, key)| key.compare(&a[i], &b[i]))
            .find(|v| !v.is_eq())
            .unwrap_or(Ordering::Equal)
    });
    for (item, (_, next)) in items.iter_mut().zip(order) {
        *item = next
    }
}

fn text(p: &Paragraph) -> String {
    p.runs
        .iter()
        .filter(|r| !r.format.generated_marker)
        .map(|r| r.text.as_str())
        .collect()
}

pub(crate) fn cell_text(c: &Cell) -> String {
    c.paragraphs.iter().map(text).collect::<Vec<_>>().join(" ")
}

fn simple(p: &Paragraph) -> bool {
    p.format.graphics.is_none()
        && !p.format.undrawn
        && p.runs.iter().all(|r| {
            r.picture.is_none()
                && r.format.object == 0
                && r.format.control == 0
                && r.format.complex_field == 0
                && r.format.change.is_none()
                && r.format.inner == 0
        })
}

fn flat(rows: &[Vec<Cell>]) -> bool {
    rows.iter().flatten().all(|c| {
        c.span <= 1 && c.rows <= 1 && !c.continuation && !c.continues && c.origin.nested.is_empty()
    })
}

impl EditSession {
    /// Replace a contiguous span and account for sections, list labels and
    /// history together. An operation cannot silently swallow a section.
    pub(super) fn replace_blocks(&mut self, span: Range<usize>, new: Vec<Block>) -> Result<()> {
        self.ensure_editable()?;
        let old = self
            .doc
            .blocks
            .get(span.clone())
            .ok_or("invalid selection")?;
        if locks::in_blocks(old) {
            return Err(locks::LOCKED);
        }
        if self
            .doc
            .sections
            .iter()
            .any(|(end, _)| span.start < *end && *end < span.end)
        {
            return Err("invalid selection");
        }
        let count = new.len();
        if self.block_count() - old.len() + count > MAX_BLOCKS
            || self.text_bytes.saturating_sub(blocks_text_bytes(old)) + blocks_text_bytes(&new)
                > MAX_DOC_BYTES
        {
            return Err("document text exceeds size limit");
        }
        let mut lists = lists_of(old);
        lists.extend(lists_of(&new));
        lists.sort();
        lists.dedup();
        let old_sections = (!self.doc.sections.is_empty()).then(|| self.doc.sections.clone());
        let (old_text_bytes, old_word_count) = (self.text_bytes, self.word_count);
        self.break_typing_coalesce();
        let start = span.start;
        let doc = self.doc_mut();
        let old_blocks = doc.blocks.splice(span.clone(), new).collect();
        for (end, _) in &mut doc.sections {
            if *end >= span.end && *end > start {
                *end = *end - span.len() + count;
            }
        }
        let markers = relabel_list_markers(doc, &lists, start..start + count);
        self.text_bytes = document_text_bytes(&self.doc);
        self.word_count = document_word_count(&self.doc);
        self.record_change(
            UndoPayload::Blocks {
                start,
                old_blocks,
                new_len: count,
                old_sections,
                old_text_bytes,
                old_word_count,
                markers,
            },
            true,
        );
        Ok(())
    }

    pub fn sort_blocks(
        &mut self,
        span: Range<usize>,
        keys: &[SortKey],
        header: bool,
        ignore: bool,
    ) -> Result<()> {
        self.ensure_editable()?;
        let skip = usize::from(header);
        if span.is_empty() || !(1..=3).contains(&keys.len()) {
            return Err("invalid selection");
        }
        tracing::debug!(keys = keys.len(), header, ignore, "sorting selection");
        if let Some(rows) = self.table(span.start) {
            if span.len() != 1
                || !flat(rows)
                || rows.len() <= skip
                || keys
                    .iter()
                    .any(|k| rows.iter().all(|r| k.column >= r.len()))
            {
                return Err(UNEVEN);
            }
            return self.change_table(span.start, |rows| {
                sort(&mut rows[skip..], keys, |row| {
                    keys.iter()
                        .map(|key| {
                            row.get(key.column)
                                .map_or(Value::Empty, |c| key.value(&cell_text(c), ignore))
                        })
                        .collect()
                })
            });
        }
        let mut blocks = self
            .doc
            .blocks
            .get(span.clone())
            .ok_or("invalid selection")?
            .to_vec();
        if blocks.iter().any(|b| !matches!(b, Block::Paragraph(_))) || blocks.len() <= skip {
            return Err("invalid selection");
        }
        sort(&mut blocks[skip..], keys, |block| {
            let Block::Paragraph(p) = block else {
                unreachable!()
            };
            let s = text(p);
            keys.iter()
                .map(|k| k.value(s.split('\t').nth(k.column).unwrap_or_default(), ignore))
                .collect()
        });
        self.replace_blocks(span, blocks)
    }

    pub fn table_formula(
        &mut self,
        block: usize,
        row: usize,
        col: usize,
        code: &str,
    ) -> Result<()> {
        self.ensure_editable()?;
        let rows = self.table(block).ok_or("expected table")?;
        let target = rows
            .get(row)
            .and_then(|r| r.get(col))
            .ok_or("table cell out of bounds")?;
        if !flat(rows)
            || target.paragraphs.iter().any(|p| {
                !simple(p)
                    && !p.runs.iter().all(|r| {
                        r.format
                            .field_code
                            .as_deref()
                            .is_some_and(|s| s.starts_with('='))
                    })
            })
        {
            return Err("invalid selection");
        }
        let code = code.trim().to_ascii_uppercase();
        let (op, dir) = code
            .strip_prefix('=')
            .and_then(|s| s.strip_suffix(')'))
            .and_then(|s| s.split_once('('))
            .ok_or("invalid table formula")?;
        let mut count = 0u32;
        let mut sum = 0.;
        for (i, line) in rows.iter().enumerate() {
            for (j, c) in line.iter().enumerate() {
                let included = match dir {
                    "ABOVE" => j == col && i < row,
                    "BELOW" => j == col && i > row,
                    "LEFT" | "RIGHT" => {
                        i == row && j != col && ((j < col) ^ target.mirrored) == (dir == "LEFT")
                    }
                    _ => return Err("invalid table formula"),
                };
                if !included {
                    continue;
                }
                if let Some(n) = number(&normalized(&cell_text(c), false)) {
                    count += 1;
                    sum += n
                }
            }
        }
        let result = match op {
            "SUM" => sum,
            "COUNT" => f64::from(count),
            "AVERAGE" if count > 0 => sum / f64::from(count),
            _ => return Err("invalid table formula"),
        };
        if !result.is_finite() {
            return Err("invalid table formula");
        }
        let value = result.to_string();
        if self.text_bytes + value.len() > MAX_DOC_BYTES {
            return Err("document text exceeds size limit");
        }
        tracing::debug!(op, dir, count, "inserting Word table formula");
        // Patched documents serialize a newly inserted field as one object
        // token, regardless of the number of digits in its cached result.
        let object = pictures::next_object(&self.doc);
        self.change_table(block, move |rows| {
            let cell = &mut rows[row][col];
            let mut p = cell.paragraphs.first().cloned().unwrap_or_default();
            let format = Format {
                object,
                run: 0,
                control: 0,
                field_code: Some(code.into()),
                ..p.format.clone()
            };
            p.runs = vec![Run {
                text: value,
                format,
                picture: None,
            }];
            cell.paragraphs = vec![p];
        })
    }

    pub fn text_to_table(&mut self, span: Range<usize>, separator: char) -> Result<()> {
        let source = self
            .doc
            .blocks
            .get(span.clone())
            .ok_or("invalid selection")?;
        let Some(Block::Paragraph(first)) = source.first() else {
            return Err("invalid selection");
        };
        let rtl = first
            .format
            .bidi
            .unwrap_or_else(|| self.section_rtl_at(span.start));
        if source.len() > MAX_TABLE_ROWS || !matches!(separator, '\t' | ',' | ';' | '\n') {
            return Err("invalid table dimensions");
        }
        let mut rows = Vec::new();
        let mut cols = 1;
        for b in source {
            let Block::Paragraph(p) = b else {
                return Err("invalid selection");
            };
            if !simple(p) {
                return Err("invalid selection");
            }
            let s = text(p);
            let mut row = vec![];
            for (column, value) in s.split(separator).enumerate() {
                if column >= MAX_TABLE_COLS {
                    return Err("invalid table dimensions");
                }
                row.push(plain_cell(value, rtl, column));
            }
            cols = cols.max(row.len());
            if cols * source.len() > MAX_NEW_CELLS {
                return Err("invalid table dimensions");
            }
            rows.push(row);
        }
        for line in &mut rows {
            while line.len() < cols {
                line.push(plain_cell("", rtl, line.len()));
            }
        }
        tracing::debug!(cols, rows = rows.len(), rtl, "converting text to table");
        self.replace_blocks(span, vec![Block::Table(rows)])
    }

    pub fn table_to_text(&mut self, block: usize, separator: char) -> Result<()> {
        let rows = self.table(block).ok_or("expected table")?;
        if !flat(rows) || !matches!(separator, '\t' | ',' | ';' | '\n') {
            return Err(UNEVEN);
        }
        let mut blocks = vec![];
        for row in rows {
            let rtl = row.first().is_some_and(|c| c.mirrored);
            let mut parts = vec![];
            for c in row {
                if c.paragraphs.iter().any(|p| !simple(p)) {
                    return Err("invalid selection");
                }
                parts.push(cell_text(c));
            }
            let joined = parts.join(&separator.to_string());
            for value in joined.split('\n') {
                if value.len() > MAX_PARAGRAPH_BYTES {
                    return Err("inserted text exceeds size limit");
                }
                blocks.push(Block::Paragraph(Box::new(plain_paragraph(value, rtl))));
            }
        }
        tracing::debug!(paragraphs = blocks.len(), "converting table to text");
        self.replace_blocks(block..block + 1, blocks)
    }
}

pub(crate) fn plain_paragraph(value: &str, rtl: bool) -> Paragraph {
    let format = Format {
        rtl,
        bidi: Some(rtl),
        ..Default::default()
    };
    let runs = if value.is_empty() {
        vec![]
    } else {
        vec![Run {
            text: value.into(),
            format: format.clone(),
            picture: None,
        }]
    };
    Paragraph { format, runs }
}

fn plain_cell(value: &str, rtl: bool, column: usize) -> Cell {
    Cell {
        column,
        mirrored: rtl,
        span: 1,
        rows: 1,
        paragraphs: vec![plain_paragraph(value, rtl)],
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arabic_sort_distinguishes_ta_marbuta_from_heh() {
        let mut words = ["اسكندريه", "اسكندرية"];
        let mut key = SortKey {
            column: 0,
            kind: SortKind::Text,
            descending: false,
        };
        sort(&mut words, &[key], |word| vec![key.value(word, true)]);
        assert_eq!(words, ["اسكندرية", "اسكندريه"]);

        key.descending = true;
        sort(&mut words, &[key], |word| vec![key.value(word, true)]);
        assert_eq!(words, ["اسكندريه", "اسكندرية"]);
    }

    #[test]
    fn arabic_keys_and_numbers() {
        assert_eq!(normalized("الْـإسكندرية", true), "اسكندرية");
        assert_eq!(normalized("الْـإسكندرية", false), "الاسكندرية");
        assert_eq!(number(&normalized("١٬٢٣٤٫٥", false)), Some(1234.5));
        assert_eq!(number("NaN"), None);
    }
}

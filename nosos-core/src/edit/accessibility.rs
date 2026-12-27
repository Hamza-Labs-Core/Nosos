// SPDX-License-Identifier: MPL-2.0
use super::*;
use replace::paragraph_at;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Description,
    Header,
    Heading(u8),
    Direction,
    Language,
    Contrast(Color),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub at: ParagraphAt,
    pub start: usize,
    pub end: usize,
    pub problem: Problem,
    run: usize,
}

// WCAG relative luminance in linear sRGB.
fn contrast(a: Color, b: Color) -> f64 {
    fn light(rgb: Color) -> f64 {
        let [r, g, b] = rgb.map(|v| {
            let x = f64::from(v) / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
    }
    let (a, b) = (light(a), light(b));
    a.max(b) / a.min(b)
}

fn arabic(run: &Run) -> bool {
    // Persian and Urdu share the script but have their own language tags.
    !run.format.hidden
        && !matches!(run.format.language, Some("fa" | "ur"))
        && run.text.chars().any(|c| {
            c.is_alphabetic()
                && matches!(c,
                '\u{600}'..='\u{6ff}' | '\u{750}'..='\u{77f}' | '\u{870}'..='\u{8ff}'
                | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
        })
}
fn inspect(
    p: &Paragraph,
    at: ParagraphAt,
    fill: Option<Color>,
    level: &mut u8,
    out: &mut Vec<Finding>,
) {
    let mut add = |problem, run, start, end| {
        out.push(Finding {
            at,
            start,
            end,
            problem,
            run,
        })
    };
    let len = p.runs.iter().map(|r| r.text.len()).sum();
    let h = p.format.heading;
    if h > 0 {
        if h > level.saturating_add(1) {
            add(Problem::Heading(*level + 1), 0, 0, len);
        }
        *level = h;
    }
    if p.runs.iter().any(arabic) {
        if p.format.bidi != Some(true) {
            add(Problem::Direction, 0, 0, len);
        }
        if p.runs
            .iter()
            .any(|r| arabic(r) && r.format.language != Some("ar"))
        {
            add(Problem::Language, 0, 0, len);
        }
    }
    let mut start = 0;
    for (i, r) in p.runs.iter().enumerate() {
        let end = start + r.text.len();
        let f = &r.format;
        if let Some(pic) = &r.picture {
            if pic.alt.trim().is_empty() {
                add(Problem::Description, i, start, end);
            }
        } else if !f.hidden && !r.text.trim().is_empty() {
            let bg = f
                .highlight
                .or(f.shade)
                .or(p.format.frame.as_ref().and_then(|frame| frame.fill))
                .or(fill)
                .unwrap_or([255; 3]);
            let fg = f.color.unwrap_or([0; 3]);
            let large = f.size.unwrap_or_default() >= if f.bold { 14. } else { 18. };
            if contrast(fg, bg) < if large { 3. } else { 4.5 } {
                let ink = if contrast([0; 3], bg) > contrast([255; 3], bg) {
                    [0; 3]
                } else {
                    [255; 3]
                };
                add(Problem::Contrast(ink), i, start, end);
            }
        }
        start = end;
    }
}
impl EditSession {
    pub fn accessibility(&self) -> Vec<Finding> {
        let mut out = vec![];
        let mut level = 0;
        for (block, b) in self.document().blocks.iter().enumerate() {
            match b {
                Block::Paragraph(p) => inspect(p, (block, None), None, &mut level, &mut out),
                Block::Table(rows) => {
                    if rows
                        .first()
                        .and_then(|r| r.first())
                        .is_some_and(|cell| !cell.header_row)
                    {
                        out.push(Finding {
                            at: (block, Some((0, 0, 0))),
                            start: 0,
                            end: 0,
                            run: 0,
                            problem: Problem::Header,
                        });
                    }
                    for (r, row) in rows.iter().enumerate() {
                        for (c, cell) in row.iter().enumerate() {
                            for (i, p) in cell.paragraphs.iter().enumerate() {
                                inspect(
                                    p,
                                    (block, Some((r, c, i))),
                                    cell.fill,
                                    &mut level,
                                    &mut out,
                                );
                            }
                        }
                    }
                }
                Block::Break => {}
            }
        }
        out
    }

    pub fn fix_accessibility(&mut self, item: &Finding, description: &str) -> Result<()> {
        self.ensure_editable()?;
        let invalid = "invalid selection";
        let at = item.at;
        if item.problem == Problem::Header {
            return self.change_table(at.0, |rows| {
                for c in rows.iter_mut().take(1).flatten() {
                    c.header_row = true;
                }
            });
        }
        let mut p = paragraph_at(self.document(), at).ok_or(invalid)?.clone();
        match item.problem {
            Problem::Description => {
                if description.trim().is_empty() {
                    return Err(invalid);
                }
                let mut pic = self.picture_at(at, item.start).ok_or(invalid)?.clone();
                pic.alt = description
                    .trim()
                    .chars()
                    .take(1000)
                    .collect::<String>()
                    .into();
                return self.change_picture(at, item.start, pic);
            }
            Problem::Direction => {
                ParaFormatPatch {
                    rtl: Some(true),
                    ..Default::default()
                }
                .apply_to(&mut p.format);
                for r in &mut p.runs {
                    r.format.bidi = Some(true);
                }
            }
            Problem::Heading(h) => ParaFormatPatch {
                heading: Some(h),
                ..Default::default()
            }
            .apply_to(&mut p.format),
            Problem::Language => {
                for r in &mut p.runs {
                    if arabic(r) && r.format.language != Some("ar") {
                        r.format.language = Some("ar");
                        Arc::make_mut(r.format.proofing.get_or_insert_with(Default::default))
                            .complex = Some("ar-SA".into());
                    }
                }
            }
            Problem::Contrast(color) => {
                p.runs.get_mut(item.run).ok_or(invalid)?.format.color = Some(color)
            }
            Problem::Header => unreachable!(),
        }
        self.put_paragraphs(vec![(at, p)], self.text_bytes, self.word_count);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::write_docx;
    fn reopen(s: &EditSession) -> EditSession {
        EditSession::open(&write_docx(s.document()).unwrap()).unwrap()
    }
    #[test]
    fn headers_survive_new_and_patched_files() {
        let mut s = EditSession::new_blank(false);
        s.insert_table(0, 2, 2).unwrap();
        for mut doc in [reopen(&s), s] {
            let found = doc.accessibility();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].problem, Problem::Header);
            doc.fix_accessibility(&found[0], "").unwrap();
            assert!(reopen(&doc).accessibility().is_empty());
            assert!(doc.undo());
            assert_eq!(doc.accessibility(), found);
        }
    }
    #[test]
    fn arabic_heading_and_contrast_are_independent() {
        let mut doc = Document::default();
        doc.blocks.push(Block::Paragraph(Box::new(Paragraph {
            format: Format {
                heading: 3,
                ..Default::default()
            },
            runs: vec![Run {
                text: "مرحبا".into(),
                format: Format {
                    color: Some([240; 3]),
                    ..Default::default()
                },
                picture: None,
            }],
        })));
        let mut s = EditSession::from_document(doc);
        let issues = s.accessibility();
        assert_eq!(issues.len(), 4);
        for issue in &issues {
            s.fix_accessibility(issue, "").unwrap();
        }
        assert!(s.accessibility().is_empty());
        assert!(reopen(&s).accessibility().is_empty());
        assert!(s.undo());
        assert_eq!(s.accessibility().len(), 1);
    }
    #[test]
    fn header_survives_structural_edits_in_a_reopened_file() {
        let mut s = EditSession::new_blank(false);
        let block = s.insert_table(0, 2, 2).unwrap();
        let mut s = reopen(&s);
        s.fix_accessibility(&s.accessibility()[0], "").unwrap();
        s.insert_rows(block, 1, 1, true).unwrap();
        let saved = reopen(&s);
        let rows = saved.table(block).unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows[0].iter().all(|c| c.header_row));
        assert!(rows[1..].iter().flatten().all(|c| !c.header_row));
    }

    #[test]
    fn large_text_and_other_script_languages_are_respected() {
        let mut p = Paragraph::default();
        p.runs.push(Run {
            text: "اردو".into(),
            format: Format {
                language: Some("ur"),
                size: Some(18.),
                color: Some([140; 3]),
                ..Default::default()
            },
            picture: None,
        });
        let mut found = vec![];
        inspect(&p, (0, None), None, &mut 0, &mut found);
        assert!(found.is_empty());
        p.runs[0].format.size = Some(12.);
        inspect(&p, (0, None), None, &mut 0, &mut found);
        assert_eq!(found[0].problem, Problem::Contrast([0; 3]));
    }

    #[test]
    fn contrast_accounts_for_the_background() {
        assert!(contrast([255; 3], [0; 3]) > 20.);
        assert!(contrast([119; 3], [255; 3]) < 4.5);
        assert!(contrast([118; 3], [255; 3]) > 4.5);
    }
}

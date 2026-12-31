// SPDX-License-Identifier: MPL-2.0
//! Insert resolved text and styles, with no source-package identities.
use super::*;
use std::collections::{HashMap, HashSet};

fn text_document(bytes: &[u8]) -> Result<Document> {
    if bytes.len() > MAX_INSERT_BYTES {
        return Err("inserted text exceeds size limit");
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "invalid text file")?
        .trim_start_matches('\u{feff}');
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return Err("invalid text file");
    }
    let mut doc = Document::default();
    for line in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        if doc.blocks.len() >= MAX_BLOCKS {
            return Err("document block limit exceeded");
        }
        let rtl = line
            .chars()
            .find(|c| c.is_alphabetic())
            .is_some_and(crate::is_arabic);
        doc.blocks.push(Block::Paragraph(Box::new(Paragraph {
            format: Format {
                bidi: Some(rtl),
                ..Default::default()
            },
            runs: vec![Run {
                text: line.into(),
                format: Format {
                    rtl,
                    ..Default::default()
                },
                picture: None,
            }],
        })))
    }
    Ok(doc)
}

fn detach(f: &mut Format) {
    f.anchors = None;
    f.bookmarks = None;
    f.source = 0;
    f.inner = 0;
    f.run = 0;
    f.object = 0;
    f.control = 0;
    f.control_fixed = false;
    f.control_locked = false;
    f.control_in_link = false;
    f.control_lines = false;
    f.complex_field = 0;
    f.simple_field = 0;
    f.field = None;
    f.field_code = None;
    f.field_continuation = false;
    f.reference = None;
    f.note = None;
    f.numbered_note = false;
    f.contents = false;
    f.ruby = None;
    f.comment_reference = false;
    f.change = None;
    f.change_author = None;
    f.revision_info = None;
    f.format_revision = None;
    f.original_style = None;
    f.mark_revision = None;
    f.commented = None;
    f.graphics = None;
    f.undrawn = false;
    f.under = None;
    f.theme = None;
    f.mark = f.mark.as_ref().and_then(|mark| mark.unnamed().kept());
    f.list = "".into();
}

impl EditSession {
    pub fn insert_file(
        &mut self,
        range: DocRange,
        bytes: &[u8],
        extension: &str,
    ) -> Result<DocPos> {
        self.ensure_editable()?;
        let extension = extension.to_ascii_lowercase();
        let mut source = match extension.as_str() {
            "txt" => text_document(bytes)?,
            "docx" | "odt" | "ott" | "fodt" | "md" | "markdown" => {
                crate::parse_as(bytes, &extension)?
            }
            _ => return Err("invalid text file"),
        };
        if source.incomplete() || blocks_text_bytes(&source.blocks) > MAX_INSERT_BYTES {
            return Err("inserted text exceeds size limit");
        }
        let mut next = Self::from_document(self.doc.clone());
        // The lists of a Markdown file are plain ones, which can go along.
        let mut lists = HashMap::new();
        if source.format == crate::DocumentFormat::Markdown {
            for (id, style) in std::mem::take(&mut source.lists) {
                lists.insert(id, next.new_list(style));
            }
        }
        let styles = next.styles();
        let mut names: HashSet<_> = styles
            .list()?
            .into_iter()
            .map(|s| s.name.to_lowercase())
            .collect();
        let definitions: HashMap<_, _> = source
            .styles
            .as_ref()
            .map(|s| s.list())
            .transpose()?
            .unwrap_or_default()
            .into_iter()
            .map(|s| (s.id.clone(), s))
            .collect();
        let mut imported = vec![];
        let mut ids = HashMap::new();
        let mut serial = 0;
        let mut remap = |id: &mut Arc<str>, character: bool| -> Result<()> {
            if id.is_empty() {
                return Ok(());
            }
            let key = (id.clone(), character);
            if let Some(known) = ids.get(&key) {
                *id = Arc::clone(known);
                return Ok(());
            }
            let (label, look) = if let Some(style) = definitions.get(id) {
                (&*style.name, &style.look)
            } else if let Some(base) = source.odt_styles.get(id) {
                (&**id, &**base)
            } else {
                *id = "".into();
                return Ok(());
            };
            if imported.len() >= 512 {
                return Err("document text exceeds size limit");
            }
            let local: Arc<str> = loop {
                serial += 1;
                let candidate = format!("Imported{serial}");
                if styles.name(&candidate).is_none() {
                    break candidate.into();
                }
            };
            let mut display = label.to_owned();
            if !names.insert(display.to_lowercase()) {
                display = format!("{label} ({local})");
                names.insert(display.to_lowercase());
            }
            let xml = crate::write::imported_style(&local, &display, character, look)?;
            ids.insert(key, local.clone());
            *id = local.clone();
            imported.push((local, xml.into()));
            Ok(())
        };
        let mut prepare = |p: &mut Paragraph| -> Result<()> {
            let f = &mut p.format;
            let list = lists.get(&f.list).cloned();
            detach(f);
            let listed = list.is_some();
            f.list = list.unwrap_or_default();
            remap(&mut f.style_id, false)?;
            f.restyled = !f.style_id.is_empty();
            f.bidi = Some(f.bidi.or(source.section.rtl).unwrap_or(false));
            p.runs.retain(|r| {
                r.picture.is_none()
                    && r.format.object == 0
                    // Its note stays in the other file.
                    && !r.format.numbered_note
                    && r.format.change != Some(crate::Change::Deletion)
            });
            for r in &mut p.runs {
                let f = &mut r.format;
                detach(f);
                f.generated_marker &= listed;
                f.style_id = p.format.style_id.clone();
                remap(&mut f.char_style, true)?;
                f.restyled = !f.char_style.is_empty();
            }
            Ok(())
        };
        for b in &mut source.blocks {
            match b {
                Block::Paragraph(p) => prepare(p)?,
                Block::Table(rows) => {
                    for cell in rows.iter_mut().flatten() {
                        cell.origin = Default::default();
                        for p in &mut cell.paragraphs {
                            prepare(p)?
                        }
                    }
                }
                Block::Break => {
                    *b = Block::Paragraph(Box::new(Paragraph {
                        format: Format {
                            page_break: true,
                            ..Default::default()
                        },
                        runs: vec![],
                    }))
                }
            }
        }
        if !imported.is_empty() {
            next.doc.styles = Some(styles.with_imports(imported)?)
        }
        tracing::info!(blocks = source.blocks.len(), format = ?source.format,
            "Inserting text from file");
        let pos = next.paste_fragment(range, source.blocks, true)?;
        self.commit_package(next)?;
        Ok(pos)
    }
}

// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::WordForm;
use nosos_core::edit::{SortKey, SortKind};
use nosos_core::mail::{self, Sheet, ENVELOPES, SHEETS};
use nosos_core::merge::Recipients;
use nosos_core::TextFrame;

fn read_frame(form: &WordForm) -> Result<Option<TextFrame>> {
    if form.choice == 3 {
        return Ok(None);
    }
    let units = |s: &str| {
        pictures::centimeters(s)
            .filter(|v| *v <= 1584.)
            .map(|v| (v * 20.).round() as u32)
            .ok_or("invalid text frame")
    };
    let distance = |s: &str| -> Result<i32> {
        if let Some(rest) = s.strip_prefix(['-', '−']) {
            Ok(-(units(rest)? as i32))
        } else {
            Ok(units(s)? as i32)
        }
    };
    let gap = units(&form.gap_x)?;
    let mut frame = if form.choice == 2 {
        TextFrame {
            width: units(&form.wide)?,
            height: units(&form.high)?,
            x: distance(&form.horizontal)?,
            y: distance(&form.vertical)?,
            h_space: gap,
            h_anchor: "text".into(),
            v_anchor: "text".into(),
            wrap: match form.wrapping {
                1 => "notBeside",
                2 => "none",
                _ => "around",
            }
            .into(),
            ..Default::default()
        }
    } else {
        TextFrame::cap(
            if form.choice == 0 { "drop" } else { "margin" },
            form.lines as u8,
            gap,
        )
    };
    frame.v_space = units(&form.gap_y)?;
    Ok(Some(frame))
}

fn sort_keys(form: &WordForm) -> Vec<SortKey> {
    [
        (form.key1, form.kind1, form.desc1),
        (form.key2, form.kind2, form.desc2),
        (form.key3, form.kind3, form.desc3),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, k, descending)| SortKey {
        column: n as usize - 1,
        kind: match k {
            1 => SortKind::Number,
            2 => SortKind::Date,
            _ => SortKind::Text,
        },
        descending,
    })
    .collect()
}

impl EditorController {
    pub(super) fn open_word_tool(&self, ui: &EditorWindow, tool: &str) -> Result<()> {
        let item = crate::palette::word_tool(ui, tool).ok_or("invalid selection")?;
        let ar = ui.get_ui_rtl();
        let paragraph = self.paragraph().ok();
        let arabic = self
            .text()
            .is_ok_and(|s| s.trim_start().starts_with(nosos_core::is_arabic));
        let rtl = ar || paragraph.is_some_and(|p| p.format.bidi == Some(true)) || arabic;
        let mut form = WordForm {
            tool: tool.into(),
            title: if ar { item.ar } else { item.en },
            key1: 1,
            rtl,
            whole_word: arabic || paragraph.is_some_and(|p| p.format.bidi == Some(true)),
            lines: 3,
            gap_x: "4".into(),
            gap_y: "0".into(),
            wide: "144".into(),
            high: "72".into(),
            horizontal: "0".into(),
            vertical: "0".into(),
            across: 3,
            down: 7,
            ..Default::default()
        };
        match tool {
            "insert-block" => {
                let names = self.edit.block_names()?;
                form.block_name = names
                    .first()
                    .map_or_else(SharedString::default, |s| s.as_str().into());
                form.names = model(names.into_iter().map(SharedString::from).collect());
            }
            "frame" => {
                if let Some(f) = paragraph.and_then(|p| p.format.text_frame.as_deref()) {
                    form.choice = match f.drop_cap.as_str() {
                        "drop" => 0,
                        "margin" => 1,
                        _ => 2,
                    };
                    form.lines = i32::from(f.lines.max(2));
                    let pt = |v: f32| SharedString::from((v / 20.).to_string());
                    form.gap_x = pt(f.h_space as f32);
                    form.gap_y = pt(f.v_space as f32);
                    if !f.is_cap() {
                        form.wide = pt(f.width as f32);
                        form.high = pt(f.height as f32);
                        form.horizontal = pt(f.x as f32);
                        form.vertical = pt(f.y as f32);
                        form.wrapping = match f.wrap.as_str() {
                            "notBeside" => 1,
                            "none" => 2,
                            _ => 0,
                        };
                    }
                }
            }
            "envelope" | "labels" => {
                form.wide = "210".into();
                form.high = if tool == "labels" { "297" } else { "110" }.into();
                form.horizontal = "10".into();
                form.vertical = "10".into();
            }
            "sort" => {
                form.header = self
                    .edit
                    .table(self.cursor.range.focus.block)
                    .is_some_and(|r| nosos_core::table::header_rows(r) > 0)
            }
            _ => {}
        }
        ui.set_word_form(form);
        ui.set_dialog("word-tools".into());
        tracing::debug!(tool, "opened Word tools dialog");
        Ok(())
    }

    pub(super) fn apply_word_tool(&mut self, ui: &EditorWindow) -> Result<()> {
        let form = ui.get_word_form();
        let tool = form.tool.as_str();
        if ui.get_dialog() != "word-tools" || crate::palette::word_tool(ui, tool).is_none() {
            return Err("invalid selection");
        }
        let result = self.word_action(&form);
        tracing::info!(tool, success = result.is_ok(), "Word tool operation");
        // Include operation and outcome only. Never log names, paths, text or addresses.
        if let Some(dir) = &self.settings {
            crate::update::write_event(
                &dir.join("editor.log"),
                if result.is_ok() { "INFO" } else { "WARN" },
                "word-tool",
                tool,
            );
        }
        result?;
        self.typing = None;
        ui.set_dialog("".into());
        Ok(())
    }

    fn word_action(&mut self, form: &WordForm) -> Result<()> {
        let tool = form.tool.as_str();
        let (a, b) = self.cursor.range.ordered();
        let span = a.block..b.block + 1;
        let block = self.cursor.range.focus.block;
        let sep = ['\t', ',', ';', '\n']
            .get(form.choice as usize)
            .copied()
            .unwrap_or('\t');
        if self.in_margin() {
            return Err("invalid selection");
        }
        match tool {
            "save-block" => {
                let fragment = if let Some(rows) = self.selected_rows() {
                    Document {
                        blocks: vec![Block::Table(clipboard::visible_rows(
                            &rows,
                            self.show_hidden,
                            false,
                        )?)],
                        ..Default::default()
                    }
                } else {
                    self.fragment(false)?
                };
                self.edit.save_block(&form.block_name, &fragment)?;
            }
            "insert-block" => {
                let mut blocks = self.edit.named_block(&form.block_name)?;
                if let Some((r, c, p)) = self.cursor.cell {
                    if matches!(blocks.as_slice(), [Block::Table(_)]) {
                        let Some(Block::Table(rows)) = blocks.pop() else {
                            unreachable!()
                        };
                        self.edit.paste_cells(block, r, c, rows)?;
                        self.enter_cell(block, (r, c))?;
                    } else {
                        let range =
                            DocRange::new(DocPos::new(p, a.offset), DocPos::new(p, b.offset));
                        self.in_cell(|cell| cell.paste_blocks(range, blocks))?;
                    }
                } else {
                    self.cursor = Cursor::at(self.edit.paste_blocks(self.cursor.range, blocks)?);
                }
            }
            "cover" => {
                self.edit.insert_cover(form.choice as usize, form.rtl)?;
                self.cursor = Cursor::at(DocPos::new(0, 0));
            }
            "sort" => {
                self.edit
                    .sort_blocks(span, &sort_keys(form), form.header, form.ignore)?;
                if self.edit.table(block).is_some() {
                    self.enter_cell(block, (0, 0))?
                } else {
                    self.cursor = Cursor::at(DocPos::new(a.block, self.marker_at(a.block, None)))
                }
            }
            "formula" => {
                let (r, c, _) = self.cursor.cell.ok_or("invalid table formula")?;
                let op = ["SUM", "AVERAGE", "COUNT"]
                    .get(form.choice as usize)
                    .ok_or("invalid table formula")?;
                let dir = ["ABOVE", "BELOW", "LEFT", "RIGHT"]
                    .get(form.direction as usize)
                    .ok_or("invalid table formula")?;
                self.edit
                    .table_formula(block, r, c, &format!("={op}({dir})"))?;
                self.enter_cell(block, (r, c))?;
            }
            "to-table" => {
                self.edit.text_to_table(span, sep)?;
                self.enter_cell(a.block, (0, 0))?;
            }
            "to-text" => {
                self.edit.table_to_text(block, sep)?;
                self.cursor = Cursor::at(DocPos::new(block, 0));
            }
            "frame" => {
                let count = self.edit.block_count();
                self.edit
                    .set_text_frame(block, read_frame(form)?, form.whole_word)?;
                let next = block.saturating_sub(count.saturating_sub(self.edit.block_count()));
                self.cursor = Cursor::at(DocPos::new(next.min(self.edit.block_count() - 1), 0));
            }
            "envelope" | "labels" => self.save_stationery(form)?,
            _ => return Err("invalid selection"),
        }
        Ok(())
    }

    fn save_stationery(&self, form: &WordForm) -> Result<()> {
        let path = Path::new(form.output.trim());
        if !has_extension(path, &["docx"]) || self.is_in_managed_install_dir(path) {
            return Err("new stationery file");
        }
        let custom = || -> Result<([f32; 2], [f32; 2])> {
            let mm = |s: &str| pictures::centimeters(s).ok_or("invalid stationery dimensions");
            Ok((
                [mm(&form.wide)?, mm(&form.high)?],
                [mm(&form.horizontal)?, mm(&form.vertical)?],
            ))
        };
        let rtl = form.rtl;
        let stock = form.stock as usize;
        let doc = if form.tool == "envelope" {
            let (paper, margins) = match ENVELOPES.get(stock) {
                Some(size) => (*size, [12., 10.]),
                None => custom()?,
            };
            mail::envelope_with_margins(
                paper,
                margins,
                &form.sender.replace('|', "\n"),
                &form.input,
                rtl,
            )?
        } else {
            let sheet = if let Some(sheet) = SHEETS.get(stock) {
                *sheet
            } else {
                let (paper, margins) = custom()?;
                Sheet {
                    paper,
                    margins,
                    across: form.across as usize,
                    down: form.down as usize,
                }
            };
            let values = match form.source {
                0 => vec![form.input.to_string()],
                1 => form
                    .input
                    .lines()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.replace('|', "\n"))
                    .collect(),
                2 => {
                    let file = Path::new(form.input.trim());
                    let data = crate::desktop::read(file).map_err(|_| "new stationery file")?;
                    let list = Recipients::read(
                        &data,
                        file.extension()
                            .and_then(|s| s.to_str())
                            .unwrap_or_default(),
                    )?;
                    list.addresses(&list.matching(""), rtl)?
                }
                3 => mail::table_addresses(
                    self.edit
                        .table(self.cursor.range.focus.block)
                        .ok_or("new stationery file")?,
                    rtl,
                ),
                4 => self.merge.addresses(rtl)?,
                _ => return Err("new stationery file"),
            };
            if values.iter().all(|s| s.trim().is_empty()) {
                return Err("new stationery file");
            }
            mail::labels(sheet, &values, form.source == 0, rtl)?
        };
        write_new_file(&write_docx(&doc)?, path).map_err(|_| "new stationery file")
    }
}

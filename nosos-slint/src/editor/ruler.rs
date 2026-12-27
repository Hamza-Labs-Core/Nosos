// SPDX-License-Identifier: MPL-2.0
//! The ruler and the keyboard editor share one operation per release or Apply.
use super::*;
use crate::{RulerState, RulerTab};
use nosos_core::edit::{PageSetup, TabEdit, MAX_INDENT};
use nosos_text::{TabAlignment, TabLeader, TabStop};

type RulerChange = (ParaFormatPatch, Option<(usize, PageSetup)>);

const KINDS: [TabAlignment; 5] = [
    TabAlignment::Left,
    TabAlignment::Center,
    TabAlignment::Right,
    TabAlignment::Decimal,
    TabAlignment::Bar,
];
const LEADERS: [Option<TabLeader>; 4] = [
    None,
    Some(TabLeader::Dot),
    Some(TabLeader::Hyphen),
    Some(TabLeader::Solid),
];

impl EditorController {
    pub(super) fn ruler_state(&self) -> RulerState {
        let Ok(p) = self.paragraph() else {
            return RulerState::default();
        };
        let block = self.cursor.range.focus.block;
        let section = self.section_here(block);
        let [top, right, bottom, left] = section.margins;
        let [start, end, first] = p.format.indent;
        let tabs: Vec<_> = p
            .format
            .tab_stops
            .iter()
            .flat_map(|s| s.iter())
            .map(|s| RulerTab {
                position: s.position,
                kind: KINDS
                    .iter()
                    .position(|v| *v == s.alignment)
                    .unwrap_or_default() as i32,
                leader: LEADERS
                    .iter()
                    .position(|v| *v == s.leader)
                    .unwrap_or_default() as i32,
            })
            .collect();
        RulerState {
            top,
            right,
            bottom,
            left,
            start,
            end,
            first,
            rtl: p
                .format
                .bidi
                .or(section.rtl)
                .unwrap_or_else(|| self.runs_rtl(&p.format, block)),
            tabs: slint::ModelRc::new(slint::VecModel::from(tabs)),
        }
    }

    pub(super) fn ruler_edit(&mut self, arg: &str) -> Result<()> {
        let (patch, page) = self.ruler_change(arg)?;
        if let Some((index, setup)) = page {
            self.edit.set_page_setup(index..=index, setup)
        } else {
            self.apply_to_paragraphs(&patch)
        }
    }

    /// Reflow a temporary document through the visible page only. Never append
    /// preview revisions to the session or publish them to recovery.
    pub(super) fn ruler_preview(&self, ui: &EditorWindow, arg: &str) -> Result<Image> {
        if arg.is_empty()
            || self.in_margin()
            || self.has_cells()
            || self.view_only.is_some()
            || self.restricted
        {
            return Ok(Image::default());
        }
        let (patch, page) = self.ruler_change(arg)?;
        let mut draft = EditSession::from_document(self.edit.document().clone());
        let range = self.cursor.range;
        if let Some((index, setup)) = page {
            draft.set_page_setup(index..=index, setup)?;
        } else if self.multiple() {
            // A disjoint selection may include cells and skip body paragraphs.
            for piece in self.pieces().iter() {
                draft.format_cell_paragraph(piece.at, &patch)?;
            }
        } else if let Some(cell) = self.cursor.cell {
            draft.format_cell_paragraph((range.focus.block, Some(cell)), &patch)?;
        } else {
            draft.apply_paragraph_format(range.anchor.block, range.focus.block, &patch)?;
        }
        let doc = draft.document();
        let mut layout = DocumentLayout::new(doc, true)?;
        let shown = self.shown();
        layout.ensure_page(doc, shown)?;
        let page = layout.page(shown).ok_or(AWAY)?;
        let mode = ui.global::<crate::PageView>().get_active();
        render(
            page,
            self.zoom as f32 * 0.0124,
            ui.window().scale_factor(),
            mode,
        )
        .map(|frame| frame.0)
    }

    fn ruler_change(&self, arg: &str) -> Result<RulerChange> {
        use paragraphs::BAD_INDENT;
        let mut fields = arg.split('|');
        let name = fields.next().unwrap_or_default();
        let raw = fields.next().unwrap_or_default();
        let value = || {
            raw.parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or(BAD_INDENT)
        };
        let mut patch = ParaFormatPatch::default();
        let [start, _, first] = self.paragraph()?.format.indent;
        match name {
            "top" | "right" | "bottom" | "left" => {
                if self.in_margin() {
                    return Err(AWAY);
                }
                let index = self.edit.section_of(self.cursor.range.focus.block);
                let mut setup = PageSetup::of(self.edit.section(index));
                let side = match name {
                    "top" => 0,
                    "right" => 1,
                    "bottom" => 2,
                    _ => 3,
                };
                setup.margins[side] = value()?.max(0.);
                return Ok((patch, Some((index, setup))));
            }
            "first" | "hanging" | "start" | "end" => {
                let v = value()?.clamp(-MAX_INDENT, MAX_INDENT);
                let (base, delta) = match name {
                    "first" => (start, v - start),
                    "hanging" => (v, start + first - v),
                    "start" => (v, first),
                    _ => {
                        patch.indents.end = Some(v);
                        return Ok((patch, None));
                    }
                };
                patch.indents.start = Some(base + delta.min(0.));
                patch.indents.first = Some(delta);
            }
            "all" => patch.tab = Some(TabEdit::ClearAll),
            "clear" => patch.tab = Some(TabEdit::Clear(value()?)),
            "set" => {
                let position = paragraphs::points(raw)
                    .filter(|v| (0.0..=2000.).contains(v))
                    .ok_or(BAD_INDENT)?;
                let mut index = || {
                    fields
                        .next()
                        .and_then(|v| v.parse::<usize>().ok())
                        .ok_or(BAD_INDENT)
                };
                let alignment = *KINDS.get(index()?).ok_or(BAD_INDENT)?;
                let leader = *LEADERS.get(index()?).ok_or(BAD_INDENT)?;
                let previous = fields
                    .next()
                    .and_then(|v| v.parse::<f32>().ok())
                    .filter(|v| *v >= 0.);
                patch.tab = Some(TabEdit::Set {
                    previous,
                    stop: TabStop {
                        position,
                        alignment,
                        leader,
                    },
                });
            }
            _ => return Err(BAD_INDENT),
        }
        Ok((patch, None))
    }
}

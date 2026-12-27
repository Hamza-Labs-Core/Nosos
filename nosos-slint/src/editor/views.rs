// SPDX-License-Identifier: MPL-2.0
use super::*;
use nosos_core::{Border, BorderStyle, Section};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ViewMode {
    #[default]
    Print,
    Reading,
    Web,
    Draft,
}
impl ViewMode {
    pub(super) fn continuous(self) -> bool {
        matches!(self, Self::Web | Self::Draft)
    }
    fn project(self, source: &Document, width: f32) -> Document {
        let mut doc = source.clone();
        let breaks: Vec<_> = doc.sections.iter().map(|(end, _)| *end).collect();
        doc.sections.clear();
        doc.design = Default::default();
        doc.section = Section {
            width: width.clamp(140., 1584.),
            height: 1024.,
            rtl: source.section.rtl,
            margins: [0., 14., 0., 14.],
            header_distance: 0.,
            footer_distance: 0.,
            ..Default::default()
        };
        // Keep both block indices and UTF-8 byte offsets stable for editing.
        for (at, block) in doc.blocks.iter_mut().enumerate() {
            let page = matches!(block, Block::Break);
            if page {
                *block = Block::Paragraph(Box::default());
            }
            if let Block::Paragraph(p) = block {
                let f = &mut p.format;
                let section = breaks.binary_search(&at).is_ok();
                let rule = |section: bool| {
                    Some(Border {
                        style: if section {
                            BorderStyle::Double
                        } else {
                            BorderStyle::Dashed
                        },
                        width: 1.,
                        color: [92, 113, 144],
                        space: 2.,
                    })
                };
                if self == Self::Draft {
                    if page || section || f.page_break {
                        Arc::make_mut(f.frame.get_or_insert_default()).borders[0] = rule(section);
                    }
                    if f.break_after {
                        Arc::make_mut(f.frame.get_or_insert_default()).borders[2] = rule(false);
                    }
                }
                f.page_break = false;
                f.break_after = false;
                f.keep = false;
                f.keep_lines = false;
                f.widow_control = Some(false);
                for run in &mut p.runs {
                    if run.text.contains(['\u{c}', '\u{b}']) {
                        if self == Self::Draft {
                            Arc::make_mut(f.frame.get_or_insert_default()).borders[2] = rule(false);
                        }
                        run.text = run.text.replace(['\u{c}', '\u{b}'], "\n");
                    }
                }
            }
        }
        doc
    }
}
fn turn(rtl: bool, right: bool) -> i32 {
    if right == rtl {
        -1
    } else {
        1
    }
}
impl EditorController {
    pub(super) fn view_layout(
        &self,
        mode: ViewMode,
        zoom: i32,
        hidden: bool,
    ) -> Result<DocumentLayout> {
        let source = self.edit.document();
        if !mode.continuous() {
            return init_visible(source, hidden);
        }
        let width = self.flow.window_width();
        let pad = if width < 850. { 26. } else { 74. };
        let points = (width - pad) / (zoom as f32 * flow::SCALE);
        let copy = mode.project(source, points);
        let mut layout = init_visible(&copy, hidden)?;
        layout.trim_continuous();
        Ok(layout)
    }
    pub(super) fn change_view(&mut self, mode: ViewMode, zoom: i32) -> Result<()> {
        if self.in_margin() {
            self.close_margin()?;
        }
        let layout = self.view_layout(mode, zoom, self.show_hidden)?;
        if layout.layout_stopped() {
            return Err("Edit exceeds layout limits. The document is unchanged.");
        }
        tracing::debug!(?mode, zoom, pages = layout.pages().len(), "editor view");
        self.layout = layout;
        self.zoom = zoom;
        self.mode = mode;
        self.frame = None;
        self.flow.forget();
        self.preview = None;
        self.viewed = None;
        self.found = None;
        Ok(())
    }
    pub(super) fn choose_view(&mut self, which: &str) -> Result<()> {
        let mode = match which {
            "print" => ViewMode::Print,
            "reading" => ViewMode::Reading,
            "web" => ViewMode::Web,
            "draft" => ViewMode::Draft,
            _ => return Err("unknown command"),
        };
        let normal = self.before_reading.unwrap_or(self.zoom);
        let reading = mode == ViewMode::Reading;
        self.change_view(mode, if reading { normal.max(140) } else { normal })?;
        self.before_reading = reading.then_some(normal);
        self.flow.single_column();
        self.log_feature("view changed");
        Ok(())
    }
    pub(super) fn turn_reading(&mut self, ui: &EditorWindow, right: bool) -> Result<()> {
        let delta = turn(self.right_to_left(), right);
        let at = (ui.get_view_page() + delta).clamp(0, self.page_count().saturating_sub(1) as i32);
        self.command(ui, "page", &at.to_string())
    }
    pub(super) fn typography(&mut self, arg: &str) -> Result<()> {
        use nosos_core::typography::{Change, Warp};
        let change = match arg {
            "outline" => Change::Outline,
            "shadow" => Change::Shadow,
            "glow" => Change::Glow,
            "reflection" => Change::Reflection,
            "gradient" => Change::Gradient,
            "clear" => Change::Clear,
            "normal" => Change::RemoveArt,
            "arch" | "wave" | "inflate" | "slant" | "circle" | "plain" => {
                Change::Warp(Warp::named(arg))
            }
            "lining" | "oldStyle" => Change::OldStyle(arg == "oldStyle"),
            "tabular" | "proportional" => Change::Tabular(arg == "tabular"),
            _ if arg.starts_with("ss") => {
                Change::Set(arg[2..].parse().map_err(|_| "unknown command")?)
            }
            _ => Change::Ligatures(
                nosos_text::Features::ligature_bits(arg).ok_or("unknown command")?,
            ),
        };
        tracing::debug!(?change, "apply typography");
        self.log_feature("typography");
        self.restyle(
            RunFormatPatch {
                typography: Some(change),
                ..Default::default()
            },
            Default::default(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arabic_turns_left_and_reflow_is_transient() {
        let mut doc = Document {
            section: Section {
                rtl: Some(true),
                ..Default::default()
            },
            ..Default::default()
        };
        doc.blocks.push(Block::Break);
        let before = write_docx(&doc).unwrap();
        assert_eq!(turn(true, true), -1);
        assert_eq!(turn(true, false), 1);
        assert_eq!(turn(false, true), 1);
        for mode in [ViewMode::Web, ViewMode::Draft] {
            let narrow = mode.project(&doc, 360.);
            let wide = mode.project(&doc, 640.);
            assert!(narrow.section.width < wide.section.width);
            let Block::Paragraph(rule) = &narrow.blocks[0] else {
                panic!("projected break")
            };
            assert_eq!(rule.format.frame.is_some(), mode == ViewMode::Draft);
            assert_eq!(doc.section.width, 612.);
            assert!(matches!(doc.blocks[0], Block::Break));
        }
        assert_eq!(before, write_docx(&doc).unwrap());
    }
}

// SPDX-License-Identifier: MPL-2.0
//! Editable cover paragraphs. Use the accent and type choices from Design.
use super::*;
use crate::Frame;

struct Cover {
    order: [usize; 4],
    before: [f32; 4],
    size: f32,
    centered: bool,
    rule: usize,
    banner: bool,
}

// Field order is title, subtitle, author, date. Spacing is a fraction of
// usable page height, leaving room for wrapped titles on smaller pages.
const COVERS: [Cover; 6] = [
    Cover {
        order: [0, 1, 2, 3],
        before: [0.16, 0.02, 0.30, 0.01],
        size: 38.,
        centered: false,
        rule: 2,
        banner: false,
    },
    Cover {
        order: [3, 0, 1, 2],
        before: [0.04, 0.21, 0.01, 0.22],
        size: 34.,
        centered: true,
        rule: 0,
        banner: false,
    },
    Cover {
        order: [0, 1, 3, 2],
        before: [0.07, 0.03, 0.39, 0.01],
        size: 36.,
        centered: false,
        rule: 3,
        banner: true,
    },
    Cover {
        order: [2, 3, 0, 1],
        before: [0.03, 0.01, 0.38, 0.02],
        size: 42.,
        centered: false,
        rule: 0,
        banner: false,
    },
    Cover {
        order: [1, 0, 2, 3],
        before: [0.18, 0.03, 0.18, 0.02],
        size: 36.,
        centered: true,
        rule: 2,
        banner: true,
    },
    Cover {
        order: [3, 2, 0, 1],
        before: [0.09, 0.01, 0.26, 0.03],
        size: 40.,
        centered: false,
        rule: 3,
        banner: false,
    },
];

impl EditSession {
    pub fn insert_cover(&mut self, style: usize, rtl: bool) -> Result<()> {
        let design = COVERS.get(style).ok_or("unsupported document design")?;
        let section = self.section(0);
        let height = section.height - section.margins[0] - section.margins[2];
        let field = |name: &str| {
            self.doc
                .field_properties
                .get(name)
                .map(String::as_str)
                .filter(|s| !s.trim().is_empty())
        };
        let author = author();
        let title = self.doc.blocks.iter().find_map(|b| match b {
            Block::Paragraph(p)
                if p.format.heading == 1 || p.format.style_id.eq_ignore_ascii_case("Title") =>
            {
                self::text(p)
            }
            _ => None,
        });
        let subtitle = self.doc.blocks.iter().find_map(|b| match b {
            Block::Paragraph(p) if p.format.style_id.eq_ignore_ascii_case("Subtitle") => {
                self::text(p)
            }
            _ => None,
        });
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let fields = [
            field("title").or(title.as_deref()).unwrap_or(if rtl {
                "عنوان المستند"
            } else {
                "Document title"
            }),
            field("subtitle")
                .or(field("subject"))
                .or(subtitle.as_deref())
                .unwrap_or(if rtl {
                    "العنوان الفرعي"
                } else {
                    "Subtitle"
                }),
            field("author").unwrap_or(if rtl && &*author == NO_AUTHOR {
                "المؤلف"
            } else {
                &author
            }),
            field("date")
                .or(field("created"))
                .unwrap_or(&today)
                .split('T')
                .next()
                .unwrap_or(&today),
        ];
        let accent = crate::patch::design::cover_accent(style);
        let mut blocks = Vec::new();
        for (i, key) in design.order.into_iter().enumerate() {
            let main = key == 0;
            let size = [design.size, 19., 14., 12.][key];
            let banner = main && design.banner;
            let mut frame = Frame {
                fill: banner.then_some(accent),
                ..Default::default()
            };
            if main && !banner {
                let edge = if rtl && design.rule == 3 {
                    1
                } else {
                    design.rule
                };
                frame.borders[edge] = Some(Border {
                    style: BorderStyle::Single,
                    width: 3.,
                    space: 8.,
                    color: accent,
                });
            }
            let mut value = fields[key].to_owned();
            if rtl && key == 3 {
                value = digits(&value, true);
            }
            let mut p = tools::plain_paragraph(&value, rtl);
            p.format.align = if design.centered {
                "center"
            } else if style == 3 && !main && key != 1 {
                "right"
            } else {
                "left"
            }
            .into();
            p.format.spacing = [Some(design.before[i] * height), Some(6.), Some(-1.15)];
            p.format.frame = main.then(|| Arc::new(frame));

            for r in &mut p.runs {
                let f = &mut r.format;
                f.size = Some(size);
                f.cs_size = Some(size);
                f.bold = main || key == 2;
                f.cs_bold = Some(f.bold);
                f.color = Some(if banner {
                    [255; 3]
                } else if main || key == 3 {
                    accent
                } else {
                    [37, 51, 72]
                });
                f.font = if rtl {
                    "Traditional Arabic"
                } else if design.centered {
                    "Cambria"
                } else {
                    "Calibri"
                }
                .into();
                f.cs_font = "Traditional Arabic".into();
                f.western_font = f.font.clone();
            }
            blocks.push(Block::Paragraph(Box::new(p)));
        }
        blocks.push(Block::Break);
        tracing::info!(style, rtl, "inserting cover page");
        self.replace_blocks(0..0, blocks)
    }
}

fn text(p: &Paragraph) -> Option<String> {
    let s: String = p
        .runs
        .iter()
        .filter(|r| !r.format.generated_marker)
        .map(|r| r.text.as_str())
        .collect();
    (!s.trim().is_empty()).then_some(s)
}

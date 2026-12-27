// SPDX-License-Identifier: MPL-2.0
//! Editable drawing content shares a paragraph mark, geometry, undo history
//! and wrapping with pictures. The source bitmap is never a rendered preview.
use crate::*;
mod office;
mod paint;
mod read;
pub(crate) use office::{graphic_data, ink_choice, Part};
pub(crate) use read::read_art;
#[cfg(test)]
mod tests;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Recolor {
    #[default]
    Original,
    Gray,
    Sepia,
    Washout,
    Duotone(Color, Color),
}

/// DrawingML units: 1000ths of a percent and 60000ths of a degree.
/// Cropping is ordered left, top, right, bottom. Border width is in points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effects {
    pub crop: [i32; 4],
    pub rotation: i32,
    pub brightness: i32,
    pub contrast: i32,
    pub recolor: Recolor,
    pub border: Option<(Color, f32)>,
    pub rounded: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Artwork {
    Shape(Shape),
    Chart(Chart),
    Diagram(Diagram),
    Ink(Vec<Ink>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ink {
    pub points: Vec<[f32; 2]>,
    pub color: Color,
    pub width: f32,
    pub highlighter: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    pub style: Preset,
    pub text: String,
    pub rtl: bool,
}
impl Shape {
    pub fn new(geometry: &str, text: &str, rtl: bool) -> Self {
        Self {
            style: Preset {
                geometry: geometry.into(),
                fill: (geometry != "line").then_some([219, 234, 254]),
                stroke: Some(StrokeStyle {
                    color: [30, 64, 130],
                    width: 1.5,
                    dash: vec![],
                }),
            },
            text: text.into(),
            rtl,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Chart {
    pub kind: String,
    pub categories: Vec<String>,
    pub series: Vec<(String, Vec<f32>)>,
    pub rtl: bool,
}
impl Chart {
    /// Semicolon-separated category names, followed by one named series per row.
    pub fn read(kind: &str, table: &str, rtl: bool) -> Option<Self> {
        if !matches!(kind, "bar" | "column" | "line" | "area" | "pie") || table.len() > 32768 {
            return None;
        }
        let mut rows = table.trim().lines();
        let categories: Vec<_> = rows
            .next()?
            .split(';')
            .map(|s| s.trim().to_owned())
            .collect();
        if categories.len() > 128 || categories.iter().any(String::is_empty) {
            return None;
        }
        let mut series = vec![];
        for row in rows {
            let mut cells = row.split(';').map(str::trim);
            let name = cells.next()?;
            let values: Vec<_> = cells
                .map(|v| v.parse::<f32>().ok().filter(|v| v.abs() <= 1e12))
                .collect::<Option<_>>()?;
            if name.is_empty() || values.len() != categories.len() || series.len() >= 16 {
                return None;
            }
            series.push((name.to_owned(), values));
        }
        (!series.is_empty()).then(|| Self {
            kind: kind.into(),
            categories,
            series,
            rtl,
        })
    }
    pub fn table(&self) -> String {
        let mut table = self.categories.join(";");
        for (name, values) in &self.series {
            table.push('\n');
            table.push_str(name);
            for value in values {
                table.push(';');
                table.push_str(&value.to_string());
            }
        }
        table
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Diagram {
    pub nodes: Vec<(Rect, Shape)>,
    pub editable: bool,
    /// Parent and child indices for an uncached hierarchy.
    pub(crate) connectors: Vec<(usize, usize)>,
    pub(crate) sources: Vec<(String, Vec<usize>)>,
}
impl Diagram {
    /// Apply one line per labeled node as a single edit. Decorative shapes
    /// have no backing label and must keep their position in the drawing.
    pub fn with_labels(&self, text: &str) -> Option<Self> {
        if !self.editable {
            return None;
        }
        let mut edited = self.clone();
        let mut labels = text.lines();
        for (i, (_, node)) in self.nodes.iter().enumerate() {
            if node.text.is_empty() {
                continue;
            }
            let label = labels.next().filter(|s| !s.trim().is_empty())?;
            if !edited.set_text(i, label.to_owned()) {
                return None;
            }
        }
        labels.next().is_none().then_some(edited)
    }

    pub fn set_text(&mut self, index: usize, text: String) -> bool {
        if !self.editable || text.len() > 4096 {
            return false;
        }
        let Some((_, shape)) = self.nodes.get_mut(index) else {
            return false;
        };
        shape.text = text;
        true
    }
}
impl Artwork {
    pub fn picture(self, width: f32, height: f32) -> Picture {
        let alt = match &self {
            Self::Shape(s) => s.text.clone(),
            Self::Chart(c) => c
                .series
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            Self::Diagram(d) => d
                .nodes
                .iter()
                .map(|(_, s)| s.text.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            Self::Ink(_) => "Ink / حبر".into(),
        };
        Picture {
            art: Some(self.into()),
            width,
            height,
            alt: alt.into(),
            ..Default::default()
        }
    }
}
impl Picture {
    pub(crate) fn item(&self, r: Rect) -> Item {
        if let Some(art) = &self.art {
            return Item::Drawing(r, art.clone());
        }
        match &self.data {
            Some(data) if self.effects != Effects::default() => {
                Item::Adjusted(r, data.clone(), self.effects.clone().into())
            }
            _ => Item::Image(r, self.data.clone()),
        }
    }
}

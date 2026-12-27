// SPDX-License-Identifier: MPL-2.0
//! The look of the mark of a list item. As in Word it is that of the paragraph
//! mark (`w:pPr/w:rPr`), under what the level of the list says.
use crate::{
    edit::{fonts, RunFormatPatch},
    Color, Format, ListLevel, ListStyle, Paragraph, Run, SymbolFont,
};
use std::sync::Arc;

/// What the paragraph mark says for itself. The rest is as its paragraph.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarkLook {
    /// A color, or the automatic one, and what the theme of the file calls it.
    pub color: Option<(Option<Color>, Option<Arc<str>>)>,
    pub size: Option<f32>,
    pub cs_size: Option<f32>,
    pub bold: Option<bool>,
    pub cs_bold: Option<bool>,
    pub italic: Option<bool>,
    pub cs_italic: Option<bool>,
    /// The fonts, by script: `ascii`, `hAnsi` and `cs`.
    pub fonts: [Option<Arc<str>>; 3],
}

impl MarkLook {
    /// For a [`Format`]: nothing where all is as in the paragraph.
    pub(crate) fn kept(self) -> Option<Arc<Self>> {
        (self != Self::default()).then(|| Arc::new(self))
    }

    pub(crate) fn apply_to(&self, f: &mut Format) {
        if let Some((color, name)) = &self.color {
            f.color = *color;
            let named = color.zip(name.clone());
            if named.is_some() || f.color_in_theme().is_some() {
                Arc::make_mut(f.theme.get_or_insert_default()).color = named
            }
        }
        if let Some(bold) = self.bold {
            f.bold = bold;
            f.bold_set = true
        }
        f.italic = self.italic.unwrap_or(f.italic);
        f.size = self.size.or(f.size);
        f.cs_size = self.cs_size.or(f.cs_size);
        f.cs_bold = self.cs_bold.or(f.cs_bold);
        f.cs_italic = self.cs_italic.or(f.cs_italic);
        for (own, font) in self
            .fonts
            .iter()
            .zip([&mut f.font, &mut f.western_font, &mut f.cs_font])
        {
            if let Some(own) = own {
                *font = own.clone()
            }
        }
    }

    /// The elements that say it, without the fonts, in schema order, each with
    /// its attributes or nothing where it is not said.
    pub(crate) fn elements(&self) -> [(&'static str, Option<String>); 7] {
        let val = |value: &dyn std::fmt::Display| format!(" w:val=\"{value}\"");
        let toggle = |on: Option<bool>| on.map(|on| val(&u8::from(on)));
        let half = |size: Option<f32>| {
            let size = size.filter(|v| v.is_finite());
            size.map(|v| val(&((v.clamp(crate::SIZES[0], crate::SIZES[1]) * 2.).round() as u32)))
        };
        let color = self.color.as_ref().map(|c| match c {
            (_, Some(name)) => name.to_string(),
            (Some([r, g, b]), _) => val(&format!("{r:02X}{g:02X}{b:02X}")),
            _ => val(&"auto"),
        });
        [
            ("b", toggle(self.bold)),
            ("bCs", toggle(self.cs_bold)),
            ("i", toggle(self.italic)),
            ("iCs", toggle(self.cs_italic)),
            ("color", color),
            ("sz", half(self.size)),
            ("szCs", half(self.cs_size)),
        ]
    }

    /// The properties of the paragraph mark in a new file.
    pub(crate) fn xml(&self) -> String {
        let mut out = String::from("<w:rPr>");
        if self.fonts.iter().any(Option::is_some) {
            out.push_str("<w:rFonts");
            for (key, font) in ["ascii", "hAnsi", "cs"].into_iter().zip(&self.fonts) {
                if let Some(font) = font {
                    out.push_str(&format!(" w:{key}=\""));
                    crate::write::escape_xml_attr(font, &mut out);
                    out.push('"')
                }
            }
            out.push_str("/>")
        }
        for (tag, value) in self.elements() {
            // A new file has no theme: a color is written as it is for text.
            let plain = match self.color {
                Some((Some([r, g, b]), _)) if tag == "color" => {
                    Some(format!(" w:val=\"{r:02X}{g:02X}{b:02X}\""))
                }
                _ => None,
            };
            if let Some(attributes) = plain.or(value) {
                out.push_str(&format!("<w:{tag}{attributes}/>"))
            }
        }
        out + "</w:rPr>"
    }
}

/// The color of text, and its name in the theme.
pub(crate) fn ink(f: &Format) -> (Option<Color>, Option<Arc<str>>) {
    (f.color, f.color_in_theme().map(Arc::from))
}

/// The format of the mark of an item: that of its paragraph, what the
/// paragraph mark says, and what the level of its list says.
pub(crate) fn mark_format(paragraph: &Format, level: Option<&ListLevel>) -> Format {
    let mut f = paragraph.clone();
    f.generated_marker = true;
    f.graphics = None;
    if let Some(look) = &paragraph.mark {
        look.apply_to(&mut f)
    }
    if let Some(level) = level {
        f.marker_alignment = level.alignment;
        f.text_scale = level.text_scale.or(f.text_scale);
        if !level.font.is_empty() {
            f.font = level.font.clone();
            f.western_font = level.font.clone();
        }
        let own = MarkLook {
            color: level.color.map(|color| (color, None)),
            size: level.size,
            cs_size: level.cs_size,
            bold: level.bold,
            cs_bold: level.cs_bold,
            italic: level.italic,
            cs_italic: level.cs_italic,
            fonts: Default::default(),
        };
        own.apply_to(&mut f)
    }
    f
}

/// The text of an item that its mark can look like. Links and tracked changes
/// have colors of their own.
fn texts(runs: &[Run]) -> impl Iterator<Item = &Format> {
    let plain = |r: &&Run| {
        let f = &r.format;
        !f.generated_marker
            && r.picture.is_none()
            && f.object == 0
            && f.link.is_none()
            && f.change.is_none()
            // Its letters are signs.
            && f.symbol.is_none()
            && fonts(f).iter().all(|name| SymbolFont::named(name).is_none())
            && !r.text.trim().is_empty()
    };
    runs.iter().filter(plain).map(|r| &r.format)
}

/// Whether an item has text for its mark to look like.
pub(crate) fn has_text(runs: &[Run]) -> bool {
    texts(runs).next().is_some()
}

/// Give the mark of an item the look all of its text has. What differs within
/// the text stays as it was. The mark of an item without text keeps the look
/// it was given.
///
/// With `only`, that is for what it changes.
pub(crate) fn dress(
    para: &mut Paragraph,
    lists: &crate::write::Lists,
    only: Option<&RunFormatPatch>,
) {
    let changes = |part: fn(&RunFormatPatch) -> bool| only.is_none_or(part);
    let Some(at) = para.runs.iter().position(|r| r.format.generated_marker) else {
        return;
    };
    let mut look = para.format.mark.as_deref().cloned().unwrap_or_default();
    let level = lists.get(&para.format.list);
    let level = level.map(|l: &ListStyle| &l.levels[para.format.level.min(8)]);
    {
        let own = [&para.runs[at].format];
        let mut all: Vec<&Format> = texts(&para.runs).collect();
        // Without text, only what was changed on the mark itself counts, and
        // not what the level of its list says.
        let on_mark = all.is_empty();
        if on_mark {
            all.extend(own)
        }
        let base = &para.format;
        let now = mark_format(base, level.filter(|_| on_mark));
        // The value all of the text has, where the paragraph has another.
        macro_rules! shared {
            ($part:expr, $field:ident, $value:expr) => {{
                let value = $value;
                let first = value(all[0]);
                let other = first != value(&now);
                if changes($part) && other && all.iter().all(|f| value(f) == first) {
                    look.$field = if first == value(base) { None } else { first }
                }
            }};
        }
        let colors = |p: &RunFormatPatch| p.color.is_some() || p.theme_color.is_some();
        let sizes = |p: &RunFormatPatch| {
            p.size.is_some() || p.latin_size.is_some() || p.cs_size.is_some() || p.size_by.is_some()
        };
        let weights = |p: &RunFormatPatch| p.bold.is_some();
        let slants = |p: &RunFormatPatch| p.italic.is_some();
        shared!(colors, color, |f: &Format| Some(ink(f)));
        shared!(sizes, size, |f: &Format| f.size);
        shared!(sizes, cs_size, |f: &Format| f.cs_size);
        shared!(weights, bold, |f: &Format| Some(f.bold));
        shared!(weights, cs_bold, |f: &Format| f.cs_bold);
        shared!(slants, italic, |f: &Format| Some(f.italic));
        shared!(slants, cs_italic, |f: &Format| f.cs_italic);
        if changes(|p| p.font.is_some() || p.cs_font.is_some()) {
            for (i, own) in look.fonts.iter_mut().enumerate() {
                let first = fonts(all[0])[i];
                // Signs stay in their font, whatever the text is in.
                let signs = own.as_ref().is_some_and(|f| SymbolFont::named(f).is_some());
                let same = signs || first == fonts(&now)[i];
                if !same && all.iter().all(|f| fonts(f)[i] == first) {
                    let other = !first.is_empty() && first != fonts(base)[i];
                    *own = other.then(|| first.clone())
                }
            }
        }
    }
    if para.format.mark.as_ref().and_then(|m| m.size) != look.size {
        para.format.para_mark_size = look.size
    }
    para.format.mark = look.kept();
    para.runs[at].format = mark_format(&para.format, level)
}

/// Take the look a paragraph without text was given away, for a style: the
/// style says how its text will look.
pub(crate) fn plain(para: &mut Paragraph, lists: &crate::write::Lists) {
    let written = |r: &Run| !r.format.generated_marker && !r.text.trim().is_empty();
    if para.runs.iter().any(written) || para.format.mark.take().is_none() {
        return;
    }
    para.format.para_mark_size = None;
    let level = lists.get(&para.format.list);
    let level = level.map(|l: &ListStyle| &l.levels[para.format.level.min(8)]);
    if let Some(at) = para.runs.iter().position(|r| r.format.generated_marker) {
        para.runs[at].format = mark_format(&para.format, level)
    }
}

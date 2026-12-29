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
    /// What the theme of the file calls these fonts.
    pub theme_fonts: [Option<Arc<str>>; 3],
    /// What the character style of the mark (`w:rStyle`) says, under the rest.
    pub style: Option<Arc<MarkLook>>,
}

impl MarkLook {
    /// For a [`Format`]: nothing where all is as in the paragraph.
    pub(crate) fn kept(self) -> Option<Arc<Self>> {
        (self != Self::default()).then(|| Arc::new(self))
    }

    /// What a style turned one format into.
    pub(crate) fn between(old: &Format, new: &Format) -> Self {
        let (mut names, mut in_theme) = <([Option<_>; 3], [Option<_>; 3])>::default();
        for i in 0..3 {
            let now = font_in(new, i);
            if now != font_in(old, i) && !now.0.is_empty() {
                (names[i], in_theme[i]) = (Some(now.0), now.1)
            }
        }
        Self {
            color: (ink(old) != ink(new)).then(|| ink(new)),
            size: new.size.filter(|_| old.size != new.size),
            cs_size: new.cs_size.filter(|_| old.cs_size != new.cs_size),
            bold: (old.bold != new.bold).then_some(new.bold),
            cs_bold: new.cs_bold.filter(|_| old.cs_bold != new.cs_bold),
            italic: (old.italic != new.italic).then_some(new.italic),
            cs_italic: new.cs_italic.filter(|_| old.cs_italic != new.cs_italic),
            fonts: names,
            theme_fonts: in_theme,
            style: None,
        }
    }

    /// The same look without a style: what the style says is said here.
    pub(crate) fn flat(&self) -> Self {
        let Some(style) = &self.style else {
            return self.clone();
        };
        let (mut fonts, mut theme_fonts) = (self.fonts.clone(), self.theme_fonts.clone());
        for i in 0..3 {
            if fonts[i].is_none() {
                fonts[i].clone_from(&style.fonts[i]);
                theme_fonts[i].clone_from(&style.theme_fonts[i])
            }
        }
        Self {
            color: self.color.clone().or_else(|| style.color.clone()),
            size: self.size.or(style.size),
            cs_size: self.cs_size.or(style.cs_size),
            bold: self.bold.or(style.bold),
            cs_bold: self.cs_bold.or(style.cs_bold),
            italic: self.italic.or(style.italic),
            cs_italic: self.cs_italic.or(style.cs_italic),
            fonts,
            theme_fonts,
            style: None,
        }
    }

    /// The same look for another file, which has other styles and another
    /// theme.
    pub(crate) fn unnamed(&self) -> Self {
        let flat = self.flat();
        Self {
            color: flat.color.map(|(color, _)| (color, None)),
            theme_fonts: Default::default(),
            ..flat
        }
    }

    pub(crate) fn apply_to(&self, f: &mut Format) {
        if let Some(style) = &self.style {
            style.apply_to(f)
        }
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
        for (i, (own, name)) in self.fonts.iter().zip(&self.theme_fonts).enumerate() {
            let Some(own) = own else { continue };
            *[&mut f.font, &mut f.western_font, &mut f.cs_font][i] = own.clone();
            if name.is_some() || f.theme.is_some() {
                Arc::make_mut(f.theme.get_or_insert_default()).fonts[i] =
                    name.clone().map(|name| (own.clone(), name))
            }
        }
    }

    /// The elements that say it, without the fonts and the style, in schema
    /// order, each with its attributes or nothing where it is not said.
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
        let look = self.flat();
        let mut out = String::from("<w:rPr>");
        if look.fonts.iter().any(Option::is_some) {
            out.push_str("<w:rFonts");
            for (key, font) in ["ascii", "hAnsi", "cs"].into_iter().zip(&look.fonts) {
                if let Some(font) = font {
                    out.push_str(&format!(" w:{key}=\""));
                    crate::write::escape_xml_attr(font, &mut out);
                    out.push('"')
                }
            }
            out.push_str("/>")
        }
        for (tag, value) in look.elements() {
            // A new file has no theme: a color is written as it is for text.
            let plain = match look.color {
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

/// The font of text for one script, and its name in the theme.
pub(crate) fn font_in(f: &Format, script: usize) -> (Arc<str>, Option<Arc<str>>) {
    let font = fonts(f)[script].clone();
    let name = f.theme.as_ref().and_then(|t| t.font(script, &font));
    let name = name.map(Arc::from);
    (font, name)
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
            ..Default::default()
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
        let now = mark_format(&para.format, level.filter(|_| on_mark));
        // What the mark has where it says nothing itself.
        let mut base = para.format.clone();
        if let Some(style) = &look.style {
            style.apply_to(&mut base)
        }
        let base = &base;
        // Text that is as its paragraph leaves the mark in its style, until
        // it is given another look.
        let plain = &para.format;
        // The value all of the text has, where the paragraph has another.
        macro_rules! shared {
            ($part:expr, $field:ident, $value:expr) => {{
                let value = $value;
                let first = value(all[0]);
                let styled = only.is_none() && look.$field.is_none() && first == value(plain);
                let other = first != value(&now) && !styled;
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
            let own = look.fonts.iter_mut().zip(&mut look.theme_fonts);
            for (i, (own, name)) in own.enumerate() {
                let first = font_in(all[0], i);
                // Signs stay in their font, whatever the text is in.
                let signs = own.as_ref().is_some_and(|f| SymbolFont::named(f).is_some());
                let styled = only.is_none() && own.is_none() && first.0 == *fonts(plain)[i];
                let shown = font_in(&now, i);
                // A font of its own is named as that of the text.
                let same = first.0 == shown.0 && (own.is_none() || first.1 == shown.1);
                if !(signs || styled || same) && all.iter().all(|f| font_in(f, i) == first) {
                    let other = !first.0.is_empty() && first != font_in(base, i);
                    (*own, *name) = if other {
                        (Some(first.0), first.1)
                    } else {
                        (None, None)
                    }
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

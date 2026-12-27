// SPDX-License-Identifier: MPL-2.0
//! Local style properties. Missing properties continue to follow the base.
use super::*;
use crate::Styles;

const ORDER: &[&str] = &[
    "name",
    "aliases",
    "basedOn",
    "next",
    "link",
    "autoRedefine",
    "hidden",
    "uiPriority",
    "semiHidden",
    "unhideWhenUsed",
    "qFormat",
    "locked",
    "personal",
    "personalCompose",
    "personalReply",
    "rsid",
    "pPr",
    "rPr",
    "tblPr",
    "trPr",
    "tcPr",
    "tblStylePr",
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleDefinition {
    pub name: String,
    pub character: bool,
    pub based_on: String,
    pub next: String,
    /// Zero is body text, 1..=9 are heading levels.
    pub outline: Option<u8>,
    pub align: String,
    pub bidi: Option<bool>,
    /// Points before and after. A negative line value is a multiple.
    pub spacing: [Option<f32>; 3],
    pub indent: [Option<f32>; 3],
    pub latin: String,
    pub arabic: String,
    pub size: Option<f32>,
    pub cs_size: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub color: Option<crate::Color>,
}

fn child<'a>(n: Node<'a>, key: &str) -> Option<Node<'a>> {
    n.children()
        .find(|c| c.has_tag_name((n.tag_name().namespace().unwrap_or_default(), key)))
}
fn val<'a>(n: Node<'a>, key: &str) -> &'a str {
    child(n, key).map_or("", |v| attribute(v, "val"))
}
fn local(n: Node<'_>) -> StyleDefinition {
    let p = child(n, "pPr");
    let r = child(n, "rPr");
    let font = |key| {
        r.and_then(|v| child(v, "rFonts"))
            .map_or("", |v| attribute(v, key))
    };
    let size = |key| {
        r.and_then(|v| val(v, key).parse::<f32>().ok())
            .map(|v| v / 2.)
    };
    let flag = |key| r.and_then(|v| child(v, key)).map(on);
    let number = |tag, key| {
        p.and_then(|v| child(v, tag))
            .and_then(|v| attribute(v, key).parse::<f32>().ok())
            .map(|v| v / 20.)
    };
    let auto = p
        .and_then(|v| child(v, "spacing"))
        .is_some_and(|n| matches!(attribute(n, "lineRule"), "" | "auto"));
    StyleDefinition {
        name: val(n, "name").into(),
        character: attribute(n, "type") == "character",
        based_on: val(n, "basedOn").into(),
        next: val(n, "next").into(),
        outline: p
            .and_then(|v| val(v, "outlineLvl").parse::<u8>().ok())
            .map(|v| if v >= 9 { 0 } else { v + 1 }),
        align: p.map_or("", |v| val(v, "jc")).into(),
        bidi: p.and_then(|v| child(v, "bidi")).map(on),
        spacing: [
            number("spacing", "before"),
            number("spacing", "after"),
            number("spacing", "line").map(|v| if auto { -v / 12. } else { v }),
        ],
        indent: [
            number("ind", "start").or(number("ind", "left")),
            number("ind", "end").or(number("ind", "right")),
            number("ind", "hanging")
                .map(|v| -v)
                .or(number("ind", "firstLine")),
        ],
        latin: if font("ascii").is_empty() {
            font("hAnsi")
        } else {
            font("ascii")
        }
        .into(),
        arabic: font("cs").into(),
        size: size("sz"),
        cs_size: size("szCs"),
        bold: flag("b"),
        italic: flag("i"),
        underline: r
            .and_then(|v| child(v, "u"))
            .map(|u| on(u) && attribute(u, "val") != "none"),
        color: r.and_then(|v| crate::parse::color(val(v, "color"))),
    }
}

pub(crate) fn read(styles: &Styles, id: &str) -> Result<StyleDefinition> {
    let tree = styles.tree()?;
    let root = tree.root_element();
    let n = root
        .children()
        .find(|n| name(*n) == "style" && attribute(*n, "styleId") == id)
        .ok_or("invalid style settings")?;
    let mut d = local(n);
    if d.name.is_empty() {
        d.name = id.into()
    }
    Ok(d)
}

impl StyleDefinition {
    pub fn match_selection(&mut self, p: &Format, r: &Format) {
        self.latin = if r.font.is_empty() {
            &r.western_font
        } else {
            &r.font
        }
        .to_string();
        self.arabic = r.cs_font.to_string();
        self.size = r.size;
        self.cs_size = r.cs_size;
        self.color = r.color;
        self.bold = Some(r.bold);
        self.italic = Some(r.italic);
        self.underline = Some(r.underline);
        if !self.character {
            self.align = p.align.to_string();
            self.bidi = p.bidi;
            self.spacing = p.spacing;
            self.indent = p.indent.map(Some);
            self.outline = Some(if p.heading <= 9 { p.heading } else { 0 });
        }
    }

    fn validate(&self, old: &Self) -> Result<()> {
        if self.name.trim().is_empty()
            || [&self.name, &self.latin, &self.arabic]
                .iter()
                .any(|s| s.chars().count() > 255 || s.chars().any(char::is_control))
            || self.outline.is_some_and(|n| n > 9)
            || self.align != old.align
                && !matches!(
                    self.align.as_str(),
                    "" | "left" | "right" | "center" | "both" | "start" | "end" | "distribute"
                )
            || [self.size, self.cs_size]
                .into_iter()
                .flatten()
                .any(|v| !(1.0..=1638.).contains(&v) || (v * 2.).fract() != 0.)
            || self
                .indent
                .into_iter()
                .flatten()
                .any(|v| !(-2000.0..=2000.).contains(&v))
            || self.spacing.iter().enumerate().any(|(i, v)| {
                v.is_some_and(|v| {
                    !((0.0..=1000.).contains(&v) || i == 2 && (-10.0..=-0.1).contains(&v))
                })
            })
        {
            return Err("invalid style settings");
        }
        Ok(())
    }

    fn changes(&self, old: &Self) -> (Vec<Op>, Vec<Op>, Vec<Op>) {
        let mut style = vec![];
        for (tag, a, b) in [
            ("name", &self.name, &old.name),
            ("basedOn", &self.based_on, &old.based_on),
            ("next", &self.next, &old.next),
        ] {
            if a != b {
                style.push(if a.is_empty() {
                    Op::Remove(tag)
                } else {
                    Op::Attrs(tag, vec![("val", a.clone())], vec![])
                })
            }
        }
        let mut r = vec![];
        for (tag, a, b) in [
            ("b", self.bold, old.bold),
            ("bCs", self.bold, old.bold),
            ("i", self.italic, old.italic),
            ("iCs", self.italic, old.italic),
        ] {
            if a != b {
                r.push(a.map_or(Op::Remove(tag), |v| {
                    Op::Attrs(tag, vec![("val", u8::from(v).to_string())], vec![])
                }))
            }
        }
        if self.underline != old.underline {
            r.push(self.underline.map_or(Op::Remove("u"), |v| {
                Op::Attrs(
                    "u",
                    vec![("val", if v { "single" } else { "none" }.into())],
                    vec![],
                )
            }))
        }
        if self.color != old.color {
            r.push(self.color.map_or(Op::Remove("color"), |[a, b, c]| {
                Op::Attrs(
                    "color",
                    vec![("val", format!("{a:02X}{b:02X}{c:02X}"))],
                    vec!["themeColor", "themeTint", "themeShade"],
                )
            }))
        }
        for (tag, a, b) in [
            ("sz", self.size, old.size),
            ("szCs", self.cs_size, old.cs_size),
        ] {
            if a != b {
                r.push(a.map_or(Op::Remove(tag), |v| {
                    Op::Attrs(
                        tag,
                        vec![("val", ((v * 2.).round() as i32).to_string())],
                        vec![],
                    )
                }))
            }
        }
        let mut fonts = vec![];
        let mut gone = vec![];
        for (key, theme, a, b) in [
            ("ascii", "asciiTheme", &self.latin, &old.latin),
            ("hAnsi", "hAnsiTheme", &self.latin, &old.latin),
            ("cs", "cstheme", &self.arabic, &old.arabic),
        ] {
            if a != b {
                gone.extend([key, theme]);
                if !a.is_empty() {
                    fonts.push((key, a.clone()))
                }
            }
        }
        if !gone.is_empty() {
            r.push(Op::Attrs("rFonts", fonts, gone))
        }
        let mut p = vec![];
        if !self.character {
            if self.align != old.align {
                p.push(if self.align.is_empty() {
                    Op::Remove("jc")
                } else {
                    Op::val("jc", &self.align)
                })
            }
            if self.bidi != old.bidi {
                p.push(
                    self.bidi
                        .map_or(Op::Remove("bidi"), |v| Op::toggle("bidi", v)),
                )
            }
            if self.outline != old.outline {
                p.push(self.outline.map_or(Op::Remove("outlineLvl"), |v| {
                    Op::val("outlineLvl", &(if v == 0 { 9 } else { v - 1 }).to_string())
                }))
            }
            for (tag, values, was, keys) in [
                (
                    "spacing",
                    self.spacing,
                    old.spacing,
                    ["before", "after", "line"],
                ),
                (
                    "ind",
                    self.indent,
                    old.indent,
                    ["left", "right", "firstLine"],
                ),
            ] {
                let mut set = vec![];
                let mut gone = vec![];
                for (i, key) in keys.into_iter().enumerate() {
                    if values[i] == was[i] {
                        continue;
                    }
                    gone.push(key);
                    if tag == "spacing" {
                        gone.push(["beforeAutospacing", "afterAutospacing", "lineRule"][i]);
                        if i < 2 {
                            gone.push(["beforeLines", "afterLines"][i])
                        }
                    } else {
                        gone.push(["start", "end", "hanging"][i])
                    }
                    if let Some(v) = values[i] {
                        let line = key == "line";
                        if line {
                            set.push(("lineRule", if v < 0. { "auto" } else { "exact" }.into()))
                        }
                        let (key, scale) = if line && v < 0. {
                            (key, -240.)
                        } else if key == "firstLine" && v < 0. {
                            ("hanging", -20.)
                        } else {
                            (key, 20.)
                        };
                        set.push((key, ((v * scale).round() as i32).to_string()));
                    }
                }
                if !gone.is_empty() {
                    p.push(Op::Attrs(tag, set, gone))
                }
            }
        }
        (style, p, r)
    }
}

pub(crate) fn apply(
    doc: &Document,
    target: Option<(Arc<Styles>, Arc<str>)>,
    d: &StyleDefinition,
) -> Result<Document> {
    design::transform(doc, 0, 0, |bytes| {
        // A gallery style can be edited before it has ever been applied.
        let mut raw = std::str::from_utf8(bytes)
            .map_err(|_| "invalid style settings")?
            .to_owned();
        let id = if let Some((styles, id)) = &target {
            let tree = xml(bytes)?;
            if !tree
                .root_element()
                .children()
                .any(|n| name(n) == "style" && attribute(n, "styleId") == &**id)
            {
                let (_, element) = styles
                    .added()
                    .iter()
                    .find(|(key, _)| key == id)
                    .ok_or("invalid style settings")?;
                let ns = tree
                    .root_element()
                    .tag_name()
                    .namespace()
                    .ok_or("invalid style settings")?;
                raw = append(
                    bytes,
                    &element.replacen("<w:style ", &format!(r#"<w:style xmlns:w="{ns}" "#), 1),
                )?;
            }
            id.to_string()
        } else {
            String::new()
        };
        let tree = xml(raw.as_bytes())?;
        let root = tree.root_element();
        let ns = root
            .tag_name()
            .namespace()
            .ok_or("invalid style settings")?;
        let all: HashMap<_, _> = root
            .children()
            .filter(|n| n.has_tag_name((ns, "style")))
            .map(|n| (attribute(n, "styleId"), n))
            .collect();
        let current = if target.is_some() {
            Some(*all.get(id.as_str()).ok_or("invalid style settings")?)
        } else {
            None
        };
        let old = current.map(local).unwrap_or_default();
        d.validate(&old)?;
        let kind = if d.character {
            "character"
        } else {
            "paragraph"
        };
        if current.is_some_and(|n| {
            !matches!(attribute(n, "type"), "" | "paragraph" | "character")
                || d.character != old.character
        }) {
            return Err("invalid style settings");
        }
        if d.name != old.name
            && all
                .values()
                .any(|n| Some(*n) != current && val(*n, "name").eq_ignore_ascii_case(d.name.trim()))
        {
            return Err("style name already exists");
        }
        let mut seen = HashSet::new();
        let mut base = d.based_on.as_str();
        while !base.is_empty() {
            if base == id || !seen.insert(base) || seen.len() >= 24 {
                return Err("style inheritance cycle");
            }
            let n = *all.get(base).ok_or("invalid style settings")?;
            if attribute(n, "type") != kind && (d.character || !attribute(n, "type").is_empty()) {
                return Err("invalid style settings");
            }
            base = val(n, "basedOn");
        }
        if !d.next.is_empty()
            && (d.character
                || all
                    .get(d.next.as_str())
                    .is_none_or(|n| !matches!(attribute(*n, "type"), "" | "paragraph")))
        {
            return Err("invalid style settings");
        }
        let (mut ops, p, r) = d.changes(&old);
        for (tag, order, changes) in [("pPr", PPR.as_slice(), p), ("rPr", RPR.as_slice(), r)] {
            if changes.is_empty() {
                continue;
            }
            let body = property_list(
                &raw,
                ns,
                current.and_then(|n| child(n, tag)),
                tag,
                order,
                changes,
            );
            ops.push(if body.is_empty() {
                Op::Remove(tag)
            } else {
                Op::Put(tag, body)
            });
        }
        if let Some(n) = current {
            if n.lookup_namespace_uri(Some("w"))
                .is_some_and(|uri| uri != ns)
            {
                return Err("invalid style settings");
            }
            let mut element = property_list(&raw, ns, Some(n), "style", ORDER, ops);
            if n.lookup_namespace_uri(Some("w")).is_none() {
                element.insert_str(element_head(&element) - 1, &format!(r#" xmlns:w="{ns}""#))
            }
            Ok(splice(&raw, vec![(n.range(), element)]))
        } else {
            let taken: HashSet<_> = all.keys().map(|id| id.to_ascii_lowercase()).collect();
            let number = (1..)
                .find(|i| !taken.contains(&format!("nosos{i}")))
                .ok_or("invalid style settings")?;
            ops.push(Op::Put("qFormat", "<w:qFormat/>".into()));
            let header = format!(
                r#"<w:style xmlns:w="{ns}" w:type="{kind}" w:customStyle="1" w:styleId="Nosos{number}">"#
            );
            let element = property_list(&raw, ns, None, "style", ORDER, ops).replacen(
                "<w:style>",
                &header,
                1,
            );
            append(bytes, &element.replace("{}", "{&#125;"))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_values_do_not_flatten_inheritance() {
        let tree=xml(br#"<x:style xmlns:x="urn:word"><x:basedOn x:val="Base"/><x:pPr><x:bidi x:val="0"/><x:outlineLvl x:val="9"/></x:pPr><x:rPr><x:i x:val="0"/><x:szCs x:val="35"/></x:rPr></x:style>"#).unwrap();
        let d = local(tree.root_element());
        assert_eq!(d.based_on, "Base");
        assert_eq!((d.bidi, d.outline), (Some(false), Some(0)));
        assert_eq!((d.bold, d.italic), (None, Some(false)));
        assert_eq!((d.size, d.cs_size), (None, Some(17.5)));
        let (style, p, r) = d.changes(&d);
        assert!(style.is_empty() && p.is_empty() && r.is_empty());
    }

    #[test]
    fn changing_one_script_preserves_other_fonts_and_extensions() {
        let source = r#"<w:rPr xmlns:w="urn:word"><w:rFonts xmlns:x="urn:private" x:hint="keep" w:asciiTheme="minorHAnsi" w:cs="Old"><x:item/></w:rFonts></w:rPr>"#;
        let tree = xml(source.as_bytes()).unwrap();
        let before = StyleDefinition {
            arabic: "Old".into(),
            ..Default::default()
        };
        let after = StyleDefinition {
            arabic: "A & B".into(),
            ..before.clone()
        };
        let (_, _, r) = after.changes(&before);
        let result = property_list(
            source,
            "urn:word",
            Some(tree.root_element()),
            "rPr",
            &RPR,
            r,
        );
        assert_eq!(result, source.replace("Old", "A &amp; B"));
    }
}

// SPDX-License-Identifier: MPL-2.0
//! Optional run properties. None of the painting choices split shaping runs.
use crate::{write::hex_color, Color, Format};
use std::sync::Arc;

pub(crate) const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effects {
    pub outline: Option<(Color, f32)>,
    pub shadow: Option<(Color, [f32; 2])>,
    pub glow: Option<(Color, f32)>,
    pub reflection: Option<f32>,
    pub gradient: Option<[Color; 2]>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warp {
    Plain,
    Arch,
    Wave,
    Inflate,
    Slant,
    Circle,
}
impl Warp {
    pub fn named(name: &str) -> Self {
        match name {
            "arch" | "textArchUp" | "textArchDown" | "textArchUpPour" | "textArchDownPour"
            | "144" | "145" => Self::Arch,
            "wave" | "textWave1" | "textWave2" | "textWave4" | "textDoubleWave1" | "156"
            | "157" | "158" | "159" => Self::Wave,
            "inflate" | "textInflate" | "160" => Self::Inflate,
            "slant" | "textSlantUp" | "textSlantDown" | "172" | "173" => Self::Slant,
            "circle" | "textCircle" | "textCirclePour" | "146" | "150" => Self::Circle,
            _ => Self::Plain,
        }
    }
    fn preset(self) -> &'static str {
        match self {
            Self::Plain => "textPlain",
            Self::Arch => "textArchUp",
            Self::Wave => "textWave1",
            Self::Inflate => "textInflate",
            Self::Slant => "textSlantUp",
            Self::Circle => "textCircle",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Ruby {
    pub text: String,
    pub size: f32,
    pub raise: f32,
    pub align: Arc<str>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emphasis {
    Dot,
    Comma,
    Circle,
    UnderDot,
}
#[derive(Clone, Copy, Debug)]
pub enum Change {
    Outline,
    Shadow,
    Glow,
    Reflection,
    Gradient,
    Clear,
    Warp(Warp),
    RemoveArt,
    Ligatures(u8),
    OldStyle(bool),
    Tabular(bool),
    Set(u8),
}
impl Change {
    pub(crate) fn apply(self, f: &mut Format) {
        fn toggle<T>(v: &mut Option<T>, default: T) {
            *v = if v.is_some() { None } else { Some(default) };
        }
        match self {
            Self::Warp(w) => f.art = Some(w),
            Self::RemoveArt => f.art = None,
            Self::Ligatures(n) => f.features.ligatures = Some(n & 15),
            Self::OldStyle(on) => f.features.old_style = Some(on),
            Self::Tabular(on) => f.features.tabular = Some(on),
            Self::Set(i) => {
                if (1..=20).contains(&i) {
                    f.features.sets ^= 1 << (i - 1);
                }
            }
            Self::Clear => f.effects = None,
            effect => {
                let e = Arc::make_mut(f.effects.get_or_insert_default());
                match effect {
                    Self::Outline => toggle(&mut e.outline, ([24, 80, 152], 0.75)),
                    Self::Shadow => toggle(&mut e.shadow, ([130, 135, 145], [1.5, 1.5])),
                    Self::Glow => toggle(&mut e.glow, ([62, 180, 230], 3.)),
                    Self::Reflection => toggle(&mut e.reflection, 2.),
                    Self::Gradient => toggle(&mut e.gradient, [[10, 69, 145], [18, 186, 167]]),
                    _ => unreachable!(),
                }
                if *e == Effects::default() {
                    f.effects = None;
                }
            }
        }
    }
}
/// Emit only changed properties when patching. Untouched extensions retain
/// their original namespace prefixes, attributes, colours and child markup.
pub(crate) fn properties(
    old: &Format,
    f: &Format,
    mut emit: impl FnMut(&'static str, Option<String>),
) {
    let blank = Effects::default();
    let a = old.effects.as_deref().unwrap_or(&blank);
    let b = f.effects.as_deref().unwrap_or(&blank);
    let ext = |name: &str, attrs: &str, body: &str| {
        format!(r#"<w14:{name} xmlns:w14="{W14}"{attrs}>{body}</w14:{name}>"#)
    };
    let rgb = |c| format!(r#"<w14:srgbClr w14:val="{}"/>"#, hex_color(c));
    let emu = |p: f32| (p * 12700.).round() as i32;
    if a.outline != b.outline {
        emit(
            "textOutline",
            b.outline.map(|(c, w)| {
                ext(
                    "textOutline",
                    &format!(r#" w14:w="{}""#, emu(w)),
                    &format!("<w14:solidFill>{}</w14:solidFill>", rgb(c)),
                )
            }),
        );
    }
    if a.shadow != b.shadow {
        emit(
            "shadow",
            b.shadow.map(|(c, [x, y])| {
                ext(
                    "shadow",
                    &format!(
                        r#" w14:dist="{}" w14:dir="{}""#,
                        emu(x.hypot(y)),
                        (y.atan2(x).to_degrees().rem_euclid(360.) * 60000.) as i32
                    ),
                    &rgb(c),
                )
            }),
        );
    }
    if a.glow != b.glow {
        emit(
            "glow",
            b.glow
                .map(|(c, r)| ext("glow", &format!(r#" w14:rad="{}""#, emu(r)), &rgb(c))),
        );
    }
    if a.reflection != b.reflection {
        emit(
            "reflection",
            b.reflection.map(|d| {
                ext(
                    "reflection",
                    &format!(
                        r#" w14:dist="{}" w14:stA="45000" w14:endA="0" w14:sy="-100000""#,
                        emu(d)
                    ),
                    "",
                )
            }),
        );
    }
    if a.gradient != b.gradient {
        emit("textFill",b.gradient.map(|[top,bottom]|ext("textFill","",&format!(r#"<w14:gradFill><w14:gsLst><w14:gs w14:pos="0">{}</w14:gs><w14:gs w14:pos="100000">{}</w14:gs></w14:gsLst><w14:lin w14:ang="5400000"/></w14:gradFill>"#,rgb(top),rgb(bottom)))));
    }
    let (a, b) = (old.features, f.features);
    let form = |v: bool| if v { "oldStyle" } else { "lining" };
    let spacing = |v: bool| if v { "tabular" } else { "proportional" };
    for (name, before, now) in [
        ("ligatures", a.ligature_name(), b.ligature_name()),
        ("numForm", a.old_style.map(form), b.old_style.map(form)),
        ("numSpacing", a.tabular.map(spacing), b.tabular.map(spacing)),
    ] {
        if before != now {
            emit(
                name,
                now.map(|v| ext(name, &format!(r#" w14:val="{v}""#), "")),
            );
        }
    }
    if a.sets != b.sets {
        let entries: String = (1..=20)
            .filter(|id| b.sets & (1 << (id - 1)) != 0)
            .map(|id| format!(r#"<w14:stylisticSet w14:id="{id}" w14:val="1"/>"#))
            .collect();
        emit(
            "stylisticSets",
            (!entries.is_empty()).then(|| ext("stylisticSets", "", &entries)),
        );
    }
}
/// Both the new writer and the source patcher pass already escaped text.
pub(crate) fn drawing(warp: Warp, text: &str, id: u32) -> String {
    let preset = warp.preset();
    format!(
        r#"<w:drawing xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wp:inline><wp:extent cx="3048000" cy="914400"/><wp:docPr id="{id}" name="WordArt {id}"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:cNvSpPr txBox="1"/><wps:spPr><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></wps:spPr><wps:txbx><w:txbxContent><w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p></w:txbxContent></wps:txbx><wps:bodyPr><a:prstTxWarp prst="{preset}"><a:avLst/></a:prstTxWarp></wps:bodyPr></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing>"#
    )
}

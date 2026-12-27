// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::fmt::Write as _;
const WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
const CHART: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const INK: &str = "customXml";
pub(crate) struct Part {
    pub id: String,
    pub path: String,
    pub mime: &'static str,
    pub relationship: &'static str,
    pub bytes: Vec<u8>,
}
fn escaped(text: &str) -> String {
    let mut s = String::new();
    crate::write::escape_xml_text(text, &mut s);
    s
}
fn hex([r, g, b]: Color) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}
fn paint(c: Color) -> String {
    format!(
        r#"<a:solidFill><a:srgbClr val="{}"/></a:solidFill>"#,
        hex(c)
    )
}
pub(crate) fn border(b: Option<(Color, f32)>) -> String {
    b.map_or_else(
        || "<a:ln><a:noFill/></a:ln>".into(),
        |(c, w)| {
            format!(
                r#"<a:ln w="{}">{}</a:ln>"#,
                (w * 12700.).round() as i64,
                paint(c)
            )
        },
    )
}
impl Effects {
    pub(crate) fn blip(&self) -> String {
        let mut out = String::new();
        let (b, c) = (self.brightness, self.contrast);
        if b != 0 || c != 0 {
            let _ = write!(out, r#"<a:lum bright="{b}" contrast="{c}"/>"#);
        }
        match self.recolor {
            Recolor::Original => (),
            Recolor::Gray => out.push_str("<a:grayscl/>"),
            tone => {
                let (dark, light) = match tone {
                    Recolor::Sepia => ([58, 35, 17], [255, 241, 197]),
                    Recolor::Duotone(d, l) => (d, l),
                    _ => ([185; 3], [255; 3]),
                };
                let _ = write!(
                    out,
                    r#"<a:duotone><a:srgbClr val="{}"/><a:srgbClr val="{}"/></a:duotone>"#,
                    hex(dark),
                    hex(light)
                );
            }
        }
        out
    }
    pub(crate) fn crop_xml(&self) -> String {
        let [l, t, r, b] = self.crop;
        if self.crop == [0; 4] {
            return String::new();
        }
        format!(r#"<a:srcRect l="{l}" t="{t}" r="{r}" b="{b}"/>"#)
    }
    pub(crate) fn frame(&self) -> String {
        let geom = if self.rounded { "roundRect" } else { "rect" };
        format!(
            r#"<a:prstGeom prst="{geom}"><a:avLst/></a:prstGeom>{}"#,
            border(self.border)
        )
    }
}

pub(crate) fn graphic_data(art: &Artwork, id: &str, w: i64, h: i64, r: &str) -> Option<String> {
    match art {
        Artwork::Chart(_) => Some(format!(
            r#"<a:graphicData uri="{CHART}"><c:chart xmlns:c="{CHART}" xmlns:r="{r}" r:id="{id}"/></a:graphicData>"#
        )),
        Artwork::Shape(shape) => {
            let text_box = &*shape.style.geometry == "textBox";
            let geom = if text_box {
                "rect"
            } else {
                &shape.style.geometry
            };
            let mut safe = String::new();
            crate::write::escape_xml_attr(geom, &mut safe);
            let fill = shape.style.fill.map_or_else(|| "<a:noFill/>".into(), paint);
            let stroke = border(shape.style.stroke.as_ref().map(|s| (s.color, s.width)));
            let mut text = String::new();
            if text_box || !shape.text.is_empty() {
                text.push_str("<wps:txbx><w:txbxContent>");
                let dir = u8::from(shape.rtl);
                for para in shape.text.split('\n') {
                    let _ = write!(
                        text,
                        r#"<w:p><w:pPr><w:bidi w:val="{dir}"/><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:rtl w:val="{dir}"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                        escaped(para)
                    );
                }
                text.push_str("</w:txbxContent></wps:txbx>");
            }
            Some(format!(
                r#"<a:graphicData uri="{WPS}"><wps:wsp xmlns:wps="{WPS}"><wps:cNvSpPr txBox="{}"/><wps:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="{safe}"><a:avLst/></a:prstGeom>{fill}{stroke}</wps:spPr>{text}<wps:bodyPr wrap="square"/></wps:wsp></a:graphicData>"#,
                u8::from(text_box)
            ))
        }
        _ => None,
    }
}
/// Keep both branches in the same paragraph-relative frame. See MS-ODRAWXML
/// sections 2.1.4 (customXml relationship) and 2.2.7.6 (Word drawing).
pub(crate) fn ink_choice(id: &str, r: &str, fallback: &str, data: &str, w: i64, h: i64) -> String {
    let reference = format!(
        r#"<a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingInk"><w14:contentPart xmlns:r="{r}" r:id="{id}"><w14:xfrm><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></w14:xfrm></w14:contentPart></a:graphicData>"#
    );
    let primary = fallback.replacen(data, &reference, 1);
    format!(
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><mc:Choice Requires="w14">{primary}</mc:Choice><mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent>"#
    )
}
impl Chart {
    fn xml(&self) -> String {
        let element = match self.kind.as_str() {
            "line" => "lineChart",
            "area" => "areaChart",
            "pie" => "pieChart",
            _ => "barChart",
        };
        let mut out = format!(
            r#"<c:chartSpace xmlns:c="{CHART}" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:lang val="{}"/><c:chart><c:plotArea><c:layout/><c:{element}>"#,
            if self.rtl { "ar-SA" } else { "en-US" }
        );
        if element == "barChart" {
            let dir = if self.kind == "bar" { "bar" } else { "col" };
            let _ = write!(
                out,
                r#"<c:barDir val="{dir}"/><c:grouping val="clustered"/>"#
            );
        } else if element != "pieChart" {
            out.push_str(r#"<c:grouping val="standard"/>"#);
        }
        for (i, (name, values)) in self.series.iter().enumerate() {
            let _ = write!(
                out,
                r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/><c:tx><c:v>{}</c:v></c:tx><c:cat><c:strLit><c:ptCount val="{}"/>"#,
                escaped(name),
                self.categories.len()
            );
            for (j, label) in self.categories.iter().enumerate() {
                let _ = write!(
                    out,
                    r#"<c:pt idx="{j}"><c:v>{}</c:v></c:pt>"#,
                    escaped(label)
                );
            }
            let _ = write!(
                out,
                r#"</c:strLit></c:cat><c:val><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val="{}"/>"#,
                values.len()
            );
            for (j, v) in values.iter().enumerate() {
                let _ = write!(out, r#"<c:pt idx="{j}"><c:v>{v}</c:v></c:pt>"#);
            }
            out.push_str("</c:numLit></c:val></c:ser>");
        }
        let axes = element != "pieChart";
        if axes {
            out.push_str(r#"<c:axId val="1"/><c:axId val="2"/>"#);
        }
        let _ = write!(out, "</c:{element}>");
        if axes {
            for (axis, id, cross) in [("catAx", 1, 2), ("valAx", 2, 1)] {
                let horizontal = (id == 1) ^ (self.kind == "bar");
                let orientation = if horizontal && self.rtl {
                    "maxMin"
                } else {
                    "minMax"
                };
                let pos = if horizontal {
                    "b"
                } else if self.rtl {
                    "r"
                } else {
                    "l"
                };
                let _ = write!(
                    out,
                    r#"<c:{axis}><c:axId val="{id}"/><c:scaling><c:orientation val="{orientation}"/></c:scaling><c:axPos val="{pos}"/><c:crossAx val="{cross}"/></c:{axis}>"#
                );
            }
        }
        let _ = write!(
            out,
            r#"</c:plotArea><c:legend><c:legendPos val="b"/><c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr rtl="{}"/></a:p></c:txPr></c:legend></c:chart></c:chartSpace>"#,
            u8::from(self.rtl)
        );
        out
    }
}
impl Picture {
    /// Parts use the same suffix as their reference, with a separate namespace
    /// for the SVG so that both branches can be resolved independently.
    pub(crate) fn art_parts(&self, id: &str) -> Vec<Part> {
        match self.art.as_deref() {
            Some(Artwork::Chart(chart)) => vec![Part {
                id: id.into(),
                path: format!("word/charts/{id}.xml"),
                mime: "application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
                relationship: "chart",
                bytes: chart.xml().into_bytes(),
            }],
            Some(Artwork::Ink(strokes)) => {
                let (w, h) = (self.width, self.height);
                let mut ink = String::from(
                    r##"<ink xmlns="http://www.w3.org/2003/InkML"><definitions><context xml:id="ctx"><inkSource xml:id="pen"><traceFormat><channel name="X" type="decimal" units="pt"/><channel name="Y" type="decimal" units="pt"/></traceFormat></inkSource></context>"##,
                );
                let mut svg = format!(
                    r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">"#
                );
                for (i, s) in strokes.iter().enumerate() {
                    let color = hex(s.color);
                    let opacity = if s.highlighter { 0.4 } else { 1. };
                    let _ = write!(
                        ink,
                        r##"<brush xml:id="b{i}"><brushProperty name="color" value="#{color}"/><brushProperty name="width" value="{0}" units="pt"/><brushProperty name="height" value="{0}" units="pt"/><brushProperty name="transparency" value="{1}"/></brush>"##,
                        s.width,
                        if s.highlighter { 153 } else { 0 }
                    );
                    let _ = write!(
                        svg,
                        r##"<polyline fill="none" stroke="#{color}" stroke-width="{}" opacity="{opacity}" stroke-linecap="round" stroke-linejoin="round" points=""##,
                        s.width
                    );
                    for [x, y] in &s.points {
                        let _ = write!(svg, "{x},{y} ");
                    }
                    svg.push_str("\"/>");
                }
                ink.push_str("</definitions>");
                for (i, s) in strokes.iter().enumerate() {
                    let _ = write!(ink, r##"<trace contextRef="#ctx" brushRef="#b{i}">"##);
                    for (k, [x, y]) in s.points.iter().enumerate() {
                        if k > 0 {
                            ink.push(',')
                        }
                        let _ = write!(ink, "{x} {y}");
                    }
                    ink.push_str("</trace>");
                }
                ink.push_str("</ink>");
                svg.push_str("</svg>");
                vec![
                    Part {
                        id: id.into(),
                        path: format!("word/ink/{id}.xml"),
                        mime: "application/inkml+xml",
                        relationship: INK,
                        bytes: ink.into_bytes(),
                    },
                    Part {
                        id: format!("{id}Svg"),
                        path: format!("word/media/{id}.svg"),
                        mime: "image/svg+xml",
                        relationship: "image",
                        bytes: svg.into_bytes(),
                    },
                ]
            }
            _ => vec![],
        }
    }
}

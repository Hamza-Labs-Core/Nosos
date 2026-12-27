// SPDX-License-Identifier: MPL-2.0
//! A Word text frame, in twips. Paragraph borders live separately in Frame.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct TextFrame {
    pub drop_cap: String,
    pub lines: u8,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub h_space: u32,
    pub v_space: u32,
    pub wrap: String,
    pub h_anchor: String,
    pub v_anchor: String,
    pub x_align: String,
    pub y_align: String,
    pub height_rule: String,
}
impl TextFrame {
    pub fn cap(mode: &str, lines: u8, gap: u32) -> Self {
        Self {
            drop_cap: mode.into(),
            lines,
            h_space: gap,
            wrap: "around".into(),
            v_anchor: "text".into(),
            h_anchor: "text".into(),
            ..Default::default()
        }
    }
    pub fn is_cap(&self) -> bool {
        matches!(self.drop_cap.as_str(), "drop" | "margin")
    }

    pub(crate) fn xml(&self) -> String {
        use crate::write::escape_xml_attr;
        let mut out = String::from("<w:framePr");
        for (key, value) in [
            ("dropCap", &self.drop_cap),
            ("wrap", &self.wrap),
            ("hAnchor", &self.h_anchor),
            ("vAnchor", &self.v_anchor),
            ("xAlign", &self.x_align),
            ("yAlign", &self.y_align),
            ("hRule", &self.height_rule),
        ] {
            if !value.is_empty() {
                out.push_str(&format!(" w:{key}=\""));
                escape_xml_attr(value, &mut out);
                out.push('"');
            }
        }
        for (key, value) in [
            ("lines", u32::from(self.lines)),
            ("w", self.width),
            ("h", self.height),
            ("hSpace", self.h_space),
            ("vSpace", self.v_space),
        ] {
            if value != 0 {
                out.push_str(&format!(" w:{key}=\"{value}\""));
            }
        }
        if !self.is_cap() && self.x_align.is_empty() {
            out.push_str(&format!(" w:x=\"{}\"", self.x));
        }
        if !self.is_cap() && self.y_align.is_empty() {
            out.push_str(&format!(" w:y=\"{}\"", self.y));
        }
        out + "/>"
    }
}

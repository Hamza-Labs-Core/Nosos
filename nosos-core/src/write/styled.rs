// SPDX-License-Identifier: MPL-2.0
//! Text with a style in a new file: the file names the style, and says beside
//! it only what is different.
use super::*;
use crate::{
    parse::styles::Open,
    patch::{paragraph_ops, text_ops, Op, PPR, RPR},
    Styles,
};
use std::sync::Arc;

/// The styles of a new file, and which of those chosen here it needs.
pub(super) struct Sheet<'d> {
    styles: &'d Styles,
    open: Open<'d>,
    used: Vec<Arc<str>>,
}

/// The styles that a new file for `doc` has or can get.
pub(super) fn of(doc: &Document) -> Arc<Styles> {
    let own = doc.styles.clone().filter(|s| s.is_new());
    own.unwrap_or_else(Styles::new_document)
}

impl<'d> Sheet<'d> {
    pub(super) fn new(styles: &'d Styles, tree: &'d roxmltree::Document<'d>) -> Self {
        Self {
            styles,
            open: Open::new(styles, tree),
            used: vec![],
        }
    }

    /// The elements of the styles to add to those of a new file.
    pub(super) fn added(&self) -> String {
        let added = self.styles.added().iter();
        let used = added.filter(|(id, _)| self.used.contains(id));
        used.map(|(_, xml)| &**xml).collect()
    }

    /// The style to write: one the new file does not have is left out, and
    /// what it said is written in its place.
    fn named(&mut self, id: &Arc<str>) -> Arc<str> {
        if !self.open.known(id) {
            return "".into();
        }
        if !self.used.contains(id) {
            self.used.push(id.clone())
        }
        id.clone()
    }

    /// What a paragraph says without any words of its own.
    fn base(&mut self, f: &Format) -> Format {
        let id = match f.heading {
            _ if f.restyled => self.named(&f.style_id),
            level @ 1..=6 => format!("Heading{level}").into(),
            _ => "".into(),
        };
        self.open.look(None, &id).unwrap_or_default()
    }

    /// The properties of a paragraph with a style, but for its mark. `number`
    /// is the list it is an item of.
    pub(super) fn paragraph(&mut self, f: &Format, number: Option<String>) -> String {
        let have = self.base(f);
        let mut ops = vec![];
        let style = self.named(&f.style_id);
        if !style.is_empty() && style != *self.styles.plain() {
            ops.push(named("pStyle", &style))
        }
        if have.keep != f.keep {
            ops.push(Op::toggle("keepNext", f.keep))
        }
        if let Some(number) = number {
            ops.push(Op::Put(
                "numPr",
                format!(
                    "<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{number}\"/></w:numPr>",
                    f.level.min(8)
                ),
            ))
        }
        crate::patch::frame_ops(&have, f, &mut ops, |changes| {
            format!(
                "<w:pBdr>{}</w:pBdr>",
                written(changes, crate::patch::BORDER_ORDER)
            )
        });
        paragraph_ops(&have, f, &mut ops);
        written(ops, &PPR)
    }

    /// The properties of text with a style, or in a paragraph with one.
    pub(super) fn text(&mut self, paragraph: &Format, f: &Format) -> String {
        let base = self.base(paragraph);
        let style = self.named(&f.char_style);
        let have = self.open.over(&base, &style).unwrap_or(base);
        let mut ops = vec![];
        if !style.is_empty() {
            ops.push(named("rStyle", &style))
        }
        ops.extend(text_ops(&have, f, None));
        match written(ops, &RPR) {
            own if own.is_empty() => own,
            own => format!("<w:rPr>{own}</w:rPr>"),
        }
    }
}

fn named(tag: &'static str, id: &str) -> Op {
    let mut name = String::new();
    escape_xml_attr(id, &mut name);
    Op::val(tag, &name)
}

/// Properties of something new, in the order of the schema.
fn written(ops: Vec<Op>, order: &[&str]) -> String {
    let mut out: Vec<(usize, String)> = vec![];
    for op in ops {
        let rank = order.iter().position(|t| *t == op.tag());
        let xml = match op {
            Op::Remove(_) => continue,
            Op::Put(_, xml) => xml,
            Op::Attrs(_, set, _) if set.is_empty() => continue,
            Op::Attrs(tag, set, _) => {
                let mut xml = format!("<w:{tag}");
                for (key, value) in set {
                    xml.push_str(&format!(" w:{key}=\""));
                    escape_xml_attr(&value, &mut xml);
                    xml.push('"')
                }
                xml + "/>"
            }
        };
        out.push((rank.unwrap_or(usize::MAX), xml))
    }
    out.sort_by_key(|(rank, _)| *rank);
    out.into_iter().map(|(_, xml)| xml).collect()
}

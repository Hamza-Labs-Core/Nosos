// SPDX-License-Identifier: MPL-2.0
//! Saving paragraphs and text that were given a style: the file names the
//! style, and says beside it only what is different.
use super::*;
use crate::parse::styles::{list_indents, PARTS_OF_LOOK};

/// What a paragraph can say of itself that a style takes the place of. Its
/// direction, its frame on the page and its mark are not of these.
const DIRECT: [&str; 17] = [
    "keepNext",
    "keepLines",
    "pageBreakBefore",
    "widowControl",
    "numPr",
    "suppressLineNumbers",
    "pBdr",
    "shd",
    "tabs",
    "suppressAutoHyphens",
    "spacing",
    "ind",
    "contextualSpacing",
    "mirrorIndents",
    "jc",
    "textAlignment",
    "outlineLvl",
];
/// What text can say of its look that is not on the page.
const UNSEEN: [&str; 9] = [
    "outline", "shadow", "emboss", "imprint", "w", "kern", "effect", "bdr", "em",
];
/// The attributes that name the fonts of each script.
const FONTS: [[&str; 2]; 3] = [
    ["ascii", "asciiTheme"],
    ["hAnsi", "hAnsiTheme"],
    ["cs", "cstheme"],
];

impl<'a> Saver<'a> {
    /// The id of the style to write for a paragraph: none that the file would
    /// not know, unless it has it already.
    fn style_of(&self, id: u32, want: &Format) -> Arc<str> {
        let known = self.sheet.borrow().known(&want.style_id);
        let own = id != 0 && self.base(id).style_id == want.style_id;
        match known || own {
            true => want.style_id.clone(),
            false => "".into(),
        }
    }

    /// Where the file has a list: one that only a style names is with those.
    pub(super) fn lists_of_file(&self, list: &str) -> &'a crate::write::Lists {
        match &self.read.styles {
            Some(styles) if !self.read.lists.contains_key(list) => styles.lists(),
            _ => &self.read.lists,
        }
    }

    /// What the style that a paragraph was given says, if it was given one.
    pub(super) fn goal(&self, id: u32, want: Option<&Format>) -> Result<Option<Rc<Format>>> {
        let Some(want) = want.filter(|f| f.restyled) else {
            return Ok(None);
        };
        let style = self.style_of(id, want);
        // A new paragraph says all of its look itself: nothing is known here
        // of the table it goes to, but for a new cell of one of the file.
        let under = match id {
            0 if self.in_cell => want.under.as_deref(),
            0 => None,
            id => self.base(id).under.as_deref(),
        };
        let mut goal = self.sheet.borrow_mut().look(under, &style)?;
        let lists = self.lists_of_file(&goal.list);
        list_indents(&mut goal, lists);
        Ok(Some(Rc::new(goal)))
    }

    /// Give a paragraph the style of `want`. The result is how it reads then.
    pub(super) fn restyled(
        &mut self,
        id: u32,
        want: &Format,
        goal: &Format,
        ops: &mut Vec<Op>,
    ) -> Format {
        let source = self.paragraph_node(id).and_then(|p| find(p, "pPr"));
        let has = |tag: &str| source.is_some_and(|s| find(s, tag).is_some());
        let mut have = goal.clone();
        let base = self.base(id);
        if has("bidi") {
            have.bidi = base.bidi
        }
        have.mark = base.mark.clone();
        // These were given their names by other means than a style.
        have.heading = want.heading;
        ops.extend(DIRECT.map(Op::Remove));
        let own = source.and_then(|s| find(s, "pStyle"));
        let own = own.map_or("", |n| attribute(n, "val"));
        let style = self.style_of(id, want);
        let plain = self.sheet.borrow().plain();
        let plain = style.is_empty() || *style == *plain;
        if *style != *own {
            ops.push(if plain {
                Op::Remove("pStyle")
            } else {
                let mut name = String::new();
                escape_xml_attr(&style, &mut name);
                Op::val("pStyle", &name)
            })
        }
        self.use_style(&style);
        have
    }

    /// Add a style to the file that was chosen here, once.
    fn use_style(&mut self, id: &Arc<str>) {
        let doc = self.doc;
        let own = self.read.styles.as_ref();
        if id.is_empty() || own.is_some_and(|s| s.name(id).is_some()) {
            return;
        }
        let added = doc.styles.as_ref().map_or(&[][..], |s| s.added());
        if let Some((_, xml)) = added.iter().find(|(known, _)| known == id) {
            if self.used.insert(id.clone()) {
                self.styles.push_str(xml)
            }
        }
    }

    /// The style of a heading that was added here, which the file now gets.
    pub(super) fn added_heading(&mut self, level: u8) -> Option<String> {
        let doc = self.doc;
        let name = format!("heading {level}");
        let styles = doc.styles.as_ref()?;
        let named = |id: &str| styles.name(id).is_some_and(|n| **n == *name);
        let (id, _) = styles.added().iter().find(|(id, _)| named(id))?;
        self.use_style(id);
        Some(id.to_string())
    }

    /// The run properties for text that should read as `want`, as
    /// [`run_xml`](Self::run_xml), where the paragraph `at` of those being
    /// written or the text itself was given a style.
    pub(super) fn text_xml(
        &mut self,
        run: Option<Node<'a>>,
        have: &Format,
        want: &Format,
        (from, to): (u32, u32),
        at: usize,
    ) -> Result<String> {
        let goal = self.goals.get(at).cloned().flatten();
        if goal.is_none() && !want.restyled {
            return Ok(self.run_xml(run, have, want, from, to));
        }
        // What the text says itself is seen from what it reads as beside what
        // its styles say, before and after.
        let had: &str = run.map_or("", |_| &*have.char_style);
        let (old, new, style) = {
            let mut sheet = self.sheet.borrow_mut();
            let known = sheet.known(&want.char_style) || *had == *want.char_style;
            let style: Arc<str> = match known {
                true => want.char_style.clone(),
                false => "".into(),
            };
            let old = sheet.over(self.base(from), &have.char_style)?;
            let new = sheet.over(goal.as_deref().unwrap_or(self.base(to)), &style)?;
            (old, new, style)
        };
        let source = run.and_then(|r| find(r, "rPr"));
        let said = |tag: &str| source.is_some_and(|s| find(s, tag).is_some());
        let mut ops = vec![];
        if *style != *had {
            ops.push(if style.is_empty() {
                Op::Remove("rStyle")
            } else {
                let mut name = String::new();
                escape_xml_attr(&style, &mut name);
                Op::val("rStyle", &name)
            })
        }
        self.use_style(&style);
        if want.cleared {
            ops.extend(UNSEEN.map(Op::Remove))
        }
        let mut now = have.clone();
        for part in &PARTS_OF_LOOK {
            if part.tag == "rFonts" && want.symbol.is_some() {
                // The sign has its font with it.
                (part.take)(&mut now, want)
            } else if said(part.tag) {
                // What the style says too, the text need not.
                if (part.same)(want, &new) {
                    ops.push(self.without(source, part.tag));
                    (part.take)(&mut now, &new)
                } else if part.tag == "rFonts" {
                    let fonts = source.and_then(|s| find(s, "rFonts"));
                    let own = |i: usize| {
                        let says = |key| fonts.is_some_and(|n| !attribute(n, key).is_empty());
                        FONTS[i].into_iter().any(says)
                    };
                    for (i, (font, new)) in [
                        (&mut now.font, &new.font),
                        (&mut now.western_font, &new.western_font),
                        (&mut now.cs_font, &new.cs_font),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if !own(i) {
                            font.clone_from(new)
                        }
                    }
                }
            } else if run.is_none() || (part.same)(have, &old) {
                (part.take)(&mut now, &new)
            } else {
                // The color of a link or of a tracked change is not written.
                (part.take)(&mut now, want)
            }
        }
        if !said("vanish") && have.hidden == old.hidden {
            now.hidden = new.hidden
        }
        if !said("rtl") && have.rtl == old.rtl {
            now.rtl = new.rtl
        }
        if !said("lang") {
            if have.language == old.language {
                now.language = new.language
            }
            if !said("noProof") && have.proofing == old.proofing {
                now.proofing = new.proofing
            }
        }
        ops.extend(text_ops(&now, want, None));
        Ok(self.properties(source, "rPr", &RPR, ops))
    }

    /// Take an element of the look away, but not what it says of other
    /// scripts.
    fn without(&self, source: Option<Node<'a>>, tag: &'static str) -> Op {
        let fonts = source.and_then(|s| find(s, "rFonts"));
        let mut names = fonts.into_iter().flat_map(|n| n.attributes());
        let ours = |name: &str| FONTS.as_flattened().contains(&name) || name == "hint";
        match tag == "rFonts" && names.any(|a| !ours(a.name())) {
            true => Op::Attrs("rFonts", vec![], FONTS.concat()),
            false => Op::Remove(tag),
        }
    }
}

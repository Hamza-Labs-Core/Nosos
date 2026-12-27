// SPDX-License-Identifier: MPL-2.0
//! The styles of a document: which there are, how text in each looks, and how
//! a paragraph takes the look of another one.
use super::*;
use crate::write::{heading_style_xml, new_styles_xml, Lists};
use std::sync::OnceLock;

/// The id was of a style that is not there any more, or of none.
pub const NO_STYLE: &str = "no such style";
/// The most styles of a file that are listed.
const LISTED: usize = 2000;

/// What a style is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleKind {
    Paragraph,
    /// Some of the text of a paragraph.
    Character,
}

/// A style to choose.
#[derive(Clone, Debug)]
pub struct Style {
    /// What [`EditSession::apply_style`](crate::edit::EditSession::apply_style)
    /// takes.
    pub key: Arc<str>,
    /// What the file calls it, or nothing for one the file does not have yet.
    pub id: Arc<str>,
    /// The name in the file. Word shows those it knows in its own language.
    pub name: Arc<str>,
    pub kind: StyleKind,
    /// How text in it looks.
    pub look: Format,
    /// The file asks not to offer it, unless it is in use.
    pub hidden: bool,
}

/// Those of Word that are offered in a file without them, in their order: the
/// name, the id, whether it is for text, and what it says.
static USUAL: [(&str, &str, u32, bool, &str); 11] = [
    (
        "No Spacing",
        "NoSpacing",
        1,
        false,
        r#"<w:pPr><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>"#,
    ),
    ("heading ", "Heading", 9, false, ""),
    (
        "Title",
        "Title",
        10,
        false,
        r#"<w:pPr><w:spacing w:before="0" w:after="80" w:line="240" w:lineRule="auto"/><w:contextualSpacing/></w:pPr><w:rPr><w:sz w:val="56"/><w:szCs w:val="56"/></w:rPr>"#,
    ),
    (
        "Subtitle",
        "Subtitle",
        11,
        false,
        r#"<w:rPr><w:color w:val="595959"/><w:sz w:val="28"/><w:szCs w:val="28"/></w:rPr>"#,
    ),
    (
        "Emphasis",
        "Emphasis",
        20,
        true,
        "<w:rPr><w:i/><w:iCs/></w:rPr>",
    ),
    (
        "Intense Emphasis",
        "IntenseEmphasis",
        21,
        true,
        r#"<w:rPr><w:i/><w:iCs/><w:color w:val="1F4E79"/></w:rPr>"#,
    ),
    (
        "Strong",
        "Strong",
        22,
        true,
        "<w:rPr><w:b/><w:bCs/></w:rPr>",
    ),
    (
        "Quote",
        "Quote",
        29,
        false,
        r#"<w:pPr><w:spacing w:before="160"/><w:jc w:val="center"/></w:pPr><w:rPr><w:i/><w:iCs/><w:color w:val="404040"/></w:rPr>"#,
    ),
    (
        "Intense Quote",
        "IntenseQuote",
        30,
        false,
        r#"<w:pPr><w:pBdr><w:top w:val="single" w:sz="4" w:space="10" w:color="1F4E79"/><w:bottom w:val="single" w:sz="4" w:space="10" w:color="1F4E79"/></w:pBdr><w:spacing w:before="360" w:after="360"/><w:ind w:left="864" w:right="864"/><w:jc w:val="center"/></w:pPr><w:rPr><w:i/><w:iCs/><w:color w:val="1F4E79"/></w:rPr>"#,
    ),
    (
        "List Paragraph",
        "ListParagraph",
        34,
        false,
        r#"<w:pPr><w:ind w:left="720"/><w:contextualSpacing/></w:pPr>"#,
    ),
    (
        "caption",
        "Caption",
        35,
        false,
        r#"<w:pPr><w:spacing w:after="200" w:line="240" w:lineRule="auto"/></w:pPr><w:rPr><w:i/><w:iCs/><w:color w:val="1F4E79"/><w:sz w:val="18"/><w:szCs w:val="18"/></w:rPr>"#,
    ),
];

struct Usual {
    name: String,
    id: String,
    /// Where it stands in the list.
    place: u32,
    /// It is for text, not for paragraphs.
    text: bool,
    /// The level of a heading, or 0.
    level: usize,
    says: &'static str,
}
/// Each of [`USUAL`], with the six headings one by one.
fn usual() -> impl Iterator<Item = Usual> {
    USUAL.iter().flat_map(|&(name, id, place, text, says)| {
        let levels = if says.is_empty() { 1..=6 } else { 0..=0 };
        levels.map(move |level| {
            let number = match level {
                0 => String::new(),
                level => level.to_string(),
            };
            Usual {
                name: format!("{name}{number}"),
                id: format!("{id}{number}"),
                place,
                text,
                level,
                says,
            }
        })
    })
}

/// The styles of a document, as its file has them.
#[derive(Clone, Debug)]
pub struct Styles {
    xml: Arc<str>,
    theme: Arc<Theme>,
    /// What the file says of all text.
    default: Format,
    /// The style of paragraphs that name none.
    plain: Arc<str>,
    /// These are the styles of a new document, not of a file.
    fresh: bool,
    /// Styles that were chosen here and are not in the file: the id of each
    /// and its element.
    added: Vec<(Arc<str>, Arc<str>)>,
    /// The lists that the styles number their paragraphs in.
    lists: Arc<Lists>,
    /// The names of the styles by their ids, once asked for.
    names: OnceLock<HashMap<Arc<str>, Arc<str>>>,
}

impl Styles {
    /// The styles `reader` has read, from the part `xml`.
    pub(super) fn of(reader: &mut Reader<'_>, xml: &str) -> Self {
        Self {
            lists: Arc::new(reader.style_lists()),
            xml: xml.into(),
            theme: reader.theme.clone(),
            default: reader.default.clone(),
            plain: reader.default_style.into(),
            fresh: false,
            added: vec![],
            names: OnceLock::new(),
        }
    }

    /// Those of a new document, which are those of a file without any too.
    pub fn new_document() -> Arc<Self> {
        static NEW: OnceLock<Arc<Styles>> = OnceLock::new();
        let read = || {
            let text = new_styles_xml();
            let tree = xml(text.as_bytes());
            let mut reader = Reader {
                word: true,
                ..Default::default()
            };
            for n in tree.iter().flat_map(|t| t.descendants()) {
                reader.metadata(n)
            }
            let mut new = Self::of(&mut reader, &text);
            new.fresh = true;
            Arc::new(new)
        };
        NEW.get_or_init(read).clone()
    }

    /// The parsed styles, for [`Open::new`].
    pub(crate) fn tree(&self) -> Result<roxmltree::Document<'_>> {
        // A file may have none.
        let own = match &*self.xml {
            "" => "<styles/>",
            own => own,
        };
        xml(own.as_bytes())
    }
    pub(crate) fn open<R>(&self, work: impl FnOnce(&mut Open<'_>) -> Result<R>) -> Result<R> {
        let tree = self.tree()?;
        let mut open = Open::new(self, &tree);
        work(&mut open)
    }

    /// The style of paragraphs that name none. Empty when the file has none.
    pub fn plain(&self) -> &Arc<str> {
        &self.plain
    }
    /// The lists that paragraphs are in by their style alone.
    pub(crate) fn lists(&self) -> &Lists {
        &self.lists
    }
    /// Whether these are the styles of a new document.
    pub(crate) fn is_new(&self) -> bool {
        self.fresh
    }
    /// The elements of styles that the file does not have.
    pub(crate) fn added(&self) -> &[(Arc<str>, Arc<str>)] {
        &self.added
    }

    /// All styles to choose from: those of the file, and the usual ones of
    /// Word that are not in it.
    pub fn list(&self) -> Result<Vec<Style>> {
        self.open(|open| {
            let mut found = vec![];
            let mut nodes: Vec<_> = open.reader.styles.iter().map(|(id, n)| (*id, *n)).collect();
            nodes.sort_by_key(|(_, n)| n.range().start);
            for (id, n) in nodes.into_iter().take(LISTED) {
                if id.is_empty() {
                    continue;
                }
                let name = value(n, "name");
                let kind = match attr(n, "type") {
                    "paragraph" | "" => StyleKind::Paragraph,
                    // The other face of a paragraph style.
                    "character" if child(n, "link").is_none() && attr(n, "default") != "1" => {
                        StyleKind::Character
                    }
                    _ => continue,
                };
                let is = |tag: &str| child(n, tag).is_some_and(|v| on(attr(v, "val")));
                let look = match kind {
                    StyleKind::Paragraph => open.look(None, id),
                    StyleKind::Character => {
                        let base = open.look(None, "")?;
                        open.over(&base, id)
                    }
                }?;
                let known = usual().find(|u| u.name.eq_ignore_ascii_case(name));
                let usual_place = known.map(|u| u.place);
                let place = match num(value(n, "uiPriority")) {
                    _ if *id == *self.plain => 0,
                    Some(place) if place > 0. => place as u32,
                    // Those of the user stand before the headings.
                    _ => usual_place.unwrap_or(5),
                };
                let style = Style {
                    key: format!("={id}").into(),
                    id: id.into(),
                    name: if name.is_empty() { id } else { name }.into(),
                    kind,
                    look,
                    // The usual ones are for every document.
                    hidden: usual_place.is_none() && (is("hidden") || is("semiHidden")),
                };
                found.push((place, style))
            }
            let missing: Vec<_> = usual()
                .filter(|u| {
                    !found
                        .iter()
                        .any(|(_, s)| s.name.eq_ignore_ascii_case(&u.name))
                })
                .map(|u| (open.free(u.id.clone()), u))
                .collect();
            // How they look is told as if they were in the file.
            let elements: String = missing.iter().map(|(id, u)| self.element(u, id)).collect();
            let with = self.with(&elements)?;
            with.open(|open| {
                let plain = open.look(None, "")?;
                for (id, u) in missing {
                    let (kind, look) = match u.text {
                        false => (StyleKind::Paragraph, open.look(None, &id)?),
                        true => (StyleKind::Character, open.over(&plain, &id)?),
                    };
                    let style = Style {
                        key: format!("+{}", u.name).into(),
                        id: "".into(),
                        name: u.name.into(),
                        kind,
                        look,
                        hidden: false,
                    };
                    found.push((u.place, style))
                }
                Ok(())
            })?;
            found.sort_by(|(a, x), (b, y)| (a, &x.name).cmp(&(b, &y.name)));
            Ok(found.into_iter().map(|(_, style)| style).collect())
        })
    }

    /// The key of the style of a heading, or of plain text for level 0.
    pub fn heading(&self, level: u8) -> Arc<str> {
        match level {
            1..=6 => format!("+heading {level}").into(),
            _ => format!("={}", self.plain).into(),
        }
    }

    /// The name in the file of the style with an id, if there is one.
    pub fn name(&self, id: &str) -> Option<&Arc<str>> {
        let read = || {
            let all = self.open(|open| {
                let named = open.reader.styles.iter().map(|(id, n)| {
                    let id: Arc<str> = (*id).into();
                    match value(*n, "name") {
                        "" => (id.clone(), id),
                        name => (id, name.into()),
                    }
                });
                Ok(named.collect())
            });
            all.unwrap_or_default()
        };
        self.names.get_or_init(read).get(id)
    }

    pub(crate) fn kind(&self, id: &str) -> Result<StyleKind> {
        self.open(|open| {
            Ok(match open.reader.misnamed(id, "paragraph") {
                true => StyleKind::Character,
                false => StyleKind::Paragraph,
            })
        })
    }

    /// The style a key is of. One of Word's that is not in the file is added.
    pub(crate) fn find(&self, key: &str) -> Result<(Arc<Self>, Arc<str>)> {
        if let Some(id) = key.strip_prefix('=') {
            let known =
                id == &*self.plain || self.open(|open| Ok(open.reader.styles.contains_key(id)))?;
            return match known {
                true => Ok((Arc::new(self.clone()), id.into())),
                false => Err(NO_STYLE),
            };
        }
        let name = key.strip_prefix('+').ok_or(NO_STYLE)?;
        let wanted = usual().find(|u| u.name.eq_ignore_ascii_case(name));
        let wanted = wanted.ok_or(NO_STYLE)?;
        let kind = if wanted.text {
            "character"
        } else {
            "paragraph"
        };
        // One of that name may be there, with another id.
        let (own, id) = self.open(|open| {
            let own = open.reader.styles.iter().filter(|(id, n)| {
                !id.is_empty()
                    && attr(**n, "type") == kind
                    && value(**n, "name").eq_ignore_ascii_case(&wanted.name)
            });
            let own = own.min_by_key(|(_, n)| n.range().start);
            let own = own.map(|(id, _)| Arc::<str>::from(*id));
            Ok((own, open.free(wanted.id.clone())))
        })?;
        if let Some(own) = own {
            return Ok((Arc::new(self.clone()), own));
        }
        let element = self.element(&wanted, &id);
        let mut with = self.with(&element)?;
        let id: Arc<str> = id.into();
        with.added.push((id.clone(), element.into()));
        Ok((Arc::new(with), id))
    }

    /// The element of one of Word's styles.
    fn element(&self, style: &Usual, id: &str) -> String {
        let mut plain = String::new();
        crate::write::escape_xml_attr(&self.plain, &mut plain);
        // A save takes these two letters for a prefix.
        let plain = plain.replace("{}", "{&#125;");
        // It goes on from plain text, and plain text comes after it, but for
        // the two that whole texts and lists are written in.
        let on = matches!(&*style.name, "No Spacing" | "List Paragraph");
        let related = if style.text || plain.is_empty() {
            "<w:qFormat/>".to_owned()
        } else if on {
            format!("<w:basedOn w:val=\"{plain}\"/><w:qFormat/>")
        } else {
            format!("<w:basedOn w:val=\"{plain}\"/><w:next w:val=\"{plain}\"/><w:qFormat/>")
        };
        let element = match style.level {
            0 => format!(
                "<w:style w:type=\"{}\" w:styleId=\"{id}\"><w:name w:val=\"{}\"/>{}</w:style>",
                if style.text { "character" } else { "paragraph" },
                style.name,
                style.says
            ),
            level => heading_style_xml(id, level),
        };
        // After the name, which comes first.
        let at = element.find("/>").map_or(0, |i| i + 2);
        format!("{}{related}{}", &element[..at], &element[at..])
    }

    /// The same with some more styles.
    pub(crate) fn with_imports(&self, entries: Vec<(Arc<str>, Arc<str>)>) -> Result<Arc<Self>> {
        let elements: String = entries.iter().map(|(_, xml)| &**xml).collect();
        let mut with = self.with(&elements)?;
        with.added.extend(entries);
        Ok(Arc::new(with))
    }

    fn with(&self, elements: &str) -> Result<Self> {
        let mut with = self.clone();
        with.names = OnceLock::new();
        with.xml = match &*self.xml {
            "" => {
                let space = crate::numbering::W_NS;
                format!("<w:styles xmlns:w=\"{space}\">{elements}</w:styles>")
            }
            xml => {
                let own = with_namespace(elements);
                crate::patch::append(xml.as_bytes(), &own)?
            }
        }
        .into();
        Ok(with)
    }
}

/// Elements that can stand in a part whose own names have another prefix. The
/// reader goes by the names alone.
fn with_namespace(elements: &str) -> String {
    let own = format!("<w:style xmlns:w=\"{}\" ", crate::numbering::W_NS);
    elements.replace("<w:style ", &own)
}

/// The styles of a document while they are read.
pub(crate) struct Open<'a> {
    reader: Reader<'a>,
}

impl<'a> Open<'a> {
    pub(crate) fn new(styles: &Styles, tree: &'a roxmltree::Document<'a>) -> Self {
        let mut reader = Reader {
            word: true,
            theme: styles.theme.clone(),
            default: styles.default.clone(),
            ..Default::default()
        };
        for n in tree
            .root_element()
            .children()
            .filter(|n| tag(*n) == "style")
        {
            reader.metadata(n)
        }
        if let Some((id, _)) = reader.styles.get_key_value(&*styles.plain) {
            reader.default_style = id
        }
        Self { reader }
    }

    /// The id of the style of paragraphs that name none.
    pub(crate) fn plain(&self) -> &'a str {
        self.reader.default_style
    }

    /// Whether a style has this id.
    pub(crate) fn known(&self, id: &str) -> bool {
        !id.is_empty() && self.reader.styles.contains_key(id)
    }

    /// The format of a paragraph that says nothing but its style, over what
    /// the table it is in says.
    pub(crate) fn look(&mut self, under: Option<&Format>, id: &str) -> Result<Format> {
        // This is work of the user, not of the file that is read.
        self.reader.work = 0;
        let mut f = under.unwrap_or(&self.reader.default).clone();
        let id = if id.is_empty() || self.reader.misnamed(id, "paragraph") {
            self.reader.default_style.to_owned()
        } else {
            id.to_owned()
        };
        self.reader.style(&id, &mut f, under.is_some())?;
        f.style_id = id.as_str().into();
        f.indent_set = [false; 3];
        f.mark = None;
        self.reader.headed(&id, None, &mut f);
        Ok(f)
    }

    /// What a table style says of the text in a cell: of every cell, and of
    /// those in `parts` of the table, the strongest last.
    pub(crate) fn under(&mut self, table: &str, parts: &[&str]) -> Result<Format> {
        self.reader.work = 0;
        let mut f = self.reader.default.clone();
        self.reader.style(table, &mut f, false)?;
        let mut chain = vec![];
        let mut id = table;
        while let Some(style) = self.reader.styles.get(id).copied() {
            if chain.len() == 24 || chain.contains(&style) {
                break;
            }
            chain.push(style);
            id = value(style, "basedOn")
        }
        for part in parts {
            for style in chain.iter().rev() {
                for n in style.children().filter(|n| tag(*n) == "tblStylePr") {
                    if attr(n, "type") == *part {
                        properties(n, &mut f, &self.reader.theme)
                    }
                }
            }
        }
        Ok(f)
    }

    /// Turn a format of the paragraph `of` that was over what one place in a
    /// table says into the same over what another place says.
    pub(crate) fn over_other(
        &mut self,
        f: &mut Format,
        of: &Format,
        under: &Arc<Format>,
    ) -> Result<()> {
        let old = self.look(of.under.as_deref(), &of.style_id)?;
        let new = self.look(Some(under), &of.style_id)?;
        let style = f.char_style.clone();
        let (old, new) = (self.over(&old, &style)?, self.over(&new, &style)?);
        let had = f.clone();
        carry(f, &old, &new);
        macro_rules! take {
            ($($field:ident)*) => { $(
                if had.$field == old.$field {
                    f.$field.clone_from(&new.$field)
                }
            )* };
        }
        take!(align spacing auto_spacing line_rule_at_least keep keep_lines contextual_spacing
            indent frame);
        if f.under.is_some() {
            f.under = Some(under.clone())
        }
        Ok(())
    }

    /// Put a paragraph of a cell over what another place in the table says.
    pub(crate) fn put_over(&mut self, p: &mut Paragraph, under: &Arc<Format>) -> Result<()> {
        let of = p.format.clone();
        for r in &mut p.runs {
            self.over_other(&mut r.format, &of, under)?
        }
        self.over_other(&mut p.format, &of, under)
    }

    /// The format of text in a character style, over that of its paragraph.
    pub(crate) fn over(&mut self, base: &Format, id: &str) -> Result<Format> {
        self.reader.work = 0;
        let mut f = base.clone();
        if !id.is_empty() && !self.reader.misnamed(id, "character") {
            self.reader.style(id, &mut f, true)?;
            f.char_style = id.into()
        }
        Ok(f)
    }

    /// The style of the paragraph after one in the style `id`.
    pub(crate) fn next(&self, id: &str) -> Option<Arc<str>> {
        let own = value(*self.reader.styles.get(id)?, "next");
        let heading = self.reader.heading_level(id) > 0;
        // Without a word of it, plain text comes after a heading.
        let next = if own.is_empty() && heading {
            self.reader.default_style
        } else {
            own
        };
        let there = match next {
            "" => heading,
            next => {
                self.reader.styles.contains_key(next) && !self.reader.misnamed(next, "paragraph")
            }
        };
        (there && next != id).then(|| next.into())
    }

    /// An id like `id` that no style has.
    fn free(&self, mut id: String) -> String {
        let styles = &self.reader.styles;
        while styles.keys().any(|taken| taken.eq_ignore_ascii_case(&id)) {
            id.push('a')
        }
        id
    }

    /// Give a paragraph a style. As in Word, what the paragraph itself said
    /// goes, but for its direction, and so does what most of its text said of
    /// its look. A word that stands out goes on doing so.
    pub(crate) fn restyle(&mut self, p: &mut Paragraph, id: &str, lists: &Lists) -> Result<()> {
        let under = p.format.under.clone();
        let old = self.look(under.as_deref(), &p.format.style_id)?;
        let new = self.look(under.as_deref(), id)?;
        self.settle(&mut p.format, &new, lists);
        let mut looks = vec![];
        for r in &mut p.runs {
            let style = r.format.char_style.clone();
            let look = self.over(&new, &style)?;
            carry(&mut r.format, &self.over(&old, &style)?, &look);
            looks.push(look)
        }
        // A look that most of the text has is that of the paragraph.
        let own: Vec<_> = p
            .runs
            .iter()
            .enumerate()
            .filter(|(_, r)| own_look(r))
            .map(|(i, _)| i)
            .collect();
        let all: usize = own.iter().map(|i| letters(&p.runs[*i])).sum();
        for part in &PARTS_OF_LOOK {
            // Not the color of a link: that is not of the text.
            let differs = |i: &&usize| {
                part.is_of(&p.runs[**i].format) && !(part.same)(&p.runs[**i].format, &looks[**i])
            };
            let much: usize = own
                .iter()
                .filter(differs)
                .map(|i| letters(&p.runs[*i]))
                .sum();
            if much * 2 > all {
                for i in &own {
                    if part.is_of(&p.runs[*i].format) {
                        (part.take)(&mut p.runs[*i].format, &looks[*i])
                    }
                }
            }
        }
        Ok(())
    }

    /// Take away what a paragraph says beside its style.
    pub(crate) fn clear_paragraph(&mut self, p: &mut Paragraph, lists: &Lists) -> Result<()> {
        let style = p.format.style_id.clone();
        self.restyle(p, &style, lists)
    }

    /// Give text a character style, or with an empty one take away what it
    /// says beside the style of its paragraph.
    pub(crate) fn restyle_text(&mut self, base: &Format, id: &str, f: &mut Format) -> Result<()> {
        let had = f.clone();
        let clears = id.is_empty();
        // A link goes on looking like one.
        let link = had.link.is_some() && id.is_empty();
        let id = if link { &*had.char_style } else { id };
        let mut look = self.look(base.under.as_deref(), &base.style_id)?;
        if !id.is_empty() {
            look = self.over(&look, id)?
        }
        // As in Word, a style of text goes over what the text said.
        for part in &PARTS_OF_LOOK {
            (part.take)(f, &look)
        }
        if had.symbol.is_some() {
            (f.font, f.western_font, f.cs_font) = (had.font, had.western_font, had.cs_font)
        }
        // The color and the line of a link or a tracked change are not said by
        // the text.
        if had.change.is_some() || link && id.is_empty() {
            f.underline_kind = had.underline_kind;
            f.underline_color = had.underline_color;
            (f.color, f.underline, f.strike) = (had.color, had.underline, had.strike)
        }
        f.char_style = id.into();
        f.restyled = true;
        f.cleared |= clears;
        Ok(())
    }

    /// Make `f` say what a paragraph in a style says, and no more.
    pub(crate) fn settle(&self, f: &mut Format, new: &Format, lists: &Lists) {
        let had = f.clone();
        carry(f, &had, new);
        macro_rules! take {
            ($($field:ident)*) => { $(f.$field.clone_from(&new.$field);)* };
        }
        take!(align indent spacing auto_spacing line_rule_at_least widow_control
            contextual_spacing keep keep_lines page_break list level tab_clears tab_stops frame
            heading style_id hyphenate suppress_auto_hyphens suppress_line_numbers auto_space_de auto_space_dn indent_set mark para_mark_size para_mark_font);
        // The direction is that of the words.
        f.bidi = had.bidi.or(new.bidi);
        list_indents(f, lists);
        // A heading stays with the text under it. Another style with a level in
        // the outline says for itself whether it does.
        f.keep |= (1..=6).contains(&self.reader.heading_level(&new.style_id));
        f.restyled = true
    }
}

/// A list that a style numbers in says how far its items go in.
pub(crate) fn list_indents(f: &mut Format, lists: &Lists) {
    if let Some(list) = lists.get(&f.list) {
        for (indent, own) in f.indent.iter_mut().zip(list.levels[f.level.min(8)].indent) {
            *indent = own.unwrap_or(*indent)
        }
    }
}

/// Text whose look is that of the paragraph or its own: objects and signs have
/// one for another reason.
fn own_look(r: &Run) -> bool {
    let f = &r.format;
    !f.generated_marker
        && f.object == 0
        && f.note.is_none()
        && f.symbol.is_none()
        && r.picture.is_none()
}

/// An Arabic letter counts as one, like a Latin one.
fn letters(r: &Run) -> usize {
    r.text.chars().count()
}

/// One thing that text can say of its look: the element of `w:rPr` that says
/// it, whether two formats have it in common, and how to copy it.
pub(crate) struct Part {
    pub tag: &'static str,
    pub same: fn(&Format, &Format) -> bool,
    pub take: fn(&mut Format, &Format),
}
impl Part {
    /// Whether some text says this itself. Links and tracked changes have their
    /// color and lines for another reason.
    fn is_of(&self, f: &Format) -> bool {
        let marked = f.link.is_some() || f.change.is_some();
        !marked || !matches!(self.tag, "color" | "u" | "strike")
    }
}
macro_rules! part {
    ($tag:literal, $field:ident) => {
        Part {
            tag: $tag,
            same: |a, b| a.$field == b.$field,
            take: |a, b| a.$field.clone_from(&b.$field),
        }
    };
}
/// Text that says no size has that of its paragraph.
macro_rules! told {
    ($tag:literal, $field:ident) => {
        Part {
            tag: $tag,
            same: |a, b| a.$field.is_none() || a.$field == b.$field,
            take: |a, b| a.$field.clone_from(&b.$field),
        }
    };
}
/// All that a save writes of the look of text.
pub(crate) static PARTS_OF_LOOK: [Part; 21] = [
    Part {
        tag: "rFonts",
        same: |a, b| {
            let pairs = [
                (&a.font, &b.font),
                (&a.western_font, &b.western_font),
                (&a.cs_font, &b.cs_font),
            ];
            pairs.iter().all(|(a, b)| a.is_empty() || a == b)
        },
        take: |a, b| {
            a.font = b.font.clone();
            a.western_font = b.western_font.clone();
            a.cs_font = b.cs_font.clone();
            if a.theme.is_some() || b.theme.is_some() {
                names(a).fonts = b
                    .theme
                    .as_ref()
                    .map(|t| t.fonts.clone())
                    .unwrap_or_default()
            }
        },
    },
    Part {
        tag: "b",
        same: |a, b| a.bold == b.bold,
        take: |a, b| (a.bold, a.bold_set) = (b.bold, b.bold_set),
    },
    told!("bCs", cs_bold),
    part!("i", italic),
    told!("iCs", cs_italic),
    part!("strike", strike),
    part!("dstrike", double_strike),
    part!("caps", caps),
    part!("smallCaps", small_caps),
    part!("vertAlign", script),
    part!("position", raised),
    part!("spacing", letter_spacing),
    part!("w", text_scale),
    part!("kern", kern),
    Part {
        tag: "u",
        same: |a, b| {
            a.underline == b.underline
                && a.underline_kind == b.underline_kind
                && a.underline_color == b.underline_color
        },
        take: |a, b| {
            a.underline = b.underline;
            a.underline_kind.clone_from(&b.underline_kind);
            a.underline_color = b.underline_color;
        },
    },
    Part {
        tag: "color",
        same: |a, b| a.color == b.color && a.color_in_theme() == b.color_in_theme(),
        take: |a, b| {
            a.color = b.color;
            if a.theme.is_some() || b.theme.is_some() {
                names(a).color = b.theme.as_ref().and_then(|t| t.color.clone())
            }
        },
    },
    part!("highlight", highlight),
    part!("bdr", run_border),
    Part {
        tag: "shd",
        same: |a, b| a.shade == b.shade && a.pattern == b.pattern,
        take: |a, b| {
            a.pattern.clone_from(&b.pattern);
            a.shade = b.shade;
            if a.theme.is_some() || b.theme.is_some() {
                names(a).shade = b.theme.as_ref().and_then(|t| t.shade.clone())
            }
        },
    },
    told!("sz", size),
    told!("szCs", cs_size),
];

/// What `f` has in common with `old` becomes that of `new`. The rest it says
/// itself, and keeps.
pub(crate) fn carry(f: &mut Format, old: &Format, new: &Format) {
    let had = f.clone();
    for part in &PARTS_OF_LOOK {
        // Protect the same properties here as in the paragraph-wide pass.
        // An automatic color can match the old style and still need to stay
        // automatic when the new style supplies a color.
        if part.is_of(&had) && (part.same)(&had, old) {
            (part.take)(f, new)
        }
    }
    // Signs keep the font that has them.
    if f.symbol.is_some() {
        (f.font, f.western_font, f.cs_font) = (had.font, had.western_font, had.cs_font)
    }
    if had.hidden == old.hidden {
        f.hidden = new.hidden
    }
    if had.language == old.language {
        f.language = new.language
    }
    if had.proofing == old.proofing {
        f.proofing.clone_from(&new.proofing)
    }
}

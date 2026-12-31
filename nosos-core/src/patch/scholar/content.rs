// SPDX-License-Identifier: MPL-2.0
//! The content controls of Word that hold text, a picture or a section that
//! repeats: making them, filling them, and their settings. The fields of a
//! form (a box to tick, a list, a date) are in [`crate::controls`]; their
//! settings can be changed here too.
use super::*;
use std::{borrow::Cow, fmt::Write as _};

const BAD: &str = "invalid content control";
const LOCKED: &str = "the content control is locked";
const UNWRITABLE: &str = "the data of the content control cannot be written";
const W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";
/// How the words are shown that say what to write in a control.
const GRAY: &str = r#"<w:rPr><w:color w:val="808080"/></w:rPr>"#;
/// More are not made of one section that repeats.
const MAX_ITEMS: usize = 1000;
/// A gray square, for as long as no picture was chosen.
const BLANK: [u8; 71] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 8, 0, 0, 0, 8, 8, 0, 0,
    0, 0, 225, 100, 225, 87, 0, 0, 0, 14, 73, 68, 65, 84, 120, 218, 99, 120, 6, 5, 12, 148, 49, 0,
    22, 192, 57, 129, 106, 237, 209, 211, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ContentKind {
    /// Any text, in several paragraphs too.
    #[default]
    Rich,
    /// Text of one look.
    Plain,
    Picture,
    /// Holds items of one shape, as many as needed.
    Repeating,
    /// One of these.
    Item,
    /// A form field, a table of contents and the like.
    Other,
}

/// A content control, as it is or as it is to be.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContentControl {
    pub kind: ContentKind,
    pub title: String,
    pub tag: String,
    /// The control cannot be deleted.
    pub keep: bool,
    /// What is in it cannot be edited.
    pub fixed: bool,
    /// Plain text can have line breaks.
    pub lines: bool,
    /// The text only says what to write there.
    pub prompt: bool,
    pub text: String,
    /// How many items a repeating section has, and the one with the caret.
    pub items: usize,
    pub item: usize,
    /// The items that a lock keeps where they are, their own or one in them.
    pub held: Vec<usize>,
}

fn setting<'a>(control: Node<'a>, key: &str) -> Option<Node<'a>> {
    find(control, "sdtPr")?
        .children()
        .find(|c| name(*c) == key && c.tag_name().namespace() == control.tag_name().namespace())
}
fn kind(control: Node<'_>) -> ContentKind {
    let settings = find(control, "sdtPr");
    let own = settings.into_iter().flat_map(|p| p.children());
    own.filter_map(|c| {
        Some(match name(c) {
            "text" => ContentKind::Plain,
            "picture" => ContentKind::Picture,
            "repeatingSection" => ContentKind::Repeating,
            "repeatingSectionItem" => ContentKind::Item,
            "checkbox" | "date" | "dropDownList" | "comboBox" | "docPartObj" | "docPartList"
            | "citation" | "bibliography" | "equation" | "group" => ContentKind::Other,
            _ => return None,
        })
    })
    .next()
    .unwrap_or_default()
}
/// All of them but the items of a repeating section, which are part of it.
fn controls<'a>(root: Node<'a>) -> Vec<Node<'a>> {
    root.descendants()
        .filter(|n| name(*n) == "sdt" && n.tag_name().namespace() == root.tag_name().namespace())
        .filter(|n| kind(*n) != ContentKind::Item)
        .filter(|n| !n.ancestors().any(|a| name(a) == "Fallback"))
        .collect()
}
fn nth<'a>(root: Node<'a>, index: usize) -> Result<Node<'a>> {
    controls(root).get(index).copied().ok_or(BAD)
}
fn items<'a>(control: Node<'a>) -> Vec<Node<'a>> {
    let content = find(control, "sdtContent").into_iter();
    content
        .flat_map(|c| c.children())
        .filter(|c| name(*c) == "sdt" && kind(*c) == ContentKind::Item)
        .collect()
}
/// Whether it has to stay, and whether what is in it has to stay as it is.
fn locks(control: Node<'_>) -> (bool, bool) {
    match setting(control, "lock").map_or("", |l| attribute(l, "val")) {
        "sdtLocked" => (true, false),
        "contentLocked" => (false, true),
        "sdtContentLocked" => (true, true),
        _ => (false, false),
    }
}
/// Whether it has a lock, or some control in it does.
fn holds_lock(control: Node<'_>) -> bool {
    let mut within = control.descendants().filter(|n| name(*n) == "sdt");
    within.any(|n| locks(n) != (false, false))
}
/// The controls around it let what is in them be edited.
fn reachable(control: Node<'_>) -> Result<()> {
    let mut around = control.ancestors().skip(1).filter(|a| name(*a) == "sdt");
    if around.any(|a| locks(a).1) {
        return Err("the content control is locked");
    }
    Ok(())
}
fn editable(control: Node<'_>) -> Result<()> {
    reachable(control)?;
    if locks(control).1 {
        return Err(LOCKED);
    }
    Ok(())
}
fn prompting(control: Node<'_>) -> bool {
    setting(control, "showingPlcHdr").is_some_and(super::super::on)
}
fn text(control: Node<'_>) -> String {
    let mut out = String::new();
    let mut first = true;
    let content = find(control, "sdtContent").into_iter();
    for n in content.flat_map(|c| c.descendants()) {
        match name(n) {
            "p" if first => first = false,
            "p" | "br" | "cr" => out.push('\n'),
            "tab" if n.parent().is_some_and(|p| name(p) == "r") => out.push('\t'),
            "t" => out.push_str(n.text().unwrap_or_default()),
            _ => {}
        }
    }
    out
}
fn read(control: Node<'_>) -> ContentControl {
    let value = |key| setting(control, key).map_or("", |n| attribute(n, "val"));
    let kind = kind(control);
    let (keep, fixed) = locks(control);
    let holds_text = matches!(kind, ContentKind::Rich | ContentKind::Plain);
    ContentControl {
        kind,
        title: value("alias").into(),
        tag: value("tag").into(),
        keep,
        fixed,
        lines: setting(control, "text")
            .is_some_and(|t| matches!(attribute(t, "multiLine"), "1" | "true" | "on")),
        prompt: prompting(control),
        text: if holds_text {
            text(control)
        } else {
            String::new()
        },
        items: items(control).len(),
        item: 0,
        held: {
            let all = items(control).into_iter().enumerate();
            all.filter(|(_, n)| holds_lock(*n))
                .map(|(i, _)| i)
                .collect()
        },
    }
}
/// What a control says while there is nothing in it.
fn prompt(control: Option<Node<'_>>, arabic: bool) -> &'static str {
    let has = |key| control.is_some_and(|n| setting(n, key).is_some());
    if has("date") {
        return if arabic {
            "انقر أو اضغط لإدخال تاريخ."
        } else {
            "Click or tap to enter a date."
        };
    }
    match (has("dropDownList") || has("comboBox"), arabic) {
        (true, true) => "اختر عنصرًا.",
        (true, false) => "Choose an item.",
        (false, true) => "انقر أو اضغط هنا لإدخال نص.",
        (false, false) => "Click or tap here to enter text.",
    }
}
/// The paragraph with the control, or the first one in it, is an Arabic one.
fn arabic(control: Node<'_>) -> bool {
    let around = control.ancestors().find(|a| name(*a) == "p");
    let p = around.or_else(|| control.descendants().find(|d| name(*d) == "p"));
    p.and_then(|p| find(p, "pPr"))
        .and_then(|p| find(p, "bidi"))
        .is_some_and(super::super::on)
}

fn lock_xml(form: &ContentControl) -> &'static str {
    match (form.keep, form.fixed) {
        (true, true) => r#"<w:lock w:val="sdtContentLocked"/>"#,
        (true, false) => r#"<w:lock w:val="sdtLocked"/>"#,
        (false, true) => r#"<w:lock w:val="contentLocked"/>"#,
        (false, false) => "",
    }
}
fn text_xml(form: &ContentControl) -> &'static str {
    if form.lines {
        r#"<w:text w:multiLine="1"/>"#
    } else {
        "<w:text/>"
    }
}
/// The settings of a control, changed to these. Those that are not known here
/// stay, in the order of the schema.
fn settings(control: Node<'_>, form: &ContentControl, id: Option<u32>) -> String {
    const ORDER: [&str; 11] = [
        "rPr",
        "alias",
        "tag",
        "id",
        "lock",
        "placeholder",
        "temporary",
        "showingPlcHdr",
        "dataBinding",
        "label",
        "tabIndex",
    ];
    let old = find(control, "sdtPr");
    let mut out = old.map_or_else(|| "<w:sdtPr>".to_owned(), |p| start_tag(contents(p)));
    for key in ORDER {
        match (key, id) {
            ("alias" | "tag", _) => {
                let value = if key == "tag" { &form.tag } else { &form.title };
                if !value.is_empty() {
                    write!(out, r#"<w:{key} w:val="{}"/>"#, escaped(value)).unwrap();
                }
            }
            ("id", Some(id)) => write!(out, r#"<w:id w:val="{id}"/>"#).unwrap(),
            ("lock", _) => out.push_str(lock_xml(form)),
            ("showingPlcHdr", _) if form.prompt => out.push_str("<w:showingPlcHdr/>"),
            ("showingPlcHdr", _) => {}
            _ => out.push_str(setting(control, key).map_or("", contents)),
        }
    }
    let rest = old.into_iter().flat_map(|p| p.children());
    for n in rest.filter(|n| n.is_element()) {
        let words = n.tag_name().namespace() == control.tag_name().namespace();
        if words && ORDER.contains(&name(n)) {
            continue;
        }
        if words && name(n) == "text" {
            out.push_str(text_xml(form));
        } else {
            out.push_str(contents(n));
        }
    }
    out + &old.map_or_else(|| "</w:sdtPr>".to_owned(), |p| end_tag(contents(p)))
}
fn set(edits: &mut Edits, control: Node<'_>, form: &ContentControl, id: Option<u32>) {
    let next = settings(control, form, id);
    let range = find(control, "sdtPr").map_or_else(
        || {
            let at = control.range().start + element_head(contents(control));
            at..at
        },
        |p| p.range(),
    );
    edits.push((range, next));
}

/// One run with this text, its line breaks and its tabs.
fn run(text: &str, look: &str) -> String {
    let mut out = format!("<w:r>{look}");
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push_str("<w:br/>");
        }
        for (j, part) in line.split('\t').enumerate() {
            if j > 0 {
                out.push_str("<w:tab/>");
            }
            if !part.is_empty() {
                out.push_str(r#"<w:t xml:space="preserve">"#);
                escape_xml_text(part, &mut out);
                out.push_str("</w:t>");
            }
        }
    }
    out + "</w:r>"
}
/// The content of a control, with this text in place of what it has. What is
/// more than text is not thrown away with it.
fn filled(control: Node<'_>, form: &ContentControl) -> Result<String> {
    let content = find(control, "sdtContent").ok_or(BAD)?;
    let more = |n: Node<'_>| {
        matches!(
            name(n),
            "sdt"
                | "tbl"
                | "tr"
                | "drawing"
                | "pict"
                | "object"
                | "sectPr"
                | "ins"
                | "del"
                | "fldChar"
                | "fldSimple"
                | "footnoteReference"
                | "endnoteReference"
                | "commentReference"
                | "oMath"
        )
    };
    let cells = content.children().filter(|n| name(*n) == "tc").count();
    if cells > 1 || content.descendants().any(more) {
        return Err("invalid content control");
    }
    let first = content.descendants().find(|n| name(*n) == "r");
    let look = first
        .filter(|_| !prompting(control))
        .and_then(|r| find(r, "rPr"))
        .or_else(|| setting(control, "rPr"));
    let look = match look {
        _ if form.prompt => GRAY,
        Some(look) => contents(look),
        None => "",
    };
    let cell = content.children().find(|n| name(*n) == "tc");
    let host = cell.unwrap_or(content);
    let mut inside = String::new();
    if let Some(p) = host.children().find(|n| name(*n) == "p") {
        let own = find(p, "pPr").map_or("", contents);
        let texts: Vec<&str> = if form.kind == ContentKind::Rich {
            form.text.split('\n').collect()
        } else {
            vec![form.text.as_str()]
        };
        for (i, words) in texts.into_iter().enumerate() {
            let (open, close) = if i == 0 {
                (start_tag(contents(p)), end_tag(contents(p)))
            } else {
                ("<w:p>".into(), "</w:p>".into())
            };
            write!(inside, "{open}{own}{}{close}", run(words, look)).unwrap();
        }
    } else {
        inside = run(&form.text, look);
    }
    if let Some(cell) = cell {
        let own = find(cell, "tcPr").map_or("", contents);
        let (open, close) = (start_tag(contents(cell)), end_tag(contents(cell)));
        inside = format!("{open}{own}{inside}{close}");
    }
    let raw = contents(content);
    Ok(format!("{}{inside}{}", start_tag(raw), end_tag(raw)))
}
/// What is between the start and the end of an element.
fn inner(raw: &str) -> &str {
    let head = element_head(raw);
    let end = raw.rfind("</").filter(|e| *e >= head).unwrap_or(head);
    &raw[head..end]
}

/// Numbers that no control and no drawing of the document has yet.
struct Numbers {
    controls: HashSet<i64>,
    next: u32,
    drawing: u32,
}
impl Numbers {
    fn of(root: Node<'_>) -> Self {
        let number = |n| attribute(n, "val").parse::<i64>().ok();
        let ids = root.descendants().filter(|n| name(*n) == "id");
        let drawings = root.descendants().filter(|n| name(*n) == "docPr");
        Self {
            controls: ids.filter_map(number).collect(),
            next: 100_000,
            drawing: drawings
                .filter_map(|n| attribute(n, "id").parse::<u32>().ok())
                .filter(|id| *id < 1 << 30)
                .max()
                .unwrap_or(0),
        }
    }
    fn control(&mut self) -> u32 {
        loop {
            self.next += 1;
            if !self.controls.contains(&i64::from(self.next)) {
                return self.next;
            }
        }
    }
    fn drawing(&mut self) -> u32 {
        self.drawing += 1;
        self.drawing
    }
}

/// The start of a new control, up to what is in it.
fn opened(form: &ContentControl, id: u32, own: &str) -> String {
    let mut out = String::from("<w:sdt><w:sdtPr>");
    for (key, value) in [("alias", &form.title), ("tag", &form.tag)] {
        if !value.is_empty() {
            write!(out, r#"<w:{key} w:val="{}"/>"#, escaped(value)).unwrap();
        }
    }
    let shown = if form.prompt {
        "<w:showingPlcHdr/>"
    } else {
        ""
    };
    write!(
        out,
        r#"<w:id w:val="{id}"/>{}{shown}{own}</w:sdtPr><w:sdtContent>"#,
        lock_xml(form)
    )
    .unwrap();
    out
}
const CLOSED: &str = "</w:sdtContent></w:sdt>";

/// Put an image in the package. Gives the id of the relationship to it.
fn image(pkg: &mut Package<'_>, data: &[u8]) -> Result<String> {
    let (extension, mime) = crate::drawing::kind(data).ok_or(BAD)?;
    if data.len() > crate::edit::MAX_ONE_PICTURE {
        return Err("the pictures exceed the size limit of a document");
    }
    let folder = crate::parse::directory(pkg.path);
    let (target, path) = (1..)
        .map(|i| format!("media/NososContent{i}.{extension}"))
        .map(|target| (target.clone(), format!("{folder}{target}")))
        .find(|(_, path)| !pkg.parts.keys().any(|p| p.eq_ignore_ascii_case(path)))
        .ok_or(BAD)?;
    pkg.relate(pkg.path, "image", &target)?;
    let types = append(
        pkg.data(TYPES).ok_or(BAD)?,
        &format!(
            r#"<{{}}Override PartName="/{}" ContentType="{mime}"/>"#,
            escaped(&path)
        ),
    )?;
    pkg.changed.insert(TYPES.into(), types.into_bytes());
    pkg.changed.insert(path, data.to_vec());
    let relations = xml(pkg.data(&part_rels(pkg.path)).ok_or(BAD)?)?;
    let own = relations
        .descendants()
        .find(|n| attribute(*n, "Target") == target)
        .ok_or(BAD)?;
    Ok(attribute(own, "Id").to_owned())
}

/// Where in the main part the text at a place of the document is.
fn place(bytes: &[u8], pos: DocPos) -> Result<usize> {
    let (doc, trace) = parse_traced(bytes)?;
    let mut units = trace.units.iter();
    let unit = units
        .find(|u| u.blocks.contains(&pos.block))
        .ok_or("invalid content control")?;
    let mut offset = pos.offset;
    for block in &doc.blocks[unit.blocks.start..pos.block] {
        offset += match block {
            Block::Paragraph(p) => p.runs.iter().map(|r| r.text.len()).sum::<usize>(),
            _ => 1,
        };
    }
    if let Some(Block::Paragraph(p)) = doc.blocks.get(pos.block) {
        if let Some(first) = p.runs.first().filter(|r| r.format.generated_marker) {
            offset = offset.saturating_sub(first.text.len());
        }
    }
    let mut end = 0;
    for leaf in trace.leaves.iter().filter(|l| unit.range.contains(&l.at)) {
        end += leaf.text.len();
        if offset <= end {
            return Ok(leaf.at);
        }
    }
    Ok(unit.range.start)
}

/// Another item like this one. A blank one has the same shape: its controls
/// say what to write in them, or its paragraphs are empty.
fn another(root: Node<'_>, item: Node<'_>, copy: bool) -> Result<String> {
    let mut numbers = Numbers::of(root);
    let mut edits: Edits = vec![];
    let mut settled: Vec<Range<usize>> = vec![];
    let within = item.descendants().filter(|n| name(*n) == "sdt");
    let within: Vec<Node<'_>> = within.filter(|n| *n != item).collect();
    if !copy {
        for control in &within {
            let own = kind(*control);
            let checkbox = find(*control, "sdtPr").is_some_and(|p| find(p, "checkbox").is_some());
            if checkbox || matches!(own, ContentKind::Picture | ContentKind::Repeating) {
                continue;
            }
            let mut form = read(*control);
            form.prompt = true;
            form.text = prompt(Some(*control), arabic(*control)).into();
            // One with more in it than text keeps that.
            let (Ok(next), Some(content)) = (filled(*control, &form), find(*control, "sdtContent"))
            else {
                continue;
            };
            edits.push((content.range(), next));
            set(&mut edits, *control, &form, Some(numbers.control()));
            if let Some((_, settings)) = edits.last_mut() {
                *settings = undated(settings);
            }
            settled.push(control.range());
        }
        if within.is_empty() {
            for p in item.descendants().filter(|n| name(*n) == "p") {
                if settled.iter().any(|s| s.contains(&p.range().start)) {
                    continue;
                }
                let own = find(p, "pPr").map_or("", contents);
                edits.push((p.range(), format!("<w:p>{own}</w:p>")));
                settled.push(p.range());
            }
        }
    }
    for n in item.descendants().filter(|n| n.is_element()) {
        if settled.iter().any(|s| s.contains(&n.range().start)) {
            continue;
        }
        // Names and numbers that only one thing in the document can have.
        let (key, next) = match name(n) {
            "id" if n.parent().is_some_and(|p| name(p) == "sdtPr") => ("val", numbers.control()),
            "docPr" => ("id", numbers.drawing()),
            "bookmarkStart" | "bookmarkEnd" | "commentRangeStart" | "commentRangeEnd"
            | "commentReference" | "permStart" | "permEnd" | "footnoteReference"
            | "endnoteReference" => {
                edits.push((n.range(), String::new()));
                continue;
            }
            _ => {
                for a in n.attributes() {
                    if matches!(a.name(), "paraId" | "textId") {
                        edits.push((a.range(), String::new()));
                    }
                }
                continue;
            }
        };
        if let Some(a) = n.attributes().find(|a| a.name() == key) {
            edits.push((a.range_value(), next.to_string()));
        }
    }
    let start = item.range().start;
    for (range, _) in &mut edits {
        *range = range.start - start..range.end - start;
    }
    checked(contents(item), edits)
}
/// The settings of a date control, without the date.
fn undated(settings: &str) -> String {
    let Some(at) = settings.find("fullDate=") else {
        return settings.to_owned();
    };
    let start = settings[..at].rfind(char::is_whitespace).unwrap_or(at);
    let value = at + "fullDate=".len();
    let end = settings[value + 1..]
        .find(['"', '\''])
        .map_or(value, |e| value + 1 + e + 1);
    format!("{}{}", &settings[..start], &settings[end..])
}
/// The mark of a control whose text only says what to write there.
const PROMPT: &str = "showingPlcHdr";
/// What says which data of the file a control shows.
const BINDING: &str = "dataBinding";
/// More controls than this are not told apart.
const MOST: usize = 1_000_000;

/// Another name for an element, in its start tag and in its end tag.
fn renamed(n: Node<'_>, to: &str) -> Edits {
    let (raw, own, start) = (contents(n), name(n), n.range().start);
    let end = raw.rfind(own).filter(|_| !raw.ends_with("/>"));
    let places = raw.find(own).into_iter().chain(end);
    places
        .map(|at| (start + at..start + at + own.len(), to.to_owned()))
        .collect()
}

/// Whether an element has a name that begins like this and goes on with a
/// number. Text that says the same is no element.
fn has_numbered(raw: &str, stem: &str) -> bool {
    raw.match_indices(stem).any(|(at, _)| {
        let number = raw.as_bytes().get(at + stem.len());
        let tag = raw[..at].rfind('<').map(|open| &raw[open..at]);
        number.is_some_and(u8::is_ascii_digit)
            && tag.is_some_and(|tag| !tag.contains(|c: char| c == '>' || c.is_whitespace()))
    })
}
/// How the names of marks begin while they have numbers: like this, or with
/// another last letter when the file has elements that are called so.
fn unused(raw: &str, stem: &str) -> Result<String> {
    let start = &stem[..stem.len() - 1];
    let others = ('a'..='z').filter(|last| !stem.ends_with(*last));
    std::iter::once(stem.to_owned())
        .chain(others.map(|last| format!("{start}{last}")))
        .find(|stem| !has_numbered(raw, stem))
        .ok_or(BAD)
}

/// What the controls of a part said before it was edited: those that show a
/// prompt, and those of text that are bound to data of the file.
pub(crate) struct Said {
    texts: Vec<String>,
    /// How the names of the marks begin: for prompts, and for bound data.
    stems: [String; 2],
}

impl Said {
    /// Number these controls in the names of their marks. A control takes its
    /// number along wherever it is moved or sorted to, so nobody has to guess
    /// later which one it was: not every control has an id, and copies can have
    /// the same one. The names are as long as before, so every place in `raw`
    /// is still the same.
    pub(crate) fn of(raw: &str) -> Result<(Cow<'_, str>, Self)> {
        let mut texts = vec![];
        if !raw.contains(PROMPT) && !raw.contains(BINDING) {
            let stems = Default::default();
            return Ok((raw.into(), Self { texts, stems }));
        }
        let stems = [unused(raw, "prompt")?, unused(raw, "bound")?];
        let numbered = |mark: Node<'_>, stem: &str, i: usize| {
            let width = name(mark).len() - stem.len();
            renamed(mark, &format!("{stem}{i:0width$}"))
        };
        let tree = xml(raw.as_bytes())?;
        let mut edits = vec![];
        for control in tree.descendants().filter(|n| name(*n) == "sdt").take(MOST) {
            let prompt = setting(control, PROMPT).filter(|_| prompting(control));
            let typed = kind(control) == ContentKind::Plain;
            let typed = typed || setting(control, "comboBox").is_some();
            let binding = setting(control, BINDING).filter(|_| typed);
            if prompt.is_none() && binding.is_none() {
                continue;
            }
            let i = texts.len();
            if let Some(mark) = prompt {
                edits.extend(numbered(mark, &stems[0], i));
            }
            if let Some(mark) = binding {
                edits.extend(numbered(mark, &stems[1], i));
            }
            texts.push(text(control));
        }
        Ok((checked(raw, edits)?.into(), Self { texts, stems }))
    }

    /// The name that a mark had before it got a number, and what its control
    /// said. Nothing for an element that only has a name like it.
    fn before(&self, mark: Node<'_>) -> Option<(&'static str, &str)> {
        let own = name(mark);
        let [prompt, bound] = &self.stems;
        let (was, number) = match own.strip_prefix(prompt.as_str()) {
            Some(number) => (PROMPT, number),
            None => (BINDING, own.strip_prefix(bound.as_str())?),
        };
        if own.len() != was.len() || !number.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let said: &str = self.texts.get(number.parse::<usize>().ok()?)?;
        Some((was, said))
    }

    /// Take the numbers away again after the edit. Text typed over what a
    /// control said to write is text of the document: the control no longer
    /// says that it only shows a prompt. Text typed into a control that is
    /// bound to data of the file goes there too: Word shows that data, and not
    /// what the control has in it.
    pub(crate) fn settle(
        self,
        after: String,
        parts: &Parts,
        changed: &mut Changes,
    ) -> Result<String> {
        if self.texts.is_empty() {
            return Ok(after);
        }
        let tree = xml(after.as_bytes())?;
        let mut edits = vec![];
        let (mut answered, mut written, mut unknown) = (0, 0, 0);
        for mark in tree.descendants().filter(|n| n.is_element()) {
            let Some((own, was)) = self.before(mark) else {
                continue;
            };
            let words = mark.tag_name().namespace();
            let control = mark.ancestors().nth(2);
            let control = control.filter(|n| name(*n) == "sdt");
            let Some(control) = control.filter(|n| n.tag_name().namespace() == words) else {
                continue;
            };
            let now = text(control);
            if own == PROMPT && was != now {
                answered += 1;
                edits.push((mark.range(), String::new()));
                continue;
            }
            edits.extend(renamed(mark, own));
            if was == now {
                continue;
            }
            // A list that takes other text too has a value for each of its own.
            let items = setting(control, "comboBox").into_iter();
            let item = items
                .flat_map(|list| list.children())
                .find(|item| attribute(*item, "displayText") == now);
            let value = item
                .map(|item| attribute(item, "value"))
                .filter(|value| !value.is_empty())
                .unwrap_or(&now);
            // Data that is not in the file cannot say something else than the
            // text. With data that is there and cannot be written, nothing is
            // saved.
            match crate::controls::write_back(parts, mark, value, changed) {
                Ok(true) => written += 1,
                Ok(false) => unknown += 1,
                Err(_) => return Err("the data of the content control cannot be written"),
            }
        }
        tracing::debug!(
            answered,
            written,
            unknown,
            "looked for text typed into content controls"
        );
        let settled = checked(&after, edits)?;
        // No number is left in a file.
        if self.stems.iter().any(|stem| has_numbered(&settled, stem)) {
            return Err(BAD);
        }
        Ok(settled)
    }
}
/// The items of a section that can get more of them, or fewer.
fn repeated<'a>(root: Node<'a>, index: usize) -> Result<Vec<Node<'a>>> {
    let control = nth(root, index)?;
    if kind(control) != ContentKind::Repeating {
        return Err(BAD);
    }
    editable(control)?;
    let settings = find(control, "sdtPr").ok_or(BAD)?;
    let refused = settings.descendants().any(|n| {
        // Word makes the items from the data the section is bound to.
        name(n) == "dataBinding"
            || (name(n) == "doNotAllowInsertDeleteSection" && super::super::on(n))
    });
    if refused {
        return Err(LOCKED);
    }
    Ok(items(control))
}

impl Document {
    /// How many content controls the Word file of the document has. An
    /// OpenDocument file keeps what is in them, but not the controls.
    pub fn content_control_count(&self) -> usize {
        let count = |bytes: &[u8]| -> Result<usize> {
            let parts = unpack(bytes)?;
            let path = main_part(&parts)?.ok_or(BAD)?;
            let tree = xml(parts.get(&path).ok_or(BAD)?)?;
            Ok(controls(tree.root_element()).len())
        };
        let origin = self.origin.as_ref();
        origin.map_or(0, |o| count(o.bytes()).unwrap_or(0))
    }
}

impl EditSession {
    /// The content controls of the text, and the one the caret is in.
    pub fn content_controls(
        &self,
        caret: Option<DocPos>,
    ) -> Result<(Vec<ContentControl>, Option<usize>)> {
        let doc = self.document();
        if doc.origin.is_none() {
            return Ok(Default::default());
        }
        if doc.reviewed_as_odt() {
            return Err(BAD);
        }
        let bytes = crate::write::write_docx(doc)?;
        let parts = unpack(&bytes)?;
        let path = main_part(&parts)?.unwrap_or_else(|| "word/document.xml".into());
        let tree = xml(parts.get(&path).ok_or(BAD)?)?;
        let all = controls(tree.root_element());
        let at = match caret {
            Some(pos) if !all.is_empty() => Some(place(&bytes, pos)?),
            _ => None,
        };
        let has = |n: &Node<'_>| at.is_some_and(|at| n.range().contains(&at));
        let current = all.iter().rposition(has);
        let mut read: Vec<ContentControl> = all.iter().map(|n| read(*n)).collect();
        for (control, n) in read.iter_mut().zip(&all) {
            control.item = items(*n).iter().position(has).unwrap_or(0);
        }
        tracing::debug!(count = read.len(), "listed the content controls");
        Ok((read, current))
    }

    /// Put a new control at the start of a range. One for a repeating section
    /// goes around the paragraphs of the range, which become its first item.
    pub fn insert_content(
        &mut self,
        range: crate::edit::DocRange,
        form: &ContentControl,
        picture: Option<&[u8]>,
    ) -> Result<()> {
        let (from, to) = range.ordered();
        let arabic = match self.document().blocks.get(from.block) {
            Some(Block::Paragraph(p)) => p.format.rtl,
            _ => return Err(BAD),
        };
        let section = self.section(self.section_of(from.block));
        let room = (section.width - section.margins[1] - section.margins[3]).max(36.);
        let mut form = form.clone();
        if form.text.is_empty() {
            form.prompt = true;
            form.text = prompt(None, arabic).into();
        }
        if form.kind == ContentKind::Plain && !form.lines && form.text.contains('\n') {
            return Err(BAD);
        }
        self.research(|pkg| {
            let mut numbers = Numbers::of(pkg.root);
            let look = if form.prompt { GRAY } else { "" };
            match form.kind {
                ContentKind::Rich | ContentKind::Plain => {
                    let own = match form.kind {
                        ContentKind::Plain => text_xml(&form),
                        _ => "",
                    };
                    let open = opened(&form, numbers.control(), own);
                    let fragment = format!("{open}{}{CLOSED}", run(&form.text, look));
                    pkg.inline(from, fragment, false)
                }
                ContentKind::Picture => {
                    form.prompt = picture.is_none();
                    let data = picture.unwrap_or(&BLANK);
                    let rel = image(pkg, data)?;
                    let [w, h] = match (picture, crate::drawing::pixels(data)) {
                        (Some(_), Some([w, h])) if w > 0. && h > 0. => [w * 0.75, h * 0.75],
                        _ => [144., 144.],
                    };
                    let scale = (room / w).min(crate::LONGEST_SIDE / h).min(1.);
                    let shown = crate::Picture {
                        data: Some(data.into()),
                        width: (w * scale).max(1.),
                        height: (h * scale).max(1.),
                        alt: form.title.as_str().into(),
                        ..Default::default()
                    };
                    let strict = pkg.word().starts_with("http://purl.");
                    let drawing = crate::drawing::new(&shown, &rel, numbers.drawing(), strict);
                    let open = opened(&form, numbers.control(), "<w:picture/>");
                    pkg.inline(from, format!("{open}<w:r>{drawing}</w:r>{CLOSED}"), false)
                }
                ContentKind::Repeating => {
                    form.prompt = false;
                    let (_, trace) = parse_traced(pkg.bytes)?;
                    let paragraph = |block: usize| {
                        let unit = trace.units.iter().find(|u| u.blocks.contains(&block))?;
                        let mut all = pkg.root.descendants();
                        all.find(|n| name(*n) == "p" && n.range() == unit.range)
                    };
                    let first = paragraph(from.block).ok_or(BAD)?;
                    let last = paragraph(to.block).ok_or(BAD)?;
                    let whole = first.range().start..last.range().end;
                    let parent = first.parent().filter(|p| last.parent() == Some(*p));
                    let ends_section = parent.ok_or(BAD)?.children().any(|c| {
                        whole.contains(&c.range().start)
                            && c.descendants().any(|n| name(n) == "sectPr")
                    });
                    if ends_section {
                        return Err(BAD);
                    }
                    reachable(first)?;
                    let own = format!(r#"<w15:repeatingSection xmlns:w15="{W15}"/>"#);
                    let one = format!(r#"<w15:repeatingSectionItem xmlns:w15="{W15}"/>"#);
                    let open = opened(&form, numbers.control(), &own);
                    let item = opened(&ContentControl::default(), numbers.control(), &one);
                    pkg.edits
                        .push((whole.start..whole.start, format!("{open}{item}")));
                    pkg.edits
                        .push((whole.end..whole.end, format!("{CLOSED}{CLOSED}")));
                    Ok(())
                }
                _ => Err(BAD),
            }
        })?;
        tracing::info!(
            kind = ?form.kind,
            prompt = form.prompt,
            keep = form.keep,
            fixed = form.fixed,
            "inserted a content control"
        );
        Ok(())
    }

    /// Give a control other settings, or another text. One without text says
    /// what to write there.
    pub fn change_content(&mut self, index: usize, form: &ContentControl) -> Result<()> {
        let mut form = form.clone();
        let mut rewritten = false;
        self.research(|pkg| {
            let control = nth(pkg.root, index)?;
            let old = read(control);
            if old.kind != form.kind {
                return Err(BAD);
            }
            reachable(control)?;
            let holds_text = matches!(form.kind, ContentKind::Rich | ContentKind::Plain);
            rewritten = holds_text && (old.text != form.text || old.prompt != form.prompt);
            if !holds_text {
                form.prompt = old.prompt;
            }
            if rewritten {
                // Taking the lock away and writing is one step.
                if old.fixed && form.fixed {
                    return Err(LOCKED);
                }
                let unwritable = crate::controls::unwritable(pkg.parts, pkg.root);
                if unwritable.contains(&control.range().start) {
                    return Err(UNWRITABLE);
                }
                if form.text.is_empty() {
                    form.prompt = true;
                    form.text = prompt(Some(control), arabic(control)).into();
                }
                if form.kind == ContentKind::Plain && !form.lines && form.text.contains('\n') {
                    return Err(BAD);
                }
                let content = find(control, "sdtContent").ok_or(BAD)?;
                pkg.edits.push((content.range(), filled(control, &form)?));
                if let Some(binding) = setting(control, "dataBinding") {
                    let value = if form.prompt { "" } else { &form.text };
                    crate::controls::bind(pkg.parts, binding, value, &mut pkg.changed)?;
                }
            }
            set(&mut pkg.edits, control, &form, None);
            Ok(())
        })?;
        tracing::info!(
            kind = ?form.kind,
            rewritten,
            prompt = form.prompt,
            keep = form.keep,
            fixed = form.fixed,
            "changed a content control"
        );
        Ok(())
    }

    /// Show another image in a picture control, as wide as the one before.
    pub fn content_picture(&mut self, index: usize, data: &[u8]) -> Result<()> {
        self.research(|pkg| {
            let control = nth(pkg.root, index)?;
            if kind(control) != ContentKind::Picture {
                return Err(BAD);
            }
            editable(control)?;
            // Word would go on showing the picture in the data.
            let binding = setting(control, "dataBinding");
            if binding.is_some_and(|b| crate::controls::is_stored(pkg.parts, b)) {
                return Err(UNWRITABLE);
            }
            let content = find(control, "sdtContent").ok_or(BAD)?;
            let mut images = content.descendants().filter(|n| name(*n) == "blip");
            let (Some(blip), None) = (images.next(), images.next()) else {
                return Err(BAD);
            };
            let shown = blip.attributes().find(|a| a.name() == "embed");
            let shown = shown.ok_or(BAD)?.range_value();
            let rel = image(pkg, data)?;
            pkg.edits.push((shown, rel));
            // The same picture as a drawing, and the crop of the old one.
            let beside = blip.parent().into_iter().flat_map(|p| p.children());
            for n in blip.children().chain(beside) {
                if matches!(name(n), "extLst" | "srcRect") {
                    pkg.edits.push((n.range(), String::new()));
                }
            }
            if let Some([w, h]) = crate::drawing::pixels(data).filter(|s| s[0] > 0. && s[1] > 0.) {
                for n in content
                    .descendants()
                    .filter(|n| name(*n).starts_with("ext"))
                {
                    let side = |key| n.attributes().find(|a| a.name() == key);
                    let (Some(cx), Some(cy)) = (side("cx"), side("cy")) else {
                        continue;
                    };
                    let wide: f32 = cx.value().parse().map_err(|_| BAD)?;
                    let tall = (wide * h / w).clamp(1., crate::LONGEST_SIDE * 12700.);
                    pkg.edits.push((cy.range_value(), format!("{tall:.0}")));
                }
            }
            let mut form = read(control);
            form.prompt = false;
            set(&mut pkg.edits, control, &form, None);
            Ok(())
        })?;
        tracing::info!(bytes = data.len(), "changed the picture of a control");
        Ok(())
    }

    /// Add an item after this one: a copy of it, or a blank one of its shape.
    pub fn add_item(&mut self, index: usize, item: usize, copy: bool) -> Result<()> {
        let mut count = 0;
        self.research(|pkg| {
            let all = repeated(pkg.root, index)?;
            let like = *all.get(item).ok_or(BAD)?;
            count = all.len() + 1;
            if count > MAX_ITEMS {
                return Err("entry limit");
            }
            let at = like.range().end;
            pkg.edits.push((at..at, another(pkg.root, like, copy)?));
            Ok(())
        })?;
        tracing::info!(count, copy, "added an item to a repeating section");
        Ok(())
    }

    /// Remove an item. The last one stays, as Word keeps it.
    pub fn remove_item(&mut self, index: usize, item: usize) -> Result<()> {
        let mut count = 0;
        self.research(|pkg| {
            let all = repeated(pkg.root, index)?;
            let gone = *all.get(item).filter(|_| all.len() > 1).ok_or(BAD)?;
            if holds_lock(gone) {
                return Err(LOCKED);
            }
            count = all.len() - 1;
            pkg.edits.push((gone.range(), String::new()));
            Ok(())
        })?;
        tracing::info!(count, "removed an item of a repeating section");
        Ok(())
    }

    /// Take a control away and leave what is in it.
    pub fn unwrap_content(&mut self, index: usize) -> Result<()> {
        self.research(|pkg| {
            let control = nth(pkg.root, index)?;
            reachable(control)?;
            if locks(control).0 {
                return Err(LOCKED);
            }
            let content = find(control, "sdtContent").ok_or(BAD)?;
            let all = items(control);
            let left: String = if !all.is_empty() {
                let held = all.iter().filter_map(|n| find(*n, "sdtContent"));
                held.map(|c| inner(contents(c))).collect()
            } else if prompting(control) && kind(control) != ContentKind::Picture {
                // What says what to write is no text of the document.
                let mut form = read(control);
                form.prompt = false;
                form.text.clear();
                inner(&filled(control, &form)?).to_owned()
            } else {
                inner(contents(content)).to_owned()
            };
            pkg.edits.push((control.range(), left));
            Ok(())
        })?;
        tracing::info!("took a content control away");
        Ok(())
    }
}

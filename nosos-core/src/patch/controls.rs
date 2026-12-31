// SPDX-License-Identifier: MPL-2.0
//! Word controls. Resolve against the current serialized document on each
//! transaction so offsets never outlive their source package.
use super::*;
const BAD: &str = "invalid form control";
const W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";

#[derive(Debug)]
pub struct Control {
    pub title: String,
    pub hint: String,
    pub kind: &'static str,
    pub options: Vec<String>,
    pub value: String,
}
fn escaped(s: &str) -> String {
    let mut out = String::new();
    escape_xml_attr(s, &mut out);
    out
}
fn val<'a>(n: Node<'a>, tag: &str) -> &'a str {
    find(n, tag).map_or("", |v| attribute(v, "val"))
}
fn legacy(n: Node<'_>) -> bool {
    matches!(name(n), "checkBox" | "ddList" | "textInput")
}
fn fields<'a>(root: Node<'a>) -> impl Iterator<Item = Node<'a>> {
    root.descendants().filter(|n| {
        let Some(p) = n.parent_element() else {
            return false;
        };
        // The lock of a control is one for all that is in it.
        let locked = || {
            let mut around = n.ancestors().filter(|a| name(*a) == "sdt");
            around.any(|a| {
                let own = find(a, "sdtPr").map_or("", |p| val(p, "lock"));
                matches!(own, "contentLocked" | "sdtContentLocked")
            })
        };
        match name(p) {
            "sdtPr" => {
                matches!(name(*n), "checkbox" | "dropDownList" | "comboBox" | "date") && !locked()
            }
            "ffData" => {
                legacy(*n)
                    && find(p, "enabled").is_none_or(on)
                    && (name(*n) != "textInput" || val(*n, "type") == "date")
                    && !locked()
            }
            _ => false,
        }
    })
}
fn content<'a>(n: Node<'a>) -> Option<Node<'a>> {
    find(n.parent()?.parent()?, "sdtContent")
}
fn describe(n: Node<'_>) -> Result<Control> {
    let p = n.parent().ok_or(BAD)?;
    let old = legacy(n);
    let mut shown = content(n)
        .map(|c| {
            c.descendants()
                .filter(|t| name(*t) == "t")
                .filter_map(|t| t.text())
                .collect::<String>()
        })
        .unwrap_or_default();
    if name(n) == "textInput" {
        shown = legacy_text(n)?
            .into_iter()
            .filter_map(|t| t.text())
            .collect();
        let parts: Vec<_> = shown.split('/').collect();
        if let [a, b, year] = parts.as_slice() {
            let (month, day) = if val(n, "format") == "dd/MM/yyyy" {
                (b, a)
            } else {
                (a, b)
            };
            shown = format!("{year}-{month:0>2}-{day:0>2}");
        }
    }
    let mut options = vec![];
    let (kind, value) = match name(n) {
        "checkbox" | "checkBox" => (
            "check",
            u8::from(
                find(n, "checked")
                    .or_else(|| find(n, "default"))
                    .is_some_and(on),
            )
            .to_string(),
        ),
        "date" | "textInput" => (
            "date",
            attribute(n, "fullDate")
                .get(..10)
                .unwrap_or(&shown)
                .to_owned(),
        ),
        _ => {
            let mut index = val(n, "result").parse::<usize>().unwrap_or_default();
            for item in n
                .children()
                .filter(|v| matches!(name(*v), "listItem" | "listEntry"))
            {
                let mut label = attribute(item, "displayText");
                if label.is_empty() {
                    label = attribute(item, if old { "val" } else { "value" });
                }
                if !old && label == shown {
                    index = options.len();
                }
                options.push(label.to_owned());
            }
            ("list", index.to_string())
        }
    };
    Ok(Control {
        title: val(p, if old { "name" } else { "alias" }).into(),
        hint: val(p, if old { "helpText" } else { "tag" }).into(),
        kind,
        value,
        options,
    })
}
fn source(doc: &Document) -> Result<(Vec<u8>, Parts, String)> {
    if doc.reviewed_as_odt() {
        return Err(BAD);
    }
    let bytes = crate::write::write_docx(doc)?;
    let parts = unpack(&bytes)?;
    let main = main_part(&parts)?.unwrap_or_else(|| "word/document.xml".into());
    Ok((bytes, parts, main))
}
pub(crate) fn read(doc: &Document) -> Result<Vec<Control>> {
    let (_, parts, main) = source(doc)?;
    let tree = xml(parts.get(&main).ok_or(BAD)?)?;
    fields(tree.root_element()).map(describe).collect()
}
fn checkbox(value: &str) -> Result<&'static str> {
    match value {
        "0" => Ok("☐"),
        "1" => Ok("☒"),
        _ => Err(BAD),
    }
}
fn insert(kind: &str, title: &str, hint: &str, options: &str, ns: &str) -> Result<String> {
    let mut props = String::new();
    let label = match kind {
        "check" => {
            props = format!(
                r#"<w14:checkbox xmlns:w14="{W14}"><w14:checked w14:val="0"/><w14:checkedState w14:val="2612" w14:font="MS Gothic"/><w14:uncheckedState w14:val="2610" w14:font="MS Gothic"/></w14:checkbox>"#
            );
            checkbox("0")?
        }
        "list" => {
            props.push_str("<w:dropDownList>");
            for item in options.split('|').map(str::trim) {
                if item.is_empty() {
                    return Err(BAD);
                }
                let item = escaped(item);
                props.push_str(&format!(
                    r#"<w:listItem w:displayText="{item}" w:value="{item}"/>"#
                ));
            }
            props.push_str("</w:dropDownList>");
            options.split('|').next().ok_or(BAD)?.trim()
        }
        "date" => {
            props.push_str(r#"<w:date><w:dateFormat w:val="yyyy-MM-dd"/></w:date>"#);
            "YYYY-MM-DD"
        }
        _ => return Err("invalid form control"),
    };
    Ok(format!(
        r#"<w:p xmlns:w="{ns}"><w:sdt><w:sdtPr><w:alias w:val="{}"/><w:tag w:val="{}"/>{props}</w:sdtPr><w:sdtContent><w:r><w:t>{}</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
        escaped(title),
        escaped(hint),
        escaped(label)
    ))
}
type Edits = Vec<(Range<usize>, String)>;
fn state(
    raw: &str,
    n: Node<'_>,
    tag: &str,
    value: &str,
    ns: &str,
    edits: &mut Edits,
) -> Result<()> {
    let next = format!(r#"<x:{tag} xmlns:x="{ns}" x:val="{value}"/>"#);
    if let Some(prev) = find(n, tag) {
        edits.push((prev.range(), next));
    } else {
        let r = n.range();
        let old = &raw[r.clone()];
        if old.ends_with("/>") {
            edits.push((r, format!("{}{next}{}", start_tag(old), end_tag(old))));
        } else {
            let at = if matches!(tag, "result" | "checked") && name(n) != "checkBox" {
                r.start + start_tag(old).len()
            } else {
                r.start + old.rfind("</").ok_or(BAD)?
            };
            edits.push((at..at, next));
        }
    }
    Ok(())
}
fn legacy_text<'a>(n: Node<'a>) -> Result<Vec<Node<'a>>> {
    let begin = n.ancestors().find(|x| name(*x) == "fldChar").ok_or(BAD)?;
    let para = begin.ancestors().find(|x| name(*x) == "p").ok_or(BAD)?;
    let mut result = false;
    let mut text = vec![];
    for node in para
        .descendants()
        .filter(|t| t.range().start >= begin.range().end)
    {
        match name(node) {
            "fldChar" => match attribute(node, "fldCharType") {
                "separate" => result = true,
                "end" => return Ok(text),
                _ => return Err(BAD),
            },
            "t" if result => text.push(node),
            _ => (),
        }
    }
    Err(BAD)
}
fn fill(raw: &str, n: Node<'_>, value: &str, ns: &str, edits: &mut Edits) -> Result<String> {
    let field = describe(n)?;
    let old = legacy(n);
    let mut bound = value.to_owned();
    let label = match field.kind {
        "check" => {
            let fallback = checkbox(value)?;
            state(raw, n, "checked", value, if old { ns } else { W14 }, edits)?;
            bound = if value == "1" { "true" } else { "false" }.into();
            u32::from_str_radix(
                val(
                    n,
                    if value == "1" {
                        "checkedState"
                    } else {
                        "uncheckedState"
                    },
                ),
                16,
            )
            .ok()
            .and_then(char::from_u32)
            .map_or_else(|| fallback.into(), |c| c.to_string())
        }
        "list" => {
            let i = value.parse::<usize>().map_err(|_| BAD)?;
            let label = field.options.get(i).ok_or(BAD)?.clone();
            if old {
                state(raw, n, "result", &i.to_string(), ns, edits)?;
            } else {
                bound = attribute(
                    n.children()
                        .filter(|v| name(*v) == "listItem")
                        .nth(i)
                        .ok_or(BAD)?,
                    "value",
                )
                .into();
            }
            label
        }
        _ => {
            let (y, m, d) = parse_date(value).ok_or(BAD)?;
            if !old {
                bound = format!("{value}T00:00:00Z");
                if let Some(a) = n.attributes().find(|a| a.name() == "fullDate") {
                    edits.push((a.range_value(), bound.clone()));
                } else {
                    let at = n.range().start
                        + raw[n.range()]
                            .find([' ', '/', '>', '\n', '\t'])
                            .ok_or(BAD)?;
                    edits.push((
                        at..at,
                        format!(r#" xmlns:datew="{ns}" datew:fullDate="{bound}""#),
                    ));
                }
            }
            let format = val(n, if old { "format" } else { "dateFormat" });
            match format {
                "M/d/yyyy" => format!("{m}/{d}/{y:04}"),
                "MM/dd/yyyy" => format!("{m:02}/{d:02}/{y:04}"),
                "dd/MM/yyyy" => format!("{d:02}/{m:02}/{y:04}"),
                _ => value.into(),
            }
        }
    };
    let texts = if old {
        legacy_text(n)?
    } else {
        let c = content(n).ok_or(BAD)?;
        if c.descendants().any(|x| name(x) == "sdt") {
            return Err(BAD);
        }
        if let Some(ph) = n.parent().and_then(|p| find(p, "showingPlcHdr")) {
            edits.push((ph.range(), String::new()));
        }
        c.descendants().filter(|x| name(*x) == "t").collect()
    };
    if texts.is_empty() {
        if old && field.kind == "check" {
            return Ok(bound);
        }
        let c = content(n).ok_or(BAD)?;
        if c.children().any(|x| x.is_element()) {
            return Err(BAD);
        }
        let old_content = &raw[c.range()];
        edits.push((
            c.range(),
            format!(
                r#"{}<w:r xmlns:w="{ns}"><w:t>{}</w:t></w:r>{}"#,
                start_tag(old_content),
                escaped(&label),
                end_tag(old_content)
            ),
        ));
    }
    for (i, t) in texts.into_iter().enumerate() {
        let s = &raw[t.range()];
        edits.push((
            t.range(),
            format!(
                "{}{}{}",
                start_tag(s),
                if i == 0 {
                    escaped(&label)
                } else {
                    String::new()
                },
                end_tag(s)
            ),
        ));
    }
    Ok(bound)
}
pub(crate) fn change(
    doc: &Document,
    update: Option<(usize, &str)>,
    new: Option<(&str, &str, &str, &str)>,
) -> Result<Document> {
    if doc
        .restriction()
        .is_some_and(|mode| mode != "forms" || new.is_some())
    {
        return Err(BAD);
    }
    let (bytes, parts, main) = source(doc)?;
    let tree = xml(parts.get(&main).ok_or(BAD)?)?;
    let root = tree.root_element();
    let raw = tree.input_text();
    let ns = root.tag_name().namespace().ok_or(BAD)?;
    let mut changed = BTreeMap::new();
    let mut edits = vec![];
    if let Some((index, value)) = update {
        let n = fields(root).nth(index).ok_or(BAD)?;
        let bound = fill(raw, n, value, ns, &mut edits)?;
        if let Some(binding) = n.parent().and_then(|p| find(p, "dataBinding")) {
            bind(&parts, binding, &bound, &mut changed)?;
        }
    } else if let Some((kind, title, hint, options)) = new {
        let body = find(root, "body").ok_or(BAD)?;
        let at = find(body, "sectPr")
            .map(|s| s.range().start)
            .or_else(|| {
                raw[body.range()]
                    .rfind("</")
                    .map(|i| body.range().start + i)
            })
            .ok_or(BAD)?;
        edits.push((at..at, insert(kind, title, hint, options, ns)?));
    }
    let unsigned = has_signature(&bytes);
    if unsigned {
        unsign(&parts, &mut changed)?;
    }
    // Malformed nested result runs must not yield overlapping source edits.
    edits.sort_by_key(|e| e.0.start);
    if edits.windows(2).any(|pair| pair[0].0.end > pair[1].0.start) {
        return Err(BAD);
    }
    changed.insert(main, splice(raw, edits).into_bytes());
    crate::parse(&repack(&bytes, changed, unsigned)?)
}

/// A name in the path of a binding, and its namespace.
type Named<'a> = (&'a str, Option<&'a str>);
fn named<'a>(b: Node<'a>, tag: &'a str) -> Result<Named<'a>> {
    let (prefix, local) = match tag.split_once(':') {
        Some((prefix, local)) => (Some(prefix), local),
        None => (None, tag),
    };
    // Anything else is no name: `*`, `text()`, `..`, an axis or a sum of paths.
    let first = |c: char| !c.is_ascii() || c.is_ascii_alphabetic() || c == '_';
    let other = |c: char| first(c) || c.is_ascii_digit() || matches!(c, '-' | '.');
    if !local.starts_with(first) || !local.chars().all(other) {
        return Err(BAD);
    }
    let Some(prefix) = prefix else {
        return Ok((local, None));
    };
    let key = format!("xmlns:{prefix}=");
    let mapping = attribute(b, "prefixMappings")
        .split_once(&key)
        .ok_or(BAD)?
        .1;
    let quote = mapping
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"'))
        .ok_or(BAD)?;
    let namespace = mapping[1..].split_once(quote).ok_or(BAD)?.0;
    Ok((local, Some(namespace)))
}
/// The path of a binding: elements with their numbers, and an attribute of the
/// last one or none.
struct Path<'a> {
    elements: Vec<(Named<'a>, usize)>,
    attribute: Option<Named<'a>>,
}
/// Read all of the path before it is looked for in the data. One that is not
/// understood says nothing about what is there.
fn path<'a>(b: Node<'a>) -> Result<Path<'a>> {
    let whole = attribute(b, "xpath").trim();
    let mut steps = whole.strip_prefix('/').ok_or(BAD)?.split('/').peekable();
    let mut read = Path {
        elements: vec![],
        attribute: None,
    };
    while let Some(step) = steps.next() {
        if let Some(tag) = step.strip_prefix('@') {
            // An attribute has nothing in it.
            if steps.peek().is_some() {
                return Err(BAD);
            }
            read.attribute = Some(named(b, tag)?);
            break;
        }
        let (tag, number) = match step.split_once('[') {
            Some((tag, number)) => {
                let number = number.strip_suffix(']').ok_or(BAD)?;
                (tag, number.parse::<usize>().map_err(|_| BAD)?)
            }
            None => (step, 1),
        };
        let index = number.checked_sub(1).ok_or(BAD)?;
        read.elements.push((named(b, tag)?, index));
    }
    Ok(read)
}
/// Where the value is in this data that a control is bound to, and whether it
/// is one of an attribute. None when the data has nothing there, and an error
/// when nobody can say or it is no text that can be written.
fn place(tree: &roxmltree::Document<'_>, b: Node<'_>) -> Result<Option<(Range<usize>, bool)>> {
    let path = path(b)?;
    let mut node = tree.root();
    for ((local, namespace), index) in path.elements {
        let next = node
            .children()
            .filter(|x| x.is_element() && name(*x) == local)
            .filter(|x| x.tag_name().namespace() == namespace)
            .nth(index);
        let Some(next) = next else {
            return Ok(None);
        };
        node = next;
    }
    if let Some((local, namespace)) = path.attribute {
        let own = node
            .attributes()
            .find(|a| a.name() == local && a.namespace() == namespace);
        return Ok(own.map(|a| (a.range_value(), true)));
    }
    if node.children().any(|c| c.is_element()) {
        return Err(BAD);
    }
    Ok(Some((node.range(), false)))
}
/// The part with the data that a control is bound to, or none when it is not in
/// the file: then Word shows what the control has in it. A control that does
/// not say which data it means has the only one that its path `leads` into.
/// When its path cannot be followed, that data can be in any of the parts.
fn store(
    parts: &Parts,
    b: Node<'_>,
    mut leads: impl FnMut(&str) -> Result<bool>,
) -> Result<Option<String>> {
    const PROPERTIES: &str = "customXml/itemProps";
    let id = attribute(b, "storeItemID").trim();
    let all = parts
        .iter()
        .filter(|(p, _)| p.starts_with("customXml/item") && p.ends_with(".xml"));
    if id.is_empty() {
        let mut found = None;
        for (item, _) in all.filter(|(p, _)| !p.starts_with(PROPERTIES)) {
            if leads(item)? && found.replace(item.clone()).is_some() {
                return Err(BAD);
            }
        }
        return Ok(found);
    }
    for (path, data) in all.filter(|(p, _)| p.starts_with(PROPERTIES)) {
        let props = xml(data)?;
        let own = attribute(props.root_element(), "itemID").trim();
        if own.eq_ignore_ascii_case(id) {
            return Ok(Some(path.replacen("itemProps", "item", 1)));
        }
    }
    Ok(None)
}
/// The same for one control alone.
fn store_of(parts: &Parts, b: Node<'_>) -> Result<Option<String>> {
    store(parts, b, |item| {
        let tree = xml(parts.get(item).ok_or(BAD)?)?;
        Ok(place(&tree, b)?.is_some())
    })
}
/// Whether the file has the data that a control is bound to.
pub(super) fn is_stored(parts: &Parts, b: Node<'_>) -> bool {
    !matches!(store_of(parts, b), Ok(None))
}
/// Write the value of a control to the data it is bound to. Gives whether the
/// file has that data. Never silently write a display-only answer when the
/// binding cannot be resolved unambiguously.
pub(super) fn write_back(
    parts: &Parts,
    b: Node<'_>,
    value: &str,
    changed: &mut BTreeMap<String, Vec<u8>>,
) -> Result<bool> {
    let Some(item) = store_of(parts, b)? else {
        return Ok(false);
    };
    // Another control may have changed the same data just before.
    let data = changed.get(&item).cloned();
    let data = data.or_else(|| parts.get(&item).map(|d| d.to_vec()));
    let data = data.ok_or(BAD)?;
    let tree = xml(&data)?;
    let (range, inside) = place(&tree, b)?.ok_or(BAD)?;
    // In an attribute, a line break by itself would be read as a space.
    let line = |line: &str| {
        line.split('\t')
            .map(escaped)
            .collect::<Vec<_>>()
            .join("&#9;")
    };
    let mut next = value
        .split('\n')
        .map(line)
        .collect::<Vec<_>>()
        .join("&#10;");
    if !inside {
        let old = &tree.input_text()[range.clone()];
        next = format!("{}{next}{}", start_tag(old), end_tag(old));
    }
    let text = splice(tree.input_text(), vec![(range, next)]);
    if text.len() > MAX_XML_ENTRY_BYTES {
        return Err("entry limit");
    }
    changed.insert(item, text.into_bytes());
    Ok(true)
}
/// The same for a control that is nothing without its data.
pub(super) fn bind(
    parts: &Parts,
    b: Node<'_>,
    value: &str,
    changed: &mut BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    if !write_back(parts, b, value, changed)? {
        return Err(BAD);
    }
    Ok(())
}
/// Where the controls begin in this part that show data of the file which text
/// typed into them could not be written to. Word would show the data and not
/// that text, so it is refused when it is typed, and not when it is saved.
pub(crate) fn unwritable(parts: &Parts, root: Node<'_>) -> HashSet<usize> {
    const KINDS: [&str; 14] = [
        "text",
        "comboBox",
        "picture",
        "date",
        "dropDownList",
        "checkbox",
        "docPartObj",
        "docPartList",
        "citation",
        "bibliography",
        "equation",
        "group",
        "repeatingSection",
        "repeatingSectionItem",
    ];
    let mut found = HashSet::new();
    if !root.document().input_text().contains("dataBinding") {
        return found;
    }
    // Many controls can show the same data.
    let mut trees: HashMap<String, Option<roxmltree::Document<'_>>> = HashMap::new();
    for control in root.descendants().filter(|n| name(*n) == "sdt") {
        let Some(settings) = find(control, "sdtPr") else {
            continue;
        };
        let words = |n: Node<'_>| n.tag_name().namespace() == control.tag_name().namespace();
        let mut bindings = settings
            .children()
            .filter(|c| name(*c) == "dataBinding")
            .collect::<Vec<_>>();
        bindings.sort_by_key(|b| !words(*b));
        let Some(binding) = bindings.first().copied() else {
            continue;
        };
        let has = |kind: &&str| find(settings, kind).is_some();
        // Text of one look is written to its data. Rich text is only bound by
        // the element of a newer Word, whose data has a whole document in it.
        let plain = KINDS[..2].iter().any(has);
        let rich = !KINDS.iter().any(has) && !words(binding);
        if !plain && !rich {
            continue;
        }
        let mut leads = |item: &str| -> Result<bool> {
            let tree = trees
                .entry(item.to_owned())
                .or_insert_with(|| parts.get(item).and_then(|data| xml(data).ok()));
            Ok(place(tree.as_ref().ok_or(BAD)?, binding)?.is_some())
        };
        let data = store(parts, binding, &mut leads);
        let written = match data {
            Ok(None) => continue,
            Ok(Some(item)) => plain && words(binding) && leads(&item) == Ok(true),
            Err(_) => false,
        };
        if !written {
            found.insert(control.range().start);
        }
    }
    if !found.is_empty() {
        tracing::debug!(
            count = found.len(),
            "controls show data that cannot be written"
        );
    }
    found
}

fn days(y: i32) -> i32 {
    let n = y - 1;
    n * 365 + n / 4 - n / 100 + n / 400
}
fn month_days(y: i32, m: i32) -> i32 {
    match m {
        2 => 28 + days(y + 1) - days(y) - 365,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
fn parse_date(value: &str) -> Option<(i32, i32, i32)> {
    if value.len() != 10 || !value.is_ascii() {
        return None;
    }
    let mut parts = value.split('-');
    let y = parts.next()?.parse().ok()?;
    let m = parts.next()?.parse().ok()?;
    let d = parts.next()?.parse().ok()?;
    ((1..=9999).contains(&y)
        && (1..=12).contains(&m)
        && (1..=month_days(y, m)).contains(&d)
        && value == format!("{y:04}-{m:02}-{d:02}"))
    .then_some((y, m, d))
}
/// Civil (tabular) Islamic calendar, epoch 19 July 622 Gregorian.
pub fn date_value(y: i32, m: i32, d: i32, hijri: bool) -> Result<String> {
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return Err(BAD);
    }
    if !hijri {
        let value = format!("{y:04}-{m:02}-{d:02}");
        return parse_date(&value).map(|_| value).ok_or(BAD);
    }
    let start = |year: i32| 227014 + (year - 1) * 354 + (3 + 11 * year) / 30;
    let offset = |month: i32| (month - 1) * 29 + month / 2;
    let end = if m == 12 {
        start(y + 1) - start(y)
    } else {
        offset(m + 1)
    };
    if offset(m) + d > end {
        return Err(BAD);
    }
    let day = start(y) + offset(m) + d - 1;
    let year = (1..=9999).find(|yy| days(yy + 1) > day).ok_or(BAD)?;
    let mut left = day - days(year);
    for month in 1..=12 {
        let len = month_days(year, month);
        if left < len {
            return Ok(format!("{year:04}-{month:02}-{:02}", left + 1));
        }
        left -= len;
    }
    Err(BAD)
}
#[test]
fn calendar_boundaries() {
    assert_eq!(date_value(1445, 9, 1, true).unwrap(), "2024-03-11");
    assert!(date_value(1445, 2, 30, true).is_err());
    assert!(date_value(1900, 2, 29, false).is_err());
    assert!(date_value(2000, 2, 29, false).is_ok());
}

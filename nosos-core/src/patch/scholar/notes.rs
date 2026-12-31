// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::edit::notes::{difference, steps, typed_lines, Step, SOFT};
use std::fmt::Write as _;

const UNSAFE: &str = "the document uses markup that cannot be edited safely";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteOptions {
    pub format: &'static str,
    pub start: usize,
    pub restart: &'static str,
    pub position: &'static str,
}
impl NoteOptions {
    pub const FORMATS: [&'static str; 9] = [
        "decimal",
        "lowerRoman",
        "upperRoman",
        "lowerLetter",
        "upperLetter",
        "chicago",
        "hindiNumbers",
        "arabicAbjad",
        "arabicAlpha",
    ];
    pub const RESTARTS: [&'static str; 3] = ["continuous", "eachSect", "eachPage"];
    pub fn new(format: &str, start: usize, restart: &str, position: &str) -> Result<Self> {
        if !(1..=32767).contains(&start) {
            return Err(BAD);
        }
        Ok(Self {
            format: Self::FORMATS
                .into_iter()
                .find(|&k| k == format)
                .ok_or(BAD)?,
            start,
            restart: Self::RESTARTS
                .into_iter()
                .find(|&r| r == restart)
                .ok_or(BAD)?,
            position: ["pageBottom", "beneathText", "sectEnd", "docEnd"]
                .into_iter()
                .find(|&p| p == position)
                .ok_or(BAD)?,
        })
    }
    pub fn label(&self, n: usize) -> String {
        if self.format == "chicago" {
            let i = n.saturating_sub(1);
            return ["*", "†", "‡", "§"][i % 4].repeat((1 + i / 4).min(32));
        }
        crate::parse::number(n, self.format)
    }
}
pub(crate) fn default_notes() -> [NoteOptions; 2] {
    [
        NoteOptions {
            format: "decimal",
            start: 1,
            restart: "continuous",
            position: "pageBottom",
        },
        NoteOptions {
            format: "lowerRoman",
            start: 1,
            restart: "continuous",
            position: "docEnd",
        },
    ]
}
fn tag(end: bool) -> &'static str {
    if end {
        "endnote"
    } else {
        "footnote"
    }
}
pub(crate) fn read_notes(n: Node<'_>, mut options: [NoteOptions; 2]) -> [NoteOptions; 2] {
    for (i, opt) in options.iter_mut().enumerate() {
        let Some(pr) = find(n, &format!("{}Pr", tag(i == 1))) else {
            continue;
        };
        let val = |key| find(pr, key).map(|v| attribute(v, "val"));
        if let Some(next) = NoteOptions::FORMATS
            .into_iter()
            .find(|&k| Some(k) == val("numFmt"))
        {
            opt.format = next;
        }
        if let Some(next) = NoteOptions::RESTARTS
            .into_iter()
            .find(|&k| Some(k) == val("numRestart"))
        {
            opt.restart = next;
        }
        if let Some(next) = ["pageBottom", "beneathText", "sectEnd", "docEnd"]
            .into_iter()
            .find(|&k| Some(k) == val("pos"))
        {
            opt.position = next;
        }
        if let Some(start) = val("numStart")
            .and_then(|s| s.parse().ok())
            .filter(|n| (1..=32767).contains(n))
        {
            opt.start = start;
        }
    }
    options
}

/// A note's id joins the two stories. Its ordinal is the position of its
/// reference in reading order, independent of that id and the part's order.
pub(crate) fn renumber(doc: &mut Document, trace: &mut Trace) {
    if doc.footnotes.is_empty() && doc.endnotes.is_empty() {
        return;
    }
    let page_restart = doc
        .sections
        .iter()
        .map(|(_, s)| s)
        .chain([&doc.section])
        .any(|s| s.notes.iter().any(|o| o.restart == "eachPage"));
    let arabic = crate::edit::references::arabic_notes(doc);
    let mut labels = HashMap::new();
    // Lay out again with the actual marks when a page boundary affects counting.
    for pass in 0..if page_restart { 3 } else { 1 } {
        let layout = if pass == 0 {
            None
        } else {
            crate::DocumentLayout::new(doc, true)
                .and_then(|mut l| {
                    l.ensure_all(doc)?;
                    Ok(l)
                })
                .ok()
        };
        let mut previous = [None; 2];
        let mut counts = [0; 2];
        let mut next = HashMap::new();
        for ((block, cell), para) in crate::edit::links::paragraphs(doc) {
            let section = doc.sections.partition_point(|(end, _)| *end <= block);
            let s = doc.sections.get(section).map_or(&doc.section, |(_, s)| s);
            let mut at = 0;
            for run in &para.runs {
                let deleted = run.format.change == Some(crate::Change::Deletion);
                if let Some(id) = run.format.note.as_ref().filter(|_| !deleted) {
                    let kind = usize::from(id.starts_with("end:"));
                    let opt = &s.notes[kind];
                    let group = match opt.restart {
                        "eachPage" => layout
                            .as_ref()
                            .and_then(|l| l.find_line_for_cursor(block, cell, at))
                            .map_or(0, |v| v.0),
                        "eachSect" => section,
                        _ => 0,
                    };
                    if previous[kind].is_none()
                        || (opt.restart != "continuous" && previous[kind] != Some(group))
                    {
                        counts[kind] = opt.start;
                    }
                    previous[kind] = Some(group);
                    let label =
                        crate::edit::references::note_label(opt, counts[kind], arabic.contains(id));
                    next.insert(id.clone(), label);
                    counts[kind] += 1;
                }
                at += run.text.len();
            }
        }
        if labels == next {
            break;
        }
        labels = next;
        let update = |p: &mut Paragraph| {
            let (mut end, mut shift) = (0, 0isize);
            let mut changes = vec![];
            for r in &mut p.runs {
                end += r.text.len();
                if let Some(label) = r.format.note.as_ref().and_then(|id| labels.get(id)) {
                    if label.len() != r.text.len() {
                        shift += label.len() as isize - r.text.len() as isize;
                        changes.push((end, shift));
                    }
                    r.text.clone_from(label);
                }
            }
            crate::edit::references::shift_anchors(p, &changes);
        };
        for block in &mut doc.blocks {
            match block {
                Block::Paragraph(p) => update(p),
                Block::Table(rows) => rows
                    .iter_mut()
                    .flatten()
                    .flat_map(|c| &mut c.paragraphs)
                    .for_each(update),
                Block::Break => (),
            }
        }
        let mut seen = HashSet::new();
        for p in doc.footnotes.iter_mut().chain(&mut doc.endnotes) {
            if let Some(id) = &p.format.note {
                if let (Some(label), Some(r)) = (labels.get(id), p.runs.first_mut()) {
                    r.text = if seen.insert(id.clone()) {
                        format!("{label} ")
                    } else {
                        String::new()
                    };
                }
            }
        }
    }
    for leaf in &mut trace.leaves {
        if let Some(label) = leaf.format.note.as_ref().and_then(|id| labels.get(id)) {
            leaf.text.clone_from(label);
        }
    }
}

fn options_xml(root: Node<'_>, end: bool, opt: &NoteOptions, edits: &mut Edits) -> Result<()> {
    let key = format!("{}Pr", tag(end));
    let old = find(root, &key);
    let extras = old
        .into_iter()
        .flat_map(|p| p.children())
        .filter(|c| {
            c.is_element() && !matches!(name(*c), "pos" | "numFmt" | "numStart" | "numRestart")
        })
        .map(contents)
        .collect::<String>();
    let pr = format!(
        r#"<w:{key}><w:pos w:val="{}"/><w:numFmt w:val="{}"/><w:numStart w:val="{}"/><w:numRestart w:val="{}"/>{extras}</w:{key}>"#,
        opt.position, opt.format, opt.start, opt.restart
    );
    if let Some(old) = old {
        edits.push((old.range(), pr));
    } else if contents(root).ends_with("/>") {
        edits.push((
            root.range(),
            format!(
                "{}{pr}{}",
                start_tag(contents(root)),
                end_tag(contents(root))
            ),
        ));
    } else {
        let after = root.children().find(|c| {
            c.is_element()
                && if name(root) == "settings" {
                    matches!(
                        name(*c),
                        "endnotePr"
                            | "compat"
                            | "docVars"
                            | "rsids"
                            | "mathPr"
                            | "attachedSchema"
                            | "themeFontLang"
                            | "clrSchemeMapping"
                            | "doNotIncludeSubdocsInStats"
                            | "doNotAutoCompressPictures"
                            | "forceUpgrade"
                            | "captions"
                            | "readModeInkLockDown"
                            | "smartTagType"
                            | "schemaLibrary"
                            | "shapeDefaults"
                            | "decimalSymbol"
                            | "listSeparator"
                            | "docId"
                            | "defaultImageDpi"
                    )
                } else {
                    !(matches!(name(*c), "headerReference" | "footerReference")
                        || end && name(*c) == "footnotePr")
                }
        });
        let at = after.map_or(close(root)?, |n| n.range().start);
        edits.push((at..at, pr));
    }
    Ok(())
}

fn reference(kind: &str, id: usize) -> String {
    format!(
        r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{kind}Reference w:id="{id}"/></w:r>"#
    )
}
fn existing(pkg: &Package<'_>, kind: &str) -> Result<(String, usize)> {
    let part = format!("word/{kind}s.xml");
    let data = if let Some(bytes) = pkg.parts.get(&part) {
        with_prefix(bytes)?
    } else {
        format!(r#"<w:{kind}s xmlns:w="{}"/>"#, pkg.word())
    };
    let next = xml(data.as_bytes())?
        .root_element()
        .children()
        .filter_map(|n| attribute(n, "id").parse::<usize>().ok())
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(BAD)?;
    Ok((data, next))
}
fn append_notes(raw: &str, added: &str) -> Result<String> {
    let tree = xml(raw.as_bytes())?;
    let root = tree.root_element();
    if contents(root).ends_with("/>") {
        Ok(format!(
            "{}{added}{}",
            start_tag(contents(root)),
            end_tag(contents(root))
        ))
    } else {
        let at = close(root)?;
        checked(raw, vec![(at..at, added.to_owned())])
    }
}

/// The elements that are text in a paragraph, each with what it shows.
fn leaves<'a>(p: Node<'a>) -> Vec<(Node<'a>, String)> {
    let inside = |n: &Node<'a>| n.parent_element().is_some_and(|r| name(r) == "r");
    let shows = |n: Node<'a>| {
        Some(match name(n) {
            "t" => n.text().unwrap_or_default().to_owned(),
            "tab" => "\t".into(),
            "noBreakHyphen" => "\u{2011}".into(),
            "softHyphen" => "\u{ad}".into(),
            "br" | "cr" => match attribute(n, "type") {
                "page" => "\u{c}".into(),
                "column" => "\u{b}".into(),
                _ => SOFT.into(),
            },
            _ => return None,
        })
    };
    let all = p.descendants().filter(|n| n.is_element()).filter(inside);
    all.filter_map(|n| Some((n, shows(n)?))).collect()
}
/// The same, when it is all that this text of a note says. The tab after the
/// number is not a part of the text.
fn leaves_of<'a>(p: Node<'a>, text: &str) -> Option<Vec<(Node<'a>, String)>> {
    let mut all = leaves(p);
    let says = |all: &[(Node<'a>, String)]| {
        let mut rest = text;
        all.iter().all(|(_, s)| {
            let next = rest.strip_prefix(s.as_str());
            rest = next.unwrap_or(rest);
            next.is_some()
        }) && rest.is_empty()
    };
    if says(&all) {
        return Some(all);
    }
    if all.first().is_some_and(|(n, _)| name(*n) == "tab") {
        all.remove(0);
    }
    says(&all).then_some(all)
}
/// The paragraphs of a note are these and nothing else.
pub(crate) fn says(note: Node<'_>, lines: &[String]) -> bool {
    let all: Vec<Node<'_>> = note.children().filter(|n| n.is_element()).collect();
    all.len() == lines.len()
        && all
            .iter()
            .zip(lines)
            .all(|(p, line)| name(*p) == "p" && leaves_of(*p, line).is_some())
}
/// Text as the elements of a run.
pub(crate) fn run_text(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        let at = rest.find(['\t', '\n', SOFT]).unwrap_or(rest.len());
        if at > 0 {
            let _ = write!(
                out,
                r#"<w:t xml:space="preserve">{}</w:t>"#,
                escaped(&rest[..at])
            );
        }
        rest = &rest[at..];
        if let Some(c) = rest.chars().next() {
            out.push_str(if c == '\t' { "<w:tab/>" } else { "<w:br/>" });
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}
pub(crate) fn is_object(n: Node<'_>) -> bool {
    matches!(
        name(n),
        "drawing"
            | "pict"
            | "object"
            | "AlternateContent"
            | "fldChar"
            | "fldSimple"
            | "oMath"
            | "sdt"
            | "ins"
            | "del"
            | "moveFrom"
            | "moveTo"
            | "footnoteReference"
            | "endnoteReference"
            | "commentReference"
    )
}
/// The look of a paragraph or of a run without its place among the changes.
fn look(n: Node<'_>) -> String {
    let start = n.range().start;
    let gone = |x: &Node<'_>| {
        matches!(
            name(*x),
            "pPrChange" | "rPrChange" | "sectPr" | "ins" | "del" | "moveFrom" | "moveTo"
        )
    };
    let edits = n
        .descendants()
        .filter(|x| gone(x) && !x.ancestors().skip(1).any(|a| gone(&a)))
        .map(|x| {
            let range = x.range();
            (range.start - start..range.end - start, String::new())
        })
        .collect();
    splice(contents(n), edits)
}
/// How the last words of a paragraph look.
fn last_look(p: Node<'_>) -> String {
    let words = p.descendants().rfind(|n| name(*n) == "t");
    let run = words.and_then(|t| t.parent_element());
    run.and_then(|r| find(r, "rPr"))
        .map_or_else(String::new, look)
}
/// How a run of this text looks.
fn props<'a>(n: Node<'a>) -> Option<Node<'a>> {
    find(n.parent_element()?, "rPr")
}
/// A content control in a paragraph.
struct Control {
    /// Its place in the file, and that of its words in the paragraph.
    file: Range<usize>,
    text: Range<usize>,
    /// It only says what to write there.
    asks: bool,
    /// Another one is right before it, and right after it.
    follows: bool,
    leads: bool,
}
impl Control {
    /// Whether text that is put here is beside the control and not in it: at
    /// the edge of a prompt, or between this control and another one. At any
    /// other edge it goes on with what the control says.
    fn stays(&self, at: usize) -> bool {
        let (begins, ends) = (self.text.start == at, self.text.end == at);
        begins && (self.asks || self.follows) || ends && (self.asks || self.leads)
    }
}
/// The controls of a paragraph with these texts, the outer ones first. While a
/// note is changed, the mark of a prompt has a number in its name: see
/// [`Said`].
fn controls_of(p: Node<'_>, all: &[(Node<'_>, String)], places: &[Range<usize>]) -> Vec<Control> {
    let is_mark = |own: &str| {
        let own = own.as_bytes();
        own.len() == 13 && own.starts_with(b"promp") && own[6..].iter().all(u8::is_ascii_digit)
    };
    let asks = |n: Node<'_>| {
        let words = n.tag_name().namespace();
        find(n, "sdtPr").is_some_and(|pr| {
            let mut all = pr.children();
            all.any(|c| is_mark(name(c)) && c.tag_name().namespace() == words)
        })
    };
    let end = places.last().map_or(0, |place| place.end);
    let mut controls: Vec<Control> = p
        .descendants()
        .filter(|n| name(*n) == "sdt")
        .map(|n| {
            let file = n.range();
            let index = |at: usize| all.partition_point(|(t, _)| t.range().start < at);
            let (first, next) = (index(file.start), index(file.end));
            let start = places.get(first).map_or(end, |place| place.start);
            let text = if first < next {
                start..places[next - 1].end
            } else {
                start..start
            };
            Control {
                file,
                text,
                asks: asks(n),
                follows: false,
                leads: false,
            }
        })
        .collect();
    // For each place in the text, where the last control that begins there
    // begins in the file, and where the first one that ends there ends. One
    // that is in another is neither before it nor after it.
    let mut begin: HashMap<usize, usize> = HashMap::new();
    let mut finish: HashMap<usize, usize> = HashMap::new();
    for c in &controls {
        let last = begin.entry(c.text.start).or_insert(c.file.start);
        *last = c.file.start.max(*last);
        let first = finish.entry(c.text.end).or_insert(c.file.end);
        *first = c.file.end.min(*first);
    }
    for c in &mut controls {
        let (before, after) = (finish.get(&c.text.start), begin.get(&c.text.end));
        c.follows = before.is_some_and(|end| *end <= c.file.start);
        c.leads = after.is_some_and(|start| *start >= c.file.end);
    }
    controls
}
/// What goes and what comes in its place, with as few of the prompts changed
/// as can be, and then as few of the other controls. The same change can be
/// told in more than one way: "Yes, " before "Your name" is also "es, Y" after
/// its first letter.
fn least_change<'a>(old: &str, new: &'a str, controls: &[Control]) -> (Range<usize>, &'a str) {
    let mut best = difference(old, new);
    let head = best.0.start;
    let short = old.len().min(new.len());
    let ends = old.chars().rev().zip(new.chars().rev());
    let tail: usize = ends
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let changed = |gone: &Range<usize>| {
        let (at, mut prompts, mut others) = (gone.start, 0, 0);
        for c in controls {
            let own = &c.text;
            let goes = at < own.end && own.start < gone.end;
            let touches = gone.is_empty() && (own.start..=own.end).contains(&at);
            if goes || touches && !c.stays(at) {
                prompts += usize::from(c.asks);
                others += usize::from(!c.asks);
            }
        }
        (prompts, others)
    };
    for c in controls.iter().filter(|c| c.asks || c.follows) {
        // Where the control begins now, when all from there on is the same.
        let Some(now) = (new.len() + c.text.start).checked_sub(old.len()) else {
            continue;
        };
        let start = head.min(c.text.start).min(now);
        if !old.is_char_boundary(start) {
            continue;
        }
        let tail = tail.min(short - start);
        let gone = start..old.len() - tail;
        if changed(&gone) < changed(&best.0) {
            best = (gone, &new[start..new.len() - tail]);
        }
    }
    best
}
/// The look for text beside a control: that of the nearest words before it, or
/// else after it. When there are none, it is the look of the prompt without
/// the style that shows it as one.
fn look_beside(all: &[(Node<'_>, String)], controls: &[Control], i: usize) -> String {
    let asks = |n: Node<'_>| {
        let at = n.range().start;
        controls.iter().any(|c| c.asks && c.file.contains(&at))
    };
    let mut near = all[..i].iter().rev().chain(&all[i..]);
    let words = |n: Node<'_>, text: &str| name(n) == "t" && !text.is_empty() && !asks(n);
    if let Some((n, _)) = near.find(|(n, text)| words(*n, text)) {
        return props(*n).map_or_else(String::new, look);
    }
    let Some(own) = props(all[i].0) else {
        return String::new();
    };
    let style = find(own, "rStyle").map_or("", contents);
    look(own).replacen(style, "", 1)
}
fn retyped(p: Node<'_>, old: &str, new: &str, edits: &mut Edits) -> Result<()> {
    let all = leaves_of(p, old).ok_or(UNSAFE)?;
    let mut end = 0;
    let places: Vec<Range<usize>> = all
        .iter()
        .map(|(_, text)| {
            let start = end;
            end += text.len();
            start..end
        })
        .collect();
    let controls = controls_of(p, &all, &places);
    let (gone, typed) = least_change(old, new, &controls);
    // The outer control with this text, when what is new is only beside it.
    let beside = |i: usize| {
        let at = all[i].0.range().start;
        controls
            .iter()
            .find(|c| c.file.contains(&at) && c.stays(gone.start))
    };
    // What comes in the place of some text goes where that text was, and not
    // after the words before it: those can be outside of a content control
    // that has the text. Only what is put between two goes on after the first,
    // or before the second, but not in a control that it is only beside.
    let words = |i: usize| name(all[i].0) == "t";
    let goes = |i: usize| places[i].start.max(gone.start) < places[i].end.min(gone.end);
    let touches = |i: usize| (places[i].start..=places[i].end).contains(&gone.start);
    let first = |fits: &dyn Fn(usize) -> bool| (0..all.len()).find(|i| fits(*i));
    let here = first(&|i| words(i) && goes(i))
        .or_else(|| first(&goes))
        .or_else(|| first(&|i| words(i) && touches(i) && beside(i).is_none()))
        .filter(|_| !typed.is_empty());
    for (i, ((n, text), place)) in all.iter().zip(&places).enumerate() {
        let from = gone.start.clamp(place.start, place.end) - place.start;
        let to = gone.end.clamp(place.start, place.end) - place.start;
        if from == to && here != Some(i) {
            continue;
        }
        let typed = if here == Some(i) { typed } else { "" };
        edits.push((
            n.range(),
            run_text(&format!("{}{typed}{}", &text[..from], &text[to..])),
        ));
    }
    if here.is_some() || typed.is_empty() {
        return Ok(());
    }
    // Beside a control, between a tab and a break, or where there are no words
    // yet.
    let last = places.iter().rposition(|place| place.end == gone.start);
    let next = (gone.start == 0 && !all.is_empty()).then_some(0);
    if let Some(i) = last.or(next) {
        let (file, text, own) = match beside(i) {
            Some(c) => {
                let look = look_beside(&all, &controls, i);
                let run = format!("<w:r>{look}{}</w:r>", run_text(typed));
                (c.file.clone(), &c.text, run)
            }
            None => (all[i].0.range(), &places[i], run_text(typed)),
        };
        // A control can begin with an element that has no text.
        let after = text.end == gone.start;
        let at = if after { file.end } else { file.start };
        edits.push((at..at, own));
        return Ok(());
    }
    let run = format!("<w:r>{}{}</w:r>", last_look(p), run_text(typed));
    if contents(p).ends_with("/>") {
        let (open, end) = (start_tag(contents(p)), end_tag(contents(p)));
        edits.push((p.range(), format!("{open}{run}{end}")));
    } else {
        let at = close(p)?;
        edits.push((at..at, run));
    }
    Ok(())
}
/// What to change in a note so that its paragraphs become the new ones. Those
/// that stay are not touched, nor is the look of the rest.
pub(crate) fn rewritten(note: Node<'_>, old: &[String], new: &[String]) -> Result<Edits> {
    let all: Vec<Node<'_>> = note.children().filter(|n| n.is_element()).collect();
    if all.is_empty() || all.len() != old.len() || all.iter().any(|n| name(*n) != "p") {
        return Err(UNSAFE);
    }
    let mut edits = vec![];
    let mut used = vec![false; all.len()];
    let mut last = 0;
    for step in steps(old, new) {
        match step {
            Step::Keep(i) => (last, used[i]) = (i, true),
            Step::Change(i, j) => {
                (last, used[i]) = (i, true);
                retyped(all[i], &old[i], &new[j], &mut edits)?;
            }
            Step::Add(i, j) => {
                let at = all[last].range().end;
                let ppr = find(all[i], "pPr").map_or_else(String::new, look);
                let mut words = String::new();
                if !new[j].is_empty() {
                    words = format!("<w:r>{}{}</w:r>", last_look(all[i]), run_text(&new[j]));
                }
                edits.push((at..at, format!("<w:p>{ppr}{words}</w:p>")));
            }
        }
    }
    for (p, _) in all.iter().zip(used).filter(|(_, used)| !used) {
        if p.descendants().any(is_object) {
            return Err(UNSAFE);
        }
        edits.push((p.range(), String::new()));
    }
    edits.sort_by_key(|e| (e.0.start, e.0.end));
    Ok(edits)
}

impl EditSession {
    /// Change the paragraphs of a note in its own part of the package.
    pub(crate) fn patch_note(&mut self, id: &str, old: &[String], new: &[String]) -> Result<()> {
        self.research(|pkg| {
            let number = id.strip_prefix("end:");
            let kind = tag(number.is_some());
            let (source, _) = existing(pkg, kind)?;
            let (raw, said) = Said::of(&source)?;
            let tree = xml(raw.as_bytes())?;
            let mut notes = tree.root_element().children();
            let note = notes
                .find(|n| name(*n) == kind && attribute(*n, "id") == number.unwrap_or(id))
                .ok_or(BAD)?;
            let next = checked(&raw, rewritten(note, old, new)?)?;
            let next = said.settle(next, pkg.parts, &mut pkg.changed)?;
            pkg.word_part(&format!("{kind}s"), next)
        })
    }
    pub fn set_note_options(&mut self, end: bool, opt: NoteOptions) -> Result<()> {
        let opt = NoteOptions::new(opt.format, opt.start, opt.restart, opt.position)?;
        if end != matches!(opt.position, "sectEnd" | "docEnd") {
            return Err(BAD);
        }
        self.research(|pkg| {
            let settings = if let Some(s) = pkg.parts.get("word/settings.xml") {
                with_prefix(s)?
            } else {
                format!(r#"<w:settings xmlns:w="{}"/>"#, pkg.word())
            };
            let tree = xml(settings.as_bytes())?;
            let mut edits = vec![];
            options_xml(tree.root_element(), end, &opt, &mut edits)?;
            pkg.word_part("settings", checked(&settings, edits)?)?;
            for sect in pkg.root.descendants().filter(|n| {
                name(*n) == "sectPr" && !n.ancestors().any(|a| name(a) == "sectPrChange")
            }) {
                if find(sect, &format!("{}Pr", tag(end))).is_some() {
                    options_xml(sect, end, &opt, &mut pkg.edits)?;
                }
            }
            Ok(())
        })
    }
    pub fn insert_note(&mut self, pos: DocPos, end: bool, text: &str) -> Result<()> {
        let mut lines = typed_lines(text.trim_matches(['\n', '\r']))
            .map_err(|_| "invalid reference or equation")?;
        lines[0].insert(0, ' ');
        tracing::info!(endnote = end, paragraphs = lines.len(), "inserting a note");
        self.research(|pkg| {
            let kind = tag(end);
            let (raw, id) = existing(pkg, kind)?;
            let bidi = if text.chars().any(crate::is_arabic) {
                "<w:pPr><w:bidi/></w:pPr>"
            } else {
                ""
            };
            let mut note = format!(r#"<w:{kind} w:id="{id}">"#);
            for (i, line) in lines.iter().enumerate() {
                let _ = write!(note, "<w:p>{bidi}");
                if i == 0 {
                    let _ = write!(
                        note,
                        r#"<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:{kind}Ref/></w:r>"#
                    );
                }
                if !line.is_empty() {
                    let _ = write!(note, "<w:r>{}</w:r>", run_text(line));
                }
                note.push_str("</w:p>");
            }
            let _ = write!(note, "</w:{kind}>");
            pkg.word_part(&format!("{kind}s"), append_notes(&raw, &note)?)?;
            pkg.inline(pos, reference(kind, id), false)
        })
    }
    /// Move the original XML, including tables, styles and hyperlinks.
    /// Word allocates ids independently in the two note parts.
    pub fn convert_notes(&mut self, from_end: bool, only: Option<&str>) -> Result<()> {
        self.research(|pkg| {
            let from = tag(from_end);
            let to = tag(!from_end);
            let (src, _) = existing(pkg, from)?;
            let (dst, mut next) = existing(pkg, to)?;
            let tree = xml(src.as_bytes())?;
            let mut moved = HashMap::new();
            let mut remove = vec![];
            let mut add = String::new();
            let mut rels = NoteLinks::new(pkg, from, to)?;
            let ref_tag = format!("{from}Ref");
            for n in tree
                .root_element()
                .children()
                .filter(|n| name(*n) == from && matches!(attribute(*n, "type"), "" | "normal"))
            {
                let id = attribute(n, "id");
                if only.is_some_and(|v| v.trim_start_matches("end:") != id) {
                    continue;
                }
                if moved.insert(id, next).is_some() {
                    return Err(BAD);
                }
                let mut body = String::new();
                for c in n.children().filter(|n| n.is_element()) {
                    let base = c.range().start;
                    let mut edits = vec![];
                    for node in c.descendants().filter(|n| n.is_element()) {
                        if name(node) == ref_tag {
                            edits.push((
                                node.range().start - base..node.range().end - base,
                                format!("<w:{to}Ref/>"),
                            ));
                        }
                        for a in node
                            .attributes()
                            .filter(|a| matches!(a.namespace(), Some(TRANSITIONAL | STRICT)))
                        {
                            let value = rels.transfer(a.value())?;
                            let r = a.range_value();
                            edits.push((r.start - base..r.end - base, value));
                        }
                    }
                    body.push_str(&checked(contents(c), edits)?);
                }
                let mut ns = String::new();
                for namespace in n
                    .namespaces()
                    .filter(|ns| ns.name() != Some("w") && ns.name() != Some("xml"))
                {
                    let prefix = namespace.name().map_or(String::new(), |p| format!(":{p}"));
                    write!(ns, r#" xmlns{prefix}="{}""#, escaped(namespace.uri())).unwrap();
                }
                write!(add, r#"<w:{to}{ns} w:id="{next}">{body}</w:{to}>"#).unwrap();
                remove.push((n.range(), String::new()));
                next = next.checked_add(1).ok_or(BAD)?;
            }
            if moved.is_empty() {
                return Err(BAD);
            }
            let key = format!("{from}Reference");
            for n in pkg.root.descendants().filter(|n| name(*n) == key) {
                let Some(id) = moved.get(attribute(n, "id")) else {
                    continue;
                };
                // What else it says stays, such as that its mark follows as text.
                let raw = n.document().input_text();
                let mut own = String::new();
                for a in n.attributes().filter(|a| a.name() != "id") {
                    own.push(' ');
                    own.push_str(&raw[a.range()]);
                }
                pkg.edits
                    .push((n.range(), format!(r#"<w:{to}Reference{own} w:id="{id}"/>"#)));
            }
            if !rels.added.is_empty() {
                pkg.changed.insert(
                    rels.target,
                    append(rels.base.as_bytes(), &rels.added)?.into_bytes(),
                );
            }
            pkg.word_part(&format!("{from}s"), checked(&src, remove)?)?;
            pkg.word_part(&format!("{to}s"), append_notes(&dst, &add)?)
        })
    }
}

struct NoteLinks {
    target: String,
    base: String,
    source: HashMap<String, String>,
    added: String,
    mapped: HashMap<String, String>,
}
impl NoteLinks {
    fn new(pkg: &Package<'_>, from: &str, to: &str) -> Result<Self> {
        let target = part_rels(&format!("word/{to}s.xml"));
        let base = pkg.parts.get(&target).map_or_else(
            || format!(r#"<Relationships xmlns="{REL_NS}"/>"#),
            |b| String::from_utf8_lossy(b).into_owned(),
        );
        let mut source = HashMap::new();
        if let Some(data) = pkg.parts.get(&part_rels(&format!("word/{from}s.xml"))) {
            for n in xml(data)?
                .root_element()
                .children()
                .filter(|n| name(*n) == "Relationship")
            {
                let mode = if attribute(n, "TargetMode") == "External" {
                    r#" TargetMode="External""#
                } else {
                    ""
                };
                source.insert(
                    attribute(n, "Id").to_owned(),
                    format!(
                        r#" Type="{}" Target="{}"{mode}/>"#,
                        escaped(attribute(n, "Type")),
                        escaped(attribute(n, "Target"))
                    ),
                );
            }
        }
        Ok(Self {
            target,
            base,
            source,
            added: String::new(),
            mapped: HashMap::new(),
        })
    }
    fn transfer(&mut self, original: &str) -> Result<String> {
        if let Some(id) = self.mapped.get(original) {
            return Ok(id.clone());
        }
        let mut i = self.mapped.len();
        let id = loop {
            let id = format!("rIdNote{i}x");
            if !self.base.contains(&id) && !self.added.contains(&id) {
                break id;
            }
            i += 1;
        };
        write!(
            self.added,
            r#"<{{}}Relationship Id="{id}"{}"#,
            self.source.get(original).ok_or(BAD)?
        )
        .unwrap();
        self.mapped.insert(original.into(), id.clone());
        Ok(id)
    }
}

// SPDX-License-Identifier: MPL-2.0
//! What [`write`](super::write) leaves out of a document, known before it
//! writes. A change to the writer that keeps more has to be made here too.
use crate::*;
use std::collections::BTreeMap;

/// Something of a document that an RTF file written here does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RtfLoss {
    /// Headers and footers.
    Headers,
    /// Page numbers, contents lists, cross-references and other fields. What
    /// they show now stays, as text.
    Fields,
    /// Footnotes and endnotes. Their marks stay in the text.
    Notes,
    Comments,
    /// Tracked changes. What was inserted and what was deleted both become
    /// ordinary text.
    Changes,
    /// Shapes, charts and embedded objects, and where a picture floats or how
    /// it is cropped, turned or coloured.
    Drawings,
    Equations,
    /// The addresses of links, and bookmarks.
    Links,
    /// Form fields. What was filled in stays, as text.
    Forms,
    Macros,
    /// Sections, columns, the size of an unusual page, its background, and the
    /// page breaks that belong to a paragraph.
    Layout,
    /// Which paragraphs are headings. They keep their look.
    Headings,
    /// Numbers other than 1, 2, 3, bullets other than the usual ones, and
    /// lists with both.
    Lists,
    /// Lines, shading, merged cells and header rows of tables, and tables that
    /// run from right to left.
    Tables,
    /// Hidden text shows.
    Hidden,
    /// Looks of text and paragraphs that the writer does not know, such as
    /// superscript, small capitals and borders.
    Formatting,
}

/// What an RTF file would not keep of `doc`, each kind once, in a fixed order.
/// Empty when the file has all that matters. Small measures, such as the space
/// between lines, are not told of: nearly every document has them, and a
/// question that always comes is not read.
///
/// What an RTF file has that was not read from it counts too: a save over that
/// file would lose it.
pub fn rtf_losses(doc: &Document) -> Vec<RtfLoss> {
    let mut lost = doc.rtf_unread.clone();
    let mut kinds = BTreeMap::new();
    let mut add = |on: bool, loss: RtfLoss| {
        if on {
            lost.insert(loss);
        }
    };
    add(has_headers(doc), RtfLoss::Headers);
    add(
        !doc.footnotes.is_empty() || !doc.endnotes.is_empty(),
        RtfLoss::Notes,
    );
    add(!doc.comments.is_empty(), RtfLoss::Comments);
    add(doc.has_revisions, RtfLoss::Changes);
    add(doc.undrawn, RtfLoss::Drawings);
    add(doc.has_macros(), RtfLoss::Macros);
    // Word makes bookmarks of its own, whose names start with a line.
    let named = |name: &Arc<str>| !name.starts_with('_');
    add(
        doc.bookmarks.iter().any(|(name, _)| named(name)),
        RtfLoss::Links,
    );
    add(
        doc.design != PageDesign::default()
            || !doc.sections.is_empty()
            || unusual_page(&doc.section),
        RtfLoss::Layout,
    );
    for block in &doc.blocks {
        match block {
            Block::Paragraph(p) => paragraph(doc, p, &mut kinds, &mut add),
            Block::Table(rows) => {
                for cell in rows.iter().flatten() {
                    add(has_table_look(cell), RtfLoss::Tables);
                    for p in &cell.paragraphs {
                        // A table inside this cell becomes text of it.
                        add(p.format.inner > 0, RtfLoss::Tables);
                        paragraph(doc, p, &mut kinds, &mut add)
                    }
                }
            }
            Block::Break => (),
        }
    }
    lost.into_iter().collect()
}

fn has_graphics(p: &Paragraph) -> bool {
    p.format.graphics.as_ref().is_some_and(|g| !g.is_empty())
}

/// A header or footer that some page has shows more than an empty line.
fn has_headers(doc: &Document) -> bool {
    let shows = |p: &Paragraph| {
        has_graphics(p)
            || p.runs
                .iter()
                .any(|r| r.picture.is_some() || !r.text.trim().is_empty())
    };
    let sections = doc.sections.iter().map(|(_, s)| s).chain([&doc.section]);
    doc.header.iter().chain(&doc.footer).any(shows)
        || sections
            .flat_map(|s| s.headers.iter().chain(&s.footers))
            .flatten()
            .any(|name| {
                doc.story_blocks(name).is_some()
                    || doc
                        .running
                        .get(name)
                        .is_some_and(|text| text.iter().any(shows))
            })
}

/// The program that opens an RTF file without a page gives it its usual one:
/// an upright A4 or Letter page. That is no loss to one that had the same.
fn unusual_page(s: &Section) -> bool {
    const SHEETS: [[f32; 2]; 2] = [[595.3, 841.9], [612., 792.]];
    let usual = SHEETS
        .iter()
        .any(|[w, h]| (s.width - w).abs() < 2. && (s.height - h).abs() < 2.);
    !usual
        || s.margins.iter().any(|m| !(53. ..=91.).contains(m))
        || s.columns.is_some_and(|n| n > 1)
        || s.line_numbers.is_some()
        || s.direction != table::Turn::Horizontal
        || s.vertical != "top"
}

fn has_table_look(cell: &Cell) -> bool {
    cell.mirrored
        || cell.header_row
        || cell.continuation
        || cell.span > 1
        || cell.rows > 1
        || cell.fill.is_some()
        || cell.border.is_some()
        || cell.sides.iter().any(Option::is_some)
}

fn tracked(f: &Format) -> bool {
    matches!(f.change, Some(Change::Insertion | Change::Deletion))
        || f.revision_info.is_some()
        || f.format_revision.is_some()
}

/// What marks the items of each list, by the first of them.
type Kinds<'a> = BTreeMap<&'a str, &'static str>;

fn paragraph<'a>(
    doc: &Document,
    p: &'a Paragraph,
    kinds: &mut Kinds<'a>,
    add: &mut impl FnMut(bool, RtfLoss),
) {
    let f = &p.format;
    add(f.contents, RtfLoss::Fields);
    add(tracked(f), RtfLoss::Changes);
    add(has_graphics(p), RtfLoss::Drawings);
    add(f.heading > 0, RtfLoss::Headings);
    add(f.page_break || f.break_after, RtfLoss::Layout);
    add(
        f.frame.is_some() || f.text_frame.is_some(),
        RtfLoss::Formatting,
    );
    let own_name = |name: &Arc<str>| !name.starts_with('_');
    add(
        f.bookmarks.iter().flat_map(|b| b.iter()).any(own_name)
            || f.anchors
                .iter()
                .flat_map(|a| a.iter())
                .any(|a| own_name(&a.name)),
        RtfLoss::Links,
    );
    let kind = edit::list_kind(doc, p);
    if !kind.is_empty() {
        // The writer marks all of a list as the first item is marked.
        let mixed = *kinds.entry(&f.list).or_insert(kind) != kind;
        add(mixed || has_other_marks(doc, p, kind), RtfLoss::Lists);
    }
    for run in &p.runs {
        if !run.format.generated_marker {
            text(doc, run, add)
        }
    }
}

/// The writer numbers every level of a list 1, 2, 3 and marks the others with
/// a dot. The marks that Nosos and Word give the levels of any list of bullets
/// are not told of: nearly every such list has them.
fn has_other_marks(doc: &Document, p: &Paragraph, kind: &str) -> bool {
    let Some(list) = doc.lists.get(&p.format.list) else {
        return false;
    };
    let level = p.format.level.min(8);
    let own = &list.levels[level];
    if kind == "bullet" {
        let mark = parse::bullet_text(&own.text, &own.font);
        let usual = [["•", "•"], ["◦", "o"], ["▪", "▪"]][level % 3];
        return &*own.format == "none"
            || own.after_text.contains("lvlPicBulletId")
            || !(mark.is_empty() || mark == "•" || usual.contains(&mark.as_str()));
    }
    &*own.format != "decimal" || *own.text != *format!("%{}.", level + 1) || own.start != 1
}

/// What is lost with a field of an RTF file that does this.
pub(super) fn field(instruction: &str) -> RtfLoss {
    let name = instruction.split_whitespace().next().unwrap_or_default();
    match name.to_ascii_uppercase().as_str() {
        "HYPERLINK" => RtfLoss::Links,
        "FORMTEXT" | "FORMCHECKBOX" | "FORMDROPDOWN" => RtfLoss::Forms,
        _ => RtfLoss::Fields,
    }
}

/// What is lost with a `\*` group of an RTF file, by its first word and what
/// comes after that. Nothing for what a program keeps for itself.
pub(super) fn ignorable(word: &[u8], rest: &[u8]) -> Option<RtfLoss> {
    // To the end of the group, or as far as is needed to know.
    let group = || {
        let mut depth = 0;
        rest.iter().take(512).take_while(move |b| {
            match b {
                b'{' => depth += 1,
                b'}' => depth -= 1,
                _ => (),
            }
            depth >= 0
        })
    };
    Some(match word {
        b"bkmkstart" | b"bkmkend" => {
            // The name is last. Word makes some of its own, as in a Word file.
            let words: Vec<u8> = group().copied().collect();
            let name = words.trim_ascii().rsplit(|b| *b == b' ').next();
            if name.is_none_or(|name| name.starts_with(b"_")) {
                return None;
            }
            RtfLoss::Links
        }
        b"annotation" | b"atnauthor" => RtfLoss::Comments,
        b"footnote" => RtfLoss::Notes,
        b"mmath" | b"moMath" | b"moMathPara" => RtfLoss::Equations,
        b"shpinst" | b"do" => RtfLoss::Drawings,
        b"background" => RtfLoss::Layout,
        b"formfield" => RtfLoss::Forms,
        // The first author is always there, and is nobody.
        b"revtbl" if group().filter(|b| **b == b';').count() > 1 => RtfLoss::Changes,
        _ => return None,
    })
}

fn text(doc: &Document, run: &Run, add: &mut impl FnMut(bool, RtfLoss)) {
    let f = &run.format;
    add(tracked(f), RtfLoss::Changes);
    add(f.hidden, RtfLoss::Hidden);
    let comment = f.comment_reference || f.change == Some(Change::Comment);
    add(comment, RtfLoss::Comments);
    add(f.note.is_some(), RtfLoss::Notes);
    if comment || f.note.is_some() {
        // The mark is small and raised because of what it is.
        return;
    }
    add(f.equation.is_some(), RtfLoss::Equations);
    // Word can write a link as a field, and a cross-reference leads to its
    // target as a link does. Each is one thing to the reader.
    let link = |code: &Arc<str>| {
        let name = code.split_whitespace().next();
        name.is_some_and(|name| name.eq_ignore_ascii_case("HYPERLINK"))
    };
    let field = f.field.is_some()
        || f.reference.is_some()
        || f.field_code.as_ref().is_some_and(|code| !link(code));
    let linked = f.link.is_some() || f.field_code.as_ref().is_some_and(link);
    add(field, RtfLoss::Fields);
    add(linked && !field, RtfLoss::Links);
    // A field in a control of its own is told of as a field.
    add(
        f.control > 0 && !field && !linked && f.simple_field == 0,
        RtfLoss::Forms,
    );
    add(f.column_break, RtfLoss::Layout);
    if let Some(picture) = &run.picture {
        // Every picture of an OpenDocument file is locked, plain ones too.
        let several = picture.locked && doc.origin.is_some();
        add(
            several
                || picture.anchor.is_some()
                || picture.floating.is_some()
                || picture.side.is_some()
                || picture.art.is_some()
                || picture.cropped
                || picture.effects != artwork::Effects::default(),
            RtfLoss::Drawings,
        );
    }
    add(
        f.script != Script::None
            || f.raised != 0.
            || f.caps
            || f.small_caps
            || f.double_strike
            || f.underline_kind.is_some()
            || f.shade.is_some()
            || f.pattern.is_some()
            || f.run_border.is_some()
            || f.effects.is_some()
            || f.art.is_some()
            || f.ruby.is_some()
            || f.emphasis.is_some()
            || f.text_scale.is_some(),
        RtfLoss::Formatting,
    );
}

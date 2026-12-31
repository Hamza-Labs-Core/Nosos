// SPDX-License-Identifier: MPL-2.0
use super::*;
use nosos_text::{TabAlignment, TabLeader, TabStop};
use package::{unpack, xml, Parts};
use std::collections::HashMap;
use std::ops::Range;
use table::{resolve, CellDress, CellOrigin, Dress, Sides, TableLook, PARTS};
use theme::{Look, Theme, ThemeNames};
type Node<'a> = roxmltree::Node<'a, 'a>;
/// Word names `textNoShape` in ordinary shapes with text. Those are artwork,
/// not `WordArt`.
fn is_warp(n: Node<'_>) -> bool {
    tag(n) == "prstTxWarp" && attr(n, "prst") != "textNoShape"
}
pub(crate) mod styles;
pub(crate) fn is_watermark(n: Node<'_>) -> bool {
    tag(n) == "shape"
        && ["PowerPlusWaterMarkObject", "WordPictureWatermark"]
            .iter()
            .any(|p| attr(n, "id").starts_with(*p))
}
fn tag(n: Node<'_>) -> &str {
    n.tag_name().name()
}
fn attr<'a>(n: Node<'a>, k: &str) -> &'a str {
    n.attributes()
        .find(|a| {
            a.name() == k && (a.value().len() <= 4096 || matches!(k, "href" | "Target" | "instr"))
        })
        .map_or("", |a| a.value())
}
fn child<'a>(n: Node<'a>, k: &str) -> Option<Node<'a>> {
    n.children().find(|c| tag(*c) == k)
}
fn value<'a>(n: Node<'a>, k: &str) -> &'a str {
    child(n, k).map_or("", |c| attr(c, "val"))
}
/// A content control that says that what is in it stays as it is.
pub(crate) fn keeps_content(n: Node<'_>) -> bool {
    let lock = || child(n, "sdtPr").map_or("", |pr| value(pr, "lock"));
    tag(n) == "sdt" && matches!(lock(), "contentLocked" | "sdtContentLocked")
}
/// A choice that is bound to data of the file. Word shows that data, so text
/// typed over the choice would be gone there: it is only picked.
fn only_picked(n: Node<'_>) -> bool {
    let has = |pr, key| child(pr, key).is_some();
    tag(n) == "sdt"
        && child(n, "sdtPr").is_some_and(|pr| {
            has(pr, "dataBinding")
                && ["date", "dropDownList", "checkbox"]
                    .iter()
                    .any(|key| has(pr, key))
        })
}
/// A border named by reading direction is stored with the physical name that
/// a left-to-right table gives it. Mirrored tables swap the pair afterwards.
fn edge<'a>(borders: Node<'a>, side: &str) -> Option<Node<'a>> {
    child(borders, side).or_else(|| match side {
        "left" => child(borders, "start"),
        "right" => child(borders, "end"),
        _ => None,
    })
}
/// The languages that change shaping or justification. Tags differ in case
/// and separator between producers ("ur-PK", "UR_pk").
pub(crate) fn language(tag: &str) -> Option<&'static str> {
    let code = tag.split(['-', '_']).next().unwrap_or_default();
    ["fa", "ur", "ar"]
        .into_iter()
        .find(|known| code.eq_ignore_ascii_case(known))
}
/// A reference that leaves the package: any scheme or network path, an
/// absolute path, or a relative one that climbs out with "..".
fn outside(url: &str) -> bool {
    classify_link(url) != LinkScheme::Relative
        || url.starts_with('/')
        || url.split('/').any(|part| part == "..")
}
fn read_columns(s: &mut Section, n: Node<'_>, word: bool) {
    s.columns = Some(
        attr(n, if word { "num" } else { "column-count" })
            .parse::<u16>()
            .unwrap_or(1)
            .clamp(1, 45),
    );
    s.column_gap = if word {
        num(attr(n, "space")).map(|g| g / 20.)
    } else {
        length(attr(n, "column-gap"))
    };
    s.column_separator = if word {
        !attr(n, "sep").is_empty() && on(attr(n, "sep"))
    } else {
        child(n, "column-sep").is_some_and(|v| attr(v, "style") != "none")
    };
    s.column_sizes.clear();
    if word && on(attr(n, "equalWidth")) {
        return;
    }

    for c in n
        .children()
        .filter(|x| tag(*x) == if word { "col" } else { "column" })
        .take(45)
    {
        let (w, g) = if word {
            (
                num(attr(c, "w")).unwrap_or(0.) / 20.,
                num(attr(c, "space")).unwrap_or(0.) / 20.,
            )
        } else {
            let indent = length(attr(c, "start-indent")).unwrap_or(0.);
            if let Some(last) = s.column_sizes.last_mut() {
                last.1 += indent;
            }

            (
                num(attr(c, "rel-width").trim_end_matches('*')).unwrap_or(1.),
                length(attr(c, "end-indent")).unwrap_or(0.),
            )
        };
        s.column_sizes.push((w.max(0.), g.max(0.)));
    }
    if s.column_sizes.len() > 1 {
        s.columns = Some(s.column_sizes.len() as u16);
        if !word {
            let total: f32 = s.column_sizes.iter().map(|v| v.0).sum();
            let available = s.width
                - s.margins[1]
                - s.margins[3]
                - s.column_sizes.iter().map(|v| v.1).sum::<f32>();
            for size in &mut s.column_sizes {
                size.0 = (size.0 * available / total.max(1.)).max(1.);
            }
        }
    } else {
        s.column_sizes.clear();
    }
}
fn on(s: &str) -> bool {
    !matches!(s, "false" | "0" | "off" | "none")
}
fn num(s: &str) -> Option<f32> {
    s.parse::<f32>()
        .ok()
        .filter(|x| x.is_finite() && x.abs() < 1e9)
}
fn length(s: &str) -> Option<f32> {
    for (unit, f) in [
        ("pt", 1.),
        ("in", 72.),
        ("cm", 72. / 2.54),
        ("mm", 72. / 25.4),
        ("px", 0.75),
    ] {
        if let Some(v) = s.strip_suffix(unit) {
            return num(v).map(|x| x * f);
        }
    }
    None
}
pub(crate) fn color(s: &str) -> Option<Color> {
    let s = s.trim_start_matches('#');
    let v = match s {
        "magenta" => 0xff00ff,
        "darkBlue" => 0x000080,
        "darkCyan" => 0x008080,
        "darkGreen" => 0x008000,
        "darkMagenta" => 0x800080,
        "darkRed" => 0x800000,
        "darkYellow" => 0x808000,
        "darkGray" => 0x808080,
        "lightGray" => 0xc0c0c0,
        "yellow" => 0xffff00,
        "green" => 0x00ff00,
        "red" => 0xff0000,
        "blue" => 0x0000ff,
        "cyan" => 0xffff,
        "black" => 0,
        "white" => 0xffffff,
        _ if s.len() == 6 => u32::from_str_radix(s, 16).ok()?,
        _ => return None,
    };
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}
/// The character that looks like the one a `w:sym` names: a font, and the code
/// the character has in it.
fn symbol(font: &str, code: &str) -> char {
    let code = u32::from_str_radix(code.trim(), 16).unwrap_or(0);
    match SymbolFont::named(font) {
        Some(font) => font.character(code),
        // Nothing says what a private use character of another font is.
        None => char::from_u32(code).filter(|c| {
            !c.is_control() && !matches!(code, 0xe000..=0xf8ff | 0xfffe | 0xffff | 0xf0000..)
        }),
    }
    .unwrap_or('□')
}
/// The character a bullet level draws. Symbol and Wingdings bullets are stored as
/// characters of the font's own code page, often in the private use area: they are
/// drawn as the Unicode characters they look like.
pub(crate) fn bullet_text(text: &str, font: &str) -> String {
    let font = font.to_ascii_lowercase();
    let table: fn(u32) -> char = match font.as_str() {
        "symbol" => |c| match c {
            0xB7 => '•',
            0x2D => '−',
            0xAE => '→',
            0xA8 => '♦',
            _ => '\0',
        },
        "wingdings 2" => |c| match c {
            0x50 => '✔',
            0x4F => '✘',
            0x52 => '☑',
            0x54 => '☒',
            0xA3 => '☐',
            _ => '\0',
        },
        "wingdings 3" => |c| match c {
            0x70 => '▲',
            0x71 => '▼',
            0x74 => '◀',
            0x75 => '▶',
            _ => '\0',
        },
        "wingdings" => |c| match c {
            0xA7 => '▪',
            0xD8 => '➢',
            0xFC => '✓',
            0x76 => '❖',
            0x6E => '■',
            0x71 => '❑',
            0xA8 => '◻',
            0x77 => '⬥',
            0x6C => '●',
            0x6F => '□',
            0x75 => '◆',
            0xA1 => '○',
            0xE8 => '➔',
            0xF0 => '⇨',
            0xFE => '☑',
            0xFD => '☒',
            _ => '\0',
        },
        _ => |_| '\0',
    };
    let signs = SymbolFont::named(&font);
    text.chars()
        .map(|c| {
            let code = c as u32;
            let private = (0xF000..=0xF0FF).contains(&code);
            let low = if private { code - 0xF000 } else { code };
            let sign = signs.filter(|_| private || low < 0x100);
            if let Some(sign) = sign {
                match table(low) {
                    '\0' => sign.character(low).unwrap_or('•'),
                    c => c,
                }
            } else if private {
                '•'
            } else {
                c
            }
        })
        .collect()
}

impl crate::ListStyle {
    /// Count one more item at `level` and label it, as Word does: numbers of
    /// deeper levels start again, and the pattern takes the number of each
    /// level up to this one. `counts` holds each level's number plus one, so a
    /// list starting at zero is told from one not started. The flag is set
    /// when a label grows absurdly long and a bullet stands in for it.
    pub(crate) fn next_label(&self, counts: &mut [usize; 9], level: usize) -> (String, bool) {
        let i = level.min(8);
        let this = &self.levels[i];
        counts[i] = if counts[i] == 0 {
            this.start.saturating_add(1)
        } else {
            counts[i].saturating_add(1)
        };
        // Deeper levels start again, unless they restart only after a level
        // shallower than this one, or never.
        for (j, count) in counts.iter_mut().enumerate().skip(i + 1) {
            let restarts = match self.levels[j].restart {
                None => true,
                Some(level) => i < level,
            };
            if restarts {
                *count = 0;
            }
        }
        match &*this.format {
            "none" => return (String::new(), false),
            "bullet" => {
                let text = bullet_text(&this.text, &this.font);
                // A bullet is a character or two, not a sentence.
                if text.chars().count() > 64 {
                    return ("•  ".into(), false);
                }
                return if text.is_empty() {
                    (String::new(), false)
                } else {
                    (format!("{text}  "), false)
                };
            }
            _ => {}
        }
        let mut label = if this.text.is_empty() {
            format!("%{}.", i + 1)
        } else {
            this.text.to_string()
        };
        for (j, count) in counts.iter().enumerate().take(i + 1) {
            let base = &self.levels[j];
            label = label.replace(
                &format!("%{}", j + 1),
                &number(
                    count.checked_sub(1).unwrap_or(base.start),
                    // A legal level numbers every level in decimals.
                    if this.legal { "decimal" } else { &base.format },
                ),
            );
            if label.len() > 4096 {
                return ("•  ".into(), true);
            }
        }
        (format!("{label}  "), false)
    }
}

pub(crate) fn number(n: usize, kind: &str) -> String {
    let alphabet = match kind {
        "lowerLetter" | "upperLetter" => "abcdefghijklmnopqrstuvwxyz",
        "arabicAbjad" => "أبجدهوزحطيكلمنسعفصقرشتثخذضظغ",
        // Word's Arabic alphabetical order.
        "arabicAlpha" => "أبتثجحخدذرزسشصضطظعغفقكلمنهوي",
        _ => "",
    };
    // Arabic-Indic digits, as Word draws hindiNumbers: ١ ٢ ٣ … ١٠.
    if kind == "hindiNumbers" {
        return n
            .to_string()
            .chars()
            .map(|d| char::from_u32(0x0660 + d.to_digit(10).unwrap_or(0)).unwrap_or(d))
            .collect();
    }
    if !alphabet.is_empty() && n > 0 {
        let len = alphabet.chars().count();
        let c = alphabet.chars().nth((n - 1) % len).unwrap();
        let s = c.to_string().repeat(((n - 1) / len + 1).min(32));
        return if kind == "upperLetter" {
            s.to_uppercase()
        } else {
            s
        };
    }
    if matches!(kind, "upperRoman" | "lowerRoman") && n <= 3999 {
        let mut n = n;
        let mut s = String::new();
        for (v, c) in [
            (1000, "M"),
            (900, "CM"),
            (500, "D"),
            (400, "CD"),
            (100, "C"),
            (90, "XC"),
            (50, "L"),
            (40, "XL"),
            (10, "X"),
            (9, "IX"),
            (5, "V"),
            (4, "IV"),
            (1, "I"),
        ] {
            while n >= v {
                n -= v;
                s.push_str(c)
            }
        }
        return if kind == "lowerRoman" {
            s.to_lowercase()
        } else {
            s
        };
    }
    n.to_string()
}
fn dimension(n: Node<'_>) -> (Option<f32>, Option<f32>) {
    let s = attr(n, "w");
    match attr(n, "type") {
        "pct" => (
            None,
            s.strip_suffix('%')
                .and_then(num)
                .map(|v| v / 100.)
                .or_else(|| num(s).map(|v| v / 5000.))
                .map(|x| x.clamp(0.01, 1.)),
        ),
        "auto" | "nil" => (None, None),
        _ => (num(s).filter(|v| *v > 0.).map(|x| x / 20.), None),
    }
}
fn revision(n: Node<'_>) -> Arc<review::Info> {
    use review::Kind;
    let info = child(n, "change-info");
    let field = |k| {
        info.and_then(|i| child(i, k))
            .and_then(|x| x.text())
            .unwrap_or("")
    };
    Arc::new(review::Info {
        source: n.range().start,
        kind: match tag(n) {
            "ins" | "insertion" | "cellIns" => Kind::Insertion,
            "del" | "deletion" | "cellDel" => Kind::Deletion,
            "moveFrom" => Kind::From,
            "moveTo" => Kind::To,
            _ => Kind::Formatting,
        },
        author: if info.is_some() {
            field("creator")
        } else {
            attr(n, "author")
        }
        .into(),
        date: if info.is_some() {
            field("date")
        } else {
            attr(n, "date")
        }
        .into(),
    })
}

/// The changes recorded in the properties of a table, a row or a cell, or
/// with the columns of a table.
fn table_revisions(props: Option<Node<'_>>) -> impl Iterator<Item = Arc<review::Info>> + '_ {
    props
        .into_iter()
        .flat_map(|p| p.children())
        .filter(|n| {
            matches!(
                tag(*n),
                "ins"
                    | "del"
                    | "cellIns"
                    | "cellDel"
                    | "cellMerge"
                    | "tblPrChange"
                    | "tblPrExChange"
                    | "tblGridChange"
                    | "trPrChange"
                    | "tcPrChange"
            )
        })
        .map(revision)
}

/// Whether an element of a Word file records a change that this app shows but
/// can keep only in the file it came in. Text that was moved is among them: a
/// new file would say it was deleted in one place and added in the other.
fn unsupported_revision(n: Node<'_>) -> bool {
    let change = |a: Node<'_>| matches!(tag(a), "ins" | "del" | "moveFrom" | "moveTo");
    match tag(n) {
        "rPrChange" | "pPrChange" | "delText" => false,
        "ins" | "del" => {
            n.ancestors()
                .skip(1)
                .any(|a| change(a) || matches!(tag(a), "trPr" | "numPr"))
                || n.next_siblings()
                    .skip(1)
                    .any(|a| change(a) && tag(a.parent().unwrap_or(a)) == "rPr")
        }
        _ => true,
    }
}
/// Whether all that a change deleted is the end of one paragraph, as this app
/// writes it: nothing of the first paragraph, and the look of the second.
fn is_deleted_break(region: Node<'_>) -> bool {
    let Some(deleted) = child(region, "deletion") else {
        return false;
    };
    let parts: Vec<_> = deleted
        .children()
        .filter(|n| n.is_element() && tag(*n) != "change-info")
        .collect();
    attr(region, "paragraph-break") == "true"
        && parts.len() == 2
        && parts.iter().all(|p| tag(*p) == "p" && !p.has_children())
}
/// The same for a change of OpenDocument text: what was deleted is more than
/// words in one paragraph.
fn unsupported_region(region: Node<'_>) -> bool {
    let Some(deleted) = child(region, "deletion") else {
        return false;
    };
    if is_deleted_break(region) {
        return false;
    }
    let mut parts = deleted
        .children()
        .filter(|n| n.is_element() && tag(*n) != "change-info");
    let plain = parts.next().is_some_and(|p| {
        tag(p) == "p"
            && p.descendants()
                .skip(1)
                .filter(|n| n.is_element())
                .all(|n| matches!(tag(n), "span" | "s" | "tab" | "line-break"))
    });
    !plain || parts.next().is_some() || attr(region, "paragraph-break") == "true"
}
/// The words in the paragraphs of a part of OpenDocument text, with its spaces,
/// tabs and line breaks.
pub(crate) fn odt_words(n: Node<'_>) -> String {
    let mut out = String::new();
    for x in n
        .descendants()
        .filter(|x| x.ancestors().any(|a| tag(a) == "p"))
    {
        match tag(x) {
            "s" => {
                let count = attr(x, "c").parse::<usize>().unwrap_or(1).min(256);
                out.extend(std::iter::repeat_n(' ', count))
            }
            "tab" => out.push('\t'),
            "line-break" => out.push('\n'),
            _ if x.is_text() => out.push_str(x.text().unwrap_or_default()),
            _ => {}
        }
    }
    out
}

fn properties(n: Node<'_>, f: &mut Format, theme: &Theme) {
    apply(n, f, None, theme)
}
/// The languages of the text in `f`, to change.
fn proofing(f: &mut Format) -> &mut crate::Proofing {
    Arc::make_mut(f.proofing.get_or_insert_default())
}
/// A language as a file names it. Real ones are short.
fn tag_of(v: &str) -> Option<Arc<str>> {
    (!v.is_empty() && v.len() <= 35).then(|| v.into())
}
/// The names of the theme in `f`, to change.
fn names(f: &mut Format) -> &mut ThemeNames {
    Arc::make_mut(f.theme.get_or_insert_default())
}
fn frame(f: &mut Format) -> &mut Frame {
    Arc::make_mut(f.frame.get_or_insert_default())
}
// ODF accepts numeric weights as well as the named values. Match the
// threshold used for selecting a bold face in the font registry.
fn odf_bold(weight: &str) -> bool {
    matches!(weight, "bold" | "600" | "700" | "800" | "900")
}

fn inline_text(n: Node<'_>) -> String {
    n.descendants()
        .filter(|x| tag(*x) == "t")
        .filter_map(|t| t.text())
        .collect()
}
fn extension(prop: Node<'_>, f: &mut Format) {
    let val = attr(prop, "val");
    let points =
        |key, default| num(attr(prop, key)).map_or(default, |n| (n / 12700.).clamp(0., 48.));
    let mut colors = prop
        .descendants()
        .filter(|n| tag(*n) == "srgbClr")
        .filter_map(|n| color(attr(n, "val")));
    fn effects(f: &mut Format) -> &mut crate::typography::Effects {
        Arc::make_mut(f.effects.get_or_insert_default())
    }
    match tag(prop) {
        "ligatures" => f.features.ligatures = nosos_text::Features::ligature_bits(val),
        "numForm" => {
            f.features.old_style = match val {
                "lining" => Some(false),
                "oldStyle" => Some(true),
                _ => None,
            }
        }
        "numSpacing" => {
            f.features.tabular = match val {
                "proportional" => Some(false),
                "tabular" => Some(true),
                _ => None,
            }
        }
        "stylisticSets" => {
            for set in prop.children().filter(|n| tag(*n) == "stylisticSet") {
                if let Ok(id @ 1..=20) = attr(set, "id").parse::<u8>() {
                    let bit = 1 << (id - 1);
                    if on(attr(set, "val")) {
                        f.features.sets |= bit;
                    } else {
                        f.features.sets &= !bit;
                    }
                }
            }
        }
        "textOutline" if !prop.descendants().any(|n| tag(n) == "noFill") => {
            effects(f).outline = Some((colors.next().unwrap_or([20; 3]), points("w", 0.75)))
        }
        "glow" => {
            effects(f).glow = Some((colors.next().unwrap_or([98, 183, 230]), points("rad", 3.)))
        }
        "shadow" => {
            let angle = (num(attr(prop, "dir")).unwrap_or(2700000.) / 60000.).to_radians();
            let d = points("dist", 2.);
            effects(f).shadow = Some((
                colors.next().unwrap_or([130; 3]),
                [angle.cos() * d, angle.sin() * d],
            ));
        }
        "reflection" => effects(f).reflection = Some(points("dist", 2.)),
        "textFill" | "gradFill" if prop.descendants().any(|n| tag(n) == "gradFill") => {
            if let Some(a) = colors.next() {
                effects(f).gradient = Some([a, colors.next_back().unwrap_or(a)]);
            }
        }
        _ => {}
    }
}
fn apply(n: Node<'_>, f: &mut Format, toggle: Option<&Format>, theme: &Theme) {
    for prop in n.children().filter(|p| p.is_element()) {
        let v = attr(prop, "val");
        if prop.tag_name().namespace() == Some(crate::typography::W14) {
            extension(prop, f);
            continue;
        }
        match tag(prop) {
            "framePr" if tag(n) == "pPr" => {
                let number = |key| attr(prop, key).parse().unwrap_or_default();
                f.text_frame = Some(Arc::new(TextFrame {
                    drop_cap: attr(prop, "dropCap").into(),
                    lines: attr(prop, "lines").parse().unwrap_or_default(),
                    width: number("w"),
                    height: number("h"),
                    h_space: number("hSpace"),
                    v_space: number("vSpace"),
                    x: attr(prop, "x").parse().unwrap_or_default(),
                    y: attr(prop, "y").parse().unwrap_or_default(),
                    wrap: attr(prop, "wrap").into(),
                    h_anchor: attr(prop, "hAnchor").into(),
                    v_anchor: attr(prop, "vAnchor").into(),
                    x_align: attr(prop, "xAlign").into(),
                    y_align: attr(prop, "yAlign").into(),
                    height_rule: attr(prop, "hRule").into(),
                }));
            }
            "em" => {
                use crate::typography::Emphasis::*;
                f.emphasis = match v {
                    "dot" => Some(Dot),
                    "circle" => Some(Circle),
                    "underDot" => Some(UnderDot),
                    "comma" => Some(Comma),
                    _ => None,
                };
            }
            "rPr" if tag(n) == "pPr" => {
                let mut own = Format::default();
                apply(prop, &mut own, None, theme);
                let has = |tag| child(prop, tag).is_some();
                f.mark = MarkLook {
                    color: has("color").then(|| crate::mark::ink(&own)),
                    size: own.size,
                    cs_size: own.cs_size,
                    bold: has("b").then_some(own.bold),
                    cs_bold: own.cs_bold,
                    italic: has("i").then_some(own.italic),
                    cs_italic: own.cs_italic,
                    fonts: crate::edit::fonts(&own)
                        .map(|name| (!name.is_empty()).then(|| name.clone())),
                    theme_fonts: [0, 1, 2].map(|script| crate::mark::font_in(&own, script).1),
                    style: None,
                }
                .kept();
                if let Some(sz) = child(prop, "sz").and_then(|s| num(attr(s, "val"))) {
                    f.para_mark_size = Some((sz / 2.).clamp(0.5, crate::SIZES[1]));
                }
                if let Some(rf) = child(prop, "rFonts") {
                    for (key, theme_key) in SCRIPTS {
                        if let Some((name, _)) = theme.font_of(rf, key, theme_key) {
                            f.para_mark_font = name;
                            break;
                        }
                    }
                }
            }
            "rPr" | "pPr" => apply(prop, f, toggle, theme),
            "b" => {
                f.bold_set = true;
                f.bold = on(v) && !toggle.is_some_and(|base| base.bold)
            }
            "bCs" => {
                f.cs_bold = Some(on(v) && !toggle.is_some_and(|base| base.cs_bold.unwrap_or(false)))
            }
            "i" => f.italic = on(v) && !toggle.is_some_and(|base| base.italic),
            "iCs" => {
                f.cs_italic =
                    Some(on(v) && !toggle.is_some_and(|base| base.cs_italic.unwrap_or(false)))
            }
            "u" => {
                f.underline = on(v);
                f.underline_color = color(attr(prop, "color"));
                f.underline_kind = (f.underline && !matches!(v, "" | "single")).then(|| v.into());
            }
            "strike" => f.strike = on(v) && !toggle.is_some_and(|base| base.strike),
            "dstrike" => f.double_strike = on(v) && !toggle.is_some_and(|base| base.double_strike),
            "caps" => f.caps = on(v) && !toggle.is_some_and(|base| base.caps),
            "smallCaps" => f.small_caps = on(v) && !toggle.is_some_and(|base| base.small_caps),
            "vertAlign" => {
                f.script = match v {
                    "superscript" => Script::Above,
                    "subscript" => Script::Below,
                    _ => Script::None,
                }
            }
            "position" => {
                if let Some(x) = num(v) {
                    f.raised = (x / 2.).clamp(-200., 200.)
                }
            }
            "w" => {
                f.text_scale = v
                    .trim_end_matches('%')
                    .parse::<u16>()
                    .ok()
                    .map(|s| s.clamp(1, 600))
            }
            "kern" => f.kern = v.parse().ok(),
            "vanish" => f.hidden = on(v) && !toggle.is_some_and(|base| base.hidden),
            "sz" => f.size = num(v).map(|s| (s / 2.).clamp(crate::SIZES[0], crate::SIZES[1])),
            "szCs" => f.cs_size = num(v).map(|s| (s / 2.).clamp(crate::SIZES[0], crate::SIZES[1])),
            "lang" => {
                let lang = if attr(prop, "bidi").is_empty() {
                    v
                } else {
                    attr(prop, "bidi")
                };
                f.language = language(lang);
                if let Some(latin) = tag_of(v) {
                    proofing(f).latin = Some(latin)
                }
                if let Some(east) = tag_of(attr(prop, "eastAsia")) {
                    proofing(f).east_asia = Some(east);
                }
                if let Some(complex) = tag_of(attr(prop, "bidi")) {
                    proofing(f).complex = Some(complex)
                }
            }
            "noProof" => proofing(f).off = on(v),
            "rFonts" => {
                for (i, (key, theme_key)) in SCRIPTS.into_iter().enumerate() {
                    let Some((font, name)) = theme.font_of(prop, key, theme_key) else {
                        continue;
                    };
                    if name.is_some() || f.theme.is_some() {
                        names(f).fonts[i] = name.map(|name| (font.clone(), name.into()))
                    }
                    *[&mut f.font, &mut f.western_font, &mut f.cs_font][i] = font
                }
            }
            "ind" => {
                for (k, i, sign) in [
                    ("left", 0, 1.),
                    ("start", 0, 1.),
                    ("right", 1, 1.),
                    ("end", 1, 1.),
                    ("firstLine", 2, 1.),
                    ("hanging", 2, -1.),
                ] {
                    if let Some(x) = num(attr(prop, k)) {
                        f.indent[i] = sign * (x / 20.).clamp(-2000., 2000.);
                        f.indent_set[i] = true;
                    }
                }
            }
            "spacing" if tag(n) == "rPr" => {
                if let Some(x) = num(v) {
                    f.letter_spacing = (x / 20.).clamp(-100., 100.);
                }
            }
            "spacing" => {
                for (i, key) in ["before", "after", "line"].iter().enumerate() {
                    if let Some(x) = num(attr(prop, key)) {
                        let rule = attr(prop, "lineRule");
                        f.spacing[i] = Some(if i == 2 && matches!(rule, "" | "auto") {
                            -(x / 240.).clamp(0.1, 10.)
                        } else {
                            (x / 20.).clamp(0., 1000.)
                        });
                        if i == 2 {
                            f.line_rule_at_least = rule == "atLeast";
                        }
                    }
                }
                for (i, key) in ["beforeAutospacing", "afterAutospacing"].iter().enumerate() {
                    let v = attr(prop, key);
                    if !v.is_empty() {
                        f.auto_spacing[i] = on(v)
                    }
                }
            }
            "widowControl" => f.widow_control = Some(on(v)),
            "suppressAutoHyphens" => f.suppress_auto_hyphens = Some(on(v)),
            "suppressLineNumbers" => f.suppress_line_numbers = Some(on(v)),
            "autoSpaceDE" => f.auto_space_de = Some(on(v)),
            "autoSpaceDN" => f.auto_space_dn = Some(on(v)),
            "contextualSpacing" => f.contextual_spacing = on(v),
            "tabs" => {
                let mut stops: std::collections::BTreeMap<_, _> = f
                    .tab_stops
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .map(|s| ((s.position * 20.).round() as i32, *s))
                    .collect();
                let mut clears: std::collections::BTreeSet<_> =
                    f.tab_clears.iter().copied().collect();
                for tab in prop.children().filter(|c| tag(*c) == "tab") {
                    let Some(position) = num(attr(tab, "pos")).map(|x| (x / 20.).clamp(0., 2000.))
                    else {
                        continue;
                    };
                    let kind = attr(tab, "val");
                    let pos = (position * 20.).round() as i32;
                    if kind == "clear" {
                        stops.remove(&pos);
                        clears.insert(pos);
                        continue;
                    }
                    clears.remove(&pos);
                    let alignment = match kind {
                        "right" | "end" => TabAlignment::Right,
                        "center" => TabAlignment::Center,
                        "decimal" => TabAlignment::Decimal,
                        "bar" => TabAlignment::Bar,
                        _ => TabAlignment::Left,
                    };
                    let leader = match attr(tab, "leader") {
                        "dot" => Some(TabLeader::Dot),
                        "hyphen" => Some(TabLeader::Hyphen),
                        "underscore" => Some(TabLeader::Solid),
                        _ => None,
                    };
                    stops.insert(
                        pos,
                        TabStop {
                            position,
                            alignment,
                            leader,
                        },
                    );
                }
                f.tab_clears = clears.into_iter().collect();
                f.tab_stops = (!stops.is_empty()).then(|| stops.into_values().collect());
            }
            "color" => {
                f.color = theme.ink(prop);
                let named = f.color.filter(|_| !attr(prop, "themeColor").is_empty());
                if named.is_some() || f.theme.is_some() {
                    names(f).color = named.map(|c| (c, theme::attributes(prop)))
                }
            }
            "shd" if tag(n) == "rPr" => {
                f.pattern = theme.pattern(prop);
                f.shade = theme.shading(prop);
                if f.shade.is_some() || f.theme.is_some() {
                    names(f).shade = f.shade.map(|c| (c, theme::attributes(prop)))
                }
            }
            "shd" if tag(n) == "pPr" => {
                let fill = theme.shading(prop);
                if fill.is_some() || f.frame.is_some() {
                    frame(f).pattern = theme.pattern(prop);
                    frame(f).fill = fill
                }
            }
            "bdr" if tag(n) == "rPr" => f.run_border = theme.border(prop),
            "pBdr" => {
                for side in prop.children().filter(|c| c.is_element()) {
                    let i = match tag(side) {
                        "top" => 0,
                        "right" | "end" => 1,
                        "bottom" => 2,
                        "left" | "start" => 3,
                        "between" => 4,
                        _ => continue,
                    };
                    let line = theme.border(side);
                    if line.is_some() || f.frame.is_some() {
                        frame(f).borders[i] = line
                    }
                }
            }
            "highlight" => f.highlight = color(v),
            "bidi" => f.bidi = Some(on(v)),
            "rtl" => f.rtl = on(v),
            "jc" => f.align = v.into(),
            "keepNext" => f.keep = on(v),
            "keepLines" => f.keep_lines = on(v),
            "pageBreakBefore" => f.page_break = on(v),
            "numPr" => {
                if child(prop, "numId").is_some() {
                    f.list = value(prop, "numId").into();
                }
                if let Ok(level) = value(prop, "ilvl").parse::<usize>() {
                    f.level = level.min(8)
                }
            }
            "outlineLvl" => f.heading = v.parse::<u8>().unwrap_or(9).min(9) + 1,
            "text-properties" | "paragraph-properties" => {
                if tag(prop) == "paragraph-properties" {
                    if let Some(tabs) = child(prop, "tab-stops") {
                        let mut stops: Vec<_> = tabs
                            .children()
                            .filter(|t| tag(*t) == "tab-stop")
                            .filter_map(|t| {
                                let position = length(attr(t, "position"))?.clamp(0., 2000.);
                                let alignment = match (attr(t, "bar"), attr(t, "type")) {
                                    ("true", _) => TabAlignment::Bar,
                                    (_, "right") => TabAlignment::Right,
                                    (_, "center") => TabAlignment::Center,
                                    (_, "char") => TabAlignment::Decimal,
                                    _ => TabAlignment::Left,
                                };
                                let leader = match (attr(t, "leader-text"), attr(t, "leader-style"))
                                {
                                    (".", _) | (_, "dotted") => Some(TabLeader::Dot),
                                    ("-", _) | (_, "dash") => Some(TabLeader::Hyphen),
                                    ("_", _) | (_, "solid") => Some(TabLeader::Solid),
                                    _ => None,
                                };
                                Some(TabStop {
                                    position,
                                    alignment,
                                    leader,
                                })
                            })
                            .collect();
                        stops.sort_by(|a, b| a.position.total_cmp(&b.position));
                        f.tab_stops = (!stops.is_empty()).then(|| stops.into());
                    }
                    for (i, side) in ["border-top", "border-right", "border-bottom", "border-left"]
                        .iter()
                        .enumerate()
                    {
                        let b = match attr(prop, side) {
                            "" => attr(prop, "border"),
                            b => b,
                        };
                        if !b.is_empty() {
                            frame(f).borders[i] = open_border(b).map(|mut line| {
                                line.space = length(attr(prop, &side.replace("border", "padding")))
                                    .or_else(|| length(attr(prop, "padding")))
                                    .unwrap_or(0.)
                                    .clamp(0., 31.);
                                line
                            })
                        }
                    }
                }
                if tag(prop) == "text-properties" && !attr(prop, "border").is_empty() {
                    f.run_border = open_border(attr(prop, "border")).map(|mut b| {
                        b.space = length(attr(prop, "padding")).unwrap_or(0.).clamp(0., 31.);
                        b
                    });
                }
                let named = |name, country| match (attr(prop, name), attr(prop, country)) {
                    (name, "" | "none") => tag_of(name),
                    ("", _) => None,
                    (name, country) => tag_of(&format!("{name}-{country}")),
                };
                if let Some(latin) = named("language", "country") {
                    proofing(f).latin = Some(latin)
                }
                if let Some(east) = named("language-asian", "country-asian") {
                    proofing(f).east_asia = Some(east);
                }
                if let Some(complex) = named("language-complex", "country-complex") {
                    proofing(f).complex = Some(complex)
                }
                let inherited = f.bidi;
                for a in prop.attributes() {
                    let v = a.value();
                    match a.name() {
                        "font-name-complex" | "font-family-complex" => {
                            f.cs_font = v.trim_matches('\'').into()
                        }
                        "font-weight-complex" => f.cs_bold = Some(odf_bold(v)),
                        "font-style-complex" => f.cs_italic = Some(v == "italic"),
                        "font-size-complex" => {
                            f.cs_size = length(v).map(|x| x.clamp(crate::SIZES[0], crate::SIZES[1]))
                        }
                        "margin-left" | "margin-right" | "text-indent"
                            if tag(prop) == "paragraph-properties" =>
                        {
                            let i = match a.name() {
                                "margin-left" | "margin-right" => {
                                    let rtl = match attr(prop, "writing-mode") {
                                        "" | "page" => inherited.unwrap_or(false),
                                        mode => mode.starts_with("rl"),
                                    };
                                    usize::from((a.name() == "margin-right") != rtl)
                                }
                                _ => 2,
                            };
                            if let Some(x) = length(v) {
                                f.indent[i] = x.clamp(-2000., 2000.)
                            }
                        }
                        "font-name" | "font-family" => f.font = v.trim_matches('\'').into(),
                        "font-size" => {
                            f.size = length(v).map(|s| s.clamp(crate::SIZES[0], crate::SIZES[1]))
                        }
                        "font-weight" => f.bold = odf_bold(v),
                        "font-style" => f.italic = v == "italic",
                        "letter-spacing" => {
                            f.letter_spacing = length(v).unwrap_or(0.).clamp(-100., 100.)
                        }
                        "line-height" => {
                            f.spacing[2] = v
                                .strip_suffix('%')
                                .and_then(num)
                                .map(|x| -x / 100.)
                                .or_else(|| length(v))
                        }
                        "display" => f.hidden = v == "none",
                        "text-scale" => {
                            f.text_scale = v
                                .trim_end_matches('%')
                                .parse::<u16>()
                                .ok()
                                .map(|s| s.clamp(1, 600))
                        }
                        "letter-kerning" => {
                            f.kern = Some(if on(v) {
                                attr(prop, "kern-half-points").parse().unwrap_or(1)
                            } else {
                                0
                            })
                        }
                        "text-underline-color" => f.underline_color = color(v),
                        "text-underline-style" => {
                            f.underline = on(v);
                            let kind = match (v, attr(prop, "text-underline-type")) {
                                _ if attr(prop, "text-underline-mode") == "skip-white-space" => {
                                    "words"
                                }
                                _ if attr(prop, "text-underline-width") == "bold" => "thick",
                                ("wave", "double") => "wavyDouble",
                                (_, "double") => "double",
                                ("wave", _) => "wave",
                                ("dotted", _) => "dotted",
                                ("dash", _) => "dash",
                                ("long-dash", _) => "dashLong",
                                ("dot-dash", _) => "dotDash",
                                ("dot-dot-dash", _) => "dotDotDash",
                                _ => "single",
                            };
                            f.underline_kind = (kind != "single").then(|| kind.into());
                        }
                        "text-line-through-style" => {
                            let twice = attr(prop, "text-line-through-type") == "double";
                            f.strike = on(v) && !twice;
                            f.double_strike = on(v) && twice
                        }
                        "text-transform" => f.caps = v == "uppercase",
                        "font-variant" => f.small_caps = v == "small-caps",
                        "text-position" => {
                            // "super 58%", "-20% 58%": where, and how large.
                            let place = v.split_whitespace().next().unwrap_or_default();
                            let up = place.trim_end_matches('%').parse::<f32>().unwrap_or(0.);
                            f.script = if place == "super" || up > 0. {
                                Script::Above
                            } else if place == "sub" || up < 0. {
                                Script::Below
                            } else {
                                Script::None
                            }
                        }
                        "color" => f.color = color(v),
                        "background-color" if tag(prop) == "paragraph-properties" => {
                            frame(f).fill = color(v)
                        }
                        "background-color" => f.highlight = color(v),
                        // "page" goes with the page again, whatever the parent says.
                        "writing-mode" => f.bidi = (v != "page").then(|| v.starts_with("rl")),
                        "text-align" => {
                            f.align = match v {
                                "left" => "physical-left",
                                "right" => "physical-right",
                                _ => v,
                            }
                            .into()
                        }
                        "margin-top" | "margin-bottom" if tag(prop) == "paragraph-properties" => {
                            if let Some(v) = length(v) {
                                let side = usize::from(a.name() == "margin-bottom");
                                f.spacing[side] = Some(v.clamp(0., 1000.))
                            }
                        }
                        "keep-with-next" => f.keep = v == "always",
                        "keep-together" => f.keep_lines = v == "always",
                        "orphans" | "widows" => {
                            f.widow_control = v.parse::<u32>().ok().map(|lines| lines > 1)
                        }
                        "break-before" => f.page_break = v == "page",
                        "break-after" => f.break_after = v == "page",
                        "hyphenate" => f.hyphenate = on(v),
                        "num-format" => f.eastern = v == "١",
                        // The complex-script language governs Arabic-script text.
                        "language-complex" => f.language = language(v),
                        "language" if prop.attributes().all(|a| a.name() != "language-complex") => {
                            if let Some(known) = language(v) {
                                f.language = Some(known)
                            }
                        }
                        _ => (),
                    }
                }
            }
            _ => (),
        }
    }
}
/// The attributes of `w:rFonts` for each script, plain and from the theme.
const SCRIPTS: [(&str, &str); 3] = [
    ("ascii", "asciiTheme"),
    ("hAnsi", "hAnsiTheme"),
    ("cs", "cstheme"),
];
/// Named attributes override the equivalent positions in the legacy binary string.
fn conditional(props: Node<'_>) -> u16 {
    let Some(n) = child(props, "cnfStyle") else {
        return 0;
    };
    let bits = attr(n, "val").as_bytes();
    [
        "firstRow",
        "lastRow",
        "firstColumn",
        "lastColumn",
        "oddVBand",
        "evenVBand",
        "oddHBand",
        "evenHBand",
        "firstRowFirstColumn",
        "firstRowLastColumn",
        "lastRowFirstColumn",
        "lastRowLastColumn",
    ]
    .into_iter()
    .enumerate()
    .fold(0, |mask, (i, key)| {
        let enabled = match attr(n, key) {
            "" => bits.get(i) == Some(&b'1'),
            v => on(v),
        };
        mask | (u16::from(enabled) << i)
    })
}
struct CellStyle<'a> {
    look: Arc<TableLook>,
    at: [usize; 2],
    of: [usize; 2],
    cnf: u16,
    variants: Arc<[(&'static str, Node<'a>)]>,
    table: usize,
    parts: Vec<Node<'a>>,
}
const SIDES: [&str; 6] = ["top", "right", "bottom", "left", "insideH", "insideV"];
/// A border of ODF, such as `0.5pt solid #000000`. The width of a double one
/// is that of both lines and the space between them.
fn open_border(text: &str) -> Option<Border> {
    let color = text.split_whitespace().find_map(color)?;
    let has = |name: &str| text.split_whitespace().any(|w| w == name);
    let (style, lines) = if has("double") {
        (BorderStyle::Double, 3.)
    } else if has("dotted") {
        (BorderStyle::Dotted, 1.)
    } else if has("dashed") {
        (BorderStyle::Dashed, 1.)
    } else {
        (BorderStyle::Single, 1.)
    };
    let width = text.split_whitespace().find_map(length).unwrap_or(0.5);
    Some(Border {
        color,
        width: (width / lines).clamp(0.25, 12.),
        space: 0.,
        style,
    })
}
/// Read all the borders of one element at once.
fn sides(borders: Option<Node<'_>>, theme: &Theme) -> Sides {
    let mut out = [None; 6];
    // By reading direction, where the physical name is not there.
    let mut read = [None; 6];
    for n in borders.into_iter().flat_map(|b| b.children()) {
        let slot = match tag(n) {
            "end" => &mut read[1],
            "start" => &mut read[3],
            name => match SIDES.iter().position(|s| *s == name) {
                Some(i) => &mut out[i],
                None => continue,
            },
        };
        slot.get_or_insert_with(|| theme.border(n));
    }
    std::array::from_fn(|i| out[i].or(read[i]))
}
impl Dress {
    fn read(part: Node<'_>, theme: &Theme) -> Self {
        let cell = child(part, "tcPr");
        Self {
            shade: cell.and_then(|c| child(c, "shd")).map(|s| theme.shading(s)),
            sides: sides(cell.and_then(|c| child(c, "tcBorders")), theme),
            margins: ["top", "right", "bottom", "left"].map(|side| {
                cell.and_then(|c| child(c, "tcMar"))
                    .and_then(|m| edge(m, side))
                    .and_then(|v| num(attr(v, "w")))
                    .map(|v| (v / 20.).clamp(0., 200.))
            }),
        }
    }
}
/// What one table style says itself, read once however many tables and cells
/// use it.
struct TableStyle<'a> {
    props: Option<Node<'a>>,
    layout: Option<Node<'a>>,
    based_on: &'a str,
    bands: [Option<usize>; 2],
    borders: Sides,
    whole: Dress,
    /// The shading of the style's table, where its cells have none.
    ground: Option<Option<Color>>,
    parts: Vec<(&'static str, Node<'a>, Dress)>,
}
impl<'a> TableStyle<'a> {
    fn read(style: Node<'a>, theme: &Theme) -> Self {
        let props = child(style, "tblPr");
        let band = |name: &str| {
            props
                .and_then(|p| child(p, name))
                .map(|v| attr(v, "val").parse().unwrap_or(0))
        };
        let whole = Dress::read(style, theme);
        let part = |n: Node<'a>| {
            let kind = attr(n, "type");
            let kind = PARTS.iter().find(|p| **p == kind)?;
            Some((*kind, n, Dress::read(n, theme)))
        };
        Self {
            based_on: value(style, "basedOn"),
            props,
            layout: props.and_then(|p| child(p, "tblLayout")),
            bands: ["tblStyleRowBandSize", "tblStyleColBandSize"].map(band),
            borders: sides(props.and_then(|p| child(p, "tblBorders")), theme),
            ground: whole.shade.or_else(|| {
                let shade = props.and_then(|p| child(p, "shd"));
                shade.map(|s| theme.shading(s))
            }),
            whole,
            parts: style
                .children()
                .filter(|c| tag(*c) == "tblStylePr")
                .filter_map(part)
                .take(64)
                .collect(),
        }
    }
}
/// The longest mark of a note that is kept. A new file is refused for a longer
/// one, which would be a number there.
const MARK_BYTES: usize = 1024;
/// How much reading a document may take: thirty thousand paragraphs with a
/// thousand units each, which is several lines of text with formatting.
const MOST_WORK: usize = 30_000_000;
#[derive(Default)]
struct Reader<'a> {
    /// The number of the last row and of the last cell read in the main part.
    table_rows: u32,
    table_cells: u32,
    table_styles: HashMap<&'a str, Arc<TableStyle<'a>>>,
    doc: Document,
    theme: Arc<Theme>,
    cell: Option<CellStyle<'a>>,
    styles: HashMap<&'a str, Node<'a>>,
    rels: HashMap<String, (Arc<str>, bool)>,
    masters: HashMap<&'a str, Node<'a>>,
    layouts: HashMap<&'a str, Node<'a>>,
    odt_lists: HashMap<&'a str, Node<'a>>,

    revisions: HashMap<&'a str, Node<'a>>,
    insertions: std::collections::BTreeMap<String, Arc<review::Info>>,
    /// With the look the text had, where the file says it.
    format_changes: std::collections::BTreeMap<String, (Arc<review::Info>, Option<Arc<Format>>)>,
    /// Where the range of each comment starts and ends in the main part, in
    /// document order, and how many of those places were passed.
    comment_edges: Vec<(usize, Arc<str>, bool)>,
    comment_edge: usize,
    /// The comments on the text being read.
    comments_here: Vec<Arc<str>>,
    /// The same, shared by all the text until the next edge.
    commented_here: Option<Arc<review::Commented>>,
    /// The deleted end of a paragraph right before the text being read.
    joined: Option<Arc<review::DeletedBreak>>,
    /// Where the undrawn objects are that a new file may keep, by their place
    /// in the main part.
    objects: Vec<usize>,
    /// The text itself is being read, not its headers or notes.
    in_text: bool,
    /// Where the controls begin whose text could not be written to the data
    /// they show.
    unwritable: std::collections::HashSet<usize>,
    default_style: &'a str,
    /// What tables say of the text in their cells, by the style of the table
    /// and its parts that are for the cell.
    unders: HashMap<(String, Vec<usize>), Arc<Format>>,
    numbering: HashMap<&'a str, Node<'a>>,
    abstracts: HashMap<&'a str, Node<'a>>,
    counters: HashMap<String, [usize; 9]>,
    odt_instances: HashMap<usize, Arc<str>>,
    parts: Parts,
    word: bool,
    directory: String,
    default: Format,
    work: usize,
    /// The number of the last `w:r` read.
    run: u32,
    /// The fonts of the text around that run.
    fonts: [Arc<str>; 3],
    /// The number of the last object met.
    object: u32,
    /// The number of the last form field met.
    control: u32,
    /// The main part is being read, not a header, a note or a comment.
    main: bool,
    /// Record `Trace` entries for lossless patching on save (skipped on plain `parse()`).
    record_trace: bool,
    /// The number of main-body paragraphs read so far (1-based `Format::source`).
    paragraph_count: u32,
    /// An object was left out of the view.
    undrawn: bool,
    /// Active VML shapetypes in the current XML part.
    shapetypes: HashMap<String, crate::vml::Shapetype>,
    /// Complex field stack inside the current paragraph: `(instruction, seen_separate, emitted,
    /// number)`. A field has its number from where its result begins.
    fields: Vec<(String, bool, bool, u32)>,
    /// The number of the last complex field with a result.
    complex_field: u32,
    /// The look of the last run in a simple field of the body.
    simple_look: Option<Format>,
    open_bookmarks: HashMap<String, (String, u32)>,
    trace: Trace,
}
/// Where the body text came from, for patching the source on save. Ranges are
/// bytes of the main part. Entries are in document order.
#[derive(Default)]
pub(crate) struct Trace {
    /// By paragraph number: the `w:p`, and the format its text starts from.
    pub paragraphs: Vec<(Range<usize>, Format)>,
    /// By run number: the effective format of the `w:r`.
    pub runs: Vec<Format>,
    /// Each piece of text and the element it was read from.
    pub leaves: Vec<TextLeaf>,
    /// XML owners represented by graphics, including explicit placeholders.
    /// Objects without a representation must always be copied verbatim.
    pub graphics: std::collections::HashSet<usize>,
    /// Where each field without a result ends, or begins if it is a simple
    /// one, with the number of the run that a result is to have.
    pub empty_fields: HashMap<usize, u32>,
    /// Each body paragraph and table, with the blocks it became.
    pub units: Vec<TraceUnit>,
    /// The paragraph that ends each of the sections but the last.
    pub sections: Vec<u32>,
    /// Where each row and each cell of the tables starts.
    pub rows: Vec<usize>,
    pub cells: Vec<usize>,
}
pub(crate) struct TextLeaf {
    pub at: usize,
    pub text: String,
    pub format: Format,
}
pub(crate) struct TraceUnit {
    pub range: Range<usize>,
    /// The paragraph's number. Zero for a table.
    pub paragraph: u32,
    pub blocks: Range<usize>,
}
impl<'a> Reader<'a> {
    /// Whether text in this control stays as it is.
    fn holds(&self, n: Node<'_>) -> bool {
        keeps_content(n)
            || only_picked(n)
            || tag(n) == "sdt" && self.unwritable.contains(&n.range().start)
    }
    /// A run without text for a field of the body that shows nothing yet, so
    /// that it is there to be updated. `n` ends the field, or is a simple one.
    fn empty_field(
        &mut self,
        n: Node<'_>,
        code: &str,
        mut f: Format,
        p: &mut Paragraph,
    ) -> Result<()> {
        // What is in the instruction of another field is not shown.
        let shown = self.fields.iter().all(|field| field.1);
        if !(self.main && self.word && shown)
            || f.object != 0
            || f.change == Some(Change::Deletion)
            || !crate::edit::fields::shows_a_result(code)
        {
            return Ok(());
        }
        self.charge(64 + code.len())?;
        self.run += 1;
        f.run = self.run;
        f.field_code = Some(code.trim().into());
        f.reference = None;
        if self.record_trace {
            self.trace.runs.push(f.clone());
            self.trace.empty_fields.insert(n.range().start, f.run);
        }
        p.runs.push(Run {
            text: String::new(),
            format: f,
            picture: None,
        });
        Ok(())
    }
    fn charge(&mut self, n: usize) -> Result<()> {
        self.work += n;
        if self.work > MOST_WORK {
            Err("document work limit")
        } else {
            Ok(())
        }
    }
    /// Whether `id` names a style of another kind. Word ignores such a name:
    /// text that names a paragraph style does not take its look, not even
    /// from the character style linked to it.
    fn misnamed(&self, id: &str, kind: &str) -> bool {
        self.word
            && self.styles.get(id).is_some_and(|s| {
                let own = attr(*s, "type");
                own != kind && !(own.is_empty() && kind == "paragraph")
            })
    }
    /// The level of a heading style, by its id or by the name Word gives it in
    /// every language. Zero for any other.
    fn heading_level(&self, id: &str) -> u8 {
        if id.to_lowercase().starts_with("heading") {
            return id
                .chars()
                .next_back()
                .and_then(|c| c.to_digit(10))
                .unwrap_or(1) as u8;
        }
        let style = self.styles.get(id).filter(|_| self.word && !id.is_empty());
        let name = style.map_or("", |s| value(*s, "name")).to_ascii_lowercase();
        let level = name.strip_prefix("heading ").and_then(|n| n.parse().ok());
        level.filter(|n| (1..=9).contains(n)).unwrap_or(0)
    }
    /// What a paragraph in the style `id` is as a heading. An ODF one says its
    /// level itself.
    fn headed(&self, id: &str, level: Option<u8>, f: &mut Format) {
        let own = self.heading_level(id);
        if level.is_some() || own > 0 && f.heading == 0 {
            f.heading = level.unwrap_or(own)
        }
        // An explicit outline level of 9 suppresses even a built-in heading.
        if f.heading == 10 {
            f.heading = 0;
        }
        if f.heading > 0 && f.heading <= 9 {
            f.size.get_or_insert(22. - 2. * f.heading.min(5) as f32);
            if id.is_empty() || !self.styles.contains_key(id) {
                if !f.bold_set {
                    f.bold = true;
                }
                f.keep = true;
            }
        }
    }
    fn style(&mut self, id: &str, f: &mut Format, toggle_layer: bool) -> Result<()> {
        let theme = self.theme.clone();
        let mut definition =
            (!self.word && !id.is_empty() && !self.doc.odt_styles.contains_key(id))
                .then(Format::default);
        let original = id;
        let mut id = id;
        let mut stack = vec![];
        // A toggle switched on by the document defaults is not a style layer
        // to toggle against: the property stays on.
        let inherited = (self.word && toggle_layer).then(|| {
            let mut base = f.clone();
            let d = &self.default;
            base.bold &= !d.bold;
            base.italic &= !d.italic;
            base.strike &= !d.strike;
            base.double_strike &= !d.double_strike;
            base.caps &= !d.caps;
            base.small_caps &= !d.small_caps;
            base.hidden &= !d.hidden;
            if d.cs_bold == Some(true) {
                base.cs_bold = Some(false)
            }
            if d.cs_italic == Some(true) {
                base.cs_italic = Some(false)
            }
            base
        });
        while !id.is_empty() {
            let Some(&n) = self.styles.get(id) else { break };
            if stack.len() == 24 || stack.contains(&n) {
                break;
            }
            stack.push(n);
            id = if self.word {
                value(n, "basedOn")
            } else {
                attr(n, "parent-style-name")
            };
        }
        for n in stack.into_iter().rev() {
            // Applying a style reads every property and its attributes.
            for d in n.descendants() {
                self.charge(1 + d.attributes().len())?
            }
            if let Some(base) = &mut definition {
                apply(n, base, None, &theme)
            }
            apply(n, f, inherited.as_ref(), &theme)
        }
        if let Some(base) = definition.filter(|_| self.styles.contains_key(original)) {
            self.doc.odt_styles.insert(original.into(), Arc::new(base));
        }
        Ok(())
    }
    fn metadata(&mut self, n: Node<'a>) {
        // Any ODF element can point outside the package: pictures, objects,
        // plugins, applets, scripts, fill images, linked sections, and
        // hyperlinks on text or on a drawing. They are listed here, from the
        // whole tree, whether or not the element is ever laid out.
        if !self.word {
            let url = attr(n, "href");
            if !url.is_empty() && outside(url) {
                self.doc.external.push(url.into())
            }
        }
        let section = &mut self.doc.section;
        match tag(n) {
            "style" => {
                let id = if self.word {
                    attr(n, "styleId")
                } else {
                    attr(n, "name")
                };
                self.styles.insert(id, n);
                if attr(n, "default") == "1" && attr(n, "type") == "paragraph" {
                    self.default_style = id;
                }
            }
            "default-style" if matches!(attr(n, "family"), "paragraph" | "text") => {
                properties(n, &mut self.default, &self.theme)
            }
            "rPrDefault" | "pPrDefault" => properties(n, &mut self.default, &self.theme),
            "evenAndOddHeaders" => section.even = on(attr(n, "val")),
            "defaultTabStop" => {
                self.doc.default_tab_stop = num(attr(n, "val")).map(|x| (x / 20.).clamp(1., 1000.))
            }
            "ins"
            | "del"
            | "delText"
            | "moveFrom"
            | "moveTo"
            | "rPrChange"
            | "pPrChange"
            | "sectPrChange"
            | "tblPrChange"
            | "tblPrExChange"
            | "tblGridChange"
            | "trPrChange"
            | "tcPrChange"
            | "numberingChange"
            | "cellIns"
            | "cellDel"
            | "cellMerge"
            | "moveFromRangeStart"
            | "moveToRangeStart"
            | "customXmlInsRangeStart"
            | "customXmlDelRangeStart"
            | "customXmlMoveFromRangeStart"
            | "customXmlMoveToRangeStart"
                if self.word =>
            {
                self.doc.has_revisions = true;
                self.doc.unsupported_revisions |= unsupported_revision(n);
            }
            "changed-region" => {
                self.doc.has_revisions = true;
                self.doc.unsupported_revisions |= unsupported_region(n);
                self.revisions.insert(attr(n, "id"), n);
            }
            "numeral" | "arabicNumeral" => {
                self.default.eastern = matches!(attr(n, "val"), "hindi" | "easternArabic" | "1")
            }
            "Relationship" => {
                let target = attr(n, "Target");
                let external = attr(n, "TargetMode").eq_ignore_ascii_case("External")
                    || classify_link(target) != LinkScheme::Relative;
                if external {
                    self.doc.external.push(target.into())
                }
                self.rels
                    .insert(attr(n, "Id").into(), (target.into(), external));
            }
            "abstractNum" => {
                self.abstracts.insert(attr(n, "abstractNumId"), n);
            }
            "num" => {
                self.numbering.insert(attr(n, "numId"), n);
            }
            "master-page" if !self.word => {
                self.masters.insert(attr(n, "name"), n);
            }
            "page-layout" if !self.word => {
                self.layouts.insert(attr(n, "name"), n);
            }
            "list-style" => {
                self.odt_lists.insert(attr(n, "name"), n);
            }
            "sectPr" => {
                if let Some(b) = child(n, "bidi") {
                    section.rtl = Some(on(attr(b, "val")))
                }
            }
            "columns"
                if !self.word
                    && n.parent_element()
                        .is_some_and(|p| tag(p) == "page-layout-properties") =>
            {
                read_columns(section, n, false);
            }
            "pgSz" | "page-layout-properties" | "pgMar" => {
                if matches!(attr(n, "writing-mode"), "rl-tb" | "lr-tb" | "rl" | "lr") {
                    section.rtl = Some(attr(n, "writing-mode").starts_with("rl"))
                }
                let get = |w: &str, o: &str| {
                    if self.word {
                        num(attr(n, w)).map(|x| x / 20.)
                    } else {
                        length(attr(n, o))
                    }
                };
                if let Some(w) = get("w", "page-width") {
                    section.width = w
                }
                if let Some(h) = get("h", "page-height") {
                    section.height = h
                }
                if let Some(m) = length(attr(n, "margin")) {
                    section.margins = [m; 4]
                }
                for (i, k) in ["top", "right", "bottom", "left"].iter().enumerate() {
                    if let Some(v) = get(k, &format!("margin-{k}")) {
                        section.margins[i] = v.abs()
                    }
                }
            }
            _ => (),
        }
    }
    fn note_undrawn(&mut self, kind: UndrawnKind) {
        self.undrawn = true;
        if !self.doc.undrawn_kinds.contains(&kind) {
            self.doc.undrawn_kinds.push(kind);
        }
        if let Some((_, count)) = self.doc.undrawn_counts.iter_mut().find(|(k, _)| *k == kind) {
            *count = count.saturating_add(1);
        } else {
            self.doc.undrawn_counts.push((kind, 1));
        }
    }
    fn branch<'b>(&mut self, n: Node<'b>) -> Option<Node<'b>> {
        let choice =
            n.children()
                .filter(|x| tag(*x) == "Choice")
                .find(|x| {
                    attr(*x, "Requires").split_whitespace().all(|s| {
                        matches!(s, "wps" | "wpg" | "w14" | "w15" | "wpi" | "a14" | "a" | "v")
                    }) && x.descendants().any(|v| {
                        matches!(
                            tag(v),
                            "relIds"
                                | "contentPart"
                                | "prstGeom"
                                | "custGeom"
                                | "ink"
                                | "blip"
                                | "imagedata"
                                | "tbl"
                                | "br"
                                | "tab"
                                | "sym"
                        ) || tag(v) == "t" && v.text().is_some_and(|s| !s.is_empty())
                    })
                })
                .or_else(|| child(n, "Fallback").filter(|v| v.children().any(|x| x.is_element())));
        if choice.is_none() {
            self.note_undrawn(classify_undrawn(n));
        }
        choice
    }
    fn auxiliary<'b>(&mut self, n: Node<'b>, out: &mut Vec<Node<'b>>, tables: bool) {
        for x in n.children().filter(|x| x.is_element()) {
            match tag(x) {
                "p" => out.push(x),
                "tbl" | "table" | "h" if tables => out.push(x),
                "AlternateContent" => {
                    if let Some(v) = self.branch(x) {
                        self.auxiliary(v, out, tables)
                    }
                }
                "object" | "control" | "oleObject" => (),
                _ => self.auxiliary(x, out, tables),
            }
        }
    }
    fn running_story(&mut self, root: Node<'_>, name: &str) -> Result<Vec<Paragraph>> {
        let mut nodes = vec![];
        self.auxiliary(root, &mut nodes, true);
        let mut story = Document::default();
        for n in nodes {
            let block = if matches!(tag(n), "tbl" | "table") {
                self.table(n, 0).map(Block::Table)
            } else {
                if !self.word
                    && n.children().any(|x| {
                        matches!(tag(x), "frame" | "custom-shape")
                            && ["Watermark", "PowerPlusWaterMarkObject"]
                                .iter()
                                .any(|prefix| attr(x, "name").starts_with(*prefix))
                    })
                {
                    continue;
                }
                self.paragraph(n).map(|p| Block::Paragraph(Box::new(p)))
            };
            match block {
                Ok(b) => story.blocks.push(b),
                Err("document work limit") => {
                    self.doc.truncated = true;
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        let text = crate::edit::paragraphs(&story);
        if story.blocks.iter().any(|b| matches!(b, Block::Table(_))) {
            self.doc
                .running_blocks
                .insert(name.into(), story.blocks.into());
        }
        Ok(text)
    }
    fn graphic_source(&mut self, n: Node<'_>) -> usize {
        if !self.main {
            return 0;
        }
        // The selected branch and its fallback must move or disappear together.
        let mut owner = n;
        for ancestor in n.ancestors().take_while(|a| tag(*a) != "p") {
            if tag(ancestor) == "AlternateContent" {
                owner = ancestor;
            }
        }
        let id = owner.range().start;
        self.trace.graphics.insert(id);
        id
    }

    /// Find the ranges of the comments in the main part. One that has no end,
    /// or no start, is a point: its mark says where.
    fn comment_ranges(&mut self, main: Node<'_>) -> Result<()> {
        let raw = main.document().input_text();
        let end = if self.word {
            "commentRangeEnd"
        } else {
            "annotation-end"
        };
        if !raw.contains(end) {
            return Ok(());
        }
        let mut edges = vec![];
        let mut found: HashMap<&str, [bool; 2]> = HashMap::new();
        for n in main.descendants() {
            // The words of an OpenDocument comment are not in its range.
            let (at, id, start) = match (self.word, tag(n)) {
                (true, "commentRangeStart") => (n.range().start, attr(n, "id"), true),
                (true, "commentRangeEnd") => (n.range().start, attr(n, "id"), false),
                (false, "annotation") => (n.range().end, attr(n, "name"), true),
                (false, "annotation-end") => (n.range().start, attr(n, "name"), false),
                _ => continue,
            };
            self.charge(1)?;
            let seen = found.entry(id).or_default();
            // Neither a second place nor an end before the start counts.
            if id.is_empty() || seen[usize::from(start)] || !(start || seen[1]) {
                continue;
            }
            seen[usize::from(start)] = true;
            edges.push((at, id, start));
        }
        edges.retain(|(_, id, _)| found.get(id) == Some(&[true; 2]));
        self.comment_edges = edges
            .into_iter()
            .map(|(at, id, start)| (at, id.into(), start))
            .collect();
        Ok(())
    }
    /// What the text at this place has to do with comments. Text between the
    /// same two edges shares one answer, so many comments on much text take the
    /// room of one list for each edge, and not for each piece of text.
    fn commented(
        &mut self,
        at: usize,
        reference: Option<Arc<str>>,
        preview: usize,
    ) -> Result<Option<Arc<review::Commented>>> {
        let mut changed = false;
        while let Some((_, id, start)) = self
            .comment_edges
            .get(self.comment_edge)
            .filter(|(edge, ..)| *edge <= at)
            .cloned()
        {
            if start {
                self.comments_here.push(id)
            } else {
                self.charge(self.comments_here.len())?;
                self.comments_here.retain(|open| *open != id)
            }
            self.comment_edge += 1;
            changed = true;
        }
        if changed {
            // As much work as the list takes room.
            self.charge(self.comments_here.len() * std::mem::size_of::<Arc<str>>())?;
            self.commented_here = (!self.comments_here.is_empty()).then(|| {
                Arc::new(review::Commented {
                    ids: self.comments_here.as_slice().into(),
                    ..Default::default()
                })
            })
        }
        let joined = self.joined.take();
        if reference.is_none() && joined.is_none() && preview == 0 {
            return Ok(self.commented_here.clone());
        }
        let here = self.commented_here.as_ref();
        Ok(Some(Arc::new(review::Commented {
            ids: here.map(|c| c.ids.clone()).unwrap_or_default(),
            reference,
            joined,
            preview,
            object: None,
        })))
    }
    /// A run for the deleted end of a paragraph that no text comes after.
    fn joint(&mut self) -> Option<Run> {
        let joined = self.joined.take()?;
        let commented = review::Commented {
            joined: Some(joined),
            ..Default::default()
        };
        Some(Run {
            text: String::new(),
            format: Format {
                commented: Some(Arc::new(commented)),
                ..Default::default()
            },
            picture: None,
        })
    }
    /// Remember an object that is not drawn. A new file can keep the element at
    /// this place, unless something around it would be lost.
    fn object_at(&mut self, owner: Node<'_>) {
        if self.in_text && self.insertions.is_empty() && self.format_changes.is_empty() {
            self.objects.push(owner.range().start)
        }
    }

    fn inline(&mut self, n: Node<'_>, base: &Format, p: &mut Paragraph) -> Result<()> {
        self.charge(8)?;
        let mut mark = None;
        let mut preview = 0;
        let mut f = base.clone();
        if !self.word {
            if let Some(code) = n
                .attribute(("urn:nosos:fields:1", "instruction"))
                .filter(|s| s.len() <= 4096)
            {
                f.field_code = Some(code.into());
                self.control += 1;
                f.control = self.control;
            }
        }
        let mut picture = None;
        let mut text = String::new();
        if (self.main || !self.word)
            && matches!(
                (self.word, tag(n)),
                (true, "bookmarkStart" | "bookmarkEnd")
                    | (false, "bookmark" | "bookmark-start" | "bookmark-end")
            )
        {
            self.charge(p.runs.len())?;
            let (name, start) = match tag(n) {
                "bookmarkEnd" => (
                    self.open_bookmarks
                        .get(attr(n, "id"))
                        .map(|(name, _)| name.as_str())
                        .unwrap_or_default(),
                    Some(false),
                ),
                "bookmark-end" => (attr(n, "name"), Some(false)),
                "bookmark" => (attr(n, "name"), None),
                _ => (attr(n, "name"), Some(true)),
            };
            if !name.is_empty() {
                let offset = p.runs.iter().map(|r| r.text.len()).sum();
                Arc::make_mut(p.format.anchors.get_or_insert_with(Default::default)).push(
                    crate::BookmarkBoundary {
                        name: name.into(),
                        offset,
                        start,
                    },
                );
            }
        }
        if self.word && self.main && tag(n) == "bookmarkStart" {
            self.doc.inline_names.insert(attr(n, "name").to_lowercase());
            self.bookmark(n);
            self.open_bookmarks
                .insert(attr(n, "id").into(), (attr(n, "name").to_owned(), self.run));
            return Ok(());
        }
        if self.word && self.main && tag(n) == "bookmarkEnd" {
            if let Some((name, start)) = self.open_bookmarks.remove(attr(n, "id")) {
                self.doc
                    .bookmark_runs
                    .insert(name.to_lowercase(), (start, self.run));
            }
            return Ok(());
        }
        if !self.main && tag(n) == "pict" && n.descendants().any(is_watermark) {
            return Ok(());
        }
        // What stands for something other than its text is one object.
        if f.object == 0
            && matches!(
                tag(n),
                "AlternateContent"
                    | "drawing"
                    | "contentPart"
                    | "ink"
                    | "text-box"
                    | "image"
                    | "pict"
                    | "oMath"
                    | "oMathPara"
                    | "commentReference"
                    | "footnoteReference"
                    | "endnoteReference"
                    | "annotation"
                    | "note"
            )
        {
            self.object += 1;
            f.object = self.object;
        }
        if n.is_text() {
            if !self.word {
                text = n.text().unwrap_or_default().into()
            }
        } else {
            match tag(n) {
                "oMath" | "oMathPara" | "math" | "frame" | "object"
                    if matches!(
                        (self.word, tag(n)),
                        (true, "oMath" | "oMathPara") | (false, "math" | "frame" | "object")
                    ) =>
                {
                    let object = child(n, "object").unwrap_or(n);
                    let path = attr(object, "href")
                        .trim_start_matches("./")
                        .trim_end_matches('/');
                    let part = if tag(object) == "object" && !path.is_empty() {
                        self.parts.get(&format!("{path}/content.xml")).cloned()
                    } else {
                        None
                    };
                    if let Some(bytes) = &part {
                        self.charge(bytes.len())?;
                    }
                    let external = part.as_deref().and_then(|b| xml(b).ok());
                    let root = external
                        .as_ref()
                        .map_or(object, roxmltree::Document::root_element);
                    let math = if self.word || tag(root) == "math" {
                        Some(root)
                    } else {
                        child(root, "math")
                    };
                    if let Some(math) = math {
                        self.charge(n.range().len() + math.range().len() * 4)?;
                        let odf =
                            (!self.word).then(|| n.document().input_text()[n.range()].to_owned());
                        if let Some(eq) = Equation::read(math, &f, odf) {
                            if f.object == 0 {
                                self.object += 1;
                                f.object = self.object;
                            }
                            f.equation = Some(Arc::new(eq));
                            text.push('\u{fffc}');
                        }
                    }
                    if text.is_empty() && matches!(tag(n), "object" | "math") {
                        self.note_undrawn(UndrawnKind::EmbeddedObject);
                        p.format.undrawn = true;
                        let frame = n.parent_element().filter(|f| tag(*f) == "frame");
                        if let Some(frame) = frame.filter(|_| self.in_text) {
                            self.object_at(frame);
                            // A picture of the object is where it goes. One
                            // without a picture gets a quiet placeholder.
                            if child(frame, "image").is_none() {
                                let side = |key, usual| {
                                    length(attr(frame, key)).unwrap_or(usual).clamp(12., 1024.)
                                };
                                let place = Graphic {
                                    width: side("width", 72.),
                                    height: side("height", 48.),
                                    placement: GraphicPlacement::Inline,
                                    paths: vec![],
                                    textboxes: vec![],
                                    placeholder: Some(UndrawnKind::EmbeddedObject),
                                    text_offset: 0,
                                    preserve_on_text_edit: true,
                                    source_id: 0,
                                };
                                let at = p.runs.iter().map(|r| r.text.len()).sum();
                                push_graphics(&mut p.format, vec![place], at, frame.range().start);
                            }
                        }
                        return Ok(());
                    }
                }
                "object" | "OLEObject" | "oleObject" if self.word => {
                    let Some(ole) = n.descendants().find(|v| {
                        matches!(tag(*v), "OLEObject" | "oleObject" | "objectEmbed")
                            && (!attr(*v, "id").is_empty() || !attr(*v, "ProgID").is_empty())
                    }) else {
                        self.note_undrawn(UndrawnKind::EmbeddedObject);
                        p.format.undrawn = true;
                        return Ok(());
                    };
                    let target = |id: &str| {
                        let (url, external) = self.rels.get(id)?;
                        if id.is_empty() || *external || url.contains("..") || url.len() > 512 {
                            return None;
                        }
                        let path = if url.starts_with('/') {
                            url.trim_start_matches('/').to_owned()
                        } else {
                            format!("{}{}", self.directory, url.trim_start_matches("./"))
                        };
                        self.parts
                            .get(&path)
                            .map(|bytes| (url.clone(), bytes.clone()))
                    };
                    let payload = target(attr(ole, "id"));
                    let filename = payload
                        .as_ref()
                        .and_then(|(url, _)| url.rsplit('/').next())
                        .unwrap_or_default();
                    let prog = attr(ole, "ProgID");
                    let label = format!(
                        "▣  {}  {}",
                        if prog.is_empty() { "OLE" } else { prog },
                        filename
                    );
                    let preview = n
                        .descendants()
                        .filter(|v| matches!(tag(*v), "imagedata" | "blip" | "svgBlip"))
                        .find_map(|v| target(attr(v, "id")).or_else(|| target(attr(v, "embed"))));
                    if f.object == 0 {
                        self.object += 1;
                        f.object = self.object;
                    }
                    if let Some((source, data)) = preview {
                        let style = n
                            .descendants()
                            .find(|v| tag(*v) == "shape")
                            .map_or("", |v| attr(v, "style"));
                        let dim = |key: &str, twips: &str, default: f32| {
                            style
                                .split(';')
                                .filter_map(|s| s.split_once(':'))
                                .find(|(k, _)| k.trim() == key)
                                .and_then(|(_, v)| length(v.trim()))
                                .or_else(|| num(attr(n, twips)).map(|x| x / 20.))
                                .unwrap_or(default)
                                .clamp(1., LONGEST_SIDE)
                        };
                        picture = Some(Picture {
                            data: Some(data),
                            source,
                            alt: label.into(),
                            locked: true,
                            width: dim("width", "dxaOrig", 120.),
                            height: dim("height", "dyaOrig", 72.),
                            ..Default::default()
                        });
                        text.push('\u{fffc}');
                    } else {
                        self.note_undrawn(UndrawnKind::EmbeddedObject);
                        p.format.undrawn = true;
                        f.shade = Some([229, 238, 250]);
                        f.color = Some([22, 53, 88]);
                        text.push_str(&label);
                    }
                }
                "control" if self.word => {
                    self.note_undrawn(UndrawnKind::EmbeddedObject);
                    p.format.undrawn = true;
                    return Ok(());
                }
                "object" | "oleObject" | "control" => {
                    self.note_undrawn(UndrawnKind::EmbeddedObject);
                    p.format.undrawn = true;
                    return Ok(());
                }
                "object-ole" | "plugin" | "applet" | "floating-frame" if !self.word => {
                    self.note_undrawn(UndrawnKind::EmbeddedObject);
                    p.format.undrawn = true;
                    return Ok(());
                }
                "pPr" | "rPr" | "script" | "scripts" | "binary-data" | "tracked-changes"
                | "annotation-end" => return Ok(()),
                "instrText" => {
                    if let Some((instr, false, ..)) = self.fields.last_mut() {
                        let s = n.text().unwrap_or_default();
                        if instr.len() + s.len() <= 4096 {
                            instr.push_str(s);
                            if instr.trim() == crate::edit::references::TOC {
                                p.format.contents = true;
                            }
                        } else {
                            instr.clear();
                            instr.push_str("UNSUPPORTED ");
                        }
                    }
                    return Ok(());
                }
                "fldChar" => {
                    match attr(n, "fldCharType") {
                        "begin" if self.fields.len() < 16 => {
                            self.fields.push((String::new(), false, false, 0));
                        }
                        "separate" => {
                            if let Some((_, sep, _, number)) = self.fields.last_mut() {
                                self.complex_field += 1;
                                *sep = true;
                                *number = self.complex_field;
                            }
                        }
                        "end" => {
                            if let Some((instr, _, emitted, number)) = self.fields.pop() {
                                let kind = page_field_kind(&instr);
                                // What is in a result has its number, or that
                                // of a field in it, which is higher.
                                let last = p.runs.last().map(|r| r.format.complex_field);
                                if kind.is_none() && (number == 0 || last < Some(number)) {
                                    let mut rf = f.clone();
                                    rf.complex_field = number;
                                    if number == 0 {
                                        self.complex_field += 1;
                                        rf.complex_field = self.complex_field
                                    }
                                    self.empty_field(n, &instr, rf, p)?
                                }
                                if let Some(kind) = kind.filter(|_| !emitted) {
                                    let mut rf = f.clone();
                                    rf.field = Some(kind);
                                    p.runs.push(Run {
                                        text: "1".into(),
                                        format: rf,
                                        picture: None,
                                    });
                                }
                            }
                        }
                        _ => (),
                    }
                    return Ok(());
                }
                "r" => {
                    // Everything inside one `w:r` is one run, however many
                    // text children it has.
                    self.run += 1;
                    f.run = self.run;
                    self.fonts = crate::edit::fonts(base).map(Arc::clone);
                    if let Some(r) = child(n, "rPr") {
                        let style = value(r, "rStyle");
                        if !self.misnamed(style, "character") {
                            self.style(style, &mut f, true)?;
                            if self.styles.contains_key(style) && !style.is_empty() {
                                f.char_style = style.into()
                            }
                        }
                        if let Some(change) = child(r, "rPrChange") {
                            f.format_revision = Some(revision(change));
                            if let Some(old) = child(change, "rPr") {
                                let mut prior = base.clone();
                                properties(old, &mut prior, &self.theme);
                                f.original_style = Some(Arc::new(prior));
                            }
                        }
                        properties(r, &mut f, &self.theme)
                    }
                    if self.main && self.record_trace {
                        self.trace.runs.push(f.clone())
                    }
                    if self.main && f.simple_field != 0 {
                        self.simple_look = Some(f.clone())
                    }
                }
                "change-start" => {
                    let id = attr(n, "change-id");
                    if let Some(region) = self.revisions.get(id) {
                        if let Some(change) = child(*region, "insertion") {
                            self.insertions.insert(id.to_owned(), revision(change));
                        } else if let Some(change) = child(*region, "format-change") {
                            // The style around the change is what it replaced.
                            let old =
                                (attr(*region, "scope") == "text").then(|| Arc::new(base.clone()));
                            self.format_changes
                                .insert(id.to_owned(), (revision(change), old));
                        }
                    }
                    return Ok(());
                }
                "change-end" => {
                    self.insertions.remove(attr(n, "change-id"));
                    self.format_changes.remove(attr(n, "change-id"));
                    return Ok(());
                }
                "ruby" if self.word => {
                    self.charge(n.range().len())?;
                    if let (Some(rt), Some(base)) = (child(n, "rt"), child(n, "rubyBase")) {
                        let pr = child(n, "rubyPr").unwrap_or(n);
                        if let Some(props) = base.descendants().find(|x| tag(*x) == "rPr") {
                            properties(props, &mut f, &self.theme);
                        }
                        text = inline_text(base);
                        let size = f.size.unwrap_or(12.);
                        f.ruby = Some(Arc::new(crate::typography::Ruby {
                            text: inline_text(rt),
                            size: num(value(pr, "hps"))
                                .map_or(size / 2., |v| v / 2.)
                                .clamp(1., 128.),
                            raise: num(value(pr, "hpsRaise"))
                                .map_or(size, |v| v / 2.)
                                .clamp(0., 256.),
                            align: value(pr, "rubyAlign").into(),
                        }));
                    }
                    if text.is_empty() {
                        return Ok(());
                    }
                }
                "drawing" | "pict" | "AlternateContent"
                    if self.word
                        && n.descendants().any(|x| {
                            is_warp(x) || tag(x) == "textpath" && !attr(x, "string").is_empty()
                        }) =>
                {
                    self.charge(n.range().len())?;
                    if let Some(warp) = n.descendants().find(|x| is_warp(*x)) {
                        let shape = warp.ancestors().find(|x| tag(*x) == "wsp").unwrap_or(n);
                        text = inline_text(shape);
                        if let Some(props) = shape.descendants().find(|x| tag(*x) == "rPr") {
                            properties(props, &mut f, &self.theme);
                        }
                        f.art = Some(crate::typography::Warp::named(attr(warp, "prst")));
                    } else if let Some(path) = n
                        .descendants()
                        .find(|x| tag(*x) == "textpath" && !attr(*x, "string").is_empty())
                    {
                        text = attr(path, "string").into();
                        let shape = path.parent_element().unwrap_or(n);
                        let id = attr(shape, "type").rsplit('t').next().unwrap_or_default();
                        f.art = Some(crate::typography::Warp::named(id));
                        f.color =
                            color(attr(shape, "fillcolor").trim_start_matches('#')).or(f.color);
                    }
                    if text.is_empty() {
                        return Ok(());
                    }
                    f.object = 0;
                }
                "AlternateContent" => {
                    if let Some(x) = self.branch(n) {
                        self.inline(x, &f, p)?
                    } else {
                        p.format.undrawn = true
                    }
                    return Ok(());
                }
                "change" => {
                    let region = self.revisions.get(attr(n, "change-id")).copied();
                    if let Some(deleted) = region.and_then(|r| child(r, "deletion")) {
                        if region.is_some_and(is_deleted_break) {
                            p.runs.extend(self.joint());
                            let style = deleted.children().rfind(|x| tag(*x) == "p");
                            let name = style.map_or("", |x| attr(x, "style-name"));
                            let name = if name.is_empty() {
                                self.default_style
                            } else {
                                name
                            };
                            let mut next = self.default.clone();
                            self.style(name, &mut next, false)?;
                            next.style_id = name.into();
                            self.doc.deleted_breaks += 1;
                            self.joined = Some(Arc::new(review::DeletedBreak {
                                info: revision(deleted),
                                next: Arc::new(next),
                            }));
                            return Ok(());
                        }
                        self.charge(deleted.descendants().count())?;
                        text = odt_words(deleted);
                        f.revision_info = Some(revision(deleted));
                        f.change = Some(Change::Deletion);
                    }
                }
                "span" => {
                    let id = attr(n, "style-name");
                    self.style(id, &mut f, true)?;
                    if !self.word && !id.is_empty() {
                        f.char_style = id.into()
                    }
                }
                "t" | "delText" => {
                    text = n.text().unwrap_or_default().into();
                    if let ("t", Some((instr, true, emitted, _))) = (tag(n), self.fields.last_mut())
                    {
                        if !*emitted {
                            f.reference = crate::Reference::word(instr);
                            if f.reference.is_some() {
                                *emitted = true;
                            }
                        }
                        if let Some(kind) = page_field_kind(instr) {
                            f.field = Some(kind);
                            if !*emitted {
                                *emitted = true;
                            } else {
                                f.field_continuation = true;
                            }
                        } else if !instr.trim().is_empty() {
                            f.field_code = Some(
                                p.runs
                                    .last()
                                    .and_then(|r| r.format.field_code.as_ref())
                                    .filter(|s| Arc::as_ref(s) == instr.trim())
                                    .cloned()
                                    .unwrap_or_else(|| instr.trim().into()),
                            );
                        }
                    }
                }
                "tab" => text.push('\t'),
                "noBreakHyphen" => text.push('\u{2011}'),
                "softHyphen" => text.push('\u{ad}'),
                "sym" => {
                    let shown = symbol(attr(n, "font"), attr(n, "char"));
                    text.push(shown);
                    f.symbol = Some(Arc::new(Sign {
                        font: attr(n, "font").into(),
                        code: attr(n, "char").into(),
                        shown,
                    }));
                    // It is what it looks like. A font of signs would make
                    // another sign of it, and of the text typed beside it.
                    crate::edit::readable_fonts(&mut f, self.fonts.each_ref());
                }
                "s" => text = " ".repeat(attr(n, "c").parse::<usize>().unwrap_or(1).min(256)),
                "br" if attr(n, "type") == "column" => {
                    f.column_break = true;
                    text.push('\u{b}');
                }
                "br" | "line-break" | "cr" => text.push(if attr(n, "type") == "page" {
                    '\u{c}'
                } else {
                    '\n'
                }),
                "ins" | "moveTo" => {
                    f.revision_info = Some(revision(n));
                    f.change = Some(Change::Insertion);
                }
                "del" | "moveFrom" => {
                    f.revision_info = Some(revision(n));
                    f.change = Some(Change::Deletion);
                }
                "commentReference" | "footnoteReference" | "endnoteReference" => {
                    f.comment_reference = tag(n) == "commentReference";
                    if f.comment_reference {
                        mark = Some(attr(n, "id").into())
                    }
                    if tag(n) == "footnoteReference" {
                        f.note = Some(attr(n, "id").into())
                    } else if tag(n) == "endnoteReference" {
                        f.note = Some(format!("end:{}", attr(n, "id")).into())
                    }
                    let own = attr(n, "customMarkFollows");
                    if let Some(id) = f.note.clone().filter(|_| !own.is_empty() && on(own)) {
                        // The mark is the text after it, which is read as text.
                        let text = n.next_siblings().skip(1).find(|x| tag(*x) == "t");
                        let text = text.and_then(|t| t.text()).unwrap_or_default();
                        self.charge(text.len())?;
                        if text.len() > MARK_BYTES {
                            self.doc.unserializable_notes = true
                        } else if !text.is_empty() {
                            self.doc.note_citations.insert(id, (text.into(), true));
                        }
                    }
                    text = format!("[{}]", attr(n, "id"));
                    // One that is raised is small already.
                    if f.script == Script::None {
                        f.size = Some(9.)
                    }
                }
                "desc" | "title"
                    if !self.word && n.parent_element().is_some_and(|a| tag(a) == "frame") =>
                {
                    return Ok(());
                }
                "sequence" | "bookmark-ref" | "sequence-ref" | "note-ref" if !self.word => {
                    let seq = tag(n) == "sequence";
                    let name = attr(n, if seq { "name" } else { "ref-name" });
                    if crate::Reference::valid(name) {
                        f.reference = Some(if seq {
                            crate::Reference::Sequence(name.into())
                        } else if tag(n) == "note-ref" {
                            crate::Reference::Note(name.into())
                        } else {
                            crate::Reference::Target(name.into())
                        });
                    }
                }
                "date" | "time" | "file-name" | "author-name" | "title" | "user-defined"
                    if !self.word && f.field_code.is_none() && attr(n, "fixed") != "true" =>
                {
                    self.control += 1;
                    f.control = self.control;
                    f.field_code = Some(match tag(n) {
                        "file-name" => "FILENAME".into(),
                        "author-name" => "AUTHOR".into(),
                        "user-defined" => format!("DOCPROPERTY \"{}\"", attr(n, "name")).into(),
                        name => name.to_ascii_uppercase().into(),
                    });
                }
                "page-number" | "page-count" if !self.word => {
                    f.field = Some(if attr(n, "section-count") == "true" {
                        PageField::SectionPages
                    } else if tag(n) == "page-number" {
                        PageField::Page
                    } else {
                        PageField::NumPages
                    });
                    if !n.has_children() {
                        text.push('1')
                    }
                }
                "annotation" | "note" => {
                    let comment = tag(n) == "annotation";
                    let mut paragraphs = Vec::new();
                    // What was deleted before this is not in its words.
                    let joined = self.joined.take();
                    let in_text = std::mem::replace(&mut self.in_text, false);
                    self.charge(n.descendants().count())?;
                    for c in n.descendants().filter(|c| tag(*c) == "p") {
                        if c.ancestors()
                            .skip(1)
                            .take_while(|a| *a != n)
                            .any(|a| matches!(tag(a), "annotation" | "note" | "p"))
                        {
                            continue;
                        }
                        let mut note = Paragraph::default();
                        self.style(attr(c, "style-name"), &mut note.format, false)?;
                        let base = note.format.clone();
                        for x in c.children() {
                            self.inline(x, &base, &mut note)?
                        }
                        paragraphs.push(note);
                    }
                    (self.joined, self.in_text) = (joined, in_text);
                    if paragraphs.is_empty() {
                        paragraphs.push(Paragraph::default())
                    }
                    if comment {
                        let id: Arc<str> = match attr(n, "name") {
                            "" => format!("#{}", n.range().start).into(),
                            name => name.into(),
                        };
                        let said = |k| child(n, k).and_then(|x| x.text()).unwrap_or_default();
                        self.doc.comment_info.insert(
                            id.clone(),
                            review::CommentInfo {
                                author: said("creator").into(),
                                date: said("date").into(),
                                initials: said("creator-initials").into(),
                                parent: Some(attr(n, "parent-name"))
                                    .filter(|name| !name.is_empty())
                                    .map(Into::into),
                                resolved: on(attr(n, "resolved"))
                                    && !attr(n, "resolved").is_empty(),
                            },
                        );
                        let words = Arc::new(review::Commented {
                            reference: Some(id.clone()),
                            ..Default::default()
                        });
                        for mut note in paragraphs {
                            note.format.commented = Some(words.clone());
                            self.doc.comments.push(note)
                        }
                        mark = Some(id);
                        f.comment_reference = true;
                        text.push_str("[*]")
                    } else {
                        let (notes, prefix) = if attr(n, "note-class") == "endnote" {
                            (&mut self.doc.endnotes, "end:")
                        } else {
                            (&mut self.doc.footnotes, "")
                        };
                        let number = notes
                            .last()
                            .and_then(|p| p.format.note.as_deref())
                            .and_then(|id| id.trim_start_matches("end:").parse::<usize>().ok())
                            .unwrap_or(0)
                            .saturating_add(1);
                        f.note = Some(format!("{prefix}{number}").into());
                        // One with more paragraphs may have been gone on with
                        // elsewhere, and then it has a look of its own.
                        let plain = |r: &Run| {
                            let f = &r.format;
                            r.picture.is_none()
                                && f.link.is_none()
                                && f.equation.is_none()
                                && !(f.bold || f.italic || f.underline || f.strike)
                        };
                        let authored = attr(n, "id").starts_with("NososFootnote")
                            && (paragraphs.len() == 1
                                || paragraphs.iter().all(|p| p.runs.iter().all(plain)));
                        for mut note in paragraphs {
                            note.format.note = f.note.clone();
                            if authored {
                                note.format.numbered_note = true;
                                note.runs.insert(
                                    0,
                                    Run {
                                        text: String::new(),
                                        format: Format::default(),
                                        picture: None,
                                    },
                                );
                            }
                            notes.push(note);
                        }
                        // A plain number is counted again in another file.
                        let cite = child(n, "note-citation");
                        let label = cite.map_or("", |c| attr(c, "label")).trim();
                        let shown = cite.and_then(|c| c.text()).unwrap_or_default().trim();
                        let own = if label.is_empty() { shown } else { label };
                        let counted = label.is_empty() && own.chars().all(char::is_numeric);
                        self.charge(own.len())?;
                        if let Some(id) = f.note.clone().filter(|_| !authored && !counted) {
                            if own.len() > MARK_BYTES {
                                self.doc.unserializable_notes = true
                            } else {
                                let own = (own.into(), !label.is_empty());
                                self.doc.note_citations.insert(id, own);
                            }
                        }
                        text = format!("[{number}]")
                    }
                }
                // A paragraph break cannot be written inside these.
                "sdt" | "fldSimple" if self.word => {
                    if tag(n) == "fldSimple" {
                        self.control += 1;
                        f.simple_field = self.control;
                        f.reference = crate::Reference::word(attr(n, "instr"));
                    }
                    let simple_field = (tag(n) == "fldSimple")
                        .then(|| page_field_kind(attr(n, "instr")))
                        .flatten();
                    if let Some(kind) = simple_field {
                        f.field = Some(kind);
                    }
                    if tag(n) == "fldSimple"
                        && simple_field.is_none()
                        && attr(n, "instr").len() <= 4096
                    {
                        f.field_code = Some(attr(n, "instr").trim().into());
                    }
                    let lines = tag(n) == "fldSimple"
                        || child(n, "sdtPr").is_none_or(|pr| match child(pr, "text") {
                            Some(plain) => {
                                let multi = attr(plain, "multiLine");
                                !multi.is_empty() && on(multi)
                            }
                            None => !pr.children().any(|c| {
                                matches!(
                                    tag(c),
                                    "date"
                                        | "dropDownList"
                                        | "comboBox"
                                        | "picture"
                                        | "checkbox"
                                        | "docPartObj"
                                        | "docPartList"
                                        | "citation"
                                        | "bibliography"
                                        | "equation"
                                        | "group"
                                )
                            }),
                        });
                    f.control_fixed |= tag(n) == "fldSimple"
                        || child(n, "sdtPr").is_some_and(|pr| {
                            pr.children().any(|c| {
                                matches!(
                                    tag(c),
                                    "date"
                                        | "dropDownList"
                                        | "comboBox"
                                        | "checkbox"
                                        | "picture"
                                        | "dataBinding"
                                ) || (tag(c) == "lock"
                                    && matches!(
                                        attr(c, "val"),
                                        "contentLocked" | "sdtContentLocked"
                                    ))
                            })
                        });
                    f.control_locked |= self.holds(n);
                    if f.control == 0 {
                        self.control += 1;
                        f.control = self.control;
                        f.control_lines = lines;
                        f.control_in_link = n
                            .ancestors()
                            .skip(1)
                            .take_while(|a| tag(*a) != "p")
                            .any(|a| tag(a) == "hyperlink");
                    } else {
                        f.control_lines &= lines
                    }
                    if let Some(kind) = simple_field {
                        let start = p.runs.len();
                        for c in n.children() {
                            self.inline(c, &f, p)?;
                        }
                        let mut seen = false;
                        for r in &mut p.runs[start..] {
                            if r.format.field == Some(kind) {
                                if seen {
                                    r.format.field_continuation = true;
                                } else {
                                    seen = true;
                                }
                            }
                        }
                        if !seen && !self.main {
                            p.runs.push(Run {
                                text: "1".into(),
                                format: f,
                                picture: None,
                            });
                        }
                        return Ok(());
                    }
                    if let Some(code) = f.field_code.clone().filter(|_| tag(n) == "fldSimple") {
                        let start = p.runs.len();
                        self.simple_look = None;
                        for c in n.children() {
                            self.inline(c, &f, p)?
                        }
                        if p.runs.len() == start {
                            // The result is to look like the run in it.
                            let mut look = self.simple_look.take().unwrap_or(f);
                            let mut around = self.fields.iter().rev().map(|field| field.3);
                            look.complex_field = around.find(|n| *n != 0).unwrap_or(0);
                            self.empty_field(n, &code, look, p)?
                        }
                        return Ok(());
                    }
                }
                "hyperlink" | "a" => {
                    let href = if self.word {
                        let target = self.rels.get(attr(n, "id")).map(|r| &r.0);
                        link_target(target, attr(n, "anchor"))
                    } else {
                        Some(Arc::from(attr(n, "href"))).filter(|h: &Arc<str>| !h.is_empty())
                    };
                    let inside = href.as_deref().is_some_and(|h| h.starts_with('#'));
                    f.link = href.or(f.link);
                    // A link inside the document looks as the file says: most
                    // are the lines of a table of contents.
                    if f.link.is_some() && !inside {
                        f.underline = true;
                        f.color = Some([23, 95, 174]);
                    }
                }
                "rect" | "ellipse"
                    if self.word || matches!(attr(n, "anchor-type"), "" | "as-char") => {}
                "drawing" | "image" | "pict" | "rect" | "ellipse" | "contentPart" | "ink"
                | "text-box" => {
                    let rtl = p.format.bidi.unwrap_or_default();
                    let mut artwork = None;
                    if self.word {
                        let source = if tag(n) == "contentPart" {
                            n.ancestors()
                                .find(|a| tag(*a) == "AlternateContent")
                                .unwrap_or(n)
                        } else {
                            n
                        };
                        for link in source
                            .descendants()
                            .filter(|v| matches!(tag(*v), "chart" | "relIds" | "contentPart"))
                        {
                            let id = attr(link, if tag(link) == "relIds" { "dm" } else { "id" });
                            if let Some((url, false)) = self.rels.get(id) {
                                let path = package::part_path(&self.directory, url);
                                self.charge(self.parts.get(&path).map_or(0, |b| b.len()))?;
                            }
                        }
                        artwork = crate::artwork::read_art(
                            source,
                            &self.rels,
                            &self.parts,
                            &self.directory,
                            rtl,
                        );
                        if artwork.is_none()
                            && tag(n) == "drawing"
                            && n.descendants()
                                .any(|v| matches!(tag(v), "contentPart" | "relIds"))
                        {
                            if let Some(fallback) = n
                                .ancestors()
                                .find(|a| tag(*a) == "Choice")
                                .and_then(|c| child(c.parent_element()?, "Fallback"))
                            {
                                self.inline(fallback, &f, p)?;
                                return Ok(());
                            }
                        }
                        if artwork.is_none() && tag(n) == "contentPart" {
                            if let Some(fallback) = child(source, "Fallback") {
                                self.inline(fallback, &f, p)?
                            }
                            return Ok(());
                        }
                    } else if tag(n) == "text-box" {
                        let frame = n.parent_element().unwrap_or(n);
                        let props = self
                            .styles
                            .get(attr(frame, "style-name"))
                            .and_then(|v| child(*v, "graphic-properties"));
                        let prop = |k: &str| props.map_or("", |v| attr(v, k));
                        // Only the words of the box are read.
                        if n.descendants().any(|v| {
                            matches!(
                                tag(v),
                                "object" | "object-ole" | "plugin" | "applet" | "floating-frame"
                            )
                        }) {
                            self.note_undrawn(UndrawnKind::EmbeddedObject);
                            p.format.undrawn = true;
                        }
                        let mut text = String::new();
                        for (i, para) in n.children().filter(|v| tag(*v) == "p").enumerate() {
                            if i > 0 {
                                text.push('\n');
                            }
                            for node in para.descendants() {
                                if node.is_text() {
                                    text.push_str(node.text().unwrap_or_default());
                                } else {
                                    match tag(node) {
                                        "tab" => text.push('\t'),
                                        "line-break" => text.push('\n'),
                                        "s" => {
                                            let count = attr(node, "c")
                                                .parse::<usize>()
                                                .unwrap_or(1)
                                                .min(256);
                                            self.charge(count)?;
                                            text.extend(std::iter::repeat_n(' ', count));
                                        }
                                        _ => (),
                                    }
                                }
                            }
                        }
                        let mut shape = crate::artwork::Shape::new(
                            "textBox",
                            &text,
                            prop("writing-mode") == "rl-tb",
                        );
                        shape.style.fill = color(prop("fill-color").trim_start_matches('#'));
                        shape.style.stroke = color(prop("stroke-color").trim_start_matches('#'))
                            .map(|color| StrokeStyle {
                                color,
                                width: length(prop("stroke-width")).unwrap_or(1.),
                                dash: vec![],
                            });
                        artwork = Some((crate::artwork::Artwork::Shape(shape), false));
                    }
                    let n = if tag(n) == "contentPart" {
                        n.ancestors()
                            .find(|a| tag(*a) == "AlternateContent")
                            .and_then(|a| a.descendants().find(|v| tag(*v) == "drawing"))
                            .unwrap_or(n)
                    } else {
                        n
                    };
                    let odt_shape = matches!(tag(n), "rect" | "ellipse");
                    if odt_shape && f.object == 0 {
                        self.object += 1;
                        f.object = self.object
                    }
                    // The subtree is searched for text boxes, the picture,
                    // its extent and its anchor.
                    self.charge(4 * n.descendants().count())?;
                    let has_raster = n
                        .descendants()
                        .any(|x| matches!(tag(x), "blip" | "imagedata"));
                    if tag(n) == "pict" && !has_raster && artwork.is_none() {
                        let mut types = std::mem::take(&mut self.shapetypes);
                        let parsed = crate::vml::parse_pict(n, &mut types, &mut |para_node| {
                            let saved_main = self.main;
                            let saved_fields = std::mem::take(&mut self.fields);
                            self.main = false;
                            let res = self.paragraph(para_node);
                            self.main = saved_main;
                            self.fields = saved_fields;
                            res
                        });
                        self.shapetypes = types;
                        if let Some((mut graphics, undrawn_count)) = parsed? {
                            // A pict and any alternate branches are indivisible on save.
                            // A drawable fallback does not represent the other branch.
                            let source_id = self.graphic_source(n);
                            if undrawn_count > 0 || (source_id != 0 && source_id != n.range().start)
                            {
                                for graphic in &mut graphics {
                                    graphic.preserve_on_text_edit = true;
                                }
                            }
                            p.format.undrawn |= undrawn_count > 0;
                            for _ in 0..undrawn_count {
                                self.note_undrawn(UndrawnKind::Shape);
                            }
                            let text_offset: usize = p.runs.iter().map(|r| r.text.len()).sum();
                            push_graphics(&mut p.format, graphics, text_offset, source_id);
                            return Ok(());
                        }
                    }
                    let mut boxes = false;
                    for boxed in n.descendants().filter(|a| {
                        artwork.is_none()
                            && tag(*a) == "txbxContent"
                            && !a
                                .ancestors()
                                .skip(1)
                                .take_while(|v| *v != n)
                                .any(|v| tag(v) == "txbxContent")
                    }) {
                        boxes = true;
                        self.inline(boxed, &f, p)?;
                    }
                    if boxes {
                        return Ok(());
                    }
                    let (target, external, w, h) = if artwork.is_some() && self.word {
                        let size = n.descendants().find(|x| tag(*x) == "extent");
                        let dim = |key| size.and_then(|s| num(attr(s, key))).map(|x| x / 12700.);
                        (Arc::<str>::from(""), false, dim("cx"), dim("cy"))
                    } else if self.word {
                        let Some(b) = n
                            .descendants()
                            .find(|x| matches!(tag(*x), "blip" | "imagedata"))
                        else {
                            let kind = classify_undrawn(n);
                            self.note_undrawn(kind);
                            p.format.undrawn = true;
                            if let Some(ph) = undrawn_placeholder(n, kind) {
                                let text_offset: usize = p.runs.iter().map(|r| r.text.len()).sum();
                                let source_id = self.graphic_source(n);
                                if source_id != 0 {
                                    let whole = |a: &Node<'_>| a.range().start == source_id;
                                    if let Some(owner) = n.ancestors().find(whole) {
                                        self.object_at(owner)
                                    }
                                }
                                push_graphics(&mut p.format, vec![ph], text_offset, source_id);
                            }
                            return Ok(());
                        };
                        let id = ["embed", "link", "id"]
                            .iter()
                            .map(|k| attr(b, k))
                            .find(|s| !s.is_empty())
                            .unwrap_or("");
                        // Prefer the embedded Office SVG. Keep the original drawing and
                        // both relationships in the package, including its compatibility PNG.
                        let vector = b
                            .descendants()
                            .find(|x| tag(*x) == "svgBlip")
                            .and_then(|x| self.rels.get(attr(x, "embed")))
                            .filter(|(url, external)| {
                                if *external || url.len() > 512 || url.contains("..") {
                                    return false;
                                }
                                let path = if url.starts_with('/') {
                                    url.trim_start_matches('/').to_owned()
                                } else {
                                    format!("{}{url}", self.directory)
                                };
                                self.parts.get(&path).is_some_and(|bytes| !bytes.is_empty())
                            });
                        let (url, ext) = vector
                            .or_else(|| self.rels.get(id))
                            .cloned()
                            .unwrap_or_default();
                        let size = n.descendants().find(|x| tag(*x) == "extent");
                        let dim = |k| size.and_then(|s| num(attr(s, k))).map(|x| x / 12700.);
                        (url, ext, dim("cx"), dim("cy"))
                    } else {
                        let url = attr(n, "href");
                        let ext = outside(url);
                        let parent = if odt_shape {
                            n
                        } else {
                            n.parent_element().unwrap_or(n)
                        };
                        (
                            Arc::<str>::from(url),
                            ext,
                            length(attr(parent, "width")),
                            length(attr(parent, "height")),
                        )
                    };
                    let path = if external || target.len() > 512 {
                        if external {
                            self.note_undrawn(UndrawnKind::LinkedPicture);
                        }
                        String::new()
                    } else if self.word && !target.starts_with('/') {
                        format!("{}{target}", self.directory)
                    } else {
                        target
                            .trim_start_matches('/')
                            .trim_start_matches("./")
                            .to_string()
                    };
                    let data = if artwork.is_some() || external || path.contains("..") {
                        None
                    } else {
                        self.parts.get(&path).cloned()
                    };
                    let (w, h) = (
                        w.unwrap_or(72.).clamp(1., 100_000.),
                        h.unwrap_or(48.).clamp(1., 100_000.),
                    );
                    let factor = (crate::LONGEST_SIDE / w.max(h)).min(1.);
                    let locked = if let Some((_, locked)) = &artwork {
                        *locked || self.word && !self.main
                    } else {
                        !(self.word
                            && self.main
                            && factor == 1.
                            && data.is_some()
                            && crate::drawing::plain(n))
                    };
                    // Text wraps beside a picture in the body, not in a cell.
                    let side = Some(n)
                        .filter(|n| !locked && !n.ancestors().any(|a| tag(a) == "tc"))
                        .and_then(crate::drawing::side);
                    let alt = if !self.word {
                        (if odt_shape {
                            Some(n)
                        } else {
                            n.parent_element()
                        })
                        .and_then(|a| child(a, "desc").or_else(|| child(a, "title")))
                        .and_then(|n| n.text())
                        .unwrap_or("")
                    } else {
                        n.descendants()
                            .find(|x| tag(*x) == "docPr")
                            .map_or("", |x| {
                                let desc = attr(x, "descr");
                                if desc.trim().is_empty() {
                                    attr(x, "title")
                                } else {
                                    desc
                                }
                            })
                    };
                    let anchor = n.descendants().find(|x| tag(*x) == "anchor").map(|a| {
                        ["positionH", "positionV"].map(|dir| {
                            child(a, dir)
                                .and_then(|v| child(v, "posOffset"))
                                .and_then(|v| v.text())
                                .and_then(num)
                                .unwrap_or(0.)
                                / 12700.
                        })
                    });
                    let (floating, anchor) = if let Some(a) = child(n, "anchor") {
                        let mut pos = anchor.unwrap_or_default();
                        let mut fl = crate::Float {
                            z: attr(a, "relativeHeight").parse().unwrap_or_default(),
                            behind: matches!(attr(a, "behindDoc"), "true" | "1" | "on"),
                            ..Default::default()
                        };
                        let reference =
                            |dir: &str| match child(a, dir).map(|v| attr(v, "relativeFrom")) {
                                Some("margin") => AnchorRef::Margin,
                                Some("line") => AnchorRef::Line,
                                Some("column" | "paragraph" | "character") => AnchorRef::Paragraph,
                                _ => AnchorRef::Page,
                            };
                        fl.horizontal = reference("positionH");
                        fl.vertical = reference("positionV");
                        fl.align = ["positionH", "positionV"].map(|dir| {
                            child(a, dir)
                                .and_then(|v| child(v, "align"))
                                .and_then(|v| v.text())
                                .map(|s| s.trim().into())
                        });
                        if matches!(attr(a, "simplePos"), "true" | "1" | "on") {
                            if let Some(simple) = child(a, "simplePos") {
                                pos = ["x", "y"]
                                    .map(|k| num(attr(simple, k)).unwrap_or_default() / 12700.);
                                fl.horizontal = AnchorRef::Page;
                                fl.vertical = AnchorRef::Page;
                                fl.align = Default::default();
                            }
                        }
                        let wrap = a.children().find(|x| tag(*x).starts_with("wrap"));
                        if let Some(v) = wrap {
                            fl.wrap = match tag(v) {
                                "wrapSquare" => WrapMode::Square,
                                "wrapTopAndBottom" => WrapMode::TopAndBottom,
                                "wrapTight" => WrapMode::Tight,
                                "wrapThrough" => WrapMode::Through,
                                _ => WrapMode::None,
                            };
                            fl.text = match attr(v, "wrapText") {
                                "left" => crate::WrapSide::Left,
                                "right" => crate::WrapSide::Right,
                                "largest" => crate::WrapSide::Largest,
                                _ => crate::WrapSide::Both,
                            };
                            if let Some(poly) = child(v, "wrapPolygon") {
                                fl.polygon = poly
                                    .children()
                                    .filter(|n| matches!(tag(*n), "start" | "lineTo"))
                                    .take(4096)
                                    .map(|n| {
                                        ["x", "y"]
                                            .map(|k| num(attr(n, k)).unwrap_or_default() / 21600.)
                                    })
                                    .collect();
                            }
                        }
                        fl.distance = ["distT", "distR", "distB", "distL"].map(|k| {
                            wrap.and_then(|x| num(attr(x, k)))
                                .or_else(|| num(attr(a, k)))
                                .unwrap_or_default()
                                .clamp(0., 12700000.)
                                / 12700.
                        });
                        if fl.polygon.is_empty() {
                            if let Some(shape) = &fl.shape {
                                fl.polygon = shape.outline().into()
                            }
                        }
                        (Some(Arc::new(fl)), Some(pos))
                    } else if let Some(frame) = odt_shape.then_some(n).or_else(|| {
                        n.parent_element().filter(|v| {
                            !self.word
                                && tag(*v) == "frame"
                                && !matches!(attr(*v, "anchor-type"), "" | "as-char")
                        })
                    }) {
                        let props = self
                            .styles
                            .get(attr(frame, "style-name"))
                            .and_then(|v| child(*v, "graphic-properties"));
                        let prop = |key: &str| props.map_or("", |v| attr(v, key));
                        let reference = |key: &str| match prop(key) {
                            "page" => AnchorRef::Page,
                            "page-content" => AnchorRef::Margin,
                            _ if attr(frame, "anchor-type") == "page" => AnchorRef::Page,
                            _ => AnchorRef::Paragraph,
                        };
                        let mut fl = crate::Float {
                            odt_anchor: Some(attr(frame, "anchor-type").into()),
                            shape: odt_shape.then(|| Preset {
                                geometry: tag(n).into(),
                                fill: (prop("fill") != "none")
                                    .then(|| color(prop("fill-color")).unwrap_or([68, 114, 196])),
                                stroke: (prop("stroke") == "solid").then(|| StrokeStyle {
                                    color: color(prop("stroke-color")).unwrap_or([0; 3]),
                                    width: length(prop("stroke-width")).unwrap_or(1.),
                                    dash: vec![],
                                }),
                            }),
                            horizontal: reference("horizontal-rel"),
                            vertical: reference("vertical-rel"),
                            align: ["horizontal-pos", "vertical-pos"].map(|k| match prop(k) {
                                s @ ("left" | "right" | "center" | "top" | "bottom" | "start"
                                | "end") => Some(s.into()),
                                _ => None,
                            }),
                            z: attr(frame, "z-index").parse().unwrap_or_default(),
                            behind: prop("run-through") == "background",
                            wrap: match prop("wrap") {
                                "run-through" => WrapMode::None,
                                "none" => WrapMode::TopAndBottom,
                                _ if prop("wrap-contour") == "true" => {
                                    if prop("wrap-contour-mode") == "full" {
                                        WrapMode::Through
                                    } else {
                                        WrapMode::Tight
                                    }
                                }
                                _ => WrapMode::Square,
                            },
                            text: match prop("wrap") {
                                "left" => crate::WrapSide::Left,
                                "right" => crate::WrapSide::Right,
                                "dynamic" => crate::WrapSide::Largest,
                                _ => crate::WrapSide::Both,
                            },
                            distance: [
                                "margin-top",
                                "margin-right",
                                "margin-bottom",
                                "margin-left",
                            ]
                            .map(|k| {
                                length(prop(k))
                                    .or_else(|| length(prop("margin")))
                                    .unwrap_or_default()
                            }),
                            ..Default::default()
                        };
                        if let Some(shape) = &fl.shape {
                            fl.polygon = shape.outline().into()
                        }
                        if let Some(poly) = child(frame, "contour-polygon") {
                            let view: Vec<_> = attr(poly, "viewBox")
                                .split_whitespace()
                                .filter_map(num)
                                .take(4)
                                .collect();
                            if let [x, y, w, h] = view.as_slice() {
                                if *w > 0. && *h > 0. {
                                    fl.polygon = poly
                                        .attributes()
                                        .find(|a| a.name() == "points")
                                        .map_or("", |a| a.value())
                                        .split_whitespace()
                                        .take(4096)
                                        .filter_map(|p| {
                                            let (a, b) = p.split_once(',')?;
                                            Some([(num(a)? - x) / w, (num(b)? - y) / h])
                                        })
                                        .collect()
                                }
                            }
                        }
                        (
                            Some(Arc::new(fl)),
                            Some(["x", "y"].map(|k| length(attr(frame, k)).unwrap_or_default())),
                        )
                    } else {
                        (None, anchor)
                    };
                    let floating = floating.filter(|_| {
                        (self.main || !self.word)
                            && !n.ancestors().any(|v| {
                                matches!(tag(v), "tc" | "table-cell" | "header" | "footer")
                            })
                    });
                    let locked =
                        locked && (self.word || floating.is_none() || !odt_shape && data.is_none());
                    // The picture that the file shows for an object goes where
                    // the object does, and is not one of the user to change.
                    let shows = |v: &Node<'_>| tag(*v) == "frame" && child(*v, "object").is_some();
                    let own = n
                        .parent_element()
                        .filter(|v| !self.word && self.in_text && shows(v));
                    preview = own.map_or(0, |v| v.range().start);
                    let locked = locked || preview != 0;
                    picture = Some(Picture {
                        effects: if artwork.is_none() {
                            crate::artwork::Effects::parse(n)
                        } else {
                            Default::default()
                        },
                        art: artwork.map(|(art, _)| Arc::new(art)),
                        compressed: false,
                        floating,
                        anchor,
                        side: side.map(|(side, _)| side),
                        alt: alt.into(),
                        locked,
                        cropped: crate::drawing::cropped(n),
                        source: target,
                        data,
                        width: w * factor,
                        height: h * factor,
                    });
                    text.push('\u{fffc}')
                }
                _ => (),
            }
        }
        if !text.is_empty() {
            self.charge(text.len())?;
            let mut around = self.fields.iter().rev().map(|field| field.3);
            f.complex_field = around.find(|number| *number != 0).unwrap_or(0);
            if let Some(code) = &f.field_code {
                if let Some(target) = field_link(code) {
                    f.link = Some(target);
                }
            }
            if !self.word && f.field_code.is_none() {
                f.field_code = f.reference.as_ref().map(|r| r.instruction().into());
            }
            // Unwrapped Word REF results are ordinary editable text. Preserve
            // their run identity so replacing a result keeps its field marks.
            let editable_ref = self.word
                && f.complex_field != 0
                && f.link.is_none()
                && matches!(f.reference, Some(crate::Reference::Target(_)));
            if !editable_ref {
                if let Some(crate::Reference::Target(name) | crate::Reference::Note(name)) =
                    &f.reference
                {
                    f.link = Some(format!("#{name}").into());
                }
            }
            if ((self.main && self.word && f.field.is_some())
                || (f.reference.is_some() && !editable_ref))
                && f.object == 0
            {
                self.object += 1;
                f.object = self.object
            }
            if let Some((info, old)) = self.format_changes.values().next() {
                f.format_revision = Some(info.clone());
                if old.is_some() {
                    f.original_style.clone_from(old);
                }
            }
            f.commented = self.commented(n.range().start, mark, preview)?;
            if f.change.is_none() {
                if let Some(info) = self.insertions.values().next() {
                    f.revision_info = Some(info.clone());
                    f.change = Some(Change::Insertion);
                }
            }
            if self.main && self.record_trace {
                self.trace.leaves.push(TextLeaf {
                    at: n.range().start,
                    text: text.clone(),
                    format: f.clone(),
                })
            }
            p.runs.push(Run {
                text,
                format: f,
                picture,
            })
        } else if n.is_element() && !matches!(tag(n), "t" | "delText") {
            for c in n.children() {
                self.inline(c, &f, p)?
            }
        }
        Ok(())
    }
    // Give each ODF list its own Word numbering instance. A start value
    // on an item restarts the sequence even when the style is unchanged.
    fn odt_list(&mut self, n: Node<'_>, list: Node<'_>, f: &mut Format) -> Result<()> {
        let key = list.range().start;
        let start = n
            .parent_element()
            .and_then(|item| attr(item, "start-value").parse::<usize>().ok());
        if let Some(id) = self.odt_instances.get(&key).filter(|_| start.is_none()) {
            f.list = id.clone();
            return Ok(());
        }
        let name = n
            .ancestors()
            .filter(|a| tag(*a) == "list")
            .map(|a| attr(a, "style-name"))
            .find(|s| !s.is_empty())
            .unwrap_or_default();
        let mut style = ListStyle::default();
        self.charge(2048)?;
        for level in &mut style.levels {
            level.start = 1;
            level.format = "bullet".into();
            level.text = "•".into();
        }
        if let Some(&source) = self.odt_lists.get(name) {
            for level in source.children().filter(|c| c.is_element()) {
                self.charge(1 + level.attributes().len())?;
                let Some(i) = attr(level, "level")
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=9).contains(n))
                else {
                    continue;
                };
                let slot = &mut style.levels[i - 1];
                match tag(level) {
                    "list-level-style-number" => {
                        slot.start = attr(level, "start-value")
                            .parse::<usize>()
                            .unwrap_or(1)
                            .min(1_000_000);
                        slot.format = match attr(level, "num-format") {
                            "a" => "lowerLetter",
                            "A" => "upperLetter",
                            "i" => "lowerRoman",
                            "I" => "upperRoman",
                            "١" => "hindiNumbers",
                            _ => "decimal",
                        }
                        .into();
                        slot.text = format!(
                            "{}%{i}{}",
                            attr(level, "num-prefix"),
                            attr(level, "num-suffix")
                        )
                        .into();
                    }
                    "list-level-style-bullet" => slot.text = attr(level, "bullet-char").into(),
                    _ => (),
                }
            }
        }
        if let Some(start) = start {
            style.levels[f.level].start = start.min(1_000_000)
        }
        f.list = format!("odt{}", n.range().start).into();
        self.odt_instances.insert(key, f.list.clone());
        self.doc.lists.insert(f.list.clone(), style);
        Ok(())
    }
    fn marker(&mut self, f: &Format) -> Result<String> {
        let i = f.level.min(8);
        if !self.doc.lists.contains_key(&*f.list) {
            let style = self.list_style(&f.list)?;
            self.doc.lists.insert(f.list.clone(), style);
        }
        let style = &self.doc.lists[&*f.list];
        let counts = self
            .counters
            .entry(style.count_key(&f.list).to_string())
            .or_default();
        let (label, _absurd) = style.next_label(counts, i);
        // One absurd label costs its own marker, not the document.
        self.charge(label.len())?;
        Ok(label)
    }
    /// The lists that styles number their paragraphs in. A paragraph can get
    /// such a style, also when none of the file has it.
    fn style_lists(&mut self) -> crate::write::Lists {
        // Both are only an aid: a file that asks for more opens without them.
        const WORK: usize = 5_000_000;
        const BYTES: usize = 8 << 20;
        let own = |s: &Node<'a>| child(child(*s, "pPr")?, "numPr");
        let ids = self.styles.values().filter_map(own);
        let mut ids: Vec<&'a str> = ids.map(|n| value(n, "numId")).collect();
        ids.sort_unstable();
        ids.dedup();
        let work = std::mem::replace(&mut self.work, MOST_WORK - WORK);
        let (mut lists, mut bytes) = (crate::write::Lists::new(), 0);
        for id in ids {
            let Some(num) = self.numbering.get(id) else {
                continue;
            };
            let base = self.abstracts.get(value(*num, "abstractNumId"));
            bytes += num.range().len() + base.map_or(0, |n| n.range().len());
            if bytes > BYTES {
                break;
            }
            let Ok(style) = self.list_style(id) else {
                break;
            };
            lists.insert(id.into(), style);
        }
        self.work = work;
        lists
    }
    /// The levels of a DOCX list, read once and kept: editors label markers again
    /// from them, and the writer saves them.
    fn list_style(&mut self, list: &str) -> Result<ListStyle> {
        let num = self.numbering.get(list).copied();
        let mut abstract_id = num.map_or("", |a| value(a, "abstractNumId"));
        let mut abstract_num = self.abstracts.get(abstract_id).copied();
        // A list style keeps its levels in the abstract list that links to it.
        let link = abstract_num.map_or("", |a| value(a, "numStyleLink"));
        if !link.is_empty() {
            let linked = self
                .abstracts
                .iter()
                .find(|(_, a)| value(**a, "styleLink") == link)
                .map(|(id, a)| (*id, *a))
                .or_else(|| {
                    // Or the style names a numbering instance of its own.
                    let style = self.styles.get(link)?;
                    let num_id = child(*style, "pPr")
                        .and_then(|p| child(p, "numPr"))
                        .map_or("", |n| value(n, "numId"));
                    let id = value(*self.numbering.get(num_id)?, "abstractNumId");
                    Some((id, *self.abstracts.get(id)?))
                });
            if let Some((id, linked)) = linked {
                if value(linked, "numStyleLink").is_empty() {
                    abstract_id = id;
                    abstract_num = Some(linked);
                }
            }
        }
        for node in [num, abstract_num].into_iter().flatten() {
            for d in node.descendants() {
                self.charge(1 + d.attributes().len())?
            }
        }
        let overrides = num.is_some_and(|a| a.children().any(|c| tag(c) == "lvlOverride"));
        let counter = if overrides || abstract_num.is_none() {
            format!("n{list}")
        } else {
            format!("a{abstract_id}")
        };
        let mut style = ListStyle {
            counter: counter.into(),
            head: abstract_num
                .map(crate::numbering::head_xml)
                .unwrap_or_default()
                .into(),
            ..ListStyle::default()
        };
        for (j, slot) in style.levels.iter_mut().enumerate() {
            let matches = |v: Node<'a>| attr(v, "ilvl").parse::<usize>().unwrap_or(0) == j;
            let over = num.and_then(|a| {
                a.children()
                    .find(|c| tag(*c) == "lvlOverride" && matches(*c))
            });
            let def =
                abstract_num.and_then(|a| a.children().find(|c| tag(*c) == "lvl" && matches(*c)));
            let custom = over.and_then(|a| child(a, "lvl"));
            let field = |k: &str| {
                custom
                    .and_then(|a| child(a, k))
                    .or_else(|| def.and_then(|a| child(a, k)))
            };
            let val = |k: &str| field(k).map_or("", |a| attr(a, "val"));
            let start = over
                .and_then(|a| value(a, "startOverride").parse::<usize>().ok())
                .or_else(|| val("start").parse().ok())
                .unwrap_or(1)
                .min(1_000_000);
            // Each property falls back to the abstract list's level on its
            // own, the label font inside the run properties too.
            let font_of = |lvl: Option<Node<'a>>| {
                let fonts = child(child(lvl?, "rPr")?, "rFonts")?;
                SCRIPTS
                    .into_iter()
                    .find_map(|(key, theme_key)| self.theme.font_of(fonts, key, theme_key))
                    .map(|(font, _)| font)
            };
            let font = font_of(custom).or_else(|| font_of(def)).unwrap_or_default();
            let mut lvl_indent = [None; 3];
            for src in [def, custom].into_iter().flatten() {
                if let Some(ind) = child(src, "pPr").and_then(|p| child(p, "ind")) {
                    for (k, i, sign) in [
                        ("left", 0, 1.),
                        ("start", 0, 1.),
                        ("right", 1, 1.),
                        ("end", 1, 1.),
                        ("firstLine", 2, 1.),
                        ("hanging", 2, -1.),
                    ] {
                        if let Some(x) = self::num(attr(ind, k)) {
                            lvl_indent[i] = Some(sign * (x / 20.).clamp(-2000., 2000.));
                        }
                    }
                }
            }
            let mut lvl_color = None;
            let mut text_scale = None;
            // For Latin letters, and for Arabic ones.
            let mut sizes = [None; 2];
            let mut bolds = [None; 2];
            let mut italics = [None; 2];
            for src in [def, custom].into_iter().flatten() {
                if let Some(rpr) = child(src, "rPr") {
                    if let Ok(scale) = value(rpr, "w").trim_end_matches('%').parse::<u16>() {
                        text_scale = Some(scale.clamp(1, 600));
                    }
                    if let Some(c) = child(rpr, "color") {
                        let color = self.theme.ink(c);
                        if color.is_some() || attr(c, "val") == "auto" {
                            lvl_color = Some(color)
                        }
                    }
                    for (size, tag) in sizes.iter_mut().zip(["sz", "szCs"]) {
                        let own = child(rpr, tag).and_then(|s| self::num(attr(s, "val")));
                        if let Some(own) = own {
                            *size = Some((own / 2.).clamp(crate::SIZES[0], crate::SIZES[1]))
                        }
                    }
                    for (toggles, tags) in
                        [(&mut bolds, ["b", "bCs"]), (&mut italics, ["i", "iCs"])]
                    {
                        for (toggle, tag) in toggles.iter_mut().zip(tags) {
                            if let Some(own) = child(rpr, tag) {
                                *toggle = Some(on(attr(own, "val")))
                            }
                        }
                    }
                }
            }
            let levels: Vec<_> = [custom, def].into_iter().flatten().collect();
            let (before_text, after_text) = crate::numbering::level_xml(&levels);
            *slot = ListLevel {
                text_scale,
                alignment: match val("lvlJc") {
                    "center" => MarkerAlignment::Center,
                    "right" | "end" => MarkerAlignment::End,
                    _ => MarkerAlignment::Start,
                },
                start,
                format: val("numFmt").into(),
                text: val("lvlText").into(),
                restart: field("lvlRestart").and_then(|r| attr(r, "val").parse().ok()),
                legal: field("isLgl").is_some_and(|v| on(attr(v, "val"))),
                font,
                before_text: before_text.into(),
                after_text: after_text.into(),
                indent: lvl_indent,
                color: lvl_color,
                size: sizes[0],
                bold: bolds[0],
                italic: italics[0],
                cs_size: sizes[1],
                cs_bold: bolds[1],
                cs_italic: italics[1],
            };
        }
        Ok(style)
    }
    fn section(&mut self, n: Node<'_>) -> Section {
        let old = std::mem::take(&mut self.doc.section);
        self.doc.section.even = old.even;
        self.doc.section.notes = crate::scholar::read_notes(n, old.notes.clone());
        self.metadata_section(n);
        let mut section = std::mem::replace(&mut self.doc.section, old);
        if let Some(m) = child(n, "pgMar") {
            let side = if child(n, "rtlGutter").is_some_and(|v| on(attr(v, "val"))) {
                1
            } else {
                3
            };
            section.margins[side] += num(attr(m, "gutter")).unwrap_or(0.).max(0.) / 20.;
        }
        section.line_numbers = child(n, "lnNumType").map(|ln| LineNumbers {
            count_by: attr(ln, "countBy").parse().unwrap_or(1),
            distance: attr(ln, "distance").parse().ok(),
            start: attr(ln, "start").parse().unwrap_or(0),
            restart: match attr(ln, "restart") {
                "continuous" => LineRestart::Continuous,
                "newSection" => LineRestart::NewSection,
                _ => LineRestart::NewPage,
            },
        });
        section.direction = match value(n, "textDirection") {
            "tbRl" | "tbRlV" => crate::table::Turn::Down,
            "btLr" => crate::table::Turn::Up,
            _ => crate::table::Turn::Horizontal,
        };
        section.first = child(n, "titlePg").is_some_and(|v| on(attr(v, "val")));
        let kind = child(n, "type").map(|v| attr(v, "val"));
        section.continuous = kind == Some("continuous");
        section.parity = match kind {
            Some("oddPage") => Some(true),
            Some("evenPage") => Some(false),
            _ => None,
        };
        if let Some(v) = child(n, "pgNumType") {
            section.page_start = attr(v, "start").parse().ok();
            section.page_format = Section::FORMATS.into_iter().find(|s| *s == attr(v, "fmt"));
        }
        if let Some(v) = child(n, "vAlign") {
            section.vertical = Section::ALIGNMENTS
                .into_iter()
                .find(|s| *s == attr(v, "val"))
                .unwrap_or("top");
        }
        for c in n
            .children()
            .filter(|x| matches!(tag(*x), "headerReference" | "footerReference"))
        {
            let target = if tag(c) == "headerReference" {
                &mut section.headers
            } else {
                &mut section.footers
            };
            let index = match attr(c, "type") {
                "first" => 1,
                "even" => 2,
                _ => 0,
            };
            if let Some((path, false)) = self.rels.get(attr(c, "id")).filter(|r| r.0.len() <= 512) {
                target[index] = Some(if path.starts_with('/') {
                    path.trim_start_matches('/').into()
                } else {
                    format!("{}{path}", self.directory)
                });
            }
        }
        self.inherit(&mut section);
        section
    }
    /// A section that names no header has that of the one before it.
    fn inherit(&self, section: &mut Section) {
        if let Some((_, prior)) = self.doc.sections.last() {
            for i in 0..3 {
                if section.headers[i].is_none() {
                    section.headers[i].clone_from(&prior.headers[i])
                }
                if section.footers[i].is_none() {
                    section.footers[i].clone_from(&prior.footers[i])
                }
            }
        }
    }
    fn metadata_section(&mut self, n: Node<'_>) {
        if let Some(cols) = child(n, "cols") {
            read_columns(&mut self.doc.section, cols, true);
        }
        self.doc.section.rtl = child(n, "bidi").map(|v| on(attr(v, "val")));
        for c in n.children().filter(|x| matches!(tag(*x), "pgSz" | "pgMar")) {
            let s = &mut self.doc.section;
            if tag(c) == "pgSz" {
                if let Some(x) = num(attr(c, "w")) {
                    s.width = x / 20.
                }
                if let Some(x) = num(attr(c, "h")) {
                    s.height = x / 20.
                }
            } else {
                for (i, k) in ["top", "right", "bottom", "left"].iter().enumerate() {
                    if let Some(x) = num(attr(c, k)) {
                        s.margins[i] = x.abs() / 20.
                    }
                }
                if let Some(x) = num(attr(c, "header")) {
                    s.header_distance = x.abs() / 20.;
                }
                if let Some(x) = num(attr(c, "footer")) {
                    s.footer_distance = x.abs() / 20.;
                }
            }
        }
    }
    /// A place in the body that a link can lead to.
    fn bookmark(&mut self, n: Node<'_>) {
        let name = attr(n, "name");
        if !name.is_empty() {
            self.doc.bookmarks.push((name.into(), self.paragraph_count))
        }
    }
    /// The look of the character style that the paragraph mark names.
    fn mark_style(&mut self, pr: Node<'_>, f: &mut Format) -> Result<()> {
        let id = child(pr, "rPr").map_or("", |mark| value(mark, "rStyle"));
        if !self.word || !self.styles.contains_key(id) || self.misnamed(id, "character") {
            return Ok(());
        }
        let mut styled = f.clone();
        self.style(id, &mut styled, true)?;
        if let Some(style) = MarkLook::between(f, &styled).kept() {
            let look = f.mark.get_or_insert_default();
            Arc::make_mut(look).style = Some(style)
        }
        Ok(())
    }
    fn paragraph(&mut self, n: Node<'_>) -> Result<Paragraph> {
        self.charge(64)?;
        let mut f = self.default.clone();
        let table = n
            .ancestors()
            .find(|v| tag(*v) == "tbl")
            .and_then(|v| child(v, "tblPr"))
            .map_or("", |v| value(v, "tblStyle"));
        if !table.is_empty() {
            self.style(table, &mut f, false)?;
            // What the style says of this cell. Its work is charged already,
            // with the whole style above.
            let start = n
                .ancestors()
                .find(|v| tag(*v) == "tbl")
                .map(|v| v.range().start);
            let cell = self.cell.as_ref().filter(|c| Some(c.table) == start);
            let extra = child(n, "pPr").map_or(0, conditional);
            let mut parts = vec![];
            if let Some(c) = cell {
                if extra == 0 {
                    parts.clone_from(&c.parts)
                } else {
                    for name in c.look.text(c.at, c.of, c.cnf | extra) {
                        parts.extend(c.variants.iter().filter(|v| v.0 == name).map(|v| v.1));
                    }
                }
            }
            for part in &parts {
                properties(*part, &mut f, &self.theme)
            }
            if self.word {
                let key = parts.iter().map(|part| part.range().start).collect();
                let under = self.unders.entry((table.to_owned(), key));
                f.under = Some(under.or_insert_with(|| Arc::new(f.clone())).clone())
            }
        }
        let prop = child(n, "pPr");
        let id = prop.map_or(attr(n, "style-name"), |p| value(p, "pStyle"));
        let id = if self.misnamed(id, "paragraph") {
            ""
        } else {
            id
        };
        let effective_id = if id.is_empty() {
            self.default_style
        } else {
            id
        };
        f.style_id = effective_id.into();
        self.style(effective_id, &mut f, !table.is_empty())?;
        if let Some(a) = n
            .ancestors()
            .find(|a| matches!(tag(*a), "del" | "ins" | "moveTo" | "moveFrom"))
        {
            if matches!(tag(a), "del" | "moveFrom") {
                f.revision_info = Some(revision(a));
                f.change = Some(Change::Deletion);
            } else {
                f.revision_info = Some(revision(a));
                f.change = Some(Change::Insertion);
            }
        }
        f.indent_set = [false; 3];
        f.mark = None;
        f.control_locked = self.word && n.ancestors().any(|a| self.holds(a));
        let ends = prop
            .and_then(|pr| child(pr, "rPr"))
            .and_then(|r| {
                r.children()
                    .find(|n| matches!(tag(*n), "ins" | "del" | "moveFrom" | "moveTo"))
            })
            .map(revision);
        if let Some(pr) = prop {
            if let Some(mark) = child(pr, "rPr")
                .and_then(|r| r.children().find(|n| matches!(tag(*n), "ins" | "del")))
            {
                f.format_revision = Some(revision(mark));
            }
            if let Some(change) = child(pr, "pPrChange") {
                f.format_revision = Some(revision(change));
                if let Some(old) = child(change, "pPr") {
                    let mut prior = f.clone();
                    properties(old, &mut prior, &self.theme);
                    f.original_style = Some(Arc::new(prior));
                }
            }
            properties(pr, &mut f, &self.theme);
            self.mark_style(pr, &mut f)?
        }
        if !self.word {
            let region = n
                .children()
                .filter(|x| matches!(tag(*x), "change" | "change-start"))
                .filter_map(|x| self.revisions.get(attr(x, "change-id")).copied())
                .find(|r| {
                    attr(*r, "paragraph-break") == "true" || attr(*r, "scope") == "paragraph"
                });
            if let Some(region) = region {
                if let Some(kind) = region.children().find(|n| n.is_element()) {
                    f.format_revision = Some(revision(kind));
                }
                if attr(region, "scope") == "paragraph" {
                    let mut prior = self.default.clone();
                    let name = attr(region, "previous-style");
                    self.style(name, &mut prior, false)?;
                    prior.style_id = name.into();
                    f.original_style = Some(Arc::new(prior));
                }
            }
        }
        // An ODF heading says its level, or is of the first one.
        let level = attr(n, "outline-level").parse().ok();
        let level = level.or((tag(n) == "h" && self.heading_level(id) == 0).then_some(1));
        let level = level.filter(|_| tag(n) == "h" || self.heading_level(id) > 0);
        self.headed(id, level, &mut f);
        if let Some(list) = n.ancestors().find(|x| tag(*x) == "list") {
            f.level = n
                .ancestors()
                .filter(|x| tag(*x) == "list")
                .count()
                .saturating_sub(1)
                .min(8);
            if !self.word
                && n.parent_element().is_some_and(|item| {
                    tag(item) == "list-item"
                        && item.children().find(|p| matches!(tag(*p), "p" | "h")) == Some(n)
                })
            {
                self.odt_list(n, list, &mut f)?;
            }
        }
        let mut marker_text = None;
        let mut marker_level: Option<ListLevel> = None;
        if !f.list.is_empty() && &*f.list != "0" {
            marker_text = Some(self.marker(&f)?);
            if self.word {
                if let Some(lvl) = self
                    .doc
                    .lists
                    .get(&*f.list)
                    .map(|s| s.levels[f.level.min(8)].clone())
                {
                    for ((dst, &set), src) in f.indent.iter_mut().zip(&f.indent_set).zip(lvl.indent)
                    {
                        if let (false, Some(val)) = (set, src) {
                            *dst = val;
                        }
                    }
                    marker_level = Some(lvl);
                }
            }
        }
        if self.main {
            self.paragraph_count += 1;
            f.source = self.paragraph_count;
            // A mark between two paragraphs belongs to the one after it.
            let marks: Vec<Node<'_>> = n
                .prev_siblings()
                .skip(1)
                .take_while(|s| !matches!(tag(*s), "p" | "tbl"))
                .filter(|s| self.word && tag(*s) == "bookmarkStart")
                .collect();
            for mark in marks {
                self.bookmark(mark);
                let name = attr(mark, "name");
                if !name.is_empty() {
                    self.doc.inline_names.insert(name.to_lowercase());
                    Arc::make_mut(f.anchors.get_or_insert_with(Default::default)).push(
                        crate::BookmarkBoundary {
                            name: name.into(),
                            offset: 0,
                            start: None,
                        },
                    );
                }
            }
            if self.record_trace {
                self.trace.paragraphs.push((n.range(), f.clone()));
            }
        }
        let mut p = Paragraph {
            format: f.clone(),
            runs: vec![],
        };
        if let Some(text) = marker_text {
            p.runs.push(Run {
                text,
                format: crate::mark::mark_format(&f, marker_level.as_ref()),
                picture: None,
            })
        }
        if !self.word {
            let names: Vec<Arc<str>> = n
                .descendants()
                .filter(|m| {
                    matches!(
                        tag(*m),
                        "reference-mark" | "reference-mark-start" | "sequence"
                    )
                })
                .map(|m| {
                    attr(
                        m,
                        if tag(m) == "sequence" {
                            "ref-name"
                        } else {
                            "name"
                        },
                    )
                })
                .filter(|s| !s.is_empty())
                .map(Into::into)
                .collect();
            if !names.is_empty() {
                p.format.bookmarks = Some(names.into())
            }
        }
        if !self.word {
            p.format.contents = n.ancestors().any(|a| {
                tag(a) == "table-of-content" && attr(a, "name").starts_with("NososContents")
            });
            if let Some(index) = n.ancestors().find(|a| {
                tag(*a) == "illustration-index" && attr(*a, "name").starts_with("NososFigures_")
            }) {
                if let Some(source) = child(index, "illustration-index-source") {
                    let label = attr(source, "caption-sequence-name");
                    if crate::Reference::valid(label) {
                        f.reference = Some(crate::Reference::Figures(label.into()));
                    }
                }
            }
        }
        if !self.main
            || !self.word
            || n.prev_siblings()
                .skip(1)
                .find(|n| n.is_element())
                .is_none_or(|x| tag(x) != "p")
        {
            self.fields.clear();
        }
        let crossing = |fields: &[(String, bool, bool, u32)]| {
            (!fields.is_empty()).then(|| fields.iter().map(|f| f.3).collect::<Arc<[u32]>>())
        };
        p.format.fields_in = crossing(&self.fields);
        for c in n.children() {
            self.inline(c, &f, &mut p)?
        }
        p.runs.extend(self.joint());
        // A field that goes on in the next paragraph stays, whatever goes in
        // this one.
        p.format.fields_out = crossing(&self.fields);
        p.format.mark_revision = if self.word {
            ends
        } else {
            // Its place in a list is not in the style it had.
            if let Some(old) = &mut p.format.original_style {
                let old = Arc::make_mut(old);
                old.list = f.list.clone();
                (old.level, old.heading) = (f.level, f.heading);
            }
            // An insertion that goes on after this paragraph has its end too.
            self.insertions.values().next().cloned()
        };
        for (instr, _, emitted, number) in &mut self.fields {
            instr.clear();
            *emitted = true;
            let number = *number;
            for run in p.runs.iter_mut().filter(|_| number != 0) {
                // Leave nested results in multi-paragraph Word indexes intact.
                if run.format.complex_field == number
                    && matches!(run.format.reference, Some(crate::Reference::Figures(_)))
                {
                    run.format.reference = None;
                }
            }
        }
        Ok(p)
    }
    fn table(&mut self, n: Node<'_>, depth: usize) -> Result<Vec<Vec<Cell>>> {
        let mut rows: Vec<Vec<Cell>> = vec![];
        let props = child(n, "tblPr");
        let odt_props = self
            .styles
            .get(attr(n, "style-name"))
            .and_then(|s| child(*s, "table-properties"));
        let mirrored = if tag(n) == "table" {
            match odt_props.map_or("", |pr| attr(pr, "writing-mode")) {
                "" | "page" => self.doc.section.rtl == Some(true),
                mode => mode.starts_with("rl"),
            }
        } else {
            props
                .and_then(|v| child(v, "bidiVisual"))
                .is_some_and(|v| on(attr(v, "val")))
        };
        let (table_width, table_fraction) = if let Some(pr) = odt_props {
            let fraction = attr(pr, "rel-width")
                .strip_suffix('%')
                .and_then(num)
                .map(|x| (x / 100.).clamp(0.01, 1.));
            (
                length(attr(pr, "width")).filter(|_| fraction.is_none()),
                fraction,
            )
        } else {
            props
                .and_then(|v| child(v, "tblW"))
                .map_or((None, None), dimension)
        };
        let auto_width = props
            .and_then(|v| child(v, "tblW"))
            .is_some_and(|w| attr(w, "type") == "auto");
        // The style of the table and the ones it is based on, nearest first.
        let theme = self.theme.clone();
        let mut chain: Vec<Arc<TableStyle<'a>>> = vec![];
        let mut id = props.map_or("", |v| value(v, "tblStyle"));
        let first_style = self.styles.get(id).copied();
        while let Some((&key, &node)) = self.styles.get_key_value(id) {
            let read = || Arc::new(TableStyle::read(node, &theme));
            let style = self.table_styles.entry(key).or_insert_with(read).clone();
            if chain.len() == 24 || chain.iter().any(|s| Arc::ptr_eq(s, &style)) {
                break;
            }
            id = style.based_on;
            chain.push(style);
        }
        let sizes = [0, 1].map(|i| {
            props
                .and_then(|p| {
                    value(p, ["tblStyleRowBandSize", "tblStyleColBandSize"][i])
                        .parse()
                        .ok()
                })
                .or_else(|| chain.iter().find_map(|s| s.bands[i]))
                .unwrap_or(1)
        });
        let look = Look::read(props, sizes);
        let fixed_layout = if self.word {
            props
                .and_then(|p| child(p, "tblLayout"))
                .or_else(|| chain.iter().find_map(|s| s.layout))
                .and_then(|v| match attr(v, "type") {
                    "fixed" => Some(true),
                    "autofit" => Some(false),
                    _ => None,
                })
        } else {
            n.children()
                .filter(|c| tag(*c) == "table-column")
                .filter_map(|c| {
                    self.styles
                        .get(attr(c, "style-name"))
                        .and_then(|s| child(*s, "table-column-properties"))
                })
                .filter_map(|p| match attr(p, "use-optimal-column-width") {
                    "true" | "1" => Some(false),
                    "false" | "0" => Some(true),
                    _ => None,
                })
                .min()
        };
        // The whole table, and the parts those styles treat specially: what a
        // style says goes before the one it is based on.
        let mut whole = Dress::default();
        let mut special: Vec<(&'static str, Vec<Node<'a>>, Dress)> = vec![];
        for style in chain.iter().rev() {
            whole = style.whole.over(whole);
            for (kind, node, dress) in &style.parts {
                match special.iter_mut().find(|s| s.0 == *kind) {
                    Some((_, nodes, all)) => {
                        nodes.push(*node);
                        *all = dress.over(*all)
                    }
                    None => special.push((kind, vec![*node], *dress)),
                }
            }
        }
        let row_count = n
            .descendants()
            .filter(|x| {
                tag(*x) == "tr" && x.ancestors().skip(1).find(|a| tag(*a) == "tbl") == Some(n)
            })
            .count();
        let ground = props
            .and_then(|p| child(p, "shd"))
            .map(|s| theme.shading(s))
            .or_else(|| chain.iter().find_map(|s| s.ground))
            .flatten();
        let style = first_style.and_then(|style| child(style, "tblPr"));
        let default_tbl_style = self
            .styles
            .values()
            .find(|s| attr(**s, "type") == "table" && attr(**s, "default") == "1")
            .and_then(|s| child(*s, "tblPr"));
        let table_indent = [props, style, default_tbl_style]
            .into_iter()
            .flatten()
            .find_map(|pr| child(pr, "tblInd"))
            .and_then(|ind| num(attr(ind, "w")))
            .map_or(0., |x| (x / 20.).clamp(-2000., 2000.));
        let mut cell_margins = [None; 4];
        for pr in default_tbl_style
            .into_iter()
            .chain(chain.iter().rev().filter_map(|s| s.props))
            .chain(props)
        {
            if let Some(mar) = child(pr, "tblCellMar") {
                for (i, side) in ["top", "right", "bottom", "left"].iter().enumerate() {
                    if let Some(w) = edge(mar, side).and_then(|e| num(attr(e, "w"))) {
                        cell_margins[i] = Some((w / 20.).clamp(0., 200.));
                    }
                }
            }
        }
        let cell_margins = if cell_margins.iter().any(Option::is_some) {
            Some([
                cell_margins[0].unwrap_or(0.),
                cell_margins[1].unwrap_or(5.4),
                cell_margins[2].unwrap_or(0.),
                cell_margins[3].unwrap_or(5.4),
            ])
        } else {
            None
        };
        let mut borders = sides(props.and_then(|p| child(p, "tblBorders")), &theme);
        for style in &chain {
            borders = std::array::from_fn(|i| borders[i].or(style.borders[i]))
        }
        let word_grid: Vec<_> = child(n, "tblGrid")
            .into_iter()
            .flat_map(|g| g.children())
            .filter(|g| tag(*g) == "gridCol")
            .map(|g| num(attr(g, "w")).unwrap_or(0.) / 20.)
            .collect();
        // What the parts of the style say, for the cells to be told how they
        // look, also when they get another place.
        let gallery =
            crate::table::Gallery::read(props.map_or("", |v| value(v, "tblStyle")), &look);
        let look = Arc::new(TableLook {
            word: self.word,
            sizes,
            look,
            style: props.map_or("", |v| value(v, "tblStyle")).into(),
            borders,
            ground,
            whole,
            special: special
                .iter()
                .map(|(name, nodes, dress)| {
                    let mut said = nodes.iter().flat_map(|n| n.children());
                    let text = said.any(|n| matches!(tag(n), "rPr" | "pPr"));
                    (*name, *dress, text)
                })
                .collect(),
        });
        let variants: Arc<[_]> = special
            .iter()
            .flat_map(|(name, nodes, _)| nodes.iter().map(move |n| (*name, *n)))
            .collect();
        let outer = self.cell.take();
        let grid: Vec<_> = n
            .children()
            .filter(|x| tag(*x) == "table-column")
            .flat_map(|c| {
                let width = self
                    .styles
                    .get(attr(c, "style-name"))
                    .and_then(|s| child(*s, "table-column-properties"))
                    .and_then(|p| length(attr(p, "column-width")));
                std::iter::repeat_n(
                    width,
                    attr(c, "number-columns-repeated")
                        .parse::<usize>()
                        .unwrap_or(1)
                        .clamp(1, 64),
                )
            })
            .take(64)
            .collect();
        let mut through = [0usize; 64];
        let mut covers = [(0usize, 1usize); 64];
        let changes: Vec<_> = ["tblPr", "tblGrid"]
            .into_iter()
            .filter(|_| self.word)
            .flat_map(|props| table_revisions(child(n, props)))
            .collect();
        for tr in n.descendants().filter(|x| {
            matches!(tag(*x), "tr" | "table-row")
                && x.ancestors()
                    .skip(1)
                    .find(|a| matches!(tag(*a), "tbl" | "table"))
                    == Some(n)
        }) {
            self.charge(128)?;
            let odt_row = self
                .styles
                .get(attr(tr, "style-name"))
                .and_then(|s| child(*s, "table-row-properties"));
            let keep = child(tr, "trPr")
                .and_then(|pr| child(pr, "cantSplit"))
                .is_some_and(|n| on(attr(n, "val")))
                || odt_row.is_some_and(|n| attr(n, "keep-together") == "always");
            let row_height = child(tr, "trPr")
                .and_then(|pr| child(pr, "trHeight"))
                .and_then(|h| {
                    let val = num(attr(h, "val")).filter(|v| *v > 0.)? / 20.;
                    Some((val.clamp(1., 2000.), attr(h, "hRule") == "exact"))
                });
            let row_height = row_height.or_else(|| {
                odt_row.and_then(|n| {
                    length(attr(n, "row-height"))
                        .map(|v| (v, true))
                        .or_else(|| length(attr(n, "min-row-height")).map(|v| (v, false)))
                })
            });
            let row_number = (self.main && depth == 0).then(|| {
                self.table_rows += 1;
                if self.record_trace {
                    self.trace.rows.push(tr.range().start)
                }
                self.table_rows
            });
            let mut changes = changes.clone();
            if self.word {
                changes.extend(table_revisions(child(tr, "tblPrEx")));
                changes.extend(table_revisions(child(tr, "trPr")));
            }
            let mut row = vec![];
            let mut covered = 0;
            let mut cells = vec![];
            cells_of(tr, &mut cells);
            // The columns the row leaves out before its first cell.
            let skipped = child(tr, "trPr").map_or("", |pr| value(pr, "gridBefore"));
            let skipped = skipped.parse::<usize>().unwrap_or(0);
            let wide = |c: &Node<'_>| {
                let span = child(*c, "tcPr").map_or("", |pr| value(pr, "gridSpan"));
                span.parse::<usize>().unwrap_or(1).clamp(1, 64)
            };
            let mut col = match skipped {
                0 => 0,
                n => n.min(64usize.saturating_sub(cells.iter().map(wide).sum())),
            };
            let properties = child(tr, "trPr");
            let after = properties
                .and_then(|pr| value(pr, "gridAfter").parse::<usize>().ok())
                .unwrap_or(0);
            let gaps = (col != 0 || after != 0).then(|| {
                let end = col + cells.iter().map(wide).sum::<usize>();
                let gap = |start: usize, span: usize, name: &str| {
                    let (fixed, relative_width) = properties
                        .and_then(|pr| child(pr, name))
                        .map(dimension)
                        .unwrap_or_default();
                    let grid = word_grid
                        .get(start..start + span)
                        .filter(|cols| cols.iter().all(|w| *w > 0.))
                        .map(|cols| cols.iter().sum());
                    crate::table::RowGap {
                        span,
                        width: grid.or(fixed),
                        relative_width: if grid.is_some() { None } else { relative_width },
                    }
                };
                Arc::new([
                    gap(0, col, "wBefore"),
                    gap(end, after.min(64usize.saturating_sub(end)), "wAfter"),
                ])
            });
            let cell_count = cells.iter().filter(|x| tag(**x) == "tc").count();
            for c in cells {
                if tag(c) == "covered-table-cell" && covered > 0 {
                    covered -= 1;
                    continue;
                }
                if col >= 64 {
                    // Keep the table and the document. Only the cells past
                    // the column limit are dropped.
                    self.doc.truncated = true;
                    break;
                }
                let pr = child(c, "tcPr")
                    .or_else(|| {
                        self.styles
                            .get(attr(c, "style-name"))
                            .and_then(|s| child(*s, "table-cell-properties"))
                    })
                    .unwrap_or(c);
                let span = if self.word {
                    value(pr, "gridSpan")
                } else {
                    attr(c, "number-columns-spanned")
                }
                .parse::<usize>()
                .unwrap_or(1)
                .clamp(1, 64 - col);
                self.charge(128)?;
                let span = if tag(c) == "covered-table-cell" && rows.len() < covers[col].0 {
                    covers[col].1
                } else {
                    span
                };
                covered = span - 1;
                let mut cell = Cell {
                    mirrored,
                    column: col,
                    table_width,
                    table_fraction,
                    continuation: tag(c) == "covered-table-cell",
                    span,
                    rows: attr(c, "number-rows-spanned")
                        .parse::<usize>()
                        .unwrap_or(1)
                        .clamp(1, 1024),
                    width: grid
                        .get(col..col + span)
                        .and_then(|s| s.iter().copied().sum()),
                    fill: color(attr(pr, "background-color")),
                    border: None,
                    header_row: child(tr, "trPr")
                        .and_then(|pr| child(pr, "tblHeader"))
                        .is_some_and(|mark| on(attr(mark, "val"))),
                    row_height,
                    table_indent,
                    cell_margins,
                    auto_width,
                    ..Default::default()
                };
                if !self.word && cell.rows > 1 {
                    covers[col] = (rows.len() + cell.rows, span);
                }
                let grid_width = word_grid
                    .get(col..col + span)
                    .map(|s| s.iter().sum::<f32>())
                    .filter(|v| *v > 0.);
                if let Some(w) = child(pr, "tcW") {
                    let (fixed, pct) = dimension(w);
                    cell.width = fixed.or(grid_width);
                    cell.relative_width = pct
                } else if self.word {
                    cell.width = grid_width
                }
                // The parts of the table this cell is in that say something of
                // its text, from the weakest to the strongest.
                let cnf = conditional(pr) | properties.map_or(0, conditional);
                let at = [rows.len(), row.len()];
                let of = [row_count, cell_count];
                let parts = look.text(at, of, cnf);
                let text: Vec<_> = parts
                    .iter()
                    .filter_map(|name| special.iter().find(|s| s.0 == *name))
                    .flat_map(|s| s.1.iter().copied())
                    .collect();
                self.cell = look.special.iter().any(|s| s.2).then(|| CellStyle {
                    look: look.clone(),
                    at,
                    of,
                    cnf,
                    variants: variants.clone(),
                    table: n.range().start,
                    parts: text,
                });
                let odf = open_border(attr(pr, "border"));
                cell.border = odf.map(|b| b.color);
                let mut direct = sides(child(pr, "tcBorders"), &theme);
                if !self.word {
                    for (i, key) in ["border-top", "border-right", "border-bottom", "border-left"]
                        .into_iter()
                        .enumerate()
                    {
                        let value = attr(pr, key);
                        if !value.is_empty() {
                            direct[i] = Some(open_border(value));
                        }
                    }
                    // ODF names physical sides. resolve() mirrors logical sides.
                    if mirrored {
                        direct.swap(1, 3);
                    }
                }
                let fill = match self.word {
                    true => child(pr, "shd").map(|sh| theme.shading(sh)),
                    false => Some(cell.fill),
                };
                let mut margins = cell_margins.unwrap_or([0., 5.4, 0., 5.4]);
                let mut custom = false;
                let mut direct_padding = [None; 4];
                for (i, side) in ["top", "right", "bottom", "left"].iter().enumerate() {
                    if let Some(v) = child(pr, "tcMar")
                        .and_then(|m| edge(m, side))
                        .and_then(|e| num(attr(e, "w")))
                        .map(|v| v / 20.)
                        .or_else(|| length(attr(pr, &format!("padding-{side}"))))
                    {
                        margins[i] = v.clamp(0., 200.);
                        direct_padding[i] = Some(margins[i]);
                        custom = true;
                    }
                }
                if custom {
                    cell.cell_margins = Some(margins);
                }
                cell.origin = CellOrigin {
                    keep,
                    table_margins: cell_margins,
                    custom_margins: custom,
                    cnf,
                    fixed_layout,
                    direct_padding,
                    tracks: if span <= 1 {
                        vec![]
                    } else if self.word {
                        word_grid
                            .get(col..col + span)
                            .filter(|s| s.iter().all(|v| *v > 0.))
                            .unwrap_or_default()
                            .to_vec()
                    } else {
                        grid.get(col..col + span)
                            .and_then(|s| s.iter().copied().collect::<Option<Vec<_>>>())
                            .unwrap_or_default()
                    },
                    gaps: gaps.clone(),
                    gallery,
                    vertical: match if self.word {
                        value(pr, "vAlign")
                    } else {
                        attr(pr, "vertical-align")
                    } {
                        "center" | "middle" => crate::table::Vertical::Center,
                        "bottom" => crate::table::Vertical::Bottom,
                        _ => crate::table::Vertical::Top,
                    },
                    turn: match if self.word {
                        value(pr, "textDirection")
                    } else {
                        attr(pr, "rotation-angle")
                    } {
                        "tbRl" | "tbRlV" | "270" => crate::table::Turn::Down,
                        "btLr" | "90" => crate::table::Turn::Up,
                        _ => crate::table::Turn::Horizontal,
                    },
                    look: Some(look.clone()),
                    dress: CellDress {
                        fill,
                        sides: std::array::from_fn(|i| direct[i]),
                        plain: odf,
                    },
                    text: parts,
                    row: row_number.unwrap_or(0),
                    cell: row_number.map_or(0, |_| {
                        self.table_cells += 1;
                        if self.record_trace {
                            self.trace.cells.push(c.range().start)
                        }
                        self.table_cells
                    }),
                    revisions: {
                        let mut all = changes.clone();
                        if self.word {
                            all.extend(table_revisions(child(c, "tcPr")))
                        }
                        all
                    },
                    ..Default::default()
                };
                if child(pr, "vMerge").is_some_and(|v| attr(v, "val") != "restart") {
                    cell.continuation = true;
                    for prev in rows.iter_mut().rev() {
                        self.charge(1)?;
                        if let Some(root) = prev.iter_mut().find(|x| x.column == col) {
                            root.continues = true;
                            if !root.continuation {
                                root.rows += 1;
                                break;
                            }
                        }
                    }
                }
                if depth > 0 {
                    cell.origin.inner = c.range().start as u32..c.range().end as u32;
                }
                // Bound recursion on untrusted files. At the limit retain the
                // remaining text, just as for other unsupported containers.
                let is_grid = |x| depth < 4 && matches!(tag(x), "tbl" | "table");
                for p in c.descendants().filter(|p| {
                    (matches!(tag(*p), "p" | "h") || is_grid(*p))
                        && !p
                            .ancestors()
                            .skip(1)
                            .take_while(|a| *a != c)
                            .any(|a| matches!(tag(a), "p" | "h") || is_grid(a))
                }) {
                    if is_grid(p) {
                        let mut grid = self.table(p, depth + 1)?;
                        for child in grid.iter_mut().flatten() {
                            cell.paragraphs.append(&mut child.paragraphs);
                        }
                        cell.origin.nested.push(Arc::new(grid));
                    } else {
                        let mut para = self.paragraph(p)?;
                        para.format.inner = cell.origin.inner.start;
                        para.format.table_conditions = child(p, "pPr").map_or(0, conditional);
                        cell.paragraphs.push(para);
                    }
                }
                row.push(cell);
                col += span;
            }
            if !row.is_empty() {
                rows.push(row)
            }
        }
        self.cell = outer;
        resolve(&mut rows);
        for (i, row) in rows.iter_mut().enumerate() {
            for cell in row {
                if cell.rows > 1 {
                    through[cell.column] = i + cell.rows;
                }
                cell.continues |= through[cell.column] > i + 1;
            }
        }
        Ok(rows)
    }
    fn odt_master(&mut self, style: Node<'a>, before: usize) {
        let name = attr(style, "master-page-name");
        let Some(master) = self.masters.get(name).copied() else {
            return;
        };
        let Some(layout) = self.layouts.get(attr(master, "page-layout-name")).copied() else {
            return;
        };
        let Some(props) = child(layout, "page-layout-properties") else {
            return;
        };
        if before > self.doc.sections.last().map_or(0, |(end, _)| *end) {
            self.doc.sections.push((before, self.doc.section.clone()));
        }
        self.doc.section = Section::default();
        self.metadata(props);
        if let Some(cols) = child(props, "columns") {
            read_columns(&mut self.doc.section, cols, false)
        }
        let sec = &mut self.doc.section;
        if name != "Standard" {
            for (kind, slots) in [("header", &mut sec.headers), ("footer", &mut sec.footers)] {
                for (i, suffix) in ["", "-first", "-left"].iter().enumerate() {
                    let tag = format!("{kind}{suffix}");
                    if child(master, &tag).is_some() {
                        slots[i] = Some(format!("odt/{tag}/{name}"));
                        sec.first |= i == 1;
                        sec.even |= i == 2;
                    }
                }
            }
        }
        sec.page_start =
            child(style, "paragraph-properties").and_then(|p| attr(p, "page-number").parse().ok());
        sec.vertical = Section::ALIGNMENTS
            .into_iter()
            .find(|s| *s == attr(props, "align"))
            .unwrap_or("top");
        sec.page_format = Section::FORMATS
            .into_iter()
            .find(|s| *s == attr(props, "format"))
            .or(match attr(props, "num-format") {
                "i" => Some("lowerRoman"),
                "I" => Some("upperRoman"),
                "a" => Some("lowerLetter"),
                "A" => Some("upperLetter"),
                _ => None,
            });
        let rtl = sec.rtl.unwrap_or(false);
        sec.parity = match attr(layout, "page-usage") {
            "right" => Some(!rtl),
            "left" => Some(rtl),
            _ => None,
        };
    }
    fn body(&mut self, n: Node<'_>) -> Result<()> {
        for x in n.children().filter(|c| c.is_element()) {
            match tag(x) {
                "p" | "h" => {
                    let before = self.doc.blocks.len();
                    if !self.word {
                        if let Some(style) = self.styles.get(attr(x, "style-name")).copied() {
                            self.odt_master(style, before);
                        }
                    }
                    let mut p = self.paragraph(x)?;
                    let number = p.format.source;
                    let runs = std::mem::take(&mut p.runs);
                    // A field without a result does not make a line of its own.
                    let shows = |runs: &[Run]| runs.iter().any(|r| !r.text.is_empty());
                    for r in runs {
                        if r.text == "\u{c}" {
                            if shows(&p.runs) {
                                let mut head = p.clone();
                                head.format.mark_revision = None;
                                self.doc.blocks.push(Block::Paragraph(Box::new(head)))
                            }
                            p.runs.clear();
                            self.doc.blocks.push(Block::Break)
                        } else {
                            p.runs.push(r)
                        }
                    }
                    // Nothing after its own page break: the break ends it.
                    if shows(&p.runs) || self.doc.blocks.len() == before {
                        self.doc.blocks.push(Block::Paragraph(Box::new(p)))
                    }
                    if self.record_trace {
                        self.trace.units.push(TraceUnit {
                            range: x.range(),
                            paragraph: number,
                            blocks: before..self.doc.blocks.len(),
                        });
                    }
                    if let Some(sec) = child(x, "pPr").and_then(|a| child(a, "sectPr")) {
                        let mut section = self.section(sec);
                        section.source_section = Some(self.doc.sections.len());
                        if self.record_trace {
                            self.trace.sections.push(number);
                        }
                        self.doc.sections.push((self.doc.blocks.len(), section));
                    }
                }
                "tbl" | "table" => {
                    let t = Block::Table(self.table(x, 0)?);
                    let at = self.doc.blocks.len();
                    self.doc.blocks.push(t);
                    if self.record_trace {
                        self.trace.units.push(TraceUnit {
                            range: x.range(),
                            paragraph: 0,
                            blocks: at..at + 1,
                        })
                    }
                }
                "table-of-content" | "alphabetical-index" | "illustration-index"
                | "table-index" | "object-index" | "user-index" | "bibliography"
                    if !self.word =>
                {
                    if let Some(entries) = child(x, "index-body") {
                        self.body(entries)?
                    } else {
                        self.doc.truncated = true
                    }
                }
                // Deleted paragraphs are represented by their inline change markers.
                // The history itself is not an omitted body container.
                "tracked-changes" if !self.word => (),
                "index-title" | "index-body" | "list-header" if !self.word => self.body(x)?,
                "section" if !self.word => {
                    let cols = self
                        .styles
                        .get(attr(x, "style-name"))
                        .and_then(|s| child(*s, "section-properties"))
                        .and_then(|p| child(p, "columns"));
                    if let Some(cols) = cols {
                        let before = self.doc.blocks.len();
                        let outer = self.doc.section.clone();
                        let previous = self.doc.sections.len();
                        if before > self.doc.sections.last().map_or(0, |(end, _)| *end) {
                            self.doc.sections.push((before, outer.clone()));
                        }
                        read_columns(&mut self.doc.section, cols, false);
                        if let Some(props) = cols.parent_element() {
                            let sec = &mut self.doc.section;
                            if attr(props, "implicit-columns") == "true" {
                                sec.columns = None;
                                sec.column_gap = None;
                            }
                            sec.parity = None;
                            sec.page_start = attr(props, "start").parse().ok();
                            sec.vertical = Section::ALIGNMENTS
                                .into_iter()
                                .find(|s| *s == attr(props, "align"))
                                .unwrap_or("top");
                            sec.page_format = Section::FORMATS
                                .into_iter()
                                .find(|s| *s == attr(props, "format"));
                            match attr(props, "writing-mode") {
                                "rl-tb" | "rl" => self.doc.section.rtl = Some(true),
                                "lr-tb" | "lr" => self.doc.section.rtl = Some(false),
                                _ => (),
                            }
                        }
                        self.doc.section.continuous = true;
                        self.body(x)?;
                        if cols
                            .parent_element()
                            .is_some_and(|p| attr(p, "final") == "true")
                        {
                            continue;
                        }
                        let inner = std::mem::replace(&mut self.doc.section, outer);
                        let end = self.doc.blocks.len();
                        if end == before {
                            self.doc.sections.truncate(previous)
                        } else {
                            if end > self.doc.sections.last().map_or(0, |(end, _)| *end) {
                                self.doc.sections.push((end, inner))
                            }
                            self.doc.section.continuous = true;
                        }
                    } else {
                        self.body(x)?
                    }
                }
                "text" | "list" | "list-item" | "section" | "sdt" | "sdtContent" | "customXml"
                | "ins" | "del" | "moveFrom" | "moveTo" => self.body(x)?,
                "AlternateContent" => {
                    if let Some(branch) = self.branch(x) {
                        self.body(branch)?
                    }
                }
                _ if !self.word
                    && x.descendants()
                        .any(|d| matches!(tag(d), "p" | "h" | "table")) =>
                {
                    self.doc.truncated = true
                }
                _ => (),
            }
        }
        Ok(())
    }
}
/// Where a link of a DOCX file leads: an address, with the place in it when it
/// names one, or `#` and the name of a bookmark of the document itself.
pub(crate) fn link_target(target: Option<&Arc<str>>, anchor: &str) -> Option<Arc<str>> {
    match target.filter(|t| !t.is_empty()) {
        Some(target) if anchor.is_empty() || target.contains('#') => Some(target.clone()),
        None if anchor.is_empty() => None,
        target => Some(format!("{}#{anchor}", target.map_or("", |t| t)).into()),
    }
}
/// The cells of a table row, also those inside a content control.
fn cells_of<'a>(row: Node<'a>, out: &mut Vec<Node<'a>>) {
    for n in row.children() {
        match tag(n) {
            "tc" | "table-cell" | "covered-table-cell" => out.push(n),
            "sdt" | "sdtContent" | "customXml" => cells_of(n, out),
            _ => (),
        }
    }
}
pub(crate) fn directory(path: &str) -> String {
    path.rsplit_once('/')
        .map_or_else(String::new, |(dir, _)| format!("{dir}/"))
}
pub(crate) fn part_rels(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, name)) => format!("{dir}/_rels/{name}.rels"),
        None => format!("_rels/{path}.rels"),
    }
}
/// One argument of a field instruction.
pub(crate) enum Token {
    Switch(char),
    Text(String),
}
/// Split a field instruction the way Word does: arguments are separated by
/// spaces unless quoted, a backslash escapes a backslash or a quote, and a
/// backslash followed by one other character is a switch.
pub(crate) fn field_tokens(instruction: &str) -> Vec<Token> {
    let mut out = vec![];
    let mut chars = instruction.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let quoted = matches!(c, '"' | '\u{201c}');
        if quoted {
            chars.next();
        } else if c == '\\' {
            let mut ahead = chars.clone();
            ahead.next();
            if let Some(k) = ahead.next().filter(|k| *k != '\\' && !k.is_whitespace()) {
                chars = ahead;
                out.push(Token::Switch(k.to_ascii_lowercase()));
                continue;
            }
        }
        let mut text = String::new();
        while let Some(c) = chars.next() {
            match c {
                '"' | '\u{201d}' if quoted => break,
                c if !quoted && c.is_whitespace() => break,
                '\\' if matches!(chars.peek(), Some('\\' | '"')) => {
                    text.extend(chars.next());
                }
                _ => text.push(c),
            }
        }
        out.push(Token::Text(text));
    }
    out
}
/// An argument that names something outside the document wherever it appears.
fn url_like(s: &str) -> bool {
    use LinkScheme::*;
    let b = s.as_bytes();
    matches!(classify_link(s), Http | Https | File | Unc)
        || s.contains('\\')
        || b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/'
}
fn field_link(code: &str) -> Option<Arc<str>> {
    let mut tokens = field_tokens(code).into_iter();
    if !matches!(tokens.next(), Some(Token::Text(s)) if s.eq_ignore_ascii_case("HYPERLINK")) {
        return None;
    }
    let mut address = None;
    let mut anchor = String::new();
    while let Some(token) = tokens.next() {
        match token {
            Token::Switch('l') => {
                if let Some(Token::Text(s)) = tokens.next() {
                    anchor = s
                }
            }
            Token::Switch('o' | 't' | '*') => {
                tokens.next();
            }
            Token::Text(s) if address.is_none() => address = Some(Arc::<str>::from(s)),
            _ => (),
        }
    }
    link_target(address.as_ref(), &anchor)
}

/// List what a field would fetch. `nested` marks a field inside another
/// field, whose arguments may become the address of the outer one.
fn record_field(instruction: &str, nested: bool, urls: &mut Vec<Arc<str>>) {
    let mut tokens = field_tokens(instruction).into_iter();
    let Some(Token::Text(name)) = tokens.next() else {
        return;
    };
    // The position of the address among the plain arguments, the switches
    // that take a value, and those of them whose value is a file.
    let (address, valued, files) = match name.to_ascii_uppercase().as_str() {
        "HYPERLINK" => (Some(0), "lot", ""),
        "INCLUDEPICTURE" | "IMPORT" => (Some(0), "c", ""),
        "INCLUDETEXT" | "INCLUDE" => (Some(0), "cntx", "t"),
        "RD" => (Some(0), "", ""),
        "LINK" => (Some(1), "f", ""),
        "DDE" | "DDEAUTO" => (Some(1), "", ""),
        // The connection string names the source as the data file does.
        "DATABASE" => (None, "bcdflst", "cd"),
        _ if nested => (None, "", ""),
        _ => return,
    };
    let mut position = 0;
    let mut value_of = None;
    for token in tokens {
        match token {
            Token::Switch(k) => value_of = (valued.contains(k) || "*#@".contains(k)).then_some(k),
            Token::Text(text) => {
                let listed = match value_of.take() {
                    // The value of a switch is fetched only when the switch
                    // names a file. A date picture such as "dd\MM" is not
                    // an address, whatever it looks like.
                    Some(k) => files.contains(k),
                    None => {
                        position += 1;
                        Some(position - 1) == address && !text.starts_with('#') || url_like(&text)
                    }
                };
                if listed && !text.is_empty() {
                    urls.push(text.into())
                }
            }
        }
    }
}
/// Add the result of an inner field to the instruction of the outer one, as
/// one quoted argument.
fn argument(outer: &mut String, result: &str) {
    if !result.trim().is_empty() {
        outer.push_str(" \"");
        outer.push_str(&result.replace('\\', "\\\\").replace('"', "\\\""));
        outer.push_str("\" ");
    }
}
fn inventory_fields(tree: &roxmltree::Document<'_>, urls: &mut Vec<Arc<str>>) {
    // Complex fields nest and may span paragraphs. Each open field collects
    // its instruction and, after the separator, its cached result.
    let mut open: Vec<(String, Option<String>)> = vec![];
    let mut overflow = 0usize;
    let mut loose = String::new();
    for n in tree.descendants().filter(|n| n.is_element()) {
        match tag(n) {
            "fldSimple" => {
                record_field(attr(n, "instr"), !open.is_empty(), urls);
                // Inside the instruction of a complex field, the result of a
                // simple field is an argument of the outer one.
                if let Some((outer, None)) = open.last_mut() {
                    let mut result = String::new();
                    for t in n.descendants().filter(|t| tag(*t) == "t") {
                        if result.len() < 4096 {
                            result.push_str(t.text().unwrap_or_default())
                        }
                    }
                    argument(outer, &result)
                }
            }
            "instrText" => {
                let text = n.text().unwrap_or_default();
                match open.last_mut() {
                    Some((instruction, None)) => instruction.push_str(text),
                    _ => loose.push_str(text),
                }
            }
            "t" => {
                if let Some((_, Some(result))) = open.last_mut() {
                    if result.len() < 4096 {
                        result.push_str(n.text().unwrap_or_default())
                    }
                }
            }
            "fldChar" => match attr(n, "fldCharType") {
                "begin" if open.len() < 64 => open.push(Default::default()),
                "begin" => overflow += 1,
                "separate" => {
                    if let Some((_, result)) = open.last_mut() {
                        result.get_or_insert_default();
                    }
                }
                "end" if overflow > 0 => overflow -= 1,
                "end" => {
                    let Some((instruction, result)) = open.pop() else {
                        continue;
                    };
                    record_field(&instruction, !open.is_empty(), urls);
                    // The result of an inner field is an argument of the outer one.
                    if let (Some((outer, None)), Some(result)) = (open.last_mut(), result) {
                        argument(outer, &result)
                    }
                }
                _ => (),
            },
            _ => (),
        }
    }
    record_field(&loose, false, urls);
    while let Some((instruction, _)) = open.pop() {
        record_field(&instruction, !open.is_empty(), urls)
    }
}
/// The main part named by the package relationships, if they name one. The
/// relationships are read and dropped here, before anything else is parsed.
pub(crate) fn main_part(parts: &Parts) -> Result<Option<String>> {
    let mut allowance = package::PART;
    let Some(data) = parts.get("_rels/.rels") else {
        return Ok(None);
    };
    let (bytes, _) = package::bounded_xml(data, &mut allowance)?;
    let tree = xml(&bytes)?;
    let target = tree
        .descendants()
        .find(|n| {
            tag(*n) == "Relationship"
                && attr(*n, "Type").ends_with("/officeDocument")
                && !attr(*n, "TargetMode").eq_ignore_ascii_case("External")
                && classify_link(attr(*n, "Target")) == LinkScheme::Relative
        })
        .map(|n| {
            attr(n, "Target")
                .trim_start_matches('/')
                .trim_start_matches("./")
                .to_owned()
        });
    Ok(target)
}
pub fn parse(bytes: &[u8]) -> Result<Document> {
    if crate::is_compound_file(bytes) {
        return crate::legacy::parse(bytes);
    }
    if bytes.starts_with(b"{\\rtf") {
        let mut doc = crate::rtf::read(bytes)?;
        doc.format = crate::DocumentFormat::RichText;
        return Ok(doc);
    }
    if crate::flat::matches(bytes) {
        return crate::flat::read(bytes);
    }
    let (mut doc, _) = parse_inner(bytes, false)?;
    if doc.directed_runs {
        doc.origin = Some(Origin(bytes.into()))
    } else {
        doc.odt_origin = Some(Origin(bytes.into()))
    }
    Ok(doc)
}
/// The document with where its text came from.
pub(crate) fn parse_traced(bytes: &[u8]) -> Result<(Document, Trace)> {
    parse_inner(bytes, true)
}
fn parse_inner(bytes: &[u8], record_trace: bool) -> Result<(Document, Trace)> {
    let parts = unpack(bytes)?;
    let target = main_part(&parts)?;
    let path = target.unwrap_or_else(|| {
        if parts.contains_key("word/document.xml") {
            "word/document.xml".to_owned()
        } else {
            "content.xml".to_owned()
        }
    });
    let path = path.as_str();
    let word = path != "content.xml";
    let primary_name = part_rels(path);
    // Every parsed tree alive at one time is charged to one total. The main
    // part, the style parts and the main relationships are held until the
    // end. The notes, the comments, the headers and the other relationship
    // parts are read one at a time beside them, from what the held parts
    // left and a reserve kept back for them.
    let mut budget = package::MAIN;
    let (bounded, truncated) =
        package::bounded_xml(parts.get(path).ok_or("missing document")?, &mut budget)?;
    budget += package::SHARED - package::RESERVE - package::MAIN;
    let main = xml(&bounded)?;
    if tag(main.root_element()) != if word { "document" } else { "document-content" } {
        return Err("wrong root");
    }
    let body = child(main.root_element(), "body").ok_or("missing body")?;
    let mut reader = Reader {
        word,
        directory: directory(path),
        parts: parts.clone(),
        record_trace,
        ..Default::default()
    };
    reader.doc.truncated = truncated;
    reader.doc.directed_runs = word;
    if !word {
        let template = parts
            .get("mimetype")
            .is_some_and(|kind| kind.trim_ascii().ends_with(b"-template"));
        reader.doc.format = if template {
            crate::DocumentFormat::OpenDocumentTemplate
        } else {
            crate::DocumentFormat::OpenDocument
        }
    }
    if matches!(path, "word/document.xml" | "content.xml") {
        match crate::properties::read(&parts, word, &mut reader.doc.field_properties) {
            Ok(p) => reader.doc.properties = p,
            // Keep editing the document possible, but do not claim that a
            // package we could not inspect was scrubbed successfully.
            Err(_) => reader.doc.properties_unreadable = true,
        }
    }
    if word && path == "word/document.xml" && crate::write::legacy_nosos(&parts) {
        reader.default.spacing = crate::edit::NEW_DOCUMENT_SPACING;
    }
    if word {
        inventory_fields(&main, &mut reader.doc.external);
    }
    let allowed = budget.min(package::AUX);
    let mut aux = allowed;
    let primary_bytes = parts
        .get(&primary_name)
        .filter(|_| word)
        .map(|data| package::bounded_xml(data, &mut aux))
        .transpose()?;
    let primary = primary_bytes
        .as_ref()
        .map(|(bytes, truncated)| {
            reader.doc.truncated |= truncated;
            xml(bytes)
        })
        .transpose()?;
    if let Some(rels) = &primary {
        for n in rels.descendants().filter(|n| tag(*n) == "Relationship") {
            reader.metadata(n)
        }
    }
    let mut extra_bytes = vec![];
    for name in [
        "word/styles.xml",
        "word/settings.xml",
        "word/numbering.xml",
        "styles.xml",
    ] {
        if word == name.starts_with("word/") {
            let data = if name == "word/settings.xml" {
                crate::patch::settings(&parts)
            } else {
                parts.get(name).map(|bytes| bytes.as_ref())
            };
            if let Some(data) = data {
                let (prefix, truncated) = package::bounded_xml(data, &mut aux)?;
                reader.doc.truncated |= truncated;
                extra_bytes.push(prefix)
            }
        }
    }
    budget -= allowed - aux;
    let extras = extra_bytes
        .iter()
        .map(|bytes| xml(bytes))
        .collect::<Result<Vec<_>>>()?;
    // What one part read beside the held ones may take.
    let spare = (budget + package::RESERVE).min(package::PART);
    if !word {
        reader.doc.track_changes = child(body, "text")
            .and_then(|t| child(t, "tracked-changes"))
            .is_some_and(|n| on(attr(n, "track-changes")));
    }
    if word {
        let settings = extras
            .iter()
            .map(|tree| tree.root_element())
            .find(|root| tag(*root) == "settings");
        reader.doc.track_changes = settings
            .and_then(|s| s.children().find(|n| tag(*n) == "trackRevisions"))
            .is_some_and(|n| on(attr(n, "val")));
        if let Some(s) = settings {
            reader.doc.section.notes =
                crate::scholar::read_notes(s, crate::scholar::default_notes());
        }
        let part = primary
            .iter()
            .flat_map(|rels| rels.descendants())
            .find(|n| tag(*n) == "Relationship" && attr(*n, "Type").ends_with("/theme"))
            .map(|n| package::part_path(&reader.directory, attr(n, "Target")))
            .and_then(|name| parts.get(&name));
        reader.theme = Arc::new(read_theme(part.map(|p| &**p), settings, spare));
        reader.doc.theme_colors = reader.theme.choices().into();
        let compat = settings.and_then(|s| child(s, "compat"));
        let old = compat.and_then(|c| child(c, "doNotUseHTMLParagraphAutoSpacing"));
        if old.is_some_and(|v| on(attr(v, "val"))) {
            reader.doc.gap = Gap::Both
        }
        let mode = compat
            .into_iter()
            .flat_map(|c| c.children())
            .find(|c| tag(*c) == "compatSetting" && attr(*c, "name") == "compatibilityMode");
        if let Some(settings) = settings {
            let switch = |key| {
                compat
                    .and_then(|c| child(c, key))
                    .is_some_and(|n| on(attr(n, "val")))
            };
            let spacing = child(settings, "characterSpacingControl")
                .or_else(|| compat.and_then(|c| child(c, "characterSpacingControl")));
            use nosos_text::CharacterSpacing;
            reader.doc.compat = Compatibility {
                mode: mode.and_then(|m| attr(m, "val").parse().ok()),
                underline_trailing_spaces: switch("ulTrailSpace"),
                shape_layout_like_ww8: switch("shapeLayoutLikeWW8"),
                do_not_expand_shift_return: switch("doNotExpandShiftReturn"),
                balance_widths: switch("balanceSingleByteDoubleByteWidth"),
                character_spacing: spacing.map(|n| match attr(n, "val") {
                    "compressPunctuation" => CharacterSpacing::Punctuation,
                    "compressPunctuationAndJapaneseKana" => CharacterSpacing::PunctuationAndKana,
                    _ => CharacterSpacing::Natural,
                }),
            };
            reader.doc.hyphenation = Hyphenation {
                automatic: child(settings, "autoHyphenation").map(|n| on(attr(n, "val"))),
                limit: value(settings, "consecutiveHyphenLimit").parse().ok(),
                zone: value(settings, "hyphenationZone").parse().ok(),
            };
            tracing::debug!(compat=?reader.doc.compat,hyphenation=?reader.doc.hyphenation,"read Word layout settings");
        }
        reader.doc.space_after_break =
            mode.is_none_or(|m| attr(m, "val").parse::<u32>().is_ok_and(|v| v < 15));
    } else {
        // Writers of ODF say so when only the larger of the two counts.
        let larger = parts.get("settings.xml").is_some_and(|data| {
            let mut allowance = spare;
            let Ok((bytes, _)) = package::bounded_xml(data, &mut allowance) else {
                return false;
            };
            xml(&bytes).is_ok_and(|tree| {
                tree.descendants()
                    .filter(|n| attr(*n, "name") == "AddParaTableSpacing")
                    .any(|n| n.text() == Some("false"))
            })
        });
        if !larger {
            reader.doc.gap = Gap::Both
        }
    }
    for tree in extras.iter().chain(std::iter::once(&main)) {
        for n in tree.descendants().filter(|n| n.is_element()) {
            if tag(n) != "Relationship" {
                reader.metadata(n)
            }
        }
    }
    // The text starts on the first master page. The layouts of other pages can
    // stand after its own in the file, and the last one read is not the first.
    let first_page = extras
        .iter()
        .chain(std::iter::once(&main))
        .filter(|_| !word)
        .flat_map(|tree| tree.descendants())
        .find(|n| tag(*n) == "master-page")
        .and_then(|master| reader.layouts.get(attr(master, "page-layout-name")))
        .and_then(|layout| child(*layout, "page-layout-properties"))
        .map(|props| match attr(props, "writing-mode") {
            "" | "page" => None,
            mode => Some(mode.starts_with("rl")),
        });
    if let Some(rtl) = first_page {
        reader.doc.section.rtl = rtl;
        tracing::debug!(?rtl, "read the direction of the first page");
    }
    if word {
        let own = extras
            .iter()
            .position(|tree| tag(tree.root_element()) == "styles");
        let text = own.map(|i| String::from_utf8_lossy(&extra_bytes[i]));
        let styles = styles::Styles::of(&mut reader, text.as_deref().unwrap_or_default());
        reader.doc.styles = Some(Arc::new(styles));
        // Picture bullets keep their pictures, which the numbering part's own
        // relationships name.
        if let Some(numbering) = extras
            .iter()
            .map(|tree| tree.root_element())
            .find(|root| tag(*root) == "numbering")
        {
            let mut allowance = spare;
            let rels_bytes = parts
                .get(&part_rels("word/numbering.xml"))
                .map(|data| package::bounded_xml(data, &mut allowance))
                .transpose()?;
            let rels = rels_bytes
                .as_ref()
                .map(|(bytes, _)| xml(bytes))
                .transpose()?;
            reader.doc.picture_bullets = crate::numbering::picture_bullets(
                numbering,
                rels.as_ref().map(|r| r.root_element()),
                &parts,
            );
        }
        for (name, data) in &parts {
            if name.ends_with(".rels") && name != &primary_name {
                let mut allowance = spare;
                let (bytes, truncated) = package::bounded_xml(data, &mut allowance)?;
                reader.doc.truncated |= truncated;
                let rels = xml(&bytes)?;
                for n in rels.descendants().filter(|n| tag(*n) == "Relationship") {
                    if attr(n, "TargetMode").eq_ignore_ascii_case("External")
                        || classify_link(attr(n, "Target")) != LinkScheme::Relative
                    {
                        reader.doc.external.push(attr(n, "Target").into());
                    }
                }
            }
        }
    }
    if word {
        reader.unwritable = crate::controls::unwritable(&parts, main.root_element());
    }
    reader.main = word;
    reader.in_text = true;
    let read = reader.comment_ranges(main.root_element());
    if let Err(e) = read.and_then(|()| reader.body(body)) {
        if e == "document work limit" {
            reader.doc.truncated = true
        } else {
            return Err(e);
        }
    }
    (reader.main, reader.in_text) = (false, false);
    // The places of controls in the parts after this are others.
    reader.unwritable.clear();
    reader.comment_edges.clear();
    reader.comments_here.clear();
    reader.commented_here = None;
    if word {
        if let Some(last) = child(body, "sectPr") {
            reader.doc.section = reader.section(last)
        } else {
            let mut last = Section {
                even: reader.doc.section.even,
                notes: reader.doc.section.notes.clone(),
                ..Default::default()
            };
            reader.inherit(&mut last);
            reader.doc.section = last
        }
    }
    if word {
        reader.doc.design.paper =
            child(main.root_element(), "background").and_then(|n| color(attr(n, "color")));
        reader.doc.design.border = main
            .descendants()
            .find(|n| tag(*n) == "pgBorders")
            .and_then(|n| {
                n.children()
                    .find(|e| e.is_element() && !matches!(attr(*e, "val"), "nil" | "none"))
            })
            .map(|e| color(attr(e, "color")).unwrap_or([0; 3]));
    }
    let refs: std::collections::HashSet<_> = reader
        .doc
        .sections
        .iter()
        .map(|(_, s)| s)
        .chain(std::iter::once(&reader.doc.section))
        .flat_map(|s| s.headers.iter().chain(&s.footers))
        .flatten()
        .cloned()
        .collect();
    // The comment each paragraph id is of, which is how threads name them.
    let mut said: HashMap<String, Arc<str>> = HashMap::new();
    for (name, data) in &parts {
        let running = refs.contains(name);
        let comments = name == "word/comments.xml";
        if word
            && name.ends_with(".xml")
            && (running || comments || name == "word/footnotes.xml" || name == "word/endnotes.xml")
        {
            reader.rels.clear();
            reader.insertions.clear();
            reader.format_changes.clear();
            reader.shapetypes.clear();
            reader.directory = directory(name);
            if let Some(data) = parts.get(&part_rels(name)) {
                let mut allowance = spare;
                let (bytes, truncated) = package::bounded_xml(data, &mut allowance)?;
                reader.doc.truncated |= truncated;
                let rels = xml(&bytes)?;
                for n in rels.descendants().filter(|x| tag(*x) == "Relationship") {
                    let target = attr(n, "Target");
                    let external = attr(n, "TargetMode").eq_ignore_ascii_case("External")
                        || classify_link(target) != LinkScheme::Relative;
                    reader
                        .rels
                        .insert(attr(n, "Id").into(), (target.into(), external));
                }
            }
            // The relationships of this part were dropped above.
            let mut allowance = spare;
            let (prefix, truncated) = package::bounded_xml(data, &mut allowance)?;
            reader.doc.truncated |= truncated;
            let tree = xml(&prefix)?;
            if running && reader.doc.design.watermark.is_none() {
                for shape in tree.descendants().filter(|n| is_watermark(*n)) {
                    if let Some(t) = shape.descendants().find(|n| tag(*n) == "textpath") {
                        reader.doc.design.watermark =
                            Some(Watermark::Text(attr(t, "string").into()));
                    } else if let Some(img) = shape.descendants().find(|n| tag(*n) == "imagedata") {
                        if let Some((path, false)) = reader.rels.get(attr(img, "id")) {
                            let key = path.strip_prefix('/').map_or_else(
                                || format!("{}{path}", reader.directory),
                                str::to_owned,
                            );
                            reader.doc.design.watermark =
                                parts.get(&key).cloned().map(Watermark::Picture);
                        }
                    }
                    if reader.doc.design.watermark.is_some() {
                        break;
                    }
                }
            }
            reader.doc.has_revisions |= tree
                .descendants()
                .any(|n| matches!(tag(n), "ins" | "del" | "moveTo" | "moveFrom"));
            reader.doc.unsupported_revisions |= tree.descendants().any(|n| {
                (matches!(tag(n), "ins" | "del" | "moveTo" | "moveFrom")
                    || tag(n).ends_with("Change"))
                    && (running || unsupported_revision(n))
            });
            inventory_fields(&tree, &mut reader.doc.external);
            let mut nodes = vec![];
            if running {
                let text = reader.running_story(tree.root_element(), name)?;
                reader.doc.running.insert(name.clone(), text);
                continue;
            }
            reader.auxiliary(tree.root_element(), &mut nodes, false);
            for n in nodes {
                if n.ancestors()
                    .any(|a| matches!(attr(a, "type"), "separator" | "continuationSeparator"))
                {
                    continue;
                }
                let mut p = match reader.paragraph(n) {
                    Ok(p) => p,
                    Err("document work limit") => {
                        reader.doc.truncated = true;
                        break;
                    }
                    Err(e) => return Err(e),
                };
                {
                    let id = n
                        .ancestors()
                        .find(|a| matches!(tag(*a), "comment" | "footnote" | "endnote"))
                        .map_or("", |a| attr(a, "id"));
                    if comments {
                        let own: Arc<str> = id.into();
                        if let Some(note) = n.ancestors().find(|a| tag(*a) == "comment") {
                            reader
                                .doc
                                .comment_info
                                .entry(own.clone())
                                .or_insert_with(|| review::CommentInfo {
                                    author: attr(note, "author").into(),
                                    date: attr(note, "date").into(),
                                    initials: attr(note, "initials").into(),
                                    ..Default::default()
                                });
                        }
                        if !attr(n, "paraId").is_empty() {
                            said.insert(attr(n, "paraId").to_owned(), own.clone());
                        }
                        p.format.commented = Some(Arc::new(review::Commented {
                            reference: Some(own),
                            ..Default::default()
                        }));
                    } else {
                        p.format.numbered_note = name == "word/footnotes.xml"
                            && n.descendants()
                                .any(|x| tag(x) == "pStyle" && attr(x, "val") == "NososFootnote");
                        // The tab after the number, in the first paragraph.
                        if p.format.numbered_note
                            && n.prev_siblings().skip(1).all(|s| tag(s) != "p")
                            && p.runs.first().is_some_and(|r| r.text == "\t")
                        {
                            p.runs.remove(0);
                        }
                        p.format.note = Some(if name == "word/endnotes.xml" {
                            format!("end:{id}").into()
                        } else {
                            id.into()
                        });
                    }
                    p.runs.insert(
                        0,
                        Run {
                            text: format!("[{id}] "),
                            format: Format::default(),
                            picture: None,
                        },
                    );
                }
                if name == "word/endnotes.xml" {
                    reader.doc.endnotes.push(p)
                } else if comments {
                    reader.doc.comments.push(p)
                } else {
                    reader.doc.footnotes.push(p)
                }
            }
        }
    }
    if let Some(data) = parts
        .get("word/commentsExtended.xml")
        .filter(|_| word && !said.is_empty())
    {
        let mut allowance = spare;
        let (bytes, truncated) = package::bounded_xml(data, &mut allowance)?;
        reader.doc.truncated |= truncated;
        let tree = xml(&bytes)?;
        for n in tree.descendants().filter(|n| tag(*n) == "commentEx") {
            let Some(id) = said.get(attr(n, "paraId")) else {
                continue;
            };
            if let Some(info) = reader.doc.comment_info.get_mut(id) {
                info.resolved = matches!(attr(n, "done"), "1" | "true" | "on");
                info.parent = said
                    .get(attr(n, "paraIdParent"))
                    .filter(|parent| *parent != id && !attr(n, "paraIdParent").is_empty())
                    .cloned();
            }
        }
    }
    if !word {
        for t in &extras {
            if let Some(p) = t
                .descendants()
                .find(|n| tag(*n) == "page-layout-properties")
            {
                reader.doc.design.paper = color(attr(p, "background-color"));
                reader.doc.design.border = attr(p, "border").split_whitespace().find_map(color);
            }
            let mark = |n: Node<'_>| {
                matches!(tag(n), "frame" | "custom-shape")
                    && ["Watermark", "PowerPlusWaterMarkObject"]
                        .iter()
                        .any(|prefix| attr(n, "name").starts_with(*prefix))
            };
            for frame in t.descendants().filter(|n| mark(*n)) {
                if let Some(img) = frame.descendants().find(|n| tag(*n) == "image") {
                    reader.doc.design.watermark = parts
                        .get(attr(img, "href"))
                        .cloned()
                        .map(Watermark::Picture);
                } else if let Some(text) = frame.descendants().find(|n| tag(*n) == "p") {
                    let label: String = text
                        .descendants()
                        .filter(|n| n.is_text())
                        .filter_map(|n| n.text())
                        .collect();
                    reader.doc.design.watermark = Some(Watermark::Text(label.into()));
                }
            }
            for root in t.descendants().filter(|n| {
                matches!(
                    tag(*n),
                    "header"
                        | "footer"
                        | "header-first"
                        | "footer-first"
                        | "header-left"
                        | "footer-left"
                )
            }) {
                let kind = tag(root);
                let master = root
                    .ancestors()
                    .find(|n| tag(*n) == "master-page")
                    .map_or("", |n| attr(n, "name"));
                let own = format!("odt/{kind}/{master}");
                if refs.contains(&own) {
                    let text = reader.running_story(root, &own)?;
                    reader.doc.running.insert(own, text);
                    continue;
                }
                let key = format!("odt:{kind}");
                let text = reader.running_story(root, &key)?;
                let header = kind.starts_with("header");
                let section = &mut reader.doc.section;
                let which = if kind.ends_with("-first") {
                    section.first = true;
                    1
                } else if kind.ends_with("-left") {
                    section.even = true;
                    2
                } else {
                    if header {
                        reader.doc.header = text.clone()
                    } else {
                        reader.doc.footer = text.clone()
                    }
                    if !reader.doc.running_blocks.contains_key(&key) {
                        continue;
                    }
                    0
                };
                let refs = if header {
                    &mut section.headers
                } else {
                    &mut section.footers
                };
                refs[which].get_or_insert_with(|| key.clone());
                for (_, other) in &mut reader.doc.sections {
                    other.first |= section.first;
                    other.even |= section.even;
                    let refs = if header {
                        &mut other.headers
                    } else {
                        &mut other.footers
                    };
                    refs[which].get_or_insert_with(|| key.clone());
                }
                reader.doc.running.insert(key, text);
            }
        }
    }
    for p in &mut reader.doc.comments {
        for r in &mut p.runs {
            r.format.change = Some(Change::Comment);
            r.format.highlight = Some([255, 246, 187])
        }
    }
    // One entry for each target, in the order first met.
    let mut seen = std::collections::HashSet::new();
    reader.doc.external.retain(|url| seen.insert(url.clone()));
    reader.doc.undrawn = reader.undrawn;
    if reader.undrawn {
        let objects = std::mem::take(&mut reader.objects);
        let kept = crate::write::objects(&main, &parts, path, &objects);
        // One that is in a header, that is active or that needs a file outside
        // is counted and is not among them.
        let all: usize = reader.doc.undrawn_counts.iter().map(|(_, n)| n).sum();
        reader.doc.unpreserved_undrawn = kept.len() != all;
        reader.doc.preserved_objects = kept;
    }
    crate::edit::references::renumber(&mut reader.doc);
    if word {
        crate::scholar::renumber(&mut reader.doc, &mut reader.trace);
    }
    Ok((reader.doc, reader.trace))
}

/// The theme of a document. One that is missing, damaged or too large is left
/// out, and the plain fonts and colours beside its names are used.
fn read_theme(part: Option<&[u8]>, settings: Option<Node<'_>>, spare: usize) -> Theme {
    let mut allowance = spare;
    part.and_then(|data| package::bounded_xml(data, &mut allowance).ok())
        .filter(|(_, cut)| !cut)
        .and_then(|(bytes, _)| {
            let tree = xml(&bytes).ok()?;
            Some(Theme::read(tree.root_element(), settings))
        })
        .unwrap_or_default()
}

pub(crate) fn page_field_kind(instr: &str) -> Option<PageField> {
    let first = instr.split_whitespace().next()?;
    if first.eq_ignore_ascii_case("PAGE") {
        Some(PageField::Page)
    } else if first.eq_ignore_ascii_case("NUMPAGES") {
        Some(PageField::NumPages)
    } else if first.eq_ignore_ascii_case("SECTIONPAGES") {
        Some(PageField::SectionPages)
    } else {
        None
    }
}

fn classify_undrawn(n: Node<'_>) -> UndrawnKind {
    for d in n.descendants().filter(|d| d.is_element()) {
        let name = tag(d);
        if name == "chart" || attr(d, "uri").contains("chart") {
            return UndrawnKind::Chart;
        }
        if name == "relIds" || attr(d, "uri").contains("diagram") {
            return UndrawnKind::SmartArt;
        }
        if matches!(name, "oleObject" | "object") {
            return UndrawnKind::EmbeddedObject;
        }
    }
    for d in n.descendants().filter(|d| d.is_element()) {
        if matches!(
            tag(d),
            "wsp"
                | "wgp"
                | "shape"
                | "group"
                | "rect"
                | "oval"
                | "roundrect"
                | "line"
                | "polyline"
                | "curve"
                | "arc"
        ) {
            return UndrawnKind::Shape;
        }
    }
    UndrawnKind::Drawing
}

fn push_graphics(format: &mut Format, mut new: Vec<Graphic>, text_offset: usize, source_id: usize) {
    if new.is_empty() {
        return;
    }
    for g in &mut new {
        g.text_offset = text_offset;
        g.source_id = source_id;
    }
    let mut all = format
        .graphics
        .as_deref()
        .map_or_else(Vec::new, <[Graphic]>::to_vec);
    all.append(&mut new);
    format.graphics = Some(Arc::from(all));
}

/// Build a quiet placeholder for an undrawn `<w:drawing>` or `<w:pict>` when its extent is known.
fn undrawn_placeholder(n: Node<'_>, kind: UndrawnKind) -> Option<Graphic> {
    let extent = n.descendants().find(|x| tag(*x) == "extent");
    let (w, h) = if let Some(ext) = extent {
        let cx = num(attr(ext, "cx")).map(|x| x / 12700.)?;
        let cy = num(attr(ext, "cy")).map(|x| x / 12700.)?;
        (cx.clamp(12., 1024.), cy.clamp(12., 1024.))
    } else {
        // Check VML style width/height on a direct child element.
        let child_el = n.children().find(|c| c.is_element())?;
        let style = attr(child_el, "style");
        let mut w = None;
        let mut h = None;
        for part in style.split(';') {
            if let Some((k, v)) = part.split_once(':') {
                let k = k.trim();
                if k.eq_ignore_ascii_case("width") {
                    w = crate::vml::parse_css_length(v);
                } else if k.eq_ignore_ascii_case("height") {
                    h = crate::vml::parse_css_length(v);
                }
            }
        }
        (w?.clamp(12., 1024.), h?.clamp(12., 1024.))
    };
    let placement = if let Some(anchor) = n.descendants().find(|x| tag(*x) == "anchor") {
        let pos = |dir: &str| {
            child(anchor, dir)
                .and_then(|v| child(v, "posOffset"))
                .and_then(|v| v.text())
                .and_then(num)
                .unwrap_or(0.)
                / 12700.
        };
        let ref_x = match child(anchor, "positionH").map_or("", |v| attr(v, "relativeFrom")) {
            "page" => AnchorRef::Page,
            _ => AnchorRef::Margin,
        };
        let ref_y = match child(anchor, "positionV").map_or("", |v| attr(v, "relativeFrom")) {
            "page" => AnchorRef::Page,
            "margin" => AnchorRef::Margin,
            "line" => AnchorRef::Line,
            _ => AnchorRef::Paragraph,
        };
        GraphicPlacement::Anchored {
            x: pos("positionH"),
            y: pos("positionV"),
            ref_x,
            ref_y,
            wrap: if child(anchor, "wrapTopAndBottom").is_some() {
                WrapMode::TopAndBottom
            } else {
                WrapMode::None
            },
            wrap_top: 0.,
            wrap_bottom: 0.,
            behind: attr(anchor, "behindDoc") == "1",
        }
    } else {
        GraphicPlacement::Inline
    };
    Some(Graphic {
        width: w,
        height: h,
        placement,
        paths: vec![],
        textboxes: vec![],
        preserve_on_text_edit: true,
        placeholder: Some(kind),
        text_offset: 0,
        source_id: 0,
    })
}

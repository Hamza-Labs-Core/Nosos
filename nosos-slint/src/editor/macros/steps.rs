// SPDX-License-Identifier: MPL-2.0
//! What a quick macro is made of. The steps are a closed list of changes to
//! the look and the letters of text. None of them opens, saves, sends or runs
//! anything, and a step that is not in the list cannot be read from a file.
use super::super::{fonts, inks, styles};
use crate::matching::Query;
use nosos_core::edit::TextTool;

/// The first line of the file.
const HEADER: &str = "nosos-macros 1";
/// A file with more than this was not written here.
pub(super) const MOST_MACROS: usize = 100;
pub(super) const MOST_STEPS: usize = 200;
const MOST_NAME: usize = 60;
const MOST_TEXT: usize = 1000;

/// What can stand after the name of a step.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Nothing,
    /// From the first to the last.
    Number(i16, i16),
    Percent,
    Size,
    Font,
    /// A colour, or this word.
    Ink(&'static str),
    Line,
    Case,
    List,
    Heading,
    Style,
    Tool,
}

/// Every step that sets something: its name, what follows, and what it is
/// called in English and in Arabic.
#[rustfmt::skip]
const KNOWN: &[(&str, Kind, &str, &str)] = &[
    ("font", Kind::Font, "Font", "الخط"),
    ("font-latin", Kind::Font, "Font of Latin text", "خط النص اللاتيني"),
    ("font-arabic", Kind::Font, "Font of Arabic text", "خط النص العربي"),
    ("size", Kind::Size, "Size", "الحجم"),
    ("size-latin", Kind::Size, "Size of Latin text", "حجم النص اللاتيني"),
    ("size-arabic", Kind::Size, "Size of Arabic text", "حجم النص العربي"),
    ("larger", Kind::Nothing, "Larger text by 1 pt", "تكبير النص نقطة واحدة"),
    ("smaller", Kind::Nothing, "Smaller text by 1 pt", "تصغير النص نقطة واحدة"),
    ("ink", Kind::Ink("auto"), "Text color", "لون النص"),
    ("highlight", Kind::Ink("none"), "Highlight color", "لون تمييز النص"),
    ("underline-style", Kind::Line, "Underline", "التسطير"),
    ("underline-color", Kind::Ink("auto"), "Underline color", "لون التسطير"),
    ("letter-spacing", Kind::Number(-100, 100), "Letter spacing in points", "تباعد الأحرف بالنقاط"),
    ("text-scale", Kind::Percent, "Horizontal scale in percent", "العرض الأفقي بالمئة"),
    ("kerning", Kind::Number(0, 1638), "Kerning from this size", "تقنين الأحرف بدءًا من حجم"),
    ("position", Kind::Number(-200, 200), "Height over the line in points", "الارتفاع عن السطر بالنقاط"),
    ("raise", Kind::Nothing, "Raise text by 1 pt", "رفع النص نقطة واحدة"),
    ("lower", Kind::Nothing, "Lower text by 1 pt", "خفض النص نقطة واحدة"),
    ("start", Kind::Nothing, "Align start", "محاذاة إلى البداية"),
    ("center", Kind::Nothing, "Center", "توسيط"),
    ("end-align", Kind::Nothing, "Align end", "محاذاة إلى النهاية"),
    ("justify", Kind::Nothing, "Justify", "ضبط النص"),
    ("rtl", Kind::Nothing, "Right to left", "من اليمين إلى اليسار"),
    ("ltr", Kind::Nothing, "Left to right", "من اليسار إلى اليمين"),
    ("spacing", Kind::Number(0, 132), "Line spacing", "تباعد الأسطر"),
    ("indent", Kind::Nothing, "Increase indent", "زيادة المسافة البادئة"),
    ("outdent", Kind::Nothing, "Decrease indent", "إنقاص المسافة البادئة"),
    ("list", Kind::List, "List", "القائمة"),
    ("style", Kind::Style, "Style", "النمط"),
    ("heading", Kind::Heading, "Style", "النمط"),
    ("clear-format", Kind::Nothing, "Clear formatting", "مسح التنسيق"),
    ("clear-characters", Kind::Nothing, "Clear character formatting", "مسح تنسيق الأحرف"),
    ("clear-paragraphs", Kind::Nothing, "Clear paragraph formatting", "مسح تنسيق الفقرات"),
    ("clear-all", Kind::Nothing, "Clear all formatting", "مسح كل التنسيق"),
    ("change-case", Kind::Case, "Change case", "تغيير حالة الأحرف"),
    ("text-tool", Kind::Tool, "Clean up text", "تنظيف النص"),
];

/// Every step that is on or off.
#[rustfmt::skip]
const SWITCHES: &[(&str, &str, &str)] = &[
    ("bold", "Bold", "غامق"),
    ("italic", "Italic", "مائل"),
    ("underline", "Underline", "تسطير"),
    ("strike", "Strikethrough", "يتوسطه خط"),
    ("superscript", "Superscript", "مرتفع"),
    ("subscript", "Subscript", "منخفض"),
    ("caps", "All capitals", "أحرف لاتينية كبيرة"),
    ("small-caps", "Small capitals", "أحرف لاتينية كبيرة مصغّرة"),
];

/// Words that can follow a step, in English and in Arabic.
#[rustfmt::skip]
const WORDS: &[(Kind, &str, &str, &str)] = &[
    (Kind::Line, "none", "None", "بلا تسطير"),
    (Kind::Line, "single", "Single", "مفرد"),
    (Kind::Line, "double", "Double", "مزدوج"),
    (Kind::Line, "dotted", "Dotted", "منقّط"),
    (Kind::Line, "dash", "Dashed", "متقطّع"),
    (Kind::Line, "wave", "Wavy", "متموّج"),
    (Kind::Line, "thick", "Thick", "سميك"),
    (Kind::Line, "words", "Words only", "الكلمات فقط"),
    (Kind::Case, "sentence", "Sentence case", "حالة الجملة"),
    (Kind::Case, "lower", "lowercase", "أحرف صغيرة"),
    (Kind::Case, "upper", "UPPERCASE", "أحرف كبيرة"),
    (Kind::Case, "words", "Capitalize Each Word", "تكبير أول حرف من كل كلمة"),
    (Kind::Case, "toggle", "tOGGLE cASE", "عكس حالة الأحرف"),
    (Kind::List, "", "None", "بلا قائمة"),
    (Kind::List, "bullet", "Bulleted", "نقطية"),
    (Kind::List, "decimal", "Numbered", "مرقّمة"),
    (Kind::Tool, "tashkeel-add", "Mark common words", "تشكيل الكلمات الشائعة"),
    (Kind::Tool, "tashkeel-remove", "Remove vowel marks", "إزالة التشكيل"),
    (Kind::Tool, "tatweel-remove", "Remove kashida (tatweel)", "إزالة الكشيدة"),
    (Kind::Tool, "spaces", "Remove extra spaces", "إزالة المسافات الزائدة"),
    (Kind::Tool, "punctuation", "Fix Arabic punctuation", "تصحيح علامات الترقيم العربية"),
];

fn word(
    kind: Kind,
    value: &str,
) -> Option<&'static (Kind, &'static str, &'static str, &'static str)> {
    WORDS
        .iter()
        .find(|(k, own, ..)| *k == kind && *own == value)
}

/// Whether this can follow a step of that kind.
fn fits(kind: Kind, value: &str) -> bool {
    match kind {
        Kind::Nothing => value.is_empty(),
        // Nothing is in no range, and neither is what is no number.
        Kind::Number(least, most) => value
            .parse::<f32>()
            .is_ok_and(|n| (f32::from(least)..=f32::from(most)).contains(&n)),
        Kind::Percent => value.parse::<u16>().is_ok_and(|n| (1..=600).contains(&n)),
        Kind::Size => value.parse::<f32>().is_ok() && fonts::typed_size(value).is_ok(),
        Kind::Font => fonts::is_font_name(value),
        Kind::Ink(own) => value == own || value.len() == 6 && inks::read(value).is_some(),
        Kind::Tool => TextTool::named(value).is_some(),
        Kind::Line | Kind::Case | Kind::List => word(kind, value).is_some(),
        Kind::Heading => value.parse::<u8>().is_ok_and(|level| level <= 6),
        Kind::Style => {
            value.starts_with(['+', '='])
                && value.chars().count() <= MOST_TEXT
                && !value.contains(char::is_control)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// A step of the list, with what follows its name.
    Set(&'static str, String),
    /// On or off, however the text was before.
    Switch(&'static str, bool),
    /// Replace all of it in the document.
    Replace {
        find: String,
        with: String,
        exact: bool,
        whole: bool,
    },
}

impl Step {
    pub fn set(name: &str, value: &str) -> Option<Self> {
        let known = KNOWN.iter().find(|(own, ..)| *own == name);
        let (name, kind, ..) = known?;
        // What comes with a command that needs nothing says nothing.
        let value = if *kind == Kind::Nothing { "" } else { value };
        fits(*kind, value).then(|| Self::Set(name, value.to_owned()))
    }

    pub fn switch(name: &str, on: bool) -> Option<Self> {
        let known = SWITCHES.iter().find(|(own, ..)| *own == name);
        known.map(|(name, ..)| Self::Switch(name, on))
    }

    pub fn replace(find: &str, with: &str, exact: bool, whole: bool) -> Option<Self> {
        let short = |text: &str| text.chars().count() <= MOST_TEXT;
        // Words of nothing but marks are found nowhere, unless they are exact.
        let finds = Query::new(find, exact, whole).is_some();
        (finds && short(find) && short(with)).then(|| Self::Replace {
            find: find.to_owned(),
            with: with.to_owned(),
            exact,
            whole,
        })
    }

    /// The line it is in a file.
    fn line(&self) -> String {
        match self {
            Self::Set(name, value) => format!("set\t{name}\t{}", escaped(value)),
            Self::Switch(name, on) => format!("switch\t{name}\t{}", if *on { "on" } else { "off" }),
            Self::Replace {
                find,
                with,
                exact,
                whole,
            } => format!(
                "replace\t{}\t{}\t{}\t{}",
                escaped(find),
                escaped(with),
                if *exact { "exact" } else { "similar" },
                if *whole { "whole" } else { "part" }
            ),
        }
    }

    fn read(line: &str) -> Option<Self> {
        let parts: Vec<&str> = line.split('\t').collect();
        let either = |word: &str, yes: &str, no: &str| {
            let on = word == yes;
            (on || word == no).then_some(on)
        };
        match parts.as_slice() {
            ["set", name, value] => {
                let value = unescaped(value)?;
                let step = Self::set(name, &value)?;
                // Nothing is passed over in a file.
                (step == Self::Set(step.name(), value)).then_some(step)
            }
            ["switch", name, on] => Self::switch(name, either(on, "on", "off")?),
            ["replace", find, with, exact, whole] => Self::replace(
                &unescaped(find)?,
                &unescaped(with)?,
                either(exact, "exact", "similar")?,
                either(whole, "whole", "part")?,
            ),
            _ => None,
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Set(name, _) | Self::Switch(name, _) => name,
            Self::Replace { .. } => "replace",
        }
    }

    /// What it does, for the user to read before playing it.
    pub fn told(&self, arabic: bool) -> String {
        let pick = |en: &'static str, ar: &'static str| if arabic { ar } else { en };
        // Names and words of the user keep their own direction.
        let own = |text: &str| format!("\u{2068}{text}\u{2069}");
        match self {
            Self::Set(name, value) => {
                let Some((_, kind, en, ar)) = KNOWN.iter().find(|(own, ..)| own == name) else {
                    return own(name);
                };
                let shown = match kind {
                    Kind::Nothing => return pick(en, ar).to_owned(),
                    Kind::Ink("none") if value == "none" => pick("None", "بلا لون").to_owned(),
                    Kind::Ink(_) if value == "auto" => pick("Automatic", "تلقائي").to_owned(),
                    Kind::Ink(_) => own(&format!("#{}", value.to_uppercase())),
                    Kind::Heading if value == "0" => own(&styles::called("Normal", arabic)),
                    Kind::Heading => own(&styles::called(&format!("heading {value}"), arabic)),
                    // The first letter says how the document knows it.
                    Kind::Style => own(&styles::called(value.get(1..).unwrap_or_default(), arabic)),
                    kind => match word(*kind, value) {
                        Some((_, _, en, ar)) => pick(en, ar).to_owned(),
                        None => own(value),
                    },
                };
                format!("{}: {shown}", pick(en, ar))
            }
            Self::Switch(name, on) => {
                let known = SWITCHES.iter().find(|(own, ..)| own == name);
                let label = known.map_or(*name, |(_, en, ar)| pick(en, ar));
                let on = if *on {
                    pick("on", "تشغيل")
                } else {
                    pick("off", "إيقاف")
                };
                format!("{label}: {on}")
            }
            Self::Replace {
                find,
                with,
                exact,
                whole,
            } => {
                let mut line = if with.is_empty() {
                    format!("{} {}", pick("Delete all:", "حذف كل:"), own(find))
                } else if arabic {
                    format!("استبدال الكل: {} ⟵ {}", own(find), own(with))
                } else {
                    format!("Replace all: {} ⟶ {}", own(find), own(with))
                };
                if *exact {
                    line += pick(" (exact letters)", " (مطابقة تامة للأحرف)");
                }
                if *whole {
                    line += pick(" (whole words)", " (كلمات كاملة)");
                }
                line
            }
        }
    }
}

/// On one line, with nothing in it that ends a part.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out += "\\\\",
            '\t' => out += "\\t",
            '\n' => out += "\\n",
            '\r' => out += "\\r",
            c => out.push(c),
        }
    }
    out
}

fn unescaped(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut letters = text.chars();
    while let Some(c) = letters.next() {
        out.push(match c {
            '\\' => match letters.next()? {
                '\\' => '\\',
                't' => '\t',
                'n' => '\n',
                'r' => '\r',
                _ => return None,
            },
            c => c,
        });
    }
    Some(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Macro {
    pub name: String,
    pub steps: Vec<Step>,
}

/// A name for a macro, as it is kept.
pub(super) fn good_name(name: &str) -> Option<String> {
    let name = name.trim();
    let fits = !name.is_empty() && name.chars().count() <= MOST_NAME;
    (fits && !name.contains(char::is_control)).then(|| name.to_owned())
}

/// All macros of the user.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Library {
    pub macros: Vec<Macro>,
    /// Lines that this version does not know, such as a macro of a newer one.
    /// They are not offered, and stay in the file.
    others: String,
}

impl Library {
    /// None when the file is something else.
    pub fn read(text: &str) -> Option<Self> {
        let mut all = Self::default();
        if text.trim().is_empty() {
            return Some(all);
        }
        let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
        if first.trim_end() != HEADER {
            return None;
        }
        let mut lines = rest.lines().peekable();
        while let Some(line) = lines.next() {
            let mut own = vec![line];
            while let Some(next) = lines.next_if(|line| !line.starts_with("macro\t")) {
                own.push(next);
            }
            match Self::one(&own).filter(|new| all.named(&new.name).is_none()) {
                Some(new) if all.macros.len() < MOST_MACROS => all.macros.push(new),
                _ => {
                    for line in own.iter().filter(|line| !line.trim().is_empty()) {
                        all.others += line;
                        all.others.push('\n');
                    }
                }
            }
        }
        Some(all)
    }

    fn one(lines: &[&str]) -> Option<Macro> {
        let (first, steps) = lines.split_first()?;
        let name = first.strip_prefix("macro\t")?;
        let steps = steps.iter().filter(|line| !line.trim().is_empty());
        let steps: Vec<Step> = steps.map(|line| Step::read(line)).collect::<Option<_>>()?;
        if steps.is_empty() || steps.len() > MOST_STEPS || good_name(name)? != name {
            return None;
        }
        let name = name.to_owned();
        Some(Macro { name, steps })
    }

    pub fn text(&self) -> String {
        let mut out = format!("{HEADER}\n");
        for one in &self.macros {
            out += &format!("macro\t{}\n", one.name);
            for step in &one.steps {
                out += &step.line();
                out.push('\n');
            }
        }
        out + &self.others
    }

    /// Capitals do not tell two names apart.
    pub fn named(&self, name: &str) -> Option<usize> {
        let small = name.trim().to_lowercase();
        self.macros
            .iter()
            .position(|one| one.name.to_lowercase() == small)
    }
}

/// Every kind of step, with every word that can follow it.
#[cfg(test)]
pub(super) fn every_step() -> Vec<Step> {
    let mut all = vec![];
    for (name, kind, ..) in KNOWN {
        let values: Vec<&str> = match kind {
            Kind::Nothing => vec![""],
            Kind::Number(..) => vec!["0", "1.5", "12"],
            Kind::Percent => vec!["1", "150"],
            Kind::Size => vec!["14", "10.5"],
            Kind::Font => vec!["Amiri", "Noto Naskh Arabic"],
            Kind::Ink(own) => vec![*own, "2686eb"],
            Kind::Heading => vec!["0", "6"],
            Kind::Style => vec!["+heading 1", "=MyStyle"],
            Kind::Line | Kind::Case | Kind::List | Kind::Tool => {
                let words = WORDS.iter().filter(|(k, ..)| k == kind);
                words.map(|(_, value, ..)| *value).collect()
            }
        };
        all.extend(values.iter().map(|value| Step::set(name, value).unwrap()));
    }
    for (name, ..) in SWITCHES {
        all.extend([true, false].map(|on| Step::switch(name, on).unwrap()));
    }
    all.push(Step::replace("a\tb\\n\n", "", true, false).unwrap());
    all.push(Step::replace("كتاب", "مصحف", false, true).unwrap());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_comes_back_from_a_file_and_is_told_in_both_languages() {
        let steps = every_step();
        let all = Library {
            macros: vec![Macro {
                name: "كل شيء 1".into(),
                steps: steps.clone(),
            }],
            others: String::new(),
        };
        assert_eq!(Library::read(&all.text()), Some(all.clone()));
        assert_eq!(Library::read(&all.text().replace('\n', "\r\n")), Some(all));
        for step in &steps {
            let [en, ar] = [false, true].map(|arabic| step.told(arabic));
            let arabic = |text: &str| text.chars().any(nosos_core::is_arabic);
            assert!(arabic(&ar), "{ar}");
            assert!(!arabic(&en) || matches!(step, Step::Replace { .. }), "{en}");
        }
        // Every tool has a name here.
        for (_, name) in TextTool::ALL {
            assert!(word(Kind::Tool, name).is_some(), "{name}");
        }
    }

    /// Nothing but the steps of the list, whatever a file says.
    #[test]
    fn a_file_cannot_bring_in_anything_else() {
        for line in [
            "",
            "run\tcalc.exe",
            "set\topen\tC:\\\\a.docx",
            "set\tlink\thttps://example.com",
            "set\tsave\t",
            "set\ttext\thello",
            "set\ttext-tool\trun",
            "set\tfont\t",
            "set\tfont\ta\\nb",
            "set\tsize\t0",
            "set\tsize\t99999",
            "set\tsize\t12 and more",
            "set\tspacing\tNaN",
            "set\tspacing\tinf",
            "set\tletter-spacing\t1e9",
            "set\tkerning\t-1",
            "set\ttext-scale\t0",
            "set\ttext-scale\t12.5",
            "set\tink\tred",
            "set\tink\tnone",
            "set\theading\t7",
            "set\tstyle\tNormal",
            "set\tchange-case\tcycle",
            "set\tcenter\tnow",
            "set\tcenter",
            "set\tfont\tbad\\x",
            "switch\tbold\tmaybe",
            "switch\thidden\ton",
            "switch\tbold\ton\ton",
            "replace\t\tb\texact\tpart",
            "replace\ta\tb\texact",
            "replace\ta\tb\tregex\tpart",
        ] {
            assert_eq!(Step::read(line), None, "{line:?}");
            let text = format!("{HEADER}\nmacro\tA\n{line}\n");
            assert!(Library::read(&text).unwrap().macros.is_empty(), "{line:?}");
        }
        let long = "a".repeat(MOST_TEXT + 1);
        assert_eq!(Step::replace(&long, "", false, false), None);
        assert_eq!(Library::read("MZ\u{0}\u{1}"), None);
        assert_eq!(Library::read("nosos-macros 2\nmacro\tA\n"), None);
    }

    #[test]
    fn a_macro_of_a_newer_version_stays_in_the_file() {
        let text = format!(
            "{HEADER}\nmacro\tNew\nset\tsparkle\t9\nmacro\tMine\nswitch\tbold\ton\nmacro\tmine\nswitch\tbold\toff\n"
        );
        let mut all = Library::read(&text).unwrap();
        assert_eq!(all.macros.len(), 1);
        assert_eq!(all.named(" MINE "), Some(0));
        all.macros[0].name = "Other".into();
        let again = all.text();
        for kept in [
            "macro\tNew\nset\tsparkle\t9\n",
            "macro\tmine\nswitch\tbold\toff\n",
        ] {
            assert!(again.contains(kept), "{again}");
        }
        assert!(again.contains("macro\tOther\nswitch\tbold\ton\n"));
    }

    #[test]
    fn a_name_is_short_and_on_one_line() {
        assert_eq!(good_name("  تقرير 1 "), Some("تقرير 1".into()));
        assert_eq!(
            good_name(&"س".repeat(MOST_NAME)),
            Some("س".repeat(MOST_NAME))
        );
        for bad in ["", "  ", "a\tb", "a\nb", &"س".repeat(MOST_NAME + 1)] {
            assert_eq!(good_name(bad), None, "{bad:?}");
        }
    }
}

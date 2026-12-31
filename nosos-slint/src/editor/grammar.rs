// SPDX-License-Identifier: MPL-2.0
//! What the grammar check knows, without a server: words that were typed
//! twice, forms that do not go together, and Arabic marks and letters. A rule
//! only speaks where the words beside it leave no other reading. What could be
//! right is left alone.
use super::*;
use nosos_core::is_arabic;
use nosos_spell::Language;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Rule {
    Repeated,
    Spacing,
    Agreement,
    Article,
    Confused,
    Hamza,
    TaMarbuta,
    Gender,
    Waw,
    Punctuation,
}
impl Rule {
    pub(super) fn label(self, ar: bool) -> &'static str {
        let (arabic, english) = match self {
            Self::Repeated => ("كلمة مكررة", "Repeated word"),
            Self::Spacing => ("المسافة حول علامة الترقيم", "Punctuation spacing"),
            Self::Agreement => ("المطابقة بين الفاعل والفعل", "Subject and verb agreement"),
            Self::Article => ("أداة التنكير a أو an", "“A” or “an”"),
            Self::Confused => ("كلمتان يُخلط بينهما", "Words that are often confused"),
            Self::Hamza => ("كتابة الهمزة", "Hamza spelling"),
            Self::TaMarbuta => ("التاء المربوطة والهاء", "Ta marbuta and ha"),
            Self::Gender => (
                "المطابقة بين اسم الإشارة والاسم",
                "Demonstrative and noun agreement",
            ),
            Self::Waw => ("واو العطف متصلة بما بعدها", "“Wa” joins the next word"),
            Self::Punctuation => ("علامة ترقيم عربية", "Arabic punctuation"),
        };
        if ar {
            arabic
        } else {
            english
        }
    }
}

#[derive(Debug)]
pub(super) struct Fix {
    pub range: Range<usize>,
    pub replacement: String,
    pub rule: Rule,
}

/// What was set aside in this window: whole rules, and words under one.
#[derive(Default)]
pub(super) struct Ignored {
    pub rules: Vec<Rule>,
    pub words: Vec<(Rule, String)>,
}
impl Ignored {
    pub(super) fn has(&self, rule: Rule, words: &str) -> bool {
        self.rules.contains(&rule) || self.words.iter().any(|(r, w)| *r == rule && w == words)
    }
}

struct Word {
    range: Range<usize>,
    /// Without vowel marks, in small letters.
    lower: String,
    arabic: bool,
    /// Only spaces are between it and the word before, of the same script.
    joined: bool,
    /// It begins a sentence.
    starts: bool,
}

const SPACES: [char; 2] = [' ', '\u{a0}'];

fn is_closer(c: char) -> bool {
    matches!(
        c,
        ')' | ']' | '}' | '"' | '\'' | '\u{2019}' | '\u{201d}' | '»'
    )
}
fn begins_sentence(before: &str) -> bool {
    let before = before.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '"' | '\u{201c}' | '\u{2018}' | '«' | '(' | '[')
    });
    before
        .chars()
        .next_back()
        .is_none_or(|c| matches!(c, '.' | '!' | '?' | '؟' | ':' | '…'))
}
fn words(p: &Paragraph, text: &str) -> Vec<Word> {
    let mut out: Vec<Word> = vec![];
    for (range, word, lang) in spelling::tagged(p, 0..text.len(), true) {
        let arabic = lang == Language::Arabic;
        let joined = out.last().is_some_and(|last| {
            let gap = text.get(last.range.end..range.start).unwrap_or_default();
            last.arabic == arabic && !gap.is_empty() && gap.trim_matches(SPACES).is_empty()
        });
        out.push(Word {
            starts: begins_sentence(&text[..range.start]),
            lower: crate::settings::dictionary_word(&word).to_lowercase(),
            range,
            arabic,
            joined,
        });
    }
    out
}

fn is_shouted(word: &str) -> bool {
    word.chars().count() > 1 && word.chars().all(char::is_uppercase)
}
/// A replacement in the capitals of what it replaces.
fn cased(old: &str, new: &str) -> String {
    let mut out = if old.contains('\u{2019}') {
        new.replace('\'', "\u{2019}")
    } else {
        new.to_owned()
    };
    let letters = || old.chars().filter(|c| c.is_alphabetic());
    if letters().count() > 1 && letters().all(char::is_uppercase) {
        out = out.to_uppercase();
    } else if letters().next().is_some_and(char::is_uppercase) {
        if let Some(first) = out.get_mut(..1) {
            first.make_ascii_uppercase();
        }
    }
    out
}

/// Words that are right when they come twice: "had had", "log in in time",
/// what Arabic repeats for stress or one by one, and names of father and son.
fn may_repeat(first: &str, second: &str, word: &Word) -> bool {
    let lower = word.lower.as_str();
    if lower.chars().count() == 1 && lower != "a" {
        return true;
    }
    if word.arabic {
        return lower.ends_with('ا')
            && !matches!(lower, "هذا" | "هنا" | "إذا" | "إلا" | "كما" | "بما")
            || lower.ends_with('ة') && !lower.starts_with("ال")
            || matches!(
                lower,
                "نعم"
                    | "لا"
                    | "أجل"
                    | "هيهات"
                    | "آمين"
                    | "الله"
                    | "مثنى"
                    | "بين"
                    | "من"
                    | "ما"
                    | "حي"
                    | "شبر"
                    | "اثنين"
                    | "رويدك"
                    | "محمد"
                    | "أحمد"
                    | "احمد"
                    | "علي"
                    | "حسن"
                    | "حسين"
                    | "محمود"
                    | "إبراهيم"
                    | "ابراهيم"
                    | "مصطفى"
                    | "سيد"
                    | "السيد"
                    | "عبده"
                    | "هو"
                    | "هي"
                    | "أنا"
                    | "أنت"
                    | "سعيد"
                    | "صالح"
                    | "يوسف"
                    | "خالد"
                    | "سالم"
                    | "عمر"
            );
    }
    let is_name = |w: &str| w.chars().next().is_some_and(char::is_uppercase);
    is_name(first) && is_name(second)
        || matches!(
            lower,
            "had"
                | "that"
                | "very"
                | "so"
                | "no"
                | "yes"
                | "bye"
                | "ha"
                | "blah"
                | "knock"
                | "tut"
                | "now"
                | "there"
                | "well"
                | "hear"
                | "chop"
                | "night"
                | "please"
                | "really"
                | "much"
                | "many"
                | "more"
                | "long"
                | "far"
                | "go"
                | "run"
                | "is"
                | "do"
                | "her"
                | "in"
                | "on"
                | "it"
                | "what"
                | "who"
                | "can"
                | "will"
                | "may"
                | "one"
                | "never"
                | "again"
                | "too"
        )
}

fn verb(words: &[Word], i: usize) -> Option<&'static str> {
    let subject = &words[i - 1];
    let before = (subject.joined && i > 1).then(|| words[i - 2].lower.as_str());
    // Anywhere else "you" and "it" may be what a verb before them has, "he
    // have" may be a question, and "I" may be a number.
    let clause = subject.starts
        || before.is_some_and(|w| {
            matches!(
                w,
                "because" | "although" | "though" | "when" | "while" | "since"
            )
        });
    let many = before == Some("and");
    match (subject.lower.as_str(), words[i].lower.as_str()) {
        ("he" | "she" | "it", "are") if clause => Some("is"),
        ("we" | "they", "is") if clause || many => Some("are"),
        ("you", "is") if clause => Some("are"),
        ("i", "is" | "are") if clause => Some("am"),
        ("he" | "she" | "it", "have") if clause => Some("has"),
        ("we" | "they", "has") if clause || many => Some("have"),
        ("you" | "i", "has") if clause => Some("have"),
        ("he" | "she" | "it", "do") if clause => Some("does"),
        ("we" | "they", "was") if clause || many => Some("were"),
        ("you", "was") if clause => Some("were"),
        ("he" | "she", "were") if subject.starts => Some("was"),
        ("he" | "she" | "it", "don't") if clause => Some("doesn't"),
        ("we" | "they", "doesn't") if clause || many => Some("don't"),
        ("you" | "i", "doesn't") if clause => Some("don't"),
        _ => None,
    }
}

/// "a" before a vowel, or "an" before a consonant, as they sound.
fn article(text: &str, words: &[Word], i: usize) -> Option<&'static str> {
    // Also what comes before a letter that stands for a number.
    const NOUNS: [&str; 54] = [
        "vitamin",
        "hepatitis",
        "influenza",
        "protein",
        "grade",
        "type",
        "group",
        "point",
        "serie",
        "class",
        "plan",
        "option",
        "section",
        "part",
        "figure",
        "table",
        "appendix",
        "column",
        "row",
        "variable",
        "letter",
        "schedule",
        "level",
        "team",
        "model",
        "exhibit",
        "annex",
        "chapter",
        "item",
        "list",
        "side",
        "note",
        "key",
        "and",
        "if",
        "let",
        "where",
        "when",
        "whether",
        "because",
        "since",
        "while",
        "angle",
        "line",
        "vector",
        "set",
        "element",
        "parameter",
        "value",
        "number",
        "input",
        "output",
        "state",
        "node",
    ];
    let own = &words[i - 1];
    let next = &words[i];
    // "Vitamin A in food" and "Plan A if".
    if own.joined && i > 1 && NOUNS.contains(&words[i - 2].lower.as_str()) {
        return None;
    }
    let raw = &text[next.range.clone()];
    let word = next.lower.as_str();
    if raw.len() < 3 || !raw.is_ascii() || raw[1..].contains(|c: char| c.is_ascii_uppercase()) {
        return None;
    }
    if matches!(
        word,
        "is" | "and"
            | "are"
            | "also"
            | "only"
            | "into"
            | "over"
            | "under"
            | "until"
            | "unless"
            | "out"
            | "off"
            | "our"
            | "all"
            | "the"
            | "for"
            | "with"
            | "was"
            | "were"
            | "has"
            | "had"
            | "can"
            | "may"
            | "will"
            | "from"
            | "but"
            | "not"
            | "nor"
            | "to"
            | "that"
            | "this"
            | "again"
    ) {
        return None;
    }
    let any = |starts: &[&str]| starts.iter().any(|s| word.starts_with(s));
    let first = word.as_bytes()[0];
    match own.lower.as_str() {
        "a" if text[own.range.clone()] == *"a" || own.starts => {
            let vowel = match first {
                b'a' | b'i' => true,
                b'e' => !any(&["eu", "ewe"]),
                b'o' => !any(&["one", "once", "oui"]),
                b'u' => {
                    any(&[
                        "uninter", "uninf", "unint", "unimp", "ugl", "ultra", "umbr", "uncle",
                    ]) || any(&["upp", "upd", "urg", "urb", "ush", "utt", "ulc", "ump"])
                        || any(&["un"]) && !any(&["uni", "unan", "una"])
                }
                b'h' => matches!(
                    word,
                    "hour" | "honest" | "honor" | "honour" | "heir" | "hourly"
                ),
                _ => false,
            };
            vowel.then_some("an")
        }
        "an" => {
            let consonant = match first {
                // "An historic" is how some write.
                b'a' | b'e' | b'i' | b'h' => any(&["euro", "eul"]),
                b'o' => matches!(word, "one" | "once"),
                b'u' => any(&[
                    "univ", "unique", "unit", "uniform", "useful", "user", "usual",
                ]),
                // Letters that are read by name: "an fbi agent", "an xml file".
                b'f' | b'l' | b'm' | b'n' | b'r' | b's' | b'x' => {
                    word.len() > 4 && word.contains(['a', 'e', 'i', 'o', 'u', 'y'])
                }
                _ => word.contains(['a', 'e', 'i', 'o', 'u', 'y']),
            };
            consonant.then_some("a")
        }
        _ => None,
    }
}

/// Forms that sound alike. Gives the word that changes and what it becomes.
fn confused(text: &str, words: &[Word], i: usize) -> Option<(usize, &'static str)> {
    let at = |j: usize| words.get(j).map_or("", |w| w.lower.as_str());
    // The word before the one before, and the one after, in the same phrase.
    let before = if i > 1 && words[i - 1].joined {
        at(i - 2)
    } else {
        ""
    };
    let after = words
        .get(i + 1)
        .filter(|w| w.joined)
        .map_or("", |w| &*w.lower);
    let tail = &text[words[i].range.end..];
    let hyphen = tail.starts_with(['-', '\u{2010}', '\u{2011}']);
    match (at(i - 1), at(i)) {
        ("could" | "should" | "would", "of") => {
            (!matches!(after, "course" | "late" | "all")).then_some((i, "have"))
        }
        ("have", "went") if matches!(before, "could" | "should" | "would") => Some((i, "gone")),
        ("their", "is" | "are" | "was" | "were") => Some((i - 1, "there")),
        ("your", "welcome") if words[i - 1].starts => {
            let ends = tail.is_empty() || tail.starts_with(['.', '!', ',']);
            ends.then_some((i - 1, "you're"))
        }
        ("your", "an") => Some((i - 1, "you're")),
        ("its", "been") => Some((i - 1, "it's")),
        ("its", "a" | "an") => {
            let letter = text[words[i].range.clone()].starts_with('A') || hyphen;
            let latin = matches!(after, "cappella" | "priori" | "posteriori" | "la" | "");
            (!letter && !latin).then_some((i - 1, "it's"))
        }
        ("it's", "own") => (!hyphen && !after.starts_with("goal")).then_some((i - 1, "its")),
        ("suppose", "to") if matches!(before, "is" | "are" | "am" | "was" | "were") => {
            Some((i - 1, "supposed"))
        }
        ("rather", "then") => Some((i, "than")),
        ("more" | "less" | "fewer" | "greater", "then") => {
            let number = tail.trim_start_matches(SPACES);
            let number = number.starts_with(|c: char| c.is_ascii_digit());
            (number && tail.starts_with(SPACES)).then_some((i, "than"))
        }
        _ => None,
    }
}

/// A word that is only right with another hamza, or without one.
fn hamza(word: &str) -> Option<&'static str> {
    Some(match word {
        "الى" => "إلى",
        "انا" => "أنا",
        "انت" => "أنت",
        "ايضا" => "أيضًا",
        "اين" => "أين",
        "لانني" => "لأنني",
        "لانه" => "لأنه",
        "لانها" => "لأنها",
        "لانهم" => "لأنهم",
        "هؤلاءك" => "أولئك",
        "اذا" => "إذا",
        "اكثر" => "أكثر",
        "اول" => "أول",
        "الاول" => "الأول",
        "اخرى" => "أخرى",
        "الاخرى" => "الأخرى",
        "اثناء" => "أثناء",
        "انسان" => "إنسان",
        "الانسان" => "الإنسان",
        "الاسلام" => "الإسلام",
        "ايام" => "أيام",
        "الايام" => "الأيام",
        "اسبوع" => "أسبوع",
        "الاسبوع" => "الأسبوع",
        "الاربعاء" => "الأربعاء",
        "الاحد" => "الأحد",
        "الان" => "الآن",
        "شئ" => "شيء",
        "إستخدام" => "استخدام",
        "الإستخدام" => "الاستخدام",
        "إستعمال" => "استعمال",
        "الإستعمال" => "الاستعمال",
        "إستمرار" => "استمرار",
        "إستقبال" => "استقبال",
        "إجتماع" => "اجتماع",
        "الإجتماع" => "الاجتماع",
        "إقتصاد" => "اقتصاد",
        "الإقتصاد" => "الاقتصاد",
        "إختبار" => "اختبار",
        "الإختبار" => "الاختبار",
        "إحترام" => "احترام",
        "إنتخاب" => "انتخاب",
        "إسم" => "اسم",
        "الإسم" => "الاسم",
        "إبن" => "ابن",
        "الإبن" => "الابن",
        _ => return None,
    })
}
/// Nouns that end in a ta marbuta. With the article they cannot have "his".
const FEMININE: [&str; 36] = [
    "المدرسة",
    "الجامعة",
    "الحكومة",
    "الدولة",
    "المدينة",
    "اللغة",
    "السنة",
    "الساعة",
    "الصفحة",
    "الكلمة",
    "الجملة",
    "الشركة",
    "المنطقة",
    "الخدمة",
    "العربية",
    "الثقافة",
    "الصحة",
    "الرسالة",
    "المشكلة",
    "النتيجة",
    "الطريقة",
    "الحياة",
    "الصلاة",
    "الزكاة",
    "القضية",
    "الأسرة",
    "المرأة",
    "الفكرة",
    "القصة",
    "الغرفة",
    "الطاولة",
    "السيارة",
    "الصورة",
    "المكتبة",
    "الوثيقة",
    "المقالة",
];
const MASCULINE: [&str; 15] = [
    "الكتاب",
    "البيت",
    "الرجل",
    "المشروع",
    "الموضوع",
    "القرار",
    "المستند",
    "النص",
    "البرنامج",
    "الملف",
    "المكان",
    "الدرس",
    "القسم",
    "السؤال",
    "الفصل",
];
fn ta_marbuta(word: &str) -> Option<&'static str> {
    match word {
        "هذة" => return Some("هذه"),
        "فية" => return Some("فيه"),
        "اللة" => return Some("الله"),
        "المياة" => return Some("المياه"),
        "اتجاة" => return Some("اتجاه"),
        "انتباة" => return Some("انتباه"),
        _ => {}
    }
    let stem = word.strip_suffix('ه')?;
    FEMININE
        .into_iter()
        .find(|f| f.strip_suffix('ة') == Some(stem))
}
/// "هذا" with a feminine noun, where nothing before it can be its verb.
fn gender(words: &[Word], i: usize) -> Option<&'static str> {
    let own = &words[i - 1];
    let before = (own.joined && i > 1).then(|| words[i - 2].lower.as_str());
    let ruled = matches!(before, Some("في" | "من" | "على" | "إلى" | "عن"));
    if !own.starts && !ruled {
        return None;
    }
    let noun = words[i].lower.as_str();
    match own.lower.as_str() {
        // "This, at that hour" has a time after it.
        "هذا" if matches!(noun, "السنة" | "الساعة") => None,
        "هذا" if FEMININE.contains(&noun) => Some("هذه"),
        "هذه" if MASCULINE.contains(&noun) => Some("هذا"),
        _ => None,
    }
}

/// The mark after a word: its spaces, and its Arabic form.
fn mark(text: &str, words: &[Word], i: usize) -> Option<Fix> {
    let word = &words[i];
    let tail = &text[word.range.end..];
    let after = tail.trim_start_matches(SPACES);
    let gap = &tail[..tail.len() - after.len()];
    // A quotation or a bracket may close first.
    let closed = if gap.is_empty() {
        after.trim_start_matches(is_closer)
    } else {
        after
    };
    let sign = closed.chars().next()?;
    if !matches!(sign, ',' | '.' | ';' | ':' | '?' | '!' | '،' | '؟' | '؛') {
        return None;
    }
    let at = text.len() - closed.len();
    let mut end = at + sign.len_utf8();
    // The words around tell which script the sentence is in.
    let arabic = word.arabic && {
        let next = text[end..].chars().find(|c| c.is_alphabetic());
        let before = i.checked_sub(1).and_then(|j| words.get(j));
        next.map_or(before.is_none_or(|w| w.arabic), is_arabic)
    };
    let shown = match (arabic, sign) {
        (true, ',') => '،',
        (true, '?') => '؟',
        (true, ';') => '؛',
        _ => sign,
    };
    let mut twice = false;
    while matches!(sign, ',' | '،' | '؛') && text[end..].starts_with(sign) {
        end += sign.len_utf8();
        twice = true;
    }
    let next = text[end..].chars().next();
    let letter = next.is_some_and(char::is_alphabetic);
    let over = next.is_none_or(|c| c.is_whitespace() || is_closer(c));
    // ".docx", ":)" and "!=" have their space where it belongs.
    let apart = !gap.is_empty()
        && !gap.contains('\u{a0}')
        && match sign {
            '.' => over,
            ':' | ';' => next.is_none_or(char::is_whitespace) || arabic && letter,
            '?' | '!' => over || arabic && letter,
            _ => over || letter,
        };
    let single = |w: &Word| w.lower.chars().count() == 1;
    let beside = words
        .get(i + 1)
        .is_some_and(|w| w.range.start == end && single(w));
    // "x,y" is a pair of names, and a time or a ratio has a colon.
    let piece = text[..at].rfind(char::is_whitespace).unwrap_or(0);
    let piece = text[piece..].split_whitespace().next().unwrap_or_default();
    let code = piece.contains(['=', '/', '&', '#', '<', '>', '{', '|', '+']);
    let tight = letter
        && !code
        && match sign {
            '.' => false,
            ':' | '!' | ';' => arabic || word.arabic,
            _ => word.arabic || !single(word) && !beside,
        };
    if !(apart || tight || twice || shown != sign) {
        return None;
    }
    // Without a reason to move it, the space before it stays.
    let start = if apart { word.range.end } else { at };
    let mut replacement = shown.to_string();
    if tight {
        replacement.push(' ');
    }
    let rule = if shown == sign {
        Rule::Spacing
    } else {
        Rule::Punctuation
    };
    Some(Fix {
        range: start..end,
        replacement,
        rule,
    })
}

pub(super) fn grammar(p: &Paragraph) -> Vec<Fix> {
    let text: String = p.runs.iter().map(|r| r.text.as_str()).collect();
    let words = words(p, &text);
    let mut fixes = Vec::new();
    for (i, word) in words.iter().enumerate() {
        let shown = &text[word.range.clone()];
        let mut fix = |range: Range<usize>, replacement: String, rule: Rule| {
            fixes.push(Fix {
                range,
                replacement,
                rule,
            })
        };
        if word.joined && i > 0 {
            let last = &words[i - 1];
            let said = &text[last.range.clone()];
            if last.lower == word.lower {
                if !may_repeat(said, shown, word) {
                    fix(
                        last.range.end..word.range.end,
                        String::new(),
                        Rule::Repeated,
                    );
                }
            } else if word.arabic {
                if let Some(to) = gender(&words, i) {
                    fix(last.range.clone(), to.into(), Rule::Gender);
                }
                // One letter beside it is a list of letters.
                let list = |w: &Word| w.lower.chars().count() < 2;
                let named = last.joined && i > 1 && {
                    let before = &words[i - 2];
                    list(before) || before.lower.ends_with("حرف")
                };
                if last.lower == "و" && !named && !list(word) {
                    fix(
                        last.range.start..word.range.end,
                        format!("{said}{shown}"),
                        Rule::Waw,
                    );
                }
            } else if !(is_shouted(shown) && !is_shouted(said)) {
                // "Their IS team" has a name of capitals.
                if let Some(to) = verb(&words, i) {
                    fix(word.range.clone(), cased(shown, to), Rule::Agreement);
                }
                if let Some(to) = article(&text, &words, i) {
                    // "A" alone is no word in capitals.
                    fix(last.range.clone(), cased(said, to), Rule::Article);
                }
                if let Some((j, to)) = confused(&text, &words, i) {
                    let range = words[j].range.clone();
                    let to = cased(&text[range.clone()], to);
                    fix(range, to, Rule::Confused);
                }
            }
        }
        if word.arabic {
            if let Some(to) = hamza(&word.lower) {
                fix(word.range.clone(), to.into(), Rule::Hamza);
            } else if let Some(to) = ta_marbuta(&word.lower) {
                fix(word.range.clone(), to.into(), Rule::TaMarbuta);
            }
        }
        fixes.extend(mark(&text, &words, i));
    }
    fixes
}

// SPDX-License-Identifier: MPL-2.0
//! How each citation style writes a source, in the text and in the list.
use super::*;

/// Stands before and after words in italics, in what [`Source::entry`] gives.
/// No text of an XML file can have this character.
pub(in crate::patch::scholar) const ITALIC: char = '\u{1}';

const MONTHS: [(&str, &str); 12] = [
    ("January", "يناير"),
    ("February", "فبراير"),
    ("March", "مارس"),
    ("April", "أبريل"),
    ("May", "مايو"),
    ("June", "يونيو"),
    ("July", "يوليو"),
    ("August", "أغسطس"),
    ("September", "سبتمبر"),
    ("October", "أكتوبر"),
    ("November", "نوفمبر"),
    ("December", "ديسمبر"),
];

/// The name of a month that the file has as a number.
fn month(text: &str, ar: bool) -> String {
    let number = text.trim().parse::<usize>().ok();
    let known = number.and_then(|n| MONTHS.get(n.checked_sub(1)?));
    known.map_or_else(
        || text.trim().to_owned(),
        |(en, arabic)| if ar { arabic } else { en }.to_string(),
    )
}

/// The parts that have something in them, with this between them. A part that
/// ends with a full stop, such as "2nd ed.", gets no other one.
fn joined(parts: &[String], between: &str) -> String {
    let mut out = String::new();
    for part in parts.iter().filter(|s| !s.is_empty()) {
        if !out.is_empty() {
            let ended = out.trim_end_matches(ITALIC).ends_with(['.', '?', '!', '؟']);
            let stop = between.strip_prefix('.').filter(|_| ended);
            out.push_str(stop.unwrap_or(between));
        }
        out.push_str(part);
    }
    out
}

/// Some words with others around them, or nothing.
fn around(before: &str, text: &str, after: &str) -> String {
    if text.is_empty() {
        String::new()
    } else {
        format!("{before}{text}{after}")
    }
}

/// A sentence, with a full stop where it has none.
fn stopped(text: &str) -> String {
    let bare = text.trim_end_matches(ITALIC);
    if text.is_empty() || bare.ends_with(['.', '?', '!', '؟', '”', '’']) {
        text.to_owned()
    } else {
        format!("{text}.")
    }
}

fn initials(first: &str, dots: bool) -> String {
    let letters = first
        .split([' ', '-'])
        .filter_map(|w| w.chars().find(|c| c.is_alphabetic()));
    if dots {
        letters
            .map(|c| format!("{c}."))
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        letters.collect()
    }
}

impl CitationStyle {
    /// The most names it writes in the text before "et al.".
    fn most_cited(self) -> usize {
        match self {
            Self::Chicago | Self::Harvard | Self::Iso690 => 3,
            _ => 2,
        }
    }
    /// The most names it writes in the list, and how many stay of more.
    fn most_listed(self) -> (usize, usize) {
        match self {
            Self::Apa => (20, 19),
            Self::Mla => (2, 1),
            Self::Chicago => (10, 7),
            Self::Ieee | Self::Vancouver => (6, if self == Self::Ieee { 1 } else { 6 }),
            Self::Harvard | Self::Iso690 => (3, 1),
            Self::Nature => (5, 1),
        }
    }
    fn name(self, last: &str, first: &str, at: usize, ar: bool) -> String {
        if first.is_empty() {
            return last.to_owned();
        }
        if ar {
            return format!("{first} {last}");
        }
        match self {
            Self::Apa | Self::Harvard | Self::Nature => {
                format!("{last}, {}", initials(first, true))
            }
            Self::Ieee => format!("{} {last}", initials(first, true)),
            Self::Vancouver => format!("{last} {}", initials(first, false)),
            Self::Iso690 => format!("{}, {first}", last.to_uppercase()),
            Self::Mla | Self::Chicago if at > 0 => format!("{first} {last}"),
            Self::Mla | Self::Chicago => format!("{last}, {first}"),
        }
    }
    fn people(self, all: &str, ar: bool) -> String {
        let mut people: Vec<String> = names(all)
            .enumerate()
            .map(|(i, (last, first))| self.name(last, first, i, ar))
            .collect();
        let (most, kept) = self.most_listed();
        let more = people.len() > most;
        if more && self == Self::Apa && !ar {
            // The last name stays too, after three dots.
            let last = people.pop().unwrap_or_default();
            people.truncate(kept);
            return format!("{}, … {last}", people.join(", "));
        }
        let comma = if ar { "، " } else { ", " };
        if more {
            people.truncate(kept);
            return match (ar, self) {
                (true, _) => format!("{} وآخرون", people.join(comma)),
                (_, Self::Ieee | Self::Nature | Self::Harvard) => {
                    format!("{} et al.", people.join(comma))
                }
                _ => format!("{}, et al.", people.join(comma)),
            };
        }
        match (people.as_slice(), self) {
            (_, _) if ar => join(&people, true, false),
            (_, Self::Vancouver) => people.join(", "),
            ([one, two], Self::Apa) => format!("{one}, & {two}"),
            ([one, two], Self::Mla | Self::Chicago) => format!("{one}, and {two}"),
            ([others @ .., last], Self::Nature) if !others.is_empty() => {
                format!("{} & {last}", others.join(", "))
            }
            _ => join(&people, false, self == Self::Apa),
        }
    }
}

impl Source {
    fn year_shown(&self, ar: bool) -> &str {
        match (self.year.is_empty(), ar) {
            (false, _) => &self.year,
            (true, true) => "د.ت.",
            (true, false) => "n.d.",
        }
    }

    pub(in crate::patch::scholar) fn citation(&self, style: CitationStyle, index: usize) -> String {
        match style {
            CitationStyle::Ieee => return format!("[{index}]"),
            CitationStyle::Vancouver => return format!("({index})"),
            CitationStyle::Nature => return index.to_string(),
            _ => {}
        }
        let ar = self.arabic();
        let last: Vec<_> = names(&self.author).map(|(s, _)| s.to_owned()).collect();
        let label = if last.is_empty() {
            self.title.clone()
        } else if last.len() > style.most_cited() {
            format!("{} {}", last[0], if ar { "وآخرون" } else { "et al." })
        } else {
            join(&last, ar, style == CitationStyle::Apa)
        };
        let year = self.year_shown(ar);
        let comma = if ar { "،" } else { "," };
        match style {
            CitationStyle::Mla => format!("({label})"),
            CitationStyle::Chicago => format!("({label} {year})"),
            _ => format!("({label}{comma} {year})"),
        }
    }

    fn edition_shown(&self, ar: bool) -> String {
        let text = self.edition.trim();
        let number = text.parse::<u32>().ok();
        match (number, ar) {
            _ if text.is_empty() => String::new(),
            (Some(n), true) => format!("ط. {n}"),
            (None, true) => text.to_owned(),
            (Some(n), false) => {
                let end = match (n % 10, n % 100) {
                    (_, 11..=13) => "th",
                    (1, _) => "st",
                    (2, _) => "nd",
                    (3, _) => "rd",
                    _ => "th",
                };
                format!("{n}{end} ed.")
            }
            (None, false) if text.to_lowercase().contains("ed") => text.to_owned(),
            (None, false) => format!("{text} ed."),
        }
    }

    fn pages_shown(&self, ar: bool) -> String {
        let several = self.pages.contains(['-', '–', ',', '،']);
        let label = match (ar, several) {
            (true, _) => "ص. ",
            (false, true) => "pp. ",
            (false, false) => "p. ",
        };
        around(label, &self.pages, "")
    }

    fn number_shown(&self, kind: SourceKind, ar: bool) -> String {
        let label = match (kind, ar) {
            (SourceKind::Patent, true) => "براءة اختراع رقم ",
            (SourceKind::Patent, false) => "Patent No. ",
            (SourceKind::Report, true) => "تقرير رقم ",
            (SourceKind::Report, false) => "Report No. ",
            _ => "",
        };
        around(label, &self.number, "")
    }

    /// Where an article is in its journal.
    fn in_journal(&self, style: CitationStyle, ar: bool) -> String {
        let name = slanted(&self.journal, ar);
        let (volume, issue, pages) = (&self.volume, &self.issue, &self.pages);
        let both = format!("{volume}{}", around("(", issue, ")"));
        if ar {
            let parts = [
                name,
                around("مج. ", volume, ""),
                around("ع. ", issue, ""),
                self.pages_shown(true),
            ];
            return joined(&parts, "، ");
        }
        match style {
            CitationStyle::Mla | CitationStyle::Ieee => joined(
                &[
                    name,
                    around("vol. ", volume, ""),
                    around("no. ", issue, ""),
                    if style == CitationStyle::Mla {
                        self.year.clone()
                    } else {
                        String::new()
                    },
                    self.pages_shown(false),
                ],
                ", ",
            ),
            CitationStyle::Chicago => {
                let at = joined(&[volume.clone(), around("(", issue, ")")], " ");
                format!("{}{}", joined(&[name, at], " "), around(": ", pages, ""))
            }
            CitationStyle::Vancouver => {
                let when = around("", &self.year, if both.is_empty() { "" } else { ";" });
                let at = format!("{when}{both}{}", around(":", pages, ""));
                joined(&[self.journal.clone(), at], ". ")
            }
            CitationStyle::Nature => joined(
                &[
                    joined(&[name, volume.clone()], " "),
                    joined(&[pages.clone(), around("(", &self.year, ")")], " "),
                ],
                ", ",
            ),
            CitationStyle::Harvard => joined(&[name, both, self.pages_shown(false)], ", "),
            CitationStyle::Apa | CitationStyle::Iso690 => {
                joined(&[name, both, pages.clone()], ", ")
            }
        }
    }

    /// The date it was looked at, and where it can be found.
    fn found_at(&self, style: CitationStyle, ar: bool) -> String {
        let place = if self.doi.is_empty() {
            self.url.clone()
        } else {
            let own = self.doi.trim();
            let bare = own.rsplit_once("doi.org/").map_or(own, |(_, bare)| bare);
            let bare = bare.trim_start_matches("doi:").trim();
            format!("https://doi.org/{bare}")
        };
        if place.is_empty() {
            return place;
        }
        let mut parts = self.accessed.splitn(3, '-');
        let [year, own_month, day] = [(); 3].map(|()| parts.next().unwrap_or(""));
        let name = month(own_month, ar);
        let day = day.trim_start_matches('0');
        let plain = joined(&[day.to_owned(), name.clone(), year.to_owned()], " ");
        // What has a lasting address needs no date.
        if plain.is_empty() || !self.doi.is_empty() {
            return match style {
                CitationStyle::Harvard if !ar => format!("Available at: {place}"),
                _ => place,
            };
        }
        let american = joined(
            &[
                joined(&[name.clone(), day.to_owned()], " "),
                year.to_owned(),
            ],
            ", ",
        );
        if ar {
            return format!("{place} (اطُّلع عليه في {plain})");
        }
        match style {
            CitationStyle::Apa => format!("Retrieved {american}, from {place}"),
            CitationStyle::Mla => format!("{place}. Accessed {plain}."),
            CitationStyle::Chicago => format!("Accessed {american}. {place}."),
            CitationStyle::Ieee => {
                format!("Accessed: {american}. [Online]. Available: {place}")
            }
            CitationStyle::Harvard => format!("Available at: {place} (Accessed: {plain})."),
            CitationStyle::Vancouver => {
                let cited = joined(&[year.to_owned(), name, day.to_owned()], " ");
                format!("[cited {cited}]. Available from: {place}")
            }
            CitationStyle::Iso690 => format!("[viewed {plain}]. Available from: {place}"),
            CitationStyle::Nature => format!("{place} (accessed {plain})"),
        }
    }

    /// The source as a line of the list. Italics are between [`ITALIC`].
    pub(in crate::patch::scholar) fn entry(&self, style: CitationStyle, index: usize) -> String {
        use CitationStyle as S;
        use SourceKind as K;
        let ar = self.arabic();
        let kind = K::of(self);
        let comma = if ar { "، " } else { ", " };
        let people = style.people(&self.author, ar);
        let title = self.title.trim_end_matches('.');
        // A part of a larger work, whose own title is the one in italics.
        let part = matches!(
            kind,
            K::Article | K::BookSection | K::Conference | K::Website
        ) && !self.journal.is_empty();
        let journal = kind == K::Article
            || (kind == K::Other && !self.journal.is_empty() && !self.volume.is_empty());
        let heading = match (part || journal, style) {
            (_, _) if ar && (part || journal) => format!("«{title}»"),
            (true, S::Mla | S::Chicago) => format!("“{title}.”"),
            (true, S::Ieee) => format!("“{title},”"),
            (true, S::Harvard) => format!("‘{title}’"),
            (true, _) => title.to_owned(),
            (false, S::Vancouver) => title.to_owned(),
            (false, _) => slanted(title, ar),
        };
        let edition = self.edition_shown(ar);
        let number = self.number_shown(kind, ar);
        let genre = if kind == K::Standard {
            String::new()
        } else {
            self.genre.clone()
        };
        let publisher = match style {
            S::Apa | S::Mla => self.publisher.clone(),
            _ if self.publisher.is_empty() => self.city.clone(),
            _ => format!("{}{}", around("", &self.city, ": "), self.publisher),
        };
        let editors = style.people(&self.editor, ar);
        let several = names(&self.editor).count() > 1;
        let edited = match (ar, style) {
            _ if editors.is_empty() => String::new(),
            (true, _) => format!("تحرير {editors}"),
            (_, S::Apa | S::Harvard | S::Vancouver | S::Nature) => {
                let role = match (style, several) {
                    (S::Apa, false) => " (Ed.)",
                    (S::Apa, true) => " (Eds.)",
                    (S::Vancouver, false) => ", editor",
                    (S::Vancouver, true) => ", editors",
                    (_, false) => " (ed.)",
                    (_, true) => " (eds.)",
                };
                format!("{editors}{role}")
            }
            (_, S::Ieee) => format!("{editors}, {}", if several { "Eds." } else { "Ed." }),
            _ => format!("edited by {editors}"),
        };
        // The year stands by the names, or at the end.
        let year = self.year_shown(ar);
        let date = if style == S::Apa && !ar && matches!(kind, K::Website | K::Conference) {
            let day = joined(&[month(&self.month, ar), self.day.clone()], " ");
            joined(&[year.to_owned(), day], ", ")
        } else {
            year.to_owned()
        };
        let container = slanted(&self.journal, ar);
        let within = if ar { "في " } else { "In " };
        let mut venue = if journal {
            self.in_journal(style, ar)
        } else if part && kind != K::Website {
            match style {
                S::Apa if !ar => {
                    let inner = joined(&[edition.clone(), self.pages_shown(ar)], ", ");
                    let book = format!("{container}{}", around(" (", &inner, ")"));
                    let place = joined(&[edited, book], ", ");
                    joined(&[format!("{within}{place}"), publisher], ". ")
                }
                S::Mla | S::Ieee | S::Nature => {
                    let within = match style {
                        S::Mla if !ar => "",
                        S::Ieee if !ar => "in ",
                        S::Nature if !ar => "in ",
                        _ => within,
                    };
                    let parts = [
                        format!("{within}{container}"),
                        edited,
                        edition.clone(),
                        publisher,
                        if style == S::Mla {
                            self.year.clone()
                        } else {
                            String::new()
                        },
                        self.pages_shown(ar),
                    ];
                    joined(&parts, comma)
                }
                _ => {
                    let book = joined(
                        &[format!("{within}{container}"), edited, edition.clone()],
                        comma,
                    );
                    joined(&[book, publisher, self.pages_shown(ar)], ". ")
                }
            }
        } else {
            let between = match style {
                S::Mla | S::Ieee | S::Nature => comma,
                _ => ". ",
            };
            let inner = if self.journal.is_empty() || !part {
                String::new()
            } else if style == S::Apa {
                self.journal.clone()
            } else {
                container
            };
            let volume = if ar {
                around("مج. ", &self.volume, "")
            } else {
                around("vol. ", &self.volume, "")
            };
            let parts = match (kind, style) {
                // These stand in brackets after the title.
                (K::Thesis, S::Apa) if !ar => [
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    String::new(),
                    self.pages_shown(ar),
                ],
                (_, S::Apa) if !ar => [
                    inner,
                    edited,
                    String::new(),
                    String::new(),
                    publisher,
                    self.pages_shown(ar),
                ],
                _ => [
                    joined(&[inner, genre.clone()], comma),
                    edited,
                    joined(&[edition.clone(), volume], comma),
                    number.clone(),
                    publisher,
                    self.pages_shown(ar),
                ],
            };
            joined(&parts, between)
        };
        if venue.is_empty() && !self.journal.is_empty() && !part && !journal {
            venue = slanted(&self.journal, ar);
        }
        let line = match style {
            S::Apa => {
                let mut brackets = String::new();
                if !ar && !part && !journal {
                    if kind == K::Thesis {
                        let of = joined(&[genre, self.publisher.clone()], ", ");
                        brackets = around(" [", &of, "]");
                    } else {
                        let more = around("Vol. ", &self.volume, "");
                        let of = joined(&[number, edition, more], ", ");
                        brackets = around(" (", &of, ")");
                    }
                }
                let heading = format!("{heading}{brackets}");
                let start = if people.is_empty() {
                    format!("{} ({date})", stopped(&heading))
                } else {
                    format!("{} ({date}). {heading}", stopped(&people))
                };
                joined(&[stopped(&start), venue], " ")
            }
            S::Chicago => {
                let start = joined(&[stopped(&people), stopped(year)], " ");
                joined(&[start, stopped(&heading), venue], " ")
            }
            S::Harvard | S::Iso690 => {
                let start = joined(&[people, format!("({year})")], " ");
                let mark = if style == S::Harvard { ", " } else { ". " };
                let start = if style == S::Harvard {
                    start
                } else {
                    stopped(&start)
                };
                let work = joined(&[heading, venue], mark);
                joined(&[start, work], " ")
            }
            S::Mla => {
                let own_year = !journal && !(part && kind != K::Website);
                let end = if own_year {
                    self.year.clone()
                } else {
                    String::new()
                };
                let venue = joined(&[venue, end], comma);
                joined(&[stopped(&people), stopped(&heading), venue], " ")
            }
            S::Ieee => {
                let mark = if part || journal { " " } else { comma };
                let work = joined(&[heading, venue], if ar { comma } else { mark });
                let line = joined(&[people, work, year.to_owned()], comma);
                format!("[{index}] {line}")
            }
            S::Vancouver => {
                let end = if journal {
                    String::new()
                } else {
                    year.to_owned()
                };
                let venue = joined(&[venue, end], "; ");
                let line = joined(&[stopped(&people), stopped(&heading), venue], " ");
                format!("{index}. {line}")
            }
            S::Nature => {
                let line = if journal {
                    joined(&[stopped(&people), stopped(&heading), venue], " ")
                } else {
                    let end = joined(&[venue, year.to_owned()], comma);
                    let work = format!("{heading} ({end})");
                    joined(&[stopped(&people), work], " ")
                };
                format!("{index}. {line}")
            }
        };
        joined(&[stopped(line.trim()), self.found_at(style, ar)], " ")
    }
}

/// Arabic has no italics.
fn slanted(text: &str, ar: bool) -> String {
    if ar {
        text.to_owned()
    } else {
        let mark = ITALIC.to_string();
        around(&mark, text, &mark)
    }
}

// SPDX-License-Identifier: MPL-2.0
//! Rich Text Format interchange. Control words are ASCII even in legacy files.
use crate::*;
mod losses;
pub use losses::{rtf_losses, RtfLoss};
use std::{collections::BTreeMap, fmt::Write as _};
const CP1252: [char; 128] = [
    '\u{20ac}', '\u{fffd}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{fffd}', '\u{17d}', '\u{fffd}',
    '\u{fffd}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{fffd}', '\u{17e}', '\u{178}',
    '\u{a0}', '\u{a1}', '\u{a2}', '\u{a3}', '\u{a4}', '\u{a5}', '\u{a6}', '\u{a7}', '\u{a8}',
    '\u{a9}', '\u{aa}', '\u{ab}', '\u{ac}', '\u{ad}', '\u{ae}', '\u{af}', '\u{b0}', '\u{b1}',
    '\u{b2}', '\u{b3}', '\u{b4}', '\u{b5}', '\u{b6}', '\u{b7}', '\u{b8}', '\u{b9}', '\u{ba}',
    '\u{bb}', '\u{bc}', '\u{bd}', '\u{be}', '\u{bf}', '\u{c0}', '\u{c1}', '\u{c2}', '\u{c3}',
    '\u{c4}', '\u{c5}', '\u{c6}', '\u{c7}', '\u{c8}', '\u{c9}', '\u{ca}', '\u{cb}', '\u{cc}',
    '\u{cd}', '\u{ce}', '\u{cf}', '\u{d0}', '\u{d1}', '\u{d2}', '\u{d3}', '\u{d4}', '\u{d5}',
    '\u{d6}', '\u{d7}', '\u{d8}', '\u{d9}', '\u{da}', '\u{db}', '\u{dc}', '\u{dd}', '\u{de}',
    '\u{df}', '\u{e0}', '\u{e1}', '\u{e2}', '\u{e3}', '\u{e4}', '\u{e5}', '\u{e6}', '\u{e7}',
    '\u{e8}', '\u{e9}', '\u{ea}', '\u{eb}', '\u{ec}', '\u{ed}', '\u{ee}', '\u{ef}', '\u{f0}',
    '\u{f1}', '\u{f2}', '\u{f3}', '\u{f4}', '\u{f5}', '\u{f6}', '\u{f7}', '\u{f8}', '\u{f9}',
    '\u{fa}', '\u{fb}', '\u{fc}', '\u{fd}', '\u{fe}', '\u{ff}',
];
const CP1256: [char; 128] = [
    '\u{20ac}', '\u{67e}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{679}', '\u{2039}', '\u{152}', '\u{686}', '\u{698}', '\u{688}',
    '\u{6af}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{6a9}', '\u{2122}', '\u{691}', '\u{203a}', '\u{153}', '\u{200c}', '\u{200d}', '\u{6ba}',
    '\u{a0}', '\u{60c}', '\u{a2}', '\u{a3}', '\u{a4}', '\u{a5}', '\u{a6}', '\u{a7}', '\u{a8}',
    '\u{a9}', '\u{6be}', '\u{ab}', '\u{ac}', '\u{ad}', '\u{ae}', '\u{af}', '\u{b0}', '\u{b1}',
    '\u{b2}', '\u{b3}', '\u{b4}', '\u{b5}', '\u{b6}', '\u{b7}', '\u{b8}', '\u{b9}', '\u{61b}',
    '\u{bb}', '\u{bc}', '\u{bd}', '\u{be}', '\u{61f}', '\u{6c1}', '\u{621}', '\u{622}', '\u{623}',
    '\u{624}', '\u{625}', '\u{626}', '\u{627}', '\u{628}', '\u{629}', '\u{62a}', '\u{62b}',
    '\u{62c}', '\u{62d}', '\u{62e}', '\u{62f}', '\u{630}', '\u{631}', '\u{632}', '\u{633}',
    '\u{634}', '\u{635}', '\u{636}', '\u{d7}', '\u{637}', '\u{638}', '\u{639}', '\u{63a}',
    '\u{640}', '\u{641}', '\u{642}', '\u{643}', '\u{e0}', '\u{644}', '\u{e2}', '\u{645}',
    '\u{646}', '\u{647}', '\u{648}', '\u{e7}', '\u{e8}', '\u{e9}', '\u{ea}', '\u{eb}', '\u{649}',
    '\u{64a}', '\u{ee}', '\u{ef}', '\u{64b}', '\u{64c}', '\u{64d}', '\u{64e}', '\u{f4}', '\u{64f}',
    '\u{650}', '\u{f7}', '\u{651}', '\u{f9}', '\u{652}', '\u{fb}', '\u{fc}', '\u{200e}',
    '\u{200f}', '\u{6d2}',
];
const CP720: [char; 128] = [
    '\u{80}', '\u{81}', '\u{e9}', '\u{e2}', '\u{84}', '\u{e0}', '\u{86}', '\u{e7}', '\u{ea}',
    '\u{eb}', '\u{e8}', '\u{ef}', '\u{ee}', '\u{8d}', '\u{8e}', '\u{8f}', '\u{90}', '\u{651}',
    '\u{652}', '\u{f4}', '\u{a4}', '\u{640}', '\u{fb}', '\u{f9}', '\u{621}', '\u{622}', '\u{623}',
    '\u{624}', '\u{a3}', '\u{625}', '\u{626}', '\u{627}', '\u{628}', '\u{629}', '\u{62a}',
    '\u{62b}', '\u{62c}', '\u{62d}', '\u{62e}', '\u{62f}', '\u{630}', '\u{631}', '\u{632}',
    '\u{633}', '\u{634}', '\u{635}', '\u{ab}', '\u{bb}', '\u{2591}', '\u{2592}', '\u{2593}',
    '\u{2502}', '\u{2524}', '\u{2561}', '\u{2562}', '\u{2556}', '\u{2555}', '\u{2563}', '\u{2551}',
    '\u{2557}', '\u{255d}', '\u{255c}', '\u{255b}', '\u{2510}', '\u{2514}', '\u{2534}', '\u{252c}',
    '\u{251c}', '\u{2500}', '\u{253c}', '\u{255e}', '\u{255f}', '\u{255a}', '\u{2554}', '\u{2569}',
    '\u{2566}', '\u{2560}', '\u{2550}', '\u{256c}', '\u{2567}', '\u{2568}', '\u{2564}', '\u{2565}',
    '\u{2559}', '\u{2558}', '\u{2552}', '\u{2553}', '\u{256b}', '\u{256a}', '\u{2518}', '\u{250c}',
    '\u{2588}', '\u{2584}', '\u{258c}', '\u{2590}', '\u{2580}', '\u{636}', '\u{637}', '\u{638}',
    '\u{639}', '\u{63a}', '\u{641}', '\u{b5}', '\u{642}', '\u{643}', '\u{644}', '\u{645}',
    '\u{646}', '\u{647}', '\u{648}', '\u{649}', '\u{64a}', '\u{2261}', '\u{64b}', '\u{64c}',
    '\u{64d}', '\u{64e}', '\u{64f}', '\u{650}', '\u{2248}', '\u{b0}', '\u{2219}', '\u{b7}',
    '\u{221a}', '\u{207f}', '\u{b2}', '\u{25a0}', '\u{a0}',
];
const CP864: [char; 128] = [
    '\u{b0}', '\u{b7}', '\u{2219}', '\u{221a}', '\u{2592}', '\u{2500}', '\u{2502}', '\u{253c}',
    '\u{2524}', '\u{252c}', '\u{251c}', '\u{2534}', '\u{2510}', '\u{250c}', '\u{2514}', '\u{2518}',
    '\u{3b2}', '\u{221e}', '\u{3c6}', '\u{b1}', '\u{bd}', '\u{bc}', '\u{2248}', '\u{ab}', '\u{bb}',
    '\u{fef7}', '\u{fef8}', '\u{fffd}', '\u{fffd}', '\u{fefb}', '\u{fefc}', '\u{fffd}', '\u{a0}',
    '\u{ad}', '\u{fe82}', '\u{a3}', '\u{a4}', '\u{fe84}', '\u{fffd}', '\u{fffd}', '\u{fe8e}',
    '\u{fe8f}', '\u{fe95}', '\u{fe99}', '\u{60c}', '\u{fe9d}', '\u{fea1}', '\u{fea5}', '\u{660}',
    '\u{661}', '\u{662}', '\u{663}', '\u{664}', '\u{665}', '\u{666}', '\u{667}', '\u{668}',
    '\u{669}', '\u{fed1}', '\u{61b}', '\u{feb1}', '\u{feb5}', '\u{feb9}', '\u{61f}', '\u{a2}',
    '\u{fe80}', '\u{fe81}', '\u{fe83}', '\u{fe85}', '\u{feca}', '\u{fe8b}', '\u{fe8d}', '\u{fe91}',
    '\u{fe93}', '\u{fe97}', '\u{fe9b}', '\u{fe9f}', '\u{fea3}', '\u{fea7}', '\u{fea9}', '\u{feab}',
    '\u{fead}', '\u{feaf}', '\u{feb3}', '\u{feb7}', '\u{febb}', '\u{febf}', '\u{fec1}', '\u{fec5}',
    '\u{fecb}', '\u{fecf}', '\u{a6}', '\u{ac}', '\u{f7}', '\u{d7}', '\u{fec9}', '\u{640}',
    '\u{fed3}', '\u{fed7}', '\u{fedb}', '\u{fedf}', '\u{fee3}', '\u{fee7}', '\u{feeb}', '\u{feed}',
    '\u{feef}', '\u{fef3}', '\u{febd}', '\u{fecc}', '\u{fece}', '\u{fecd}', '\u{fee1}', '\u{fe7d}',
    '\u{651}', '\u{fee5}', '\u{fee9}', '\u{feec}', '\u{fef0}', '\u{fef2}', '\u{fed0}', '\u{fed5}',
    '\u{fef5}', '\u{fef6}', '\u{fedd}', '\u{fed9}', '\u{fef1}', '\u{25a0}', '\u{fffd}',
];
const CP28596: [char; 128] = [
    '\u{80}', '\u{81}', '\u{82}', '\u{83}', '\u{84}', '\u{85}', '\u{86}', '\u{87}', '\u{88}',
    '\u{89}', '\u{8a}', '\u{8b}', '\u{8c}', '\u{8d}', '\u{8e}', '\u{8f}', '\u{90}', '\u{91}',
    '\u{92}', '\u{93}', '\u{94}', '\u{95}', '\u{96}', '\u{97}', '\u{98}', '\u{99}', '\u{9a}',
    '\u{9b}', '\u{9c}', '\u{9d}', '\u{9e}', '\u{9f}', '\u{a0}', '\u{fffd}', '\u{fffd}', '\u{fffd}',
    '\u{a4}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}',
    '\u{60c}', '\u{ad}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}',
    '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{61b}',
    '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{61f}', '\u{fffd}', '\u{621}', '\u{622}', '\u{623}',
    '\u{624}', '\u{625}', '\u{626}', '\u{627}', '\u{628}', '\u{629}', '\u{62a}', '\u{62b}',
    '\u{62c}', '\u{62d}', '\u{62e}', '\u{62f}', '\u{630}', '\u{631}', '\u{632}', '\u{633}',
    '\u{634}', '\u{635}', '\u{636}', '\u{637}', '\u{638}', '\u{639}', '\u{63a}', '\u{fffd}',
    '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{640}', '\u{641}', '\u{642}', '\u{643}',
    '\u{644}', '\u{645}', '\u{646}', '\u{647}', '\u{648}', '\u{649}', '\u{64a}', '\u{64b}',
    '\u{64c}', '\u{64d}', '\u{64e}', '\u{64f}', '\u{650}', '\u{651}', '\u{652}', '\u{fffd}',
    '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}',
    '\u{fffd}', '\u{fffd}', '\u{fffd}', '\u{fffd}',
];

#[derive(Clone, Copy, PartialEq, Default)]
enum Dest {
    #[default]
    Body,
    Skip,
    Fonts,
    Colors,
    Marker,
    Lists,
    Overrides,
    Image,
    /// What a field does.
    Instruction,
    /// A header or footer. It is not read, only whether there is something in it.
    Header,
}
#[derive(Clone, Default)]
struct State {
    dest: Dest,
    fmt: Format,
    para: Format,
    cp: i32,
    uc: usize,
    font: i32,
    table: bool,
    /// What comes next is about a line of a table.
    table_border: bool,
    /// In a group with a picture for programs that know its kind.
    shppict: bool,
    /// There was a picture in that group, and it was read.
    shppict_decoded: bool,
    /// The group that just ended was one with a picture that was read.
    after_shppict: bool,
    /// This group comes right after such a group. If it is the same picture
    /// for old programs, nothing is lost with it.
    twin_slot: bool,
}
#[derive(Default)]
struct Reader {
    doc: Document,
    s: State,
    text: Vec<u16>,
    fallback: usize,
    p: Paragraph,
    fonts: BTreeMap<i32, (Arc<str>, i32)>,
    colors: Vec<Option<Color>>,
    rgb: Option<Color>,
    row: Vec<Cell>,
    cell: Cell,
    edges: Vec<i32>,
    marker: String,
    // A list override (ls) refers to a listid in the separate list table.
    definitions: BTreeMap<i32, bool>,
    overrides: BTreeMap<i32, i32>,
    list_id: i32,
    bullet: Option<bool>,
    default_font: i32,
    ansi: i32,
    counts: BTreeMap<Arc<str>, [usize; 9]>,
    image: Picture,
    data: Vec<u8>,
    high: Option<u8>,
    objects: u32,
    /// The start of what the field does that is being read.
    instruction: String,
    work: usize,
}
impl Reader {
    /// The file has something that the document does not get.
    fn unread(&mut self, lost: RtfLoss) {
        self.doc.rtf_unread.insert(lost);
    }
    /// A picture for old programs, which is only a loss when it is not the twin
    /// of one that was read right before it.
    fn old_picture(&mut self, twin: bool) {
        if !twin {
            self.unread(RtfLoss::Drawings)
        }
        self.s.dest = Dest::Skip
    }
    /// A `\*` group, which a program that does not know it leaves out: `rest`
    /// is what comes after the star.
    fn ignorable(&mut self, rest: &[u8]) {
        if self.s.dest == Dest::Skip {
            return;
        }
        let rest = rest.trim_ascii_start();
        let word = rest.strip_prefix(b"\\").unwrap_or_default();
        let length = word.iter().take_while(|b| b.is_ascii_alphabetic()).count();
        let (word, rest) = word.split_at(length);
        if matches!(word, b"shppict" | b"listtable" | b"listoverridetable") {
            return;
        }
        if word == b"nonshppict" && self.s.dest == Dest::Body {
            let twin = std::mem::take(&mut self.s.twin_slot);
            return self.old_picture(twin);
        }
        let instruction = word == b"fldinst";
        let lost = losses::ignorable(word, rest);
        if self.s.dest == Dest::Header {
            if instruction || lost.is_some() {
                self.unread(RtfLoss::Headers)
            }
        } else if let Some(lost) = lost {
            self.unread(lost)
        } else if instruction && matches!(self.s.dest, Dest::Body | Dest::Instruction) {
            self.s.dest = Dest::Instruction;
            return;
        }
        self.s.dest = Dest::Skip
    }
    fn byte(&mut self, b: u8) -> Result<()> {
        if self.fallback > 0 {
            self.fallback -= 1;
            return Ok(());
        }
        if self.s.dest == Dest::Image {
            if b.is_ascii_whitespace() {
                return Ok(());
            }
            let n = (b as char).to_digit(16).ok_or("invalid RTF")? as u8;
            if let Some(h) = self.high.take() {
                self.data.push(h * 16 + n)
            } else {
                self.high = Some(n)
            }
            return Ok(());
        }
        let c = if b < 128 {
            b as char
        } else {
            (match self.s.cp {
                1256 => &CP1256,
                720 => &CP720,
                864 => &CP864,
                28596 => &CP28596,
                _ => &CP1252,
            })[usize::from(b - 128)]
        };
        self.unit(c as u16)
    }
    fn unit(&mut self, u: u16) -> Result<()> {
        self.s.after_shppict = false;
        self.s.twin_slot = false;
        match self.s.dest {
            Dest::Skip | Dest::Image | Dest::Lists | Dest::Overrides => (),
            Dest::Header => {
                if u > 32 {
                    self.unread(RtfLoss::Headers)
                }
            }
            Dest::Instruction => {
                if self.instruction.len() < 64 {
                    self.instruction
                        .push(char::from_u32(u.into()).unwrap_or(' '))
                }
            }
            Dest::Colors => {
                if u == 59 {
                    if self.colors.len() > 65535 {
                        return Err("document work limit");
                    }
                    self.colors.push(self.rgb.take())
                }
            }
            Dest::Fonts if u == 59 => {
                if self.fonts.len() > 4096 {
                    return Err("document work limit");
                }
                self.fonts.insert(
                    self.s.font,
                    (
                        String::from_utf16_lossy(&self.text).trim().into(),
                        self.s.cp,
                    ),
                );
                self.text.clear()
            }
            Dest::Marker => {
                if self.marker.len() < 128 {
                    self.marker.push(char::from_u32(u.into()).unwrap_or('?'))
                }
            }
            _ => {
                if self.text.len() > 131072 || (self.s.dest == Dest::Fonts && self.text.len() > 256)
                {
                    return Err("document work limit");
                }
                self.text.push(u)
            }
        }
        Ok(())
    }
    fn flush(&mut self) {
        if self.s.dest == Dest::Body && !self.text.is_empty() {
            self.p.runs.push(Run {
                text: String::from_utf16_lossy(&self.text),
                format: self.s.fmt.clone(),
                picture: None,
            });
            self.text.clear();
            self.work += 1
        }
    }
    fn paragraph(&mut self) {
        self.flush();
        self.work += 1;
        let mut p = std::mem::take(&mut self.p);
        p.format = self.s.para.clone();
        let f = &mut p.format;
        if !self.marker.is_empty() || !f.list.is_empty() {
            let bullet = f
                .list
                .parse::<i32>()
                .ok()
                .and_then(|id| self.overrides.get(&id))
                .and_then(|id| self.definitions.get(id))
                .copied()
                .unwrap_or_else(|| {
                    !self.marker.trim().is_empty()
                        && !self.marker.chars().any(char::is_alphanumeric)
                });
            if f.list.is_empty() {
                f.list = if bullet { "1" } else { "2" }.into()
            }
            let style = self
                .doc
                .lists
                .entry(f.list.clone())
                .or_insert_with(|| edit::lists::style(bullet));
            let (text, _) =
                style.next_label(self.counts.entry(f.list.clone()).or_default(), f.level);
            p.runs.insert(
                0,
                Run {
                    text,
                    format: mark::mark_format(f, style.levels.get(f.level)),
                    picture: None,
                },
            );
            self.marker.clear();
        }
        if self.s.table {
            self.cell.paragraphs.push(p)
        } else {
            self.doc.blocks.push(Block::Paragraph(Box::new(p)))
        }
    }
    fn cell(&mut self) {
        self.s.table = true;
        self.paragraph();
        let i = self.row.len();
        let left = if i == 0 {
            0
        } else {
            self.edges.get(i - 1).copied().unwrap_or(0)
        };
        self.cell.width = self
            .edges
            .get(i)
            .map(|x| ((*x as f32 - left as f32) / 20.).clamp(1., 1584.));
        self.cell.column = i;
        self.cell.span = 1;
        self.cell.rows = 1;
        self.row.push(std::mem::take(&mut self.cell))
    }
    fn row(&mut self) {
        if !self.p.runs.is_empty() || !self.cell.paragraphs.is_empty() {
            self.cell()
        }
        if !self.row.is_empty() {
            let row = std::mem::take(&mut self.row);
            if let Some(Block::Table(t)) = self.doc.blocks.last_mut() {
                t.push(row)
            } else {
                self.doc.blocks.push(Block::Table(vec![row]))
            }
        }
        self.edges.clear();
        self.s.table = false
    }
    fn close(&mut self, mut parent: State) -> Result<()> {
        self.flush();
        if self.s.dest == Dest::Image && parent.dest != Dest::Image {
            if self.high.is_some() {
                return Err("invalid RTF");
            }
            let png = self.data.starts_with(b"\x89PNG\r\n\x1a\n");
            if png || self.data.starts_with(b"\xff\xd8") {
                self.objects += 1;
                let mut pic = std::mem::take(&mut self.image);
                pic.source = format!(
                    "word/media/image{}.{}",
                    self.objects,
                    if png { "png" } else { "jpg" }
                )
                .into();
                pic.data = Some(std::mem::take(&mut self.data).into());
                let mut format = parent.fmt.clone();
                format.object = self.objects;
                self.p.runs.push(Run {
                    text: "\u{fffc}".into(),
                    format,
                    picture: Some(pic),
                });
                self.s.shppict_decoded = true;
                self.work += 1
            } else if !self.data.is_empty() {
                // A drawing of Windows or the Mac, which is not read.
                self.unread(RtfLoss::Drawings)
            }
        }
        if self.s.dest == Dest::Instruction && parent.dest != Dest::Instruction {
            let instruction = std::mem::take(&mut self.instruction);
            self.unread(losses::field(&instruction))
        }
        if self.s.dest == Dest::Fonts && parent.dest != Dest::Fonts {
            self.text.clear()
        }
        if self.s.shppict {
            if parent.shppict {
                parent.shppict_decoded |= self.s.shppict_decoded
            } else {
                parent.after_shppict = self.s.shppict_decoded
            }
        }
        self.s = parent;
        Ok(())
    }
    fn word(&mut self, w: &str, n: i32) -> Result<()> {
        if self.s.dest == Dest::Skip {
            return Ok(());
        }
        // Only the first thing in the next group can be a twin.
        self.s.after_shppict = false;
        let twin = std::mem::take(&mut self.s.twin_slot);
        if matches!(self.s.dest, Dest::Lists | Dest::Overrides) {
            if self.definitions.len() > 1024 || self.overrides.len() > 1024 {
                return Err("document work limit");
            }
            match (self.s.dest, w) {
                (Dest::Lists, "list") => self.bullet = None,
                (Dest::Lists, "levelnfc" | "levelnfcn") => {
                    self.bullet.get_or_insert(n == 23);
                }
                (Dest::Lists, "listid") => {
                    self.definitions.insert(n, self.bullet.unwrap_or(false));
                }
                (Dest::Overrides, "listid") => self.list_id = n,
                (Dest::Overrides, "ls") => {
                    self.overrides.insert(n, self.list_id);
                }
                _ => (),
            }
            return Ok(());
        }
        if w == "u" {
            self.unit(n as u16)?;
            self.fallback = self.s.uc;
            return Ok(());
        }
        if w == "uc" {
            self.s.uc = n.clamp(0, 255) as usize;
            return Ok(());
        }
        if self.s.dest == Dest::Fonts {
            match w {
                "f" => self.s.font = n,
                "fcharset" if n == 178 => self.s.cp = 1256,
                "cpg" => self.s.cp = n,
                _ => (),
            }
            return Ok(());
        }
        if self.s.dest == Dest::Colors {
            if let Some(i) = ["red", "green", "blue"].iter().position(|v| *v == w) {
                self.rgb.get_or_insert([0; 3])[i] = n as u8
            }
            return Ok(());
        }
        let pt = n as f32 / 20.;
        if self.s.dest == Dest::Image {
            match w {
                "picwgoal" => self.image.width = pt.clamp(1., 1584.),
                "pichgoal" => self.image.height = pt.clamp(1., 1584.),
                "picw" => self.image.width = (n as f32 * 0.75).clamp(1., 1584.),
                "pich" => self.image.height = (n as f32 * 0.75).clamp(1., 1584.),
                _ => (),
            }
            return Ok(());
        }
        match w {
            "tab" => return self.unit(9),
            "line" => return self.unit(10),
            "bullet" => return self.unit(8226),
            "emdash" => return self.unit(8212),
            "endash" => return self.unit(8211),
            "lquote" => return self.unit(8216),
            "rquote" => return self.unit(8217),
            "ldblquote" => return self.unit(8220),
            "rdblquote" => return self.unit(8221),
            _ => (),
        }
        if self.s.dest == Dest::Header && w == "chpgn" {
            self.unread(RtfLoss::Headers)
        }
        if self.s.dest != Dest::Body {
            return Ok(());
        }
        self.flush();
        let s = &mut self.s;
        let color = |n: i32| n > 0 && self.colors.get(n as usize).copied().flatten().is_some();
        match w {
            "fonttbl" => s.dest = Dest::Fonts,
            "listtable" => s.dest = Dest::Lists,
            "listoverridetable" => s.dest = Dest::Overrides,
            "deff" => self.default_font = n,
            "colortbl" => s.dest = Dest::Colors,
            "stylesheet" | "info" | "filetbl" | "datastore" | "xmlnstbl" | "themedata"
            | "generator" => s.dest = Dest::Skip,
            "header" | "footer" | "headerl" | "headerr" | "footerl" | "footerr" | "headerf"
            | "footerf" => s.dest = Dest::Header,
            "fldinst" => s.dest = Dest::Instruction,
            "object" | "shp" => {
                s.dest = Dest::Skip;
                self.unread(RtfLoss::Drawings)
            }
            "shppict" => {
                s.shppict = true;
                s.shppict_decoded = false
            }
            "nonshppict" => self.old_picture(twin),
            // Its text is read, as text of the paragraph it is in.
            "footnote" => self.unread(RtfLoss::Notes),
            "revised" | "deleted" if n != 0 => self.unread(RtfLoss::Changes),
            "pict" => {
                s.dest = Dest::Image;
                self.data.clear();
                self.high = None;
                self.image = Picture {
                    width: 72.,
                    height: 72.,
                    ..Default::default()
                }
            }
            "listtext" | "pntext" => s.dest = Dest::Marker,
            "ansicpg" => {
                s.cp = n;
                self.ansi = n
            }
            "f" => {
                if let Some((font, cp)) = self.fonts.get(&n) {
                    s.fmt.font = font.clone();
                    s.cp = *cp
                }
            }
            "plain" => {
                s.fmt = Format::default();
                s.cp = self.ansi;
                if let Some((name, cp)) = self.fonts.get(&self.default_font) {
                    s.fmt.font = name.clone();
                    s.cp = *cp
                }
            }
            "b" => s.fmt.bold = n != 0,
            "i" => s.fmt.italic = n != 0,
            "ul" => s.fmt.underline = n != 0,
            "ulnone" => s.fmt.underline = false,
            "strike" => s.fmt.strike = n != 0,
            "v" => s.fmt.hidden = n != 0,
            "fs" => s.fmt.size = Some((n as f32 / 2.).clamp(1., 1638.)),
            "cf" => s.fmt.color = self.colors.get(n as usize).copied().flatten(),
            "highlight" => s.fmt.highlight = self.colors.get(n as usize).copied().flatten(),
            "rtlch" | "ltrch" => s.fmt.rtl = w == "rtlch",
            "pard" => {
                s.para = Format::default();
                s.table = false;
                s.table_border = false
            }
            "rtlpar" | "ltrpar" => {
                s.para.bidi = Some(w == "rtlpar");
                s.para.rtl = w == "rtlpar"
            }
            "ql" | "qr" | "qc" | "qj" => {
                s.para.align = match w {
                    "qr" => "right",
                    "qc" => "center",
                    "qj" => "both",
                    _ => "left",
                }
                .into()
            }
            "li" => s.para.indent[0] = pt,
            "ri" => s.para.indent[1] = pt,
            "fi" => s.para.indent[2] = pt,
            "sa" => s.para.spacing[1] = Some(pt),
            "sb" => s.para.spacing[0] = Some(pt),
            "ls" if n > 0 => {
                if self.doc.lists.len() > 1024 {
                    return Err("document work limit");
                }
                s.para.list = n.to_string().into()
            }
            "ilvl" => s.para.level = n.clamp(0, 8) as usize,
            "par" => self.paragraph(),
            "page" => {
                if !self.p.runs.is_empty() {
                    self.paragraph()
                }
                self.doc.blocks.push(Block::Break);
                self.work += 1
            }
            "trhdr" | "rtlrow" if n != 0 => self.unread(RtfLoss::Tables),
            "clmgf" | "clmrg" | "clvmgf" | "clvmrg" => self.unread(RtfLoss::Tables),
            "clcbpat" | "clcfpat" | "clcbpatraw" | "clcfpatraw" if color(n) => {
                self.unread(RtfLoss::Tables)
            }
            "clshdng" | "clshdngraw" if n > 0 => self.unread(RtfLoss::Tables),
            "clbrdrt" | "clbrdrb" | "clbrdrl" | "clbrdrr" | "trbrdrt" | "trbrdrb" | "trbrdrl"
            | "trbrdrr" | "trbrdrh" | "trbrdrv" => s.table_border = true,
            // Word says the last of these of each cell without lines.
            "brdrnone" | "brdrnil" | "brdrtbl" => s.table_border = false,
            "brdrw" if n <= 0 => (),
            "brdrcf" => (),
            _ if s.table_border && w.starts_with("brdr") => self.unread(RtfLoss::Tables),
            "trowd" => {
                s.table_border = false;
                self.edges.clear()
            }
            "cellx" => {
                s.table_border = false;
                if self.edges.len() > 1024 {
                    return Err("document work limit");
                }
                self.edges.push(n)
            }
            "intbl" => s.table = true,
            "cell" => {
                s.table_border = false;
                self.cell()
            }
            "row" => {
                s.table_border = false;
                self.row()
            }
            _ => (),
        }
        Ok(())
    }
}

pub(crate) fn read(bytes: &[u8]) -> Result<Document> {
    if bytes.len() > package::INPUT {
        return Err("document text exceeds size limit");
    }
    if !bytes.starts_with(b"{\\rtf1") {
        return Err("invalid RTF");
    }
    let mut r = Reader {
        ansi: 1252,
        doc: edit::EditSession::new_blank(false).document().clone(),
        s: State {
            cp: 1252,
            uc: 1,
            ..Default::default()
        },
        ..Default::default()
    };
    r.doc.blocks.clear();
    let mut stack = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if r.work > 90000 || stack.len() > 128 || r.row.len() > 1024 {
            return Err("document work limit");
        }
        let b = bytes[i];
        i += 1;
        match b {
            b'{' => {
                r.flush();
                r.fallback = 0;
                let twin_slot = std::mem::take(&mut r.s.after_shppict);
                r.s.twin_slot = false;
                stack.push(r.s.clone());
                r.s.twin_slot = twin_slot
            }
            b'}' => {
                let parent = stack.pop().ok_or("invalid RTF")?;
                r.fallback = 0;
                if stack.is_empty() {
                    if !bytes[i..]
                        .iter()
                        .all(|b| b.is_ascii_whitespace() || *b == 0)
                    {
                        return Err("invalid RTF");
                    }
                    r.flush();
                    if !r.p.runs.is_empty() {
                        r.paragraph()
                    }
                    r.row();
                    let unread = r.doc.rtf_unread.len();
                    if unread > 0 {
                        tracing::info!(losses = unread, "RTF file was not read in full");
                    }
                    return Ok(r.doc);
                }
                r.close(parent)?
            }
            b'\r' | b'\n' => (),
            b'\\' => {
                let c = *bytes.get(i).ok_or("invalid RTF")?;
                i += 1;
                match c {
                    b'\\' | b'{' | b'}' => r.byte(c)?,
                    b'*' => r.ignorable(&bytes[i..]),
                    b'~' | b'-' | b'_' => {
                        if r.fallback > 0 {
                            r.fallback -= 1
                        } else {
                            r.unit(match c {
                                b'~' => 160,
                                b'-' => 173,
                                _ => 8209,
                            })?
                        }
                    }
                    b'\'' => {
                        let hex = bytes.get(i..i + 2).ok_or("invalid RTF")?;
                        let byte = u8::from_str_radix(
                            std::str::from_utf8(hex).map_err(|_| "invalid RTF")?,
                            16,
                        )
                        .map_err(|_| "invalid RTF")?;
                        i += 2;
                        r.byte(byte)?
                    }
                    _ if c.is_ascii_alphabetic() => {
                        let start = i - 1;
                        while bytes.get(i).is_some_and(u8::is_ascii_alphabetic) {
                            i += 1
                        }
                        let w = std::str::from_utf8(&bytes[start..i]).map_err(|_| "invalid RTF")?;
                        let start = i;
                        if bytes.get(i) == Some(&b'-') {
                            i += 1
                        }
                        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                            i += 1
                        }
                        let n = if start == i {
                            1
                        } else {
                            std::str::from_utf8(&bytes[start..i])
                                .ok()
                                .and_then(|s| s.parse::<i32>().ok())
                                .ok_or("invalid RTF")?
                        };
                        if bytes.get(i) == Some(&b' ') {
                            i += 1
                        }
                        if w == "bin" {
                            let end = i
                                .checked_add(n as usize)
                                .filter(|e| *e <= bytes.len())
                                .ok_or("invalid RTF")?;
                            if r.s.dest == Dest::Image {
                                r.data.extend_from_slice(&bytes[i..end])
                            }
                            i = end
                        } else if r.fallback > 0 && w != "u" {
                            r.fallback -= 1
                        } else {
                            r.word(w, n)?
                        }
                    }
                    _ => (),
                }
            }
            _ => r.byte(b)?,
        }
    }
    Err("invalid RTF")
}

fn escape(out: &mut String, text: &str) {
    for u in text.encode_utf16() {
        match u {
            9 => out.push_str("\\tab "),
            10 => out.push_str("\\line "),
            92 | 123 | 125 => {
                out.push('\\');
                out.push(u as u8 as char)
            }
            32..=126 => out.push(u as u8 as char),
            _ => write!(out, "\\u{}?", u as i16).unwrap(),
        }
    }
}
#[derive(Default)]
struct Writer {
    body: String,
    fonts: Vec<Arc<str>>,
    colors: Vec<Color>,
    lists: BTreeMap<Arc<str>, (usize, bool)>,
}
impl Writer {
    fn paragraph(&mut self, doc: &Document, p: &Paragraph, cell: bool) -> Result<()> {
        let out = &mut self.body;
        let f = &p.format;
        out.push_str("\\pard\\plain");
        if cell {
            out.push_str("\\intbl")
        }
        out.push_str(if f.bidi.unwrap_or(f.rtl) {
            "\\rtlpar"
        } else {
            "\\ltrpar"
        });
        out.push_str(match &*f.align {
            "right" => "\\qr",
            "center" => "\\qc",
            "both" | "justify" => "\\qj",
            _ => "\\ql",
        });
        for (key, val) in ["li", "ri", "fi"].into_iter().zip(f.indent).chain(
            ["sb", "sa"]
                .into_iter()
                .zip(f.spacing.iter().take(2).map(|v| v.unwrap_or_default())),
        ) {
            if val != 0. {
                write!(out, "\\{key}{}", (val * 20.).round() as i32).unwrap()
            }
        }
        let kind = edit::list_kind(doc, p);
        if !kind.is_empty() {
            let id = self.lists.len() + 1;
            let (id, bullet) = *self
                .lists
                .entry(f.list.clone())
                .or_insert((id, kind == "bullet"));
            write!(out, "\\ls{id}\\ilvl{}{{\\listtext ", f.level.min(8)).unwrap();
            let label = p
                .runs
                .iter()
                .find(|r| r.format.generated_marker)
                .map(|r| r.text.trim())
                .unwrap_or(if bullet { "•" } else { "1." });
            escape(out, label);
            out.push_str("\\tab }");
        }
        for run in &p.runs {
            let f = &run.format;
            if f.generated_marker {
                continue;
            }
            if let Some(pic) = &run.picture {
                let data = pic.data.as_deref().ok_or("invalid image")?;
                let kind = if data.starts_with(b"\x89PNG") {
                    "pngblip"
                } else if data.starts_with(b"\xff\xd8") {
                    "jpegblip"
                } else {
                    return Err("invalid image");
                };
                if data.len() > package::INPUT / 2 {
                    return Err("document work limit");
                }
                write!(
                    out,
                    "{{\\pict\\{kind}\\picwgoal{}\\pichgoal{} ",
                    (pic.width * 20.) as i32,
                    (pic.height * 20.) as i32
                )
                .unwrap();
                for b in data {
                    write!(out, "{b:02x}").unwrap()
                }
                out.push('}');
            } else {
                out.push('{');
                for (on, key) in [
                    (f.bold, "b"),
                    (f.italic, "i"),
                    (f.underline, "ul"),
                    (f.strike, "strike"),
                    (f.rtl, "rtlch"),
                ] {
                    if on {
                        write!(out, "\\{key}").unwrap()
                    }
                }
                if let Some(size) = f.size {
                    write!(out, "\\fs{}", (size * 2.).round() as i32).unwrap()
                }
                if !f.font.is_empty() {
                    let i = self
                        .fonts
                        .iter()
                        .position(|x| x == &f.font)
                        .unwrap_or_else(|| {
                            self.fonts.push(f.font.clone());
                            self.fonts.len() - 1
                        });
                    write!(out, "\\f{i}").unwrap()
                }
                for (key, c) in [("cf", f.color), ("highlight", f.highlight)] {
                    if let Some(c) = c {
                        let i = self.colors.iter().position(|x| *x == c).unwrap_or_else(|| {
                            self.colors.push(c);
                            self.colors.len() - 1
                        });
                        write!(out, "\\{key}{}", i + 1).unwrap()
                    }
                }
                // A delimiter is consumed only after a control word.
                if !out.ends_with('{') {
                    out.push(' ')
                }
                escape(out, &run.text);
                out.push('}')
            }
            if out.len() > package::INPUT {
                return Err("document work limit");
            }
        }
        Ok(())
    }
}

/// Serialize editable body content using Unicode RTF with ANSI fallbacks.
/// What that leaves out of `doc` is what [`rtf_losses`] says.
pub fn write(doc: &Document) -> Result<Vec<u8>> {
    if doc.incomplete() {
        return Err("refusing to serialize truncated document");
    }
    let mut w = Writer {
        fonts: vec!["Arial".into()],
        ..Default::default()
    };
    for block in &doc.blocks {
        match block {
            Block::Paragraph(p) => {
                w.paragraph(doc, p, false)?;
                w.body.push_str("\\par\n")
            }
            Block::Break => w.body.push_str("\\page\n"),
            Block::Table(rows) => {
                for row in rows {
                    w.body.push_str("\\trowd");
                    let mut x = 0.;
                    for c in row {
                        x += c.width.unwrap_or(100.) * 20.;
                        write!(w.body, "\\cellx{}", x.round() as i32).unwrap()
                    }
                    for c in row {
                        for (i, p) in c.paragraphs.iter().enumerate() {
                            if i > 0 {
                                w.body.push_str("\\par ")
                            }
                            w.paragraph(doc, p, true)?
                        }
                        w.body.push_str("\\cell ")
                    }
                    w.body.push_str("\\row\n")
                }
            }
        }
    }
    let mut out = String::from("{\\rtf1\\ansi\\ansicpg1252\\uc1\\deff0{\\fonttbl");
    for (i, font) in w.fonts.iter().enumerate() {
        write!(out, "{{\\f{i}\\fnil ").unwrap();
        escape(&mut out, &font.replace(';', " "));
        out.push_str(";}")
    }
    out.push_str("}{\\colortbl ;");
    for [r, g, b] in w.colors {
        write!(out, "\\red{r}\\green{g}\\blue{b};").unwrap()
    }
    out.push('}');
    if !w.lists.is_empty() {
        out.push_str("{\\*\\listtable");
        for &(id, bullet) in w.lists.values() {
            write!(out, "{{\\list\\listtemplateid{id}").unwrap();
            for level in 0..9 {
                out.push_str("{\\listlevel");
                if bullet {
                    out.push_str(
                        "\\levelnfc23\\levelstartat1{\\leveltext\\'01\\u8226?;}{\\levelnumbers;}",
                    )
                } else {
                    write!(out,"\\levelnfc0\\levelstartat1{{\\leveltext\\'02\\'{level:02x}.;}}{{\\levelnumbers\\'01;}}").unwrap()
                }
                write!(out, "\\fi-360\\li{}}}", 720 * (level + 1)).unwrap()
            }
            write!(out, "\\listid{id}}}").unwrap()
        }
        out.push_str("}{\\*\\listoverridetable");
        for &(id, _) in w.lists.values() {
            write!(
                out,
                "{{\\listoverride\\listid{id}\\listoverridecount0\\ls{id}}}"
            )
            .unwrap()
        }
        out.push('}')
    }
    out.push_str(&w.body);
    out.push('}');
    if out.len() > package::INPUT {
        return Err("document work limit");
    }
    // A save must respect the same complexity limits as a subsequent open.
    let bytes = out.into_bytes();
    read(&bytes)?;
    Ok(bytes)
}

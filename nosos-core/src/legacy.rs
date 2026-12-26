// SPDX-License-Identifier: MPL-2.0
//! Word 97–2003 import. Build a fresh, passive OOXML package so subsequent
//! edits use the normal patcher without retaining OLE objects or macros.
mod cfb;
mod output;
mod properties;
use crate::{Document, Result};
use properties::Properties;

const BAD: &str = "invalid legacy Word document";
const LIMIT: &str = "legacy Word document limit";
pub(crate) fn matches(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1")
}
fn slice(b: &[u8], at: usize, len: usize) -> Result<&[u8]> {
    b.get(at..)
        .and_then(|s| s.get(..len))
        .ok_or("invalid legacy Word document")
}
fn word(b: &[u8], at: usize) -> Result<usize> {
    let x = slice(b, at, 2)?;
    Ok(u16::from_le_bytes([x[0], x[1]]) as usize)
}
fn dword(b: &[u8], at: usize) -> Result<usize> {
    let x = slice(b, at, 4)?;
    Ok(u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize)
}
struct Fib<'a> {
    doc: &'a [u8],
    table: &'a [u8],
}
impl Fib<'_> {
    // FibRgFcLcb97 follows FibBase, FibRgW97 and FibRgLw97.
    fn part(&self, index: usize) -> Result<&[u8]> {
        let at = 154 + 8 * index;
        let len = dword(self.doc, at + 4)?;
        if len == 0 {
            return Ok(&[]);
        }
        slice(self.table, dword(self.doc, at)?, len)
    }
    fn story(&self, index: usize) -> Result<usize> {
        let n = dword(self.doc, 76 + index * 4)?;
        if n > 4 << 20 {
            return Err("legacy Word document limit");
        }
        Ok(n)
    }
}
pub(crate) fn parse(bytes: &[u8]) -> Result<Document> {
    let mut file = cfb::Compound::open(bytes)?;
    let doc = file
        .stream("worddocument")?
        .ok_or("unsupported compound document")?;
    if word(&doc, 0)? != 0xa5ec || !matches!(word(&doc, 2)?, 0xc1 | 0xd9 | 0x101 | 0x10c | 0x112) {
        return Err("unsupported legacy Word version");
    }
    let flags = word(&doc, 10)?;
    if flags & 0x8100 != 0 {
        return Err("encrypted legacy Word document");
    }
    if word(&doc, 32)? != 14 || word(&doc, 62)? != 22 || word(&doc, 152)? < 93 {
        return Err(BAD);
    }
    slice(&doc, 154, 8 * word(&doc, 152)?)?;
    let table = file
        .stream(if flags & 0x200 != 0 {
            "1table"
        } else {
            "0table"
        })?
        .ok_or(BAD)?;
    let data = file.stream("data")?.unwrap_or_default();
    let fib = Fib {
        doc: &doc,
        table: &table,
    };
    drop(file);
    let text = pieces(&fib)?;
    let chars = properties::read(&fib, false)?;
    let paras = properties::read(&fib, true)?;
    let package = output::convert(&fib, &text, &chars, &paras, &data)?;
    drop((text, chars, paras, data, doc, table));
    let imported = crate::parse(&package)?;
    if imported.truncated {
        return Err(LIMIT);
    }
    Ok(imported)
}

// Keep one record per Word character position (UTF-16 code unit), even
// across piece boundaries. Formatting runs use byte positions instead.
struct Unit {
    fc: usize,
    code: u16,
}
fn pieces(fib: &Fib<'_>) -> Result<Vec<Unit>> {
    let mut clx = fib.part(33)?;
    while clx.first() == Some(&1) {
        clx = clx.get(3 + word(clx, 1)?..).ok_or(BAD)?;
    }
    if clx.first() != Some(&2) {
        return Err(BAD);
    }
    let plc = slice(clx, 5, dword(clx, 1)?)?;
    if plc.len() < 16 || plc.len() % 12 != 4 || dword(plc, 0)? != 0 {
        return Err(BAD);
    }
    let count = plc.len() / 12;
    if count > 100_000 {
        return Err(LIMIT);
    }
    let total = dword(plc, count * 4)?;
    if total > 4 << 20 {
        return Err(LIMIT);
    }
    let mut text = Vec::with_capacity(total.min(64 << 10));
    let arabic = word(fib.doc, 6)? & 0x3ff == 1 || word(fib.doc, 20)? == 178;
    for i in 0..count {
        let end = dword(plc, 4 * (i + 1))?;
        if end <= text.len() || end > total {
            return Err(BAD);
        }
        let raw = dword(plc, 4 * (count + 1) + 8 * i + 2)?;
        let compressed = raw & 0x4000_0000 != 0;
        if raw & 0x8000_0000 != 0 || (compressed && raw & 1 != 0) {
            return Err(BAD);
        }
        let width = if compressed { 1 } else { 2 };
        let start = if compressed {
            (raw & 0x3fff_ffff) / 2
        } else {
            raw
        };
        if start < 154 + 8 * word(fib.doc, 152)? {
            return Err(BAD);
        }
        let bytes = slice(fib.doc, start, width * (end - text.len()))?;
        for (k, b) in bytes.chunks_exact(width).enumerate() {
            let code = if compressed {
                decode(b[0], arabic)
            } else {
                u16::from_le_bytes([b[0], b[1]])
            };
            text.push(Unit {
                fc: start + k * width,
                code,
            });
        }
    }
    let mut required = 0;
    for i in [0, 1, 2, 4, 5, 6, 7] {
        required += fib.story(i)?
    }
    if fib.story(0)? == 0 || required > total || total - required > 1 {
        return Err(BAD);
    }
    Ok(text)
}
fn decode(b: u8, arabic: bool) -> u16 {
    if b < 128 {
        return b.into();
    }
    let table = if arabic { &CP1256 } else { &CP1252 };
    table[usize::from(b - 128)]
}
const CP1256: [u16; 128] = [
    0x20ac, 0x67e, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x679, 0x2039,
    0x152, 0x686, 0x698, 0x688, 0x6af, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014,
    0x6a9, 0x2122, 0x691, 0x203a, 0x153, 0x200c, 0x200d, 0x6ba, 0xa0, 0x60c, 0xa2, 0xa3, 0xa4,
    0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0x6be, 0xab, 0xac, 0xad, 0xae, 0xaf, 0xb0, 0xb1, 0xb2, 0xb3,
    0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0x61b, 0xbb, 0xbc, 0xbd, 0xbe, 0x61f, 0x6c1, 0x621, 0x622,
    0x623, 0x624, 0x625, 0x626, 0x627, 0x628, 0x629, 0x62a, 0x62b, 0x62c, 0x62d, 0x62e, 0x62f,
    0x630, 0x631, 0x632, 0x633, 0x634, 0x635, 0x636, 0xd7, 0x637, 0x638, 0x639, 0x63a, 0x640,
    0x641, 0x642, 0x643, 0xe0, 0x644, 0xe2, 0x645, 0x646, 0x647, 0x648, 0xe7, 0xe8, 0xe9, 0xea,
    0xeb, 0x649, 0x64a, 0xee, 0xef, 0x64b, 0x64c, 0x64d, 0x64e, 0xf4, 0x64f, 0x650, 0xf7, 0x651,
    0xf9, 0x652, 0xfb, 0xfc, 0x200e, 0x200f, 0x6d2,
];
const CP1252: [u16; 128] = [
    0x20ac, 0xfffd, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160, 0x2039,
    0x152, 0xfffd, 0x17d, 0xfffd, 0xfffd, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013, 0x2014,
    0x2dc, 0x2122, 0x161, 0x203a, 0x153, 0xfffd, 0x17e, 0x178, 0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf, 0xb0, 0xb1, 0xb2, 0xb3, 0xb4, 0xb5,
    0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xbb, 0xbc, 0xbd, 0xbe, 0xbf, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xcb, 0xcc, 0xcd, 0xce, 0xcf, 0xd0, 0xd1, 0xd2, 0xd3, 0xd4, 0xd5,
    0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xdb, 0xdc, 0xdd, 0xde, 0xdf, 0xe0, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5,
    0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xeb, 0xec, 0xed, 0xee, 0xef, 0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5,
    0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xfb, 0xfc, 0xfd, 0xfe, 0xff,
];

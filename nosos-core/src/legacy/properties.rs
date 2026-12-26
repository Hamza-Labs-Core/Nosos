// SPDX-License-Identifier: MPL-2.0
//! MS-DOC PlcBteChpx/PlcBtePapx and the 512-byte formatting pages.
use super::{dword, slice, word, Fib, Result, BAD, LIMIT};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Properties {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub size: usize,
    pub rtl: bool,
    pub align: u8,
    pub table: bool,
    pub row: bool,
    pub table_rtl: bool,
    pub list: usize,
    pub level: u8,
    pub picture: Option<usize>,
}
pub(super) type Runs = BTreeMap<usize, (usize, Properties)>;
pub(super) fn at(runs: &Runs, fc: usize) -> Properties {
    runs.range(..=fc)
        .next_back()
        .filter(|(_, (end, _))| fc < *end)
        .map(|(_, (_, props))| *props)
        .unwrap_or_default()
}
pub(super) fn read(fib: &Fib<'_>, paragraph: bool) -> Result<Runs> {
    let index = fib.part(if paragraph { 13 } else { 12 })?;
    let mut runs = Runs::new();
    if index.is_empty() {
        return Ok(runs);
    }
    if index.len() % 8 != 4 {
        return Err(BAD);
    }
    let n = index.len() / 8;
    if n > 8192 {
        return Err(LIMIT);
    }
    let mut budget = 16_usize << 20;
    let mut count = 0;
    for i in 0..n {
        let pn = dword(index, 4 * (n + 1 + i))? & 0x3f_ffff;
        let page = slice(fib.doc, pn * 512, 512)?;
        let items = usize::from(page[511]);
        let stride = if paragraph { 13 } else { 1 };
        let records = 4 * (items + 1);
        if records + items * stride > 511 {
            return Err(BAD);
        }
        count += items;
        if count > 150_000 {
            return Err(LIMIT);
        }
        for j in 0..items {
            let start = dword(page, 4 * j)?;
            let end = dword(page, 4 * j + 4)?;
            let offset = 2 * usize::from(page[records + j * stride]);
            if start >= end {
                return Err(BAD);
            }
            if offset == 0 {
                continue;
            }
            let len = usize::from(page[offset]);
            let grp = if !paragraph {
                slice(page, offset + 1, len)?
            } else {
                let papx = if len == 0 {
                    slice(page, offset + 2, 2 * usize::from(page[offset + 1]))?
                } else {
                    slice(page, offset + 1, len * 2 - 1)?
                };
                papx.get(2..).ok_or(BAD)?
            };
            budget = budget.checked_sub(grp.len()).ok_or(LIMIT)?;
            runs.insert(start, (end, parse(grp)?));
        }
    }
    Ok(runs)
}
fn parse(mut grp: &[u8]) -> Result<Properties> {
    let mut p = Properties::default();
    while grp.len() >= 2 {
        let op = word(grp, 0)?;
        grp = &grp[2..];
        // spra identifies the operand size even for properties we skip.
        let n = match op >> 13 {
            0 | 1 => 1,
            2 | 4 | 5 => 2,
            3 => 4,
            7 => 3,
            _ if matches!(op, 0xd608 | 0xd606) => {
                let n = word(grp, 0)?;
                grp = &grp[2..];
                n.checked_sub(1).ok_or(BAD)?
            }
            _ => {
                let (&n, rest) = grp.split_first().ok_or(BAD)?;
                grp = rest;
                usize::from(n)
            }
        };
        let data = slice(grp, 0, n)?;
        grp = &grp[n..];
        let value = data.first().copied().unwrap_or_default();
        let on = value & 1 != 0;
        match op {
            0x0835 | 0x085c => p.bold = on,
            0x0836 | 0x085d => p.italic = on,
            0x0837 => p.strike = on,
            0x2a3e => p.underline = value != 0,
            0x4a43 | 0x4a61 => p.size = word(data, 0)?.clamp(2, 3276),
            0x085a | 0x2441 => p.rtl = on,
            0x2403 | 0x2461 => p.align = value,
            0x2416 => p.table = on,
            0x2417 => p.row = on,
            0x560b => p.table_rtl = on,
            0x460b => p.list = word(data, 0)?,
            0x260a => p.level = value.min(8),
            0x6a03 => p.picture = Some(dword(data, 0)?),
            _ => (),
        }
    }
    Ok(p)
}

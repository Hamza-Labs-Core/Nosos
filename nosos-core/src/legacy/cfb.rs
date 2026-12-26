// SPDX-License-Identifier: MPL-2.0
//! MS-CFB v3/v4. Only visit root streams. Never descend into embedded objects.
use super::{dword, word, Result, BAD, LIMIT};
const END: usize = 0xffff_fffe;
const FREE: usize = 0xffff_ffff;

struct Sectors<'a> {
    bytes: &'a [u8],
    size: usize,
    taken: Vec<bool>,
    fat: Vec<usize>,
}
impl<'a> Sectors<'a> {
    fn take(&mut self, id: usize) -> Result<&'a [u8]> {
        if std::mem::replace(self.taken.get_mut(id).ok_or(BAD)?, true) {
            return Err(BAD);
        }
        self.bytes.chunks_exact(self.size).nth(id).ok_or(BAD)
    }
    fn chain(&mut self, mut id: usize, len: Option<usize>) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        while id != END {
            if len.is_some_and(|n| out.len() >= n) {
                return Err(BAD);
            }
            if len.is_none() && out.len() >= 4 << 20 {
                return Err(LIMIT);
            }
            out.extend_from_slice(self.take(id)?);
            id = *self.fat.get(id).ok_or(BAD)?;
        }
        if let Some(n) = len {
            if out.len() < n {
                return Err(BAD);
            }
            out.truncate(n);
        }
        Ok(out)
    }
}
fn entries(data: &[u8]) -> impl Iterator<Item = usize> + '_ {
    data.as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b) as usize)
}
pub(super) struct Compound<'a> {
    disk: Sectors<'a>,
    directory: Vec<u8>,
    mini: Vec<u8>,
    mini_fat: Vec<usize>,
    mini_taken: Vec<bool>,
    streams: std::collections::HashMap<String, usize>,
}
impl<'a> Compound<'a> {
    pub fn open(b: &'a [u8]) -> Result<Self> {
        if b.len() > 64 << 20 {
            return Err(LIMIT);
        }
        let size = match (word(b, 26)?, word(b, 30)?) {
            (3, 9) => 512,
            (4, 12) => 4096,
            _ => return Err(BAD),
        };
        if word(b, 28)? != 0xfffe
            || word(b, 32)? != 6
            || dword(b, 56)? != 4096
            || !b.len().is_multiple_of(size)
        {
            return Err(BAD);
        }
        let bytes = b.get(size..).ok_or(BAD)?;
        let count = bytes.len() / size;
        let mut disk = Sectors {
            bytes,
            size,
            taken: vec![false; count],
            fat: vec![],
        };
        let n = dword(b, 44)?;
        if n == 0 || n > count.div_ceil(size / 4) + 1 {
            return Err(BAD);
        }
        let mut ids: Vec<_> = entries(&b[76..512]).take(n).collect();
        let mut next = dword(b, 68)?;
        let extra = dword(b, 72)?;
        if extra != n.saturating_sub(109).div_ceil(size / 4 - 1) {
            return Err(BAD);
        }
        for _ in 0..extra {
            let page = disk.take(next)?;
            ids.extend(entries(&page[..size - 4]).take(n - ids.len()));
            next = dword(page, size - 4)?;
        }
        if extra > 0 && next != END {
            return Err(BAD);
        }
        for id in ids {
            let page = disk.take(id)?;
            disk.fat.extend(entries(page));
        }
        let directory = disk.chain(dword(b, 48)?, None)?;
        if directory.get(66) != Some(&5) {
            return Err(BAD);
        }
        let mini = disk.chain(dword(&directory, 116)?, Some(dword(&directory, 120)?))?;
        let mini_taken = vec![false; mini.len() / 64];
        let pages = dword(b, 64)?;
        if pages > mini_taken.len().div_ceil(size / 4) + 1 {
            return Err(BAD);
        }
        let mini_fat = if pages == 0 {
            vec![]
        } else {
            entries(&disk.chain(dword(b, 60)?, Some(pages * size))?).collect()
        };
        let mut streams = std::collections::HashMap::new();
        let mut seen = vec![false; directory.len() / 128];
        let mut stack = vec![dword(&directory, 76)?];
        while let Some(id) = stack.pop() {
            if id == FREE {
                continue;
            }
            if std::mem::replace(seen.get_mut(id).ok_or(BAD)?, true) {
                return Err(BAD);
            }
            let entry = &directory[id * 128..];
            stack.extend([dword(entry, 68)?, dword(entry, 72)?]);
            if entry[66] != 2 {
                continue;
            }
            let len = word(entry, 64)?;
            if !(2..=64).contains(&len) || !len.is_multiple_of(2) || word(entry, len - 2)? != 0 {
                return Err(BAD);
            }
            let name = String::from_utf16_lossy(
                &entry[..len - 2]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| u16::from_le_bytes(*p))
                    .collect::<Vec<_>>(),
            )
            .to_ascii_lowercase();
            if streams.insert(name, id).is_some() {
                return Err(BAD);
            }
        }
        Ok(Self {
            disk,
            directory,
            mini,
            mini_fat,
            mini_taken,
            streams,
        })
    }
    pub fn stream(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        let Some(&id) = self.streams.get(name) else {
            return Ok(None);
        };
        let e = &self.directory[id * 128..];
        let start = dword(e, 116)?;
        let len = dword(e, 120)?;
        if self.disk.size == 4096 && dword(e, 124)? != 0 {
            return Err(BAD);
        }
        if len >= 4096 {
            return self.disk.chain(start, Some(len)).map(Some);
        }
        let mut small = Sectors {
            bytes: &self.mini,
            size: 64,
            taken: std::mem::take(&mut self.mini_taken),
            fat: std::mem::take(&mut self.mini_fat),
        };
        let result = small.chain(start, Some(len))?;
        self.mini_taken = small.taken;
        self.mini_fat = small.fat;
        Ok(Some(result))
    }
}

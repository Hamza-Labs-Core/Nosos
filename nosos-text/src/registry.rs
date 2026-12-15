// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::sync::{Mutex, OnceLock};
/// Host-provided fonts retain stable IDs for outstanding display lists. Registration
/// is process-wide and bounded. Never register fonts supplied by an attachment.
static EXTRA: [OnceLock<Face<'static>>; 32] = [const { OnceLock::new() }; 32];
static REGISTERED: Mutex<Vec<(String, u16, bool, usize)>> = Mutex::new(Vec::new());
#[derive(Default)]
pub struct FontRegistry {
    system: fontdb::Database,
}
impl FontRegistry {
    pub fn load_system_fonts(&mut self) {
        self.system.load_system_fonts()
    }
    pub fn register(
        &self,
        name: &str,
        weight: u16,
        italic: bool,
        data: &[u8],
        index: u32,
    ) -> Result<Font, Error> {
        if name.len() > 128 || data.len() > 16 << 20 || Face::from_slice(data, index).is_none() {
            return Err(Error::Font);
        }
        let mut reg = REGISTERED.lock().map_err(|_| Error::Font)?;
        if let Some(i) = reg
            .iter()
            .position(|(n, w, it, _)| n.eq_ignore_ascii_case(name) && *w == weight && *it == italic)
        {
            return Ok(Font(24 + i as u8));
        }
        if reg.len() >= EXTRA.len()
            || reg.iter().map(|v| v.3).sum::<usize>() + data.len() > 64 << 20
        {
            return Err(Error::Limit);
        }
        let id = reg.len();
        let data = Box::leak(data.to_vec().into_boxed_slice());
        let face = Face::from_slice(data, index).ok_or(Error::Font)?;
        EXTRA[id].set(face).map_err(|_| Error::Font)?;
        reg.push((name.into(), weight, italic, data.len()));
        Ok(Font(24 + id as u8))
    }
    pub fn resolve(&self, name: &str, weight: u16, italic: bool) -> Font {
        let mut best = None;
        if let Ok(reg) = REGISTERED.lock() {
            best = reg
                .iter()
                .enumerate()
                .filter(|(_, v)| v.0.eq_ignore_ascii_case(name))
                .min_by_key(|(_, v)| {
                    v.1.abs_diff(weight) as usize + if v.2 != italic { 1000 } else { 0 }
                })
                .map(|(i, v)| (Font(24 + i as u8), v.1 == weight && v.2 == italic));
        }
        if let Some((font, true)) = best {
            return font;
        }
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(name)],
            weight: fontdb::Weight(weight),
            style: if italic {
                fontdb::Style::Italic
            } else {
                fontdb::Style::Normal
            },
            ..Default::default()
        };
        if let Some(id) = self.system.query(&query) {
            let Some(info) = self.system.face(id) else {
                return Font::resolve(name, weight >= 600, italic);
            };
            if let Some(Ok(font)) = self.system.with_face_data(id, |data, index| {
                self.register(
                    info.families.first().map_or(name, |v| &v.0),
                    info.weight.0,
                    info.style != fontdb::Style::Normal,
                    data,
                    index,
                )
            }) {
                return font;
            }
        }
        best.map_or_else(|| Font::resolve(name, weight >= 600, italic), |b| b.0)
    }
}
#[derive(Debug, Clone, Copy, Default)]
pub struct Metrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    pub baseline: f32,
    pub underline: f32,
    pub underline_thickness: f32,
}
impl Font {
    pub(super) fn bold(self) -> bool {
        if self.0 < 24 {
            return self.0 % 2 == 1;
        }
        REGISTERED
            .lock()
            .ok()
            .and_then(|r| r.get((self.0 - 24) as usize).map(|v| v.1 >= 600))
            .unwrap_or(false)
    }
    pub(super) fn buzz(self) -> &'static Face<'static> {
        if self.0 < 24 {
            &FACES[self.0 as usize]
        } else {
            EXTRA[(self.0 - 24) as usize]
                .get()
                .expect("registered face")
        }
    }
    pub fn metrics(self, size: f32) -> Metrics {
        let f = self.face();
        let s = size / f.units_per_em() as f32;
        let u = f.underline_metrics();
        Metrics {
            ascent: f.ascender() as f32 * s,
            descent: -(f.descender() as f32) * s,
            line_gap: f.line_gap() as f32 * s,
            baseline: f.ascender() as f32 * s,
            underline: u.map_or(size * 0.1, |m| -(m.position as f32) * s),
            underline_thickness: u.map_or(size * 0.05, |m| m.thickness as f32 * s),
        }
    }
}

#[test]
fn same_face() {
    let mut db = FontRegistry::default();
    db.system
        .load_font_data(include_bytes!("../fonts/Carlito-Regular.ttf").to_vec());
    assert_eq!(
        db.resolve("Carlito", 410, false),
        db.resolve("Carlito", 420, false)
    )
}

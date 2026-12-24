// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::sync::{Mutex, OnceLock};
const FIRST_EXTRA: u16 = 24;
const FONT_ID_MASK: u16 = 0x3fff;
const WEIGHT_OVERRIDE: u16 = 0x8000;
const WEIGHT_BOLD: u16 = 0x4000;
const MAX_COLLECTION_FACES: u32 = 64;
/// The Chinese fonts of Windows have up to 36 MiB.
const MAX_FONT_BYTES: usize = 40 << 20;
const MAX_REGISTERED_BYTES: usize = 128 << 20;

fn validate_font_data(data: &[u8], index: u32) -> Result<(), Error> {
    if data.is_empty() || data.len() > MAX_FONT_BYTES {
        return Err(Error::Font);
    }
    if data.starts_with(b"ttcf") {
        if data.len() < 12 {
            return Err(Error::Font);
        }
        let version = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
        if !matches!(version, 0x0001_0000 | 0x0002_0000) {
            return Err(Error::Font);
        }
        let declared = u32::from_be_bytes([data[8], data[9], data[10], data[11]]);
        if declared == 0 || declared > MAX_COLLECTION_FACES || index >= declared {
            return Err(Error::Font);
        }
        let min_header = 12usize
            .checked_add((declared as usize).saturating_mul(4))
            .ok_or(Error::Font)?;
        if data.len() < min_header {
            return Err(Error::Font);
        }
    } else if index != 0 {
        return Err(Error::Font);
    }
    Ok(())
}
// Aliases point at stable registration IDs. Loading an optional style later
// must never change the outlines referenced by an existing glyph.
#[cfg(not(feature = "bundled-fonts"))]
static PACK: [OnceLock<Font>; FIRST_EXTRA as usize] =
    [const { OnceLock::new() }; FIRST_EXTRA as usize];
/// The font of `SIGNS_ID`, once the host gave it.
#[cfg(not(feature = "bundled-fonts"))]
static SIGNS_PACK: OnceLock<Font> = OnceLock::new();
static EXTRA: [OnceLock<Face<'static>>; 32] = [const { OnceLock::new() }; 32];
static REGISTERED: Mutex<Vec<(String, u16, bool, usize)>> = Mutex::new(Vec::new());
/// Host-provided fonts retain stable IDs for outstanding display lists. Registration
/// is process-wide and bounded. Never register fonts supplied by an attachment.
#[derive(Default)]
pub struct FontRegistry {
    #[cfg(not(target_arch = "wasm32"))]
    system: fontdb::Database,
}
impl FontRegistry {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_system_fonts(&mut self) {
        self.system.load_system_fonts()
    }
    /// Register trusted font data. Without bundled fonts, register "Carlito"
    /// and "Noto Naskh Arabic" at weight 400 before laying out documents.
    pub fn register(
        &self,
        name: &str,
        weight: u16,
        italic: bool,
        data: &[u8],
        index: u32,
    ) -> Result<Font, Error> {
        if name.len() > 128 {
            return Err(Error::Font);
        }
        validate_font_data(data, index)?;
        if Face::from_slice(data, index).is_none() {
            return Err(Error::Font);
        }
        let mut reg = REGISTERED.lock().map_err(|_| Error::Font)?;
        if let Some(i) = reg
            .iter()
            .position(|(n, w, it, _)| n.eq_ignore_ascii_case(name) && *w == weight && *it == italic)
        {
            return Ok(Font(FIRST_EXTRA + i as u16));
        }
        if reg.len() >= EXTRA.len()
            || reg.iter().map(|v| v.3).sum::<usize>() + data.len() > MAX_REGISTERED_BYTES
        {
            return Err(Error::Limit);
        }
        let id = reg.len();
        let data = Box::leak(data.to_vec().into_boxed_slice());
        let face = Face::from_slice(data, index).ok_or(Error::Font)?;
        #[cfg(not(feature = "bundled-fonts"))]
        let face = if name.eq_ignore_ascii_case("Noto Naskh Arabic") {
            super::variable_weight(face, weight.into())
        } else {
            face
        };
        EXTRA[id].set(face).map_err(|_| Error::Font)?;
        reg.push((name.into(), weight, italic, data.len()));
        let font = Font(FIRST_EXTRA + id as u16);
        #[cfg(not(feature = "bundled-fonts"))]
        if name.eq_ignore_ascii_case("Nosos Symbols") {
            SIGNS_PACK.get_or_init(|| font);
        }
        #[cfg(not(feature = "bundled-fonts"))]
        if let Some(base) = Font::family(name) {
            let slot = Font::variant(base, weight >= 600, italic);
            PACK[slot.0 as usize].get_or_init(|| font);
        }
        Ok(font)
    }
    pub fn resolve(&self, name: &str, weight: u16, italic: bool) -> Font {
        let requested_bold = weight >= 600;
        let mut best = None;
        if let Ok(reg) = REGISTERED.lock() {
            best = reg
                .iter()
                .enumerate()
                .filter(|(_, v)| v.0.eq_ignore_ascii_case(name))
                .min_by_key(|(_, v)| {
                    v.1.abs_diff(weight) as usize + if v.2 != italic { 1000 } else { 0 }
                })
                .map(|(i, v)| (Font(FIRST_EXTRA + i as u16), v.1 == weight && v.2 == italic));
        }
        if let Some((font, true)) = best {
            return font;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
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
                    return Font::resolve(name, requested_bold, italic);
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
                    return font.with_requested_bold(requested_bold);
                }
            }
        }
        if let Some((font, _)) = best {
            #[cfg(not(feature = "bundled-fonts"))]
            if font.bold() != requested_bold && Font::family(name).is_some() {
                let alias = Font::resolve(name, requested_bold, italic);
                if alias.loaded() == Some(font) {
                    return alias.with_requested_bold(requested_bold);
                }
            }
            return font.with_requested_bold(requested_bold);
        }
        Font::resolve(name, requested_bold, italic)
    }
}
/// Above and below the baseline and the gap between lines, in ems, as Word
/// takes them from fonts Nosos does not have. `Some` is for one weight only.
type Asked = (&'static str, Option<bool>, [f32; 3]);
const ASKED: &[Asked] = &[
    ("Aldhabi", None, [0.643, 0.357, 0.75]),
    ("Andalus", None, [1.105, 0.421, 0.]),
    ("Aptos", None, [0.939, 0.282, 0.]),
    ("Arabic Typesetting", None, [0.701, 0.439, 0.008]),
    ("Dubai", None, [1.129, 0.559, 0.]),
    ("Georgia", None, [0.917, 0.219, 0.]),
    ("Microsoft Sans Serif", None, [0.922, 0.21, 0.]),
    ("Microsoft Uighur", None, [0.684, 0.316, 0.081]),
    ("Sakkal Majalla", None, [0.884, 0.513, 0.]),
    ("Segoe UI", None, [1.079, 0.251, 0.]),
    ("Simplified Arabic", None, [1.18, 0.48, 0.]),
    ("Simplified Arabic Fixed", None, [0.8, 0.292, 0.]),
    ("Tahoma", None, [1., 0.207, 0.]),
    ("Traditional Arabic", Some(false), [0.994, 0.5, 0.]),
    ("Traditional Arabic", Some(true), [1.023, 0.51, 0.]),
    ("Urdu Typesetting", None, [1.37, 0.333, 0.]),
    ("Verdana", None, [1.005, 0.21, 0.]),
];
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Metrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    pub baseline: f32,
    pub underline: f32,
    pub underline_thickness: f32,
}
impl Font {
    pub(super) fn base_id(self) -> u16 {
        self.0 & FONT_ID_MASK
    }
    pub(super) fn with_requested_bold(self, requested_bold: bool) -> Self {
        let base = Self(self.base_id());
        if base.bold() == requested_bold {
            base
        } else {
            Self(base.0 | WEIGHT_OVERRIDE | if requested_bold { WEIGHT_BOLD } else { 0 })
        }
    }
    pub(super) fn loaded(self) -> Option<Self> {
        let id = self.base_id();
        #[cfg(not(feature = "bundled-fonts"))]
        if id == SIGNS_ID {
            return SIGNS_PACK.get().copied();
        }
        #[cfg(not(feature = "bundled-fonts"))]
        if id < FIRST_EXTRA {
            // Prefer exact style, then same weight non-italic, then regular, then any loaded style in the family.
            let candidates: [u16; 4] = match id {
                0..=15 => {
                    let base = id / 4 * 4;
                    let same_weight = base + (id - base) % 2;
                    [id, same_weight, base, base + 1]
                }
                16..=17 => [id, 16, 17, 16],
                18..=21 => {
                    let base = 18;
                    let same_weight = base + (id - base) % 2;
                    [id, same_weight, base, base + 1]
                }
                _ => [id, id, id, id],
            };
            if let Some(found) = candidates
                .into_iter()
                .find_map(|slot| PACK[slot as usize].get())
            {
                return Some(*found);
            }
            if id < 16 || (18..=21).contains(&id) {
                let base = if id < 16 { id / 4 * 4 } else { 18 };
                return (base..base + 4).find_map(|slot| PACK[slot as usize].get().copied());
            }
            return None;
        }
        Some(Self(id))
    }
    pub(super) fn primary(self) -> Option<Self> {
        self.loaded()
            .or_else(|| Self(0).loaded())
            .or_else(|| EXTRA[0].get().map(|_| Self(FIRST_EXTRA)))
    }
    pub(super) fn bold(self) -> bool {
        if self.0 & WEIGHT_OVERRIDE != 0 {
            return self.0 & WEIGHT_BOLD != 0;
        }
        let id = self.base_id();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(own) = installed::own(id) {
            return own.bold;
        }
        if !(22..ALEXANDRIA_BASE).contains(&id) {
            return id % 2 == 1;
        }
        if id < FIRST_EXTRA {
            return false;
        }
        REGISTERED
            .lock()
            .ok()
            .and_then(|r| r.get((id - FIRST_EXTRA) as usize).map(|v| v.1 >= 600))
            .unwrap_or(false)
    }
    /// Whether the face itself is italic.
    pub(super) fn italic(self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(own) = installed::own(self.base_id()) {
            return own.italic;
        }
        match self.base_id() {
            id @ 0..=15 => id % 4 >= 2,
            id @ 18..=21 => id >= 20,
            id if (FIRST_EXTRA..ALEXANDRIA_BASE).contains(&id) => REGISTERED
                .lock()
                .ok()
                .and_then(|r| r.get((id - FIRST_EXTRA) as usize).map(|v| v.2))
                .unwrap_or(false),
            _ => false,
        }
    }
    pub(super) fn try_buzz(self) -> Option<&'static Face<'static>> {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(own) = installed::own(self.base_id()) {
            return Some(&own.face);
        }
        #[cfg(feature = "bundled-fonts")]
        if self.base_id() == SIGNS_ID {
            return SIGNS.as_ref();
        }
        if let Some(index) = self.base_id().checked_sub(ALEXANDRIA_BASE) {
            return ALEXANDRIA.get()?.get(usize::from(index));
        }
        #[cfg(feature = "bundled-fonts")]
        {
            let id = self.base_id();
            if id < FIRST_EXTRA {
                return FACES.get(id as usize);
            }
        }
        let font = self.primary()?;
        EXTRA[(font.0 - FIRST_EXTRA) as usize].get()
    }
    /// No face is available before the first registration in external-font builds.
    pub fn try_face(self) -> Option<&'static ttf_parser::Face<'static>> {
        self.try_buzz().map(AsRef::as_ref)
    }
    /// Returns scaled font metrics, or `None` before fonts are registered in
    /// external-font builds.
    pub fn try_metrics(self, size: f32) -> Option<Metrics> {
        let f = self.try_face()?;
        let s = size / f.units_per_em() as f32;
        let u = f.underline_metrics();
        Some(Metrics {
            ascent: f.ascender() as f32 * s,
            descent: -(f.descender() as f32) * s,
            line_gap: f.line_gap() as f32 * s,
            baseline: f.ascender() as f32 * s,
            underline: u.map_or(size * 0.1, |m| -(m.position as f32) * s),
            underline_thickness: u.map_or(size * 0.05, |m| m.thickness as f32 * s),
        })
    }
    /// Whether Arabic letters fall back to this font.
    pub(super) fn is_arabic(self) -> bool {
        [16, 17].map(|id| Self(id).loaded()).contains(&Some(self))
    }
    /// Ascent, descent and line gap, in ems, of the font a file asks for by
    /// name, for text that may be drawn in another one. Names that are not
    /// known have those of the font [`Font::resolve`] gives.
    pub fn asked_line(name: &str, bold: bool, italic: bool) -> [f32; 3] {
        let known = ASKED.iter().find(|(known, on, _)| {
            on.is_none_or(|on| on == bold) && known.eq_ignore_ascii_case(name.trim())
        });
        known.map_or_else(
            || {
                let font = Self::resolve(name, bold, italic);
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(own) = installed::own(font.base_id()) {
                    return installed::line(&own.face);
                }
                let own = font.metrics(1.);
                [own.ascent, own.descent, own.line_gap]
            },
            |known| known.2,
        )
    }
    /// Returns scaled font metrics. In external-font builds before any font is
    /// registered, returns zeroed [`Metrics::default`] rather than panicking;
    /// prefer [`Self::try_metrics`] to distinguish unregistered state.
    pub fn metrics(self, size: f32) -> Metrics {
        self.try_metrics(size).unwrap_or_default()
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn same_face() {
    let mut db = FontRegistry::default();
    db.system
        .load_font_data(std::fs::read("fonts/Carlito-Regular.ttf").unwrap());
    assert_eq!(
        db.resolve("Carlito", 410, false),
        db.resolve("Carlito", 420, false)
    )
}

#[test]
fn takes_a_font_as_large_as_those_of_windows() {
    let mut data = std::fs::read("fonts/Carlito-Regular.ttf").unwrap();
    data.resize(20 << 20, 0);
    assert_eq!(validate_font_data(&data, 0), Ok(()));
    data.resize(MAX_FONT_BYTES + 1, 0);
    assert_eq!(validate_font_data(&data, 0), Err(Error::Font));
}

#[test]
fn rejects_invalid_font_collections() {
    let db = FontRegistry::default();
    let make_ttc = |version: u32, count: u32, extra_bytes: usize| {
        let mut bytes = Vec::with_capacity(12 + extra_bytes);
        bytes.extend_from_slice(b"ttcf");
        bytes.extend_from_slice(&version.to_be_bytes());
        bytes.extend_from_slice(&count.to_be_bytes());
        bytes.resize(12 + extra_bytes, 0);
        bytes
    };
    assert_eq!(
        db.register(
            "OverflowMax",
            400,
            false,
            &make_ttc(0x0001_0000, u32::MAX, 0),
            0
        ),
        Err(Error::Font)
    );
    assert_eq!(
        db.register(
            "OverflowWasm",
            400,
            false,
            &make_ttc(0x0001_0000, 0x4000_0000, 0),
            0
        ),
        Err(Error::Font)
    );
    assert_eq!(
        db.register("ZeroFaces", 400, false, &make_ttc(0x0001_0000, 0, 0), 0),
        Err(Error::Font)
    );
    assert_eq!(
        db.register(
            "TooManyFaces",
            400,
            false,
            &make_ttc(0x0001_0000, MAX_COLLECTION_FACES + 1, 0),
            0
        ),
        Err(Error::Font)
    );
    assert_eq!(
        db.register(
            "TruncatedTable",
            400,
            false,
            &make_ttc(0x0001_0000, 4, 8),
            0
        ),
        Err(Error::Font)
    );
    assert_eq!(
        db.register("IndexOob", 400, false, &make_ttc(0x0001_0000, 2, 8), 2),
        Err(Error::Font)
    );
    assert_eq!(
        db.register("BadVersion", 400, false, &make_ttc(0x0003_0000, 1, 4), 0),
        Err(Error::Font)
    );
    assert_eq!(
        db.register("SingleWithIndex", 400, false, &[0, 1, 0, 0, 0, 0, 0, 0], 1),
        Err(Error::Font)
    );
}

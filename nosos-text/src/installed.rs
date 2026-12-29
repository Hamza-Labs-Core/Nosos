// SPDX-License-Identifier: MPL-2.0
//! The fonts of the computer. A program asks for them once, with
//! [`use_installed_fonts`]. From then on text is drawn in the font its file
//! names, when that font is here, and in one of the bundled fonts otherwise.
use super::{variable_weight, Error, Font, SymbolFont};
use rustybuzz::ttf_parser::{self, name_id, GlyphId};
use rustybuzz::{Face, UnicodeBuffer};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        LazyLock, Mutex, OnceLock, RwLock,
    },
};

/// The first ID of these fonts. The ones below are the bundled fonts and those
/// a host registers.
pub(super) const FIRST: u16 = 64;
/// The faces a run of the program can use. A document rarely has ten.
const MOST: usize = 512;
/// The collections of macOS are the largest fonts a computer comes with.
const MOST_FILE: usize = 96 << 20;
/// All fonts in use stay in memory: display lists point at them.
const MOST_BYTES: usize = 384 << 20;
const REGULAR: u16 = 400;
const BOLD: u16 = 700;

/// A face that text is drawn in.
pub(super) struct Own {
    pub face: Face<'static>,
    pub bold: bool,
    pub italic: bool,
    /// The font has no bold letters: these are to be drawn heavier.
    pub heavy: bool,
}
static OWN: [OnceLock<Box<Own>>; MOST] = [const { OnceLock::new() }; MOST];

/// One face of a family, as the family counts it.
#[derive(Clone, Copy)]
struct Member {
    id: fontdb::ID,
    weight: u16,
    italic: bool,
    /// How far it is from the usual width.
    stretch: u16,
}
struct Family {
    name: String,
    /// Among the names a list shows. Other ones are only found.
    listed: bool,
    arabic: bool,
    members: Vec<Member>,
}
struct System {
    db: fontdb::Database,
    /// By the name in lower case.
    families: HashMap<String, Family>,
    /// The fonts whose files are too large to be used, in the same way.
    large: HashSet<String>,
    limits: Limits,
}
/// How many bytes of fonts are used: of one file, and of all together.
#[derive(Clone, Copy)]
struct Limits {
    file: usize,
    all: usize,
}
const LIMITS: Limits = Limits {
    file: MOST_FILE,
    all: MOST_BYTES,
};
static WANTED: AtomicBool = AtomicBool::new(false);
static SYSTEM: OnceLock<System> = OnceLock::new();

/// A font that text can be given, for a list to choose from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontName {
    pub name: String,
    /// It has Arabic letters of its own.
    pub arabic: bool,
}

/// Draw text in the fonts of this computer from now on. They are read in the
/// background: text in one of them waits for that, text in a bundled font
/// does not. Call it before the first file is opened.
pub fn use_installed_fonts() {
    WANTED.store(true, Ordering::Release);
    std::thread::spawn(system);
}
/// The same with these font files and no others, for tests. Whether they are
/// used: the fonts can be set once.
pub fn use_fonts(files: Vec<Vec<u8>>) -> bool {
    use_fonts_within(files, MOST_FILE, MOST_BYTES)
}
/// The same with other limits for the bytes of one file and of all in use.
pub fn use_fonts_within(files: Vec<Vec<u8>>, file: usize, all: usize) -> bool {
    let mut db = fontdb::Database::new();
    for file in files {
        db.load_font_data(file)
    }
    let set = SYSTEM.set(System::new(db, Limits { file, all })).is_ok();
    WANTED.store(true, Ordering::Release);
    set
}
fn system() -> Option<&'static System> {
    WANTED.load(Ordering::Acquire).then(|| {
        SYSTEM.get_or_init(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            System::new(db, LIMITS)
        })
    })
}

/// The names of a face under `id`, the English one first.
fn names(face: &Face<'_>, id: u16) -> Vec<String> {
    const ENGLISH: u16 = 0x409;
    let mut all: Vec<(bool, String)> = face
        .names()
        .into_iter()
        .filter(|n| n.name_id == id && n.is_unicode())
        .filter_map(|n| Some((n.language_id != ENGLISH, n.to_string()?)))
        .filter(|(_, name)| !name.trim().is_empty() && name.len() <= 128)
        .collect();
    all.sort_by_key(|(other, _)| *other);
    all.into_iter().map(|(_, name)| name).collect()
}

impl System {
    fn new(db: fontdb::Database, limits: Limits) -> Self {
        let mut families: HashMap<String, Family> = HashMap::new();
        let mut large = HashSet::new();
        for info in db.faces() {
            let read = |data: &[u8], index: u32| {
                let face = Face::from_slice(data, index)?;
                let tables = face.tables();
                // Fonts that hold pictures only, as some of emoji do, have no
                // letters that can be drawn here.
                if tables.glyf.is_none() && tables.cff.is_none() && tables.cff2.is_none() {
                    return None;
                }
                Some((
                    names(&face, name_id::FAMILY),
                    names(&face, name_id::TYPOGRAPHIC_FAMILY),
                    face.is_bold(),
                    face.glyph_index('ع').is_some(),
                    data.len() > limits.file,
                ))
            };
            let Some((mut own, wider, bold, arabic, too_large)) =
                db.with_face_data(info.id, read).flatten()
            else {
                continue;
            };
            if own.is_empty() {
                own = info.families.iter().map(|(name, _)| name.clone()).collect()
            }
            if too_large {
                // It is only known by name, to say why it is not used.
                large.extend(own.iter().chain(&wider).map(|name| name.to_lowercase()));
                continue;
            }
            let member = Member {
                id: info.id,
                weight: info.weight.0,
                italic: info.style != fontdb::Style::Normal,
                stretch: info.stretch.to_number().abs_diff(5),
            };
            // Word knows a family by the name that has at most a regular, a
            // bold and their italics: "Segoe UI Semibold" is one of its own.
            // Its letters are the regular ones there.
            let plain = Member {
                weight: if bold { BOLD } else { REGULAR },
                stretch: 0,
                ..member
            };
            let alone = wider.iter().all(|name| own.contains(name));
            let first = own.first().cloned();
            for (name, member, listed) in own
                .into_iter()
                .map(|name| {
                    let listed = Some(&name) == first.as_ref();
                    (name, if alone { member } else { plain }, listed)
                })
                .chain(wider.into_iter().map(|name| (name, member, false)))
            {
                let family = families
                    .entry(name.to_lowercase())
                    .or_insert_with(|| Family {
                        name,
                        listed: false,
                        arabic: false,
                        members: vec![],
                    });
                family.listed |= listed;
                family.arabic |= arabic;
                if family.members.iter().all(|m| m.id != member.id) {
                    family.members.push(member)
                }
            }
        }
        Self {
            db,
            families,
            large,
            limits,
        }
    }
    fn family(&self, name: &str) -> Option<&Family> {
        self.families.get(&name.trim().to_lowercase())
    }
}
impl Family {
    fn best(&self, bold: bool, italic: bool) -> Option<Member> {
        let weight = if bold { BOLD } else { REGULAR };
        self.members.iter().copied().min_by_key(|m| {
            (
                m.stretch,
                m.italic != italic,
                m.weight.abs_diff(weight),
                m.weight,
            )
        })
    }
}

/// Fonts that are drawn the same on every computer: the bundled ones by their
/// own names, and those whose letters are signs.
fn bundled(name: &str) -> bool {
    let name = name.trim();
    name.is_empty()
        || SymbolFont::named(name).is_some()
        || BUNDLED
            .iter()
            .any(|(own, _)| own.eq_ignore_ascii_case(name))
        || name.eq_ignore_ascii_case("Alexandria") && super::ALEXANDRIA.get().is_some()
}
/// The bundled fonts to choose from, and whether they have Arabic letters.
const BUNDLED: [(&str, bool); 6] = [
    ("Caladea", false),
    ("Carlito", false),
    ("Liberation Mono", false),
    ("Liberation Sans", false),
    ("Liberation Serif", false),
    ("Noto Naskh Arabic", true),
];

/// Faces by the name asked for, bold and italic, once they were looked for.
type Known = HashMap<(String, bool, bool), Option<Font>>;
static KNOWN: LazyLock<RwLock<Known>> = LazyLock::new(Default::default);
/// The fonts of the computer that were not loaded, as they are too large for
/// the room that was left. By the name in lower case.
static REFUSED: LazyLock<RwLock<HashSet<String>>> = LazyLock::new(Default::default);
#[derive(Default)]
struct Loaded {
    files: HashMap<PathBuf, &'static [u8]>,
    /// What each entry of [`OWN`] is: the face, its weight, and heavier or not.
    faces: Vec<(fontdb::ID, u16, bool)>,
    bytes: usize,
}
static LOADED: LazyLock<Mutex<Loaded>> = LazyLock::new(Default::default);

pub(super) fn own(id: u16) -> Option<&'static Own> {
    OWN.get(usize::from(id.checked_sub(FIRST)?))?
        .get()
        .map(|own| &**own)
}

/// The font of this computer with that name.
pub(super) fn resolve(name: &str, bold: bool, italic: bool) -> Option<Font> {
    if !WANTED.load(Ordering::Acquire) || bundled(name) {
        return None;
    }
    let key = (name.to_owned(), bold, italic);
    if let Some(known) = KNOWN.read().ok()?.get(&key) {
        return *known;
    }
    let system = system()?;
    let found = system
        .family(name)
        .and_then(|family| family.best(bold, italic))
        .and_then(|member| {
            let font = load(system, member, bold);
            if let (Err(Error::Limit), Ok(mut refused)) = (&font, REFUSED.write()) {
                refused.insert(name.trim().to_lowercase());
            }
            font.ok()
        });
    // A file can name fonts without end.
    let mut known = KNOWN.write().ok()?;
    if known.len() >= 4096 {
        known.clear()
    }
    known.insert(key, found);
    found
}

fn load(system: &System, member: Member, bold: bool) -> Result<Font, Error> {
    let mut loaded = LOADED.lock().map_err(|_| Error::Font)?;
    let info = system.db.face(member.id).ok_or(Error::Font)?;
    let wanted = if bold { BOLD } else { REGULAR };
    let path = match &info.source {
        fontdb::Source::File(path) => Some(path.clone()),
        _ => None,
    };
    let known = path.as_ref().and_then(|path| loaded.files.get(path));
    let data = match known {
        Some(data) => *data,
        None => {
            let room = system.limits.all.saturating_sub(loaded.bytes);
            let room = room.min(system.limits.file);
            let copy = |data: &[u8], _| (data.len() <= room).then(|| data.to_vec());
            let copy = system.db.with_face_data(member.id, copy).flatten();
            let data: &'static [u8] = Box::leak(copy.ok_or(Error::Limit)?.into_boxed_slice());
            loaded.bytes += data.len();
            if let Some(path) = path {
                loaded.files.insert(path, data);
            }
            data
        }
    };
    let face = Face::from_slice(data, info.index).ok_or(Error::Font)?;
    // One file may have every weight.
    let axis = face
        .variation_axes()
        .into_iter()
        .find(|a| a.tag == ttf_parser::Tag::from_bytes(b"wght"));
    let (face, weight) = match axis {
        Some(axis) => {
            let weight = f32::from(wanted).clamp(axis.min_value, axis.max_value);
            (variable_weight(face, weight), weight as u16)
        }
        None => (face, member.weight),
    };
    let heavy = bold && weight < 600;
    let key = (member.id, weight, heavy);
    let at = match loaded.faces.iter().position(|face| *face == key) {
        Some(at) => at,
        None => {
            let at = loaded.faces.len();
            let own = Own {
                face,
                bold: bold || weight >= 600,
                italic: member.italic,
                heavy,
            };
            OWN.get(at)
                .ok_or(Error::Limit)?
                .set(Box::new(own))
                .map_err(|_| Error::Limit)?;
            loaded.faces.push(key);
            at
        }
    };
    Ok(Font(FIRST + at as u16))
}

/// Ascent, descent and line gap in ems as Windows has them, and Word with it.
pub(super) fn line(face: &ttf_parser::Face<'_>) -> [f32; 3] {
    let em = f32::from(face.units_per_em());
    let tables = face.tables();
    let hhea = tables.hhea;
    let of = |v: i16| f32::from(v) / em;
    match tables.os2 {
        Some(os2) if !os2.use_typographic_metrics() => {
            let up = of(os2.windows_ascender());
            let down = of(os2.windows_descender()).abs();
            if up + down > 0. {
                let inner = of(hhea.ascender) - of(hhea.descender);
                let gap = (of(hhea.line_gap) - (up + down - inner)).max(0.);
                return [up, down, gap];
            }
        }
        _ => {}
    }
    [
        of(face.ascender()),
        -of(face.descender()),
        of(face.line_gap()).max(0.),
    ]
}

/// Every font text can be given here, by name. The first call may wait for the
/// fonts of the computer to be read.
pub fn font_names() -> Vec<FontName> {
    let mut all: Vec<FontName> = BUNDLED
        .iter()
        .map(|&(name, arabic)| FontName {
            name: name.into(),
            arabic,
        })
        .collect();
    if super::ALEXANDRIA.get().is_some() {
        all.push(FontName {
            name: "Alexandria".into(),
            arabic: true,
        })
    }
    if let Some(system) = system() {
        // macOS hides its own fonts behind a dot, and Windows the turned ones
        // for text from top to bottom behind an "@".
        let shown = |f: &&Family| f.listed && !f.name.starts_with(['.', '@']) && !bundled(&f.name);
        all.extend(system.families.values().filter(shown).map(|f| FontName {
            name: f.name.clone(),
            arabic: f.arabic,
        }))
    }
    all.sort_by_cached_key(|f| f.name.to_lowercase());
    all
}

impl Font {
    /// The bundled font that Arabic or other text in the font `name` is shown
    /// in, because this computer has no font of that name, or one that is too
    /// large. `None` when there is one to use.
    pub fn stand_in(name: &str, arabic: bool) -> Option<&'static str> {
        let here = || system().is_some_and(|s| s.family(name).is_some());
        if bundled(name) || here() && !Self::too_large(name) {
            return None;
        }
        let font = Self(Self::family(name).unwrap_or(0));
        // Letters it lacks come from another one.
        let drawn = arabic.then(|| font.fallback("ب").ok()).flatten();
        Some(match drawn.unwrap_or(font).0 {
            4 => "Caladea",
            8 => "Liberation Sans",
            12 => "Liberation Serif",
            16 => "Noto Naskh Arabic",
            18 => "Liberation Mono",
            _ => "Carlito",
        })
    }
    /// This computer has the font `name`, but the file is too large to be used,
    /// or was too large for the room the fonts in use had left.
    pub fn too_large(name: &str) -> bool {
        if bundled(name) {
            return false;
        }
        let name = name.trim().to_lowercase();
        let refused = || REFUSED.read().is_ok_and(|all| all.contains(&name));
        refused()
            || system().is_some_and(|s| s.large.contains(&name) && !s.families.contains_key(&name))
    }
    /// The font has no bold letters, and these are to look bold: they are drawn
    /// heavier than they are.
    pub fn heavy(self) -> bool {
        own(self.base_id()).is_some_and(|own| own.heavy)
    }
}

/// Draw a few words in the font `name` for a list of fonts, without keeping
/// the font. `draw` gets each glyph and its place in ems from the start of the
/// line. Gives the width in ems, or `None` when the font lacks a letter.
pub fn show_words(
    name: &str,
    words: &str,
    mut draw: impl FnMut(&ttf_parser::Face<'_>, GlyphId, f32, f32),
) -> Option<f32> {
    if SymbolFont::named(name).is_some() || words.len() > 512 {
        return None;
    }
    let mut show = |face: &Face<'_>| {
        if words.chars().any(|c| face.glyph_index(c).is_none()) {
            return None;
        }
        let em = face.units_per_em() as f32;
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(words);
        buffer.guess_segment_properties();
        let shaped = rustybuzz::shape(face, &[], buffer);
        let mut x = 0.;
        for (info, at) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
            let id = GlyphId(info.glyph_id as u16);
            let (left, up) = (at.x_offset as f32 / em, at.y_offset as f32 / em);
            draw(face, id, x + left, up);
            x += at.x_advance as f32 / em
        }
        Some(x)
    };
    if bundled(name) {
        return show(Font::resolve(name, false, false).try_buzz()?);
    }
    let system = system()?;
    let member = system.family(name)?.best(false, false)?;
    system
        .db
        .with_face_data(member.id, |data, index| {
            show(&Face::from_slice(data, index)?)
        })
        .flatten()
}

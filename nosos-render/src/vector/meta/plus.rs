// SPDX-License-Identifier: MPL-2.0
//! EMF+ records inside EMR_COMMENT. Keep this device context independent
//! of the alternate GDI drawing in a dual metafile.
use super::*;
pub(super) struct Plus<'a> {
    pub(super) scene: Scene,
    objects: [Option<(u16, Bytes<'a>)>; 256],
    left: usize,
    ended: bool,
    supported: bool,
    levels: Vec<u32>,
}
fn rgba(v: u32) -> String {
    format!("#{:06x}", v & 0xffffff)
}
fn point(r: Bytes<'_>, off: usize, small: bool) -> Option<Point> {
    if small {
        Some([r.short(off)?, r.short(off + 2)?])
    } else {
        Some([r.f(off)?, r.f(off + 4)?])
    }
}
fn bounds(r: Bytes<'_>, off: usize, small: bool) -> Option<(Point, Point)> {
    let [x, y] = point(r, off, small)?;
    let [w, h] = point(r, off + if small { 4 } else { 8 }, small)?;
    Some(([x, y], [x + w, y + h]))
}
fn path(r: Bytes<'_>, small: bool, count: usize, types: Option<Bytes<'_>>) -> Option<String> {
    if count > 16384 {
        return None;
    }
    let mut out = String::new();
    let mut curve = 0;
    for i in 0..count {
        let [x, y] = point(r, i * if small { 4 } else { 8 }, small)?;
        let t = if let Some(data) = types {
            *data.0.get(i)?
        } else {
            u8::from(i != 0)
        };
        let cmd = match t & 15 {
            0 => "M",
            1 => "L",
            3 => {
                let first = curve == 0;
                curve = (curve + 1) % 3;
                if first {
                    "C"
                } else {
                    " "
                }
            }
            _ => return None,
        };
        write!(out, "{cmd}{x} {y}").ok()?;
        if t & 128 != 0 {
            out.push('Z')
        }
    }
    Some(out)
}
impl<'a> Plus<'a> {
    pub(super) fn new() -> Self {
        Self {
            scene: Scene::new(),
            objects: [None; 256],
            left: 8192,
            ended: false,
            supported: true,
            levels: vec![],
        }
    }
    pub(super) fn complete(&self) -> bool {
        self.ended && self.supported && !self.scene.out.is_empty()
    }
    fn object(&self, id: usize, kind: u16) -> Option<Bytes<'a>> {
        let (t, data) = self.objects.get(id).copied().flatten()?;
        (t == kind).then_some(data)
    }
    fn brush(&self, id: u32, flags: u16) -> Option<String> {
        if flags & 0x8000 != 0 {
            return Some(rgba(id));
        }
        let b = self.object(id as usize, 1)?;
        if b.d(4)? != 0 {
            return None;
        }
        Some(rgba(b.d(8)?))
    }
    fn stroke(&mut self, id: usize) -> Option<()> {
        let p = self.object(id, 2)?;
        let flags = p.d(8)?;
        if flags & !0x3e != 0 {
            return None;
        }
        let brush = 20 + 4 * flags.count_ones() as usize;
        let style = if flags & 32 != 0 { p.d(brush - 4)? } else { 0 };
        self.scene
            .dc
            .select(&pen(style, p.f(16)?, rgba(p.d(brush + 8)?)));
        Some(())
    }
    fn outline(&self, id: usize) -> Option<String> {
        let obj = self.object(id, 3)?;
        let n = obj.n(4)?;
        let flags = obj.word(8)?;
        if n > 16384 || flags & 0x1800 != 0 {
            return None;
        }
        let small = flags & 0x4000 != 0;
        path(
            obj.tail(12)?,
            small,
            n,
            Some(obj.tail(12 + n * if small { 4 } else { 8 })?),
        )
    }
    pub(super) fn records(&mut self, mut data: Bytes<'a>) -> Option<()> {
        while !data.0.is_empty() {
            self.left = self.left.checked_sub(1)?;
            let k = data.word(0)?;
            let flags = data.word(2)?;
            let len = data.n(4)?;
            if len < 12 || !len.is_multiple_of(4) {
                return None;
            }
            let r = data.sub(0, len)?.sub(12, data.n(8)?)?;
            data = data.tail(len)?;
            if self.supported && self.record(k, flags, r).is_none() {
                self.supported = false;
            }
        }
        Some(())
    }
    fn record(&mut self, k: u16, flags: u16, r: Bytes<'a>) -> Option<()> {
        let id = usize::from(flags & 255);
        let small = flags & 0x4000 != 0;
        match k {
            0x4001 | 0x4003..=0x4005 | 0x401d..=0x4024 => {}
            0x4002 => self.ended = true,
            0x4008 if flags & 0x8000 == 0 => self.objects[id] = Some((flags >> 8, r)),
            0x400a..=0x400f | 0x4014 | 0x4015 => {
                let fill = k & 1 == 0;
                let offset = if fill {
                    self.scene.dc.fill = self.brush(r.d(0)?, flags)?;
                    4
                } else {
                    self.stroke(if k == 0x4015 { r.n(0)? } else { id })?;
                    0
                };
                match k {
                    0x400a | 0x400b => {
                        let n = r.n(offset)?;
                        if n > 4096 {
                            return None;
                        }
                        for i in 0..n {
                            let (a, b) =
                                bounds(r, offset + 4 + i * if small { 8 } else { 16 }, small)?;
                            self.scene.draw(&rect(a, b), fill, !fill)?
                        }
                    }
                    0x400c | 0x400d => {
                        if flags & 0x800 != 0 {
                            return None;
                        }
                        let mut d = path(r.tail(offset + 4)?, small, r.n(offset)?, None)?;
                        if fill || flags & 0x2000 != 0 {
                            d.push('Z')
                        }
                        self.scene.draw(&d, fill, !fill)?
                    }
                    0x400e | 0x400f => {
                        let (a, b) = bounds(r, offset, small)?;
                        self.scene.draw(&ellipse(a, b), fill, !fill)?
                    }
                    _ => {
                        let p = self.outline(id)?;
                        self.scene.draw(&p, fill, !fill)?
                    }
                }
            }
            0x4019 => {
                self.stroke(id)?;
                let n = r.n(0)?;
                if !(4..=16384).contains(&n) || !(n - 1).is_multiple_of(3) {
                    return None;
                }
                let mut d = String::new();
                for i in 0..n {
                    let [x, y] = point(r, 4 + i * if small { 4 } else { 8 }, small)?;
                    let cmd = if i == 0 {
                        "M"
                    } else if i % 3 == 1 {
                        "C"
                    } else {
                        " "
                    };
                    write!(d, "{cmd}{x} {y}").ok()?;
                }
                self.scene.draw(&d, false, true)?
            }
            0x401a => {
                let img = self.object(id, 5)?;
                if img.d(4)? != 1 {
                    return None;
                }
                let ([x, y], [a, b]) = bounds(r, 24, small)?;
                let size = [a - x, b - y];
                match img.d(24)? {
                    1 => self.scene.image(img.tail(28)?.0, [x, y], size)?,
                    0 => {
                        let (w, h) = (img.d(8)?, img.d(12)?);
                        if w.max(h) > 4096 {
                            return None;
                        }
                        self.scene.pixels =
                            self.scene.pixels.checked_sub(u64::from(w) * u64::from(h))?;
                        let stride = img.d(16)? as i32;
                        let pitch = stride.unsigned_abs() as usize;
                        let format = img.d(20)?;
                        let channels = match (format >> 8) & 255 {
                            24 => 3,
                            32 => 4,
                            _ => return None,
                        };
                        let row = w as usize * channels;
                        if pitch < row {
                            return None;
                        }
                        let raw = img.sub(28, pitch.checked_mul(h as usize)?)?;
                        let mut map = tiny_skia::Pixmap::new(w, h)?;
                        for (j, dest) in map.pixels_mut().chunks_mut(w as usize).enumerate() {
                            let line = if stride < 0 { h as usize - 1 - j } else { j };
                            for (dst, src) in dest
                                .iter_mut()
                                .zip(raw.sub(line * pitch, row)?.0.chunks(channels))
                            {
                                let alpha = if channels == 4 && format & 0x40000 != 0 {
                                    src[3]
                                } else {
                                    255
                                };
                                *dst = tiny_skia::ColorU8::from_rgba(src[2], src[1], src[0], alpha)
                                    .premultiply();
                            }
                        }
                        self.scene.bitmap(&map, [x, y], size)?
                    }
                    _ => return None,
                }
            }
            0x401c => {
                let font = self.object(id, 6)?;
                self.scene.dc.size = font.f(4)?.abs().clamp(1., 4096.);
                self.scene.dc.bold = font.d(12)? & 1 != 0;
                self.scene.dc.text = self.brush(r.d(0)?, flags)?;
                self.scene
                    .words(point(r, 12, false)?, &r.string(28, r.n(8)?, true, false)?)?
            }
            0x4025 => {
                self.scene.save()?;
                self.levels.push(r.d(0)?)
            }
            0x4026 => {
                let level = r.d(0)?;
                let i = self.levels.iter().rposition(|&v| v == level)?;
                self.levels.truncate(i);
                self.scene.restore((i + 1) as i32)?
            }
            0x402a => self.scene.dc.world = r.matrix(0)?,
            0x402b => self.scene.dc.world = UNIT,
            0x402c..=0x402f => {
                let m = match k {
                    0x402c => r.matrix(0)?,
                    0x402d => [1., 0., 0., 1., r.f(0)?, r.f(4)?],
                    0x402e => [r.f(0)?, 0., 0., r.f(4)?, 0., 0.],
                    _ => {
                        let (s, c) = r.f(0)?.to_radians().sin_cos();
                        [c, s, -s, c, 0., 0.]
                    }
                };
                let world = self.scene.dc.world;
                self.scene.dc.world = if flags & 0x2000 != 0 {
                    mul(m, world)
                } else {
                    mul(world, m)
                }
            }
            0x4030 => {}
            0x4031 => self.scene.dc.clip.clear(),
            0x4032 => {
                let (a, b) = bounds(r, 0, false)?;
                self.scene.clip(&rect(a, b))?
            }
            0x4033 => {
                let p = self.outline(id)?;
                self.scene.clip(&p)?
            }
            _ => return None,
        }
        Some(())
    }
}

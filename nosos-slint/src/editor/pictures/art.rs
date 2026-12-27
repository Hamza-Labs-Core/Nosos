// SPDX-License-Identifier: MPL-2.0
//! Commands share picture selection, history, drag handles and announcements.
use super::*;
use crate::ArtForm;
use nosos_core::{
    artwork::{Artwork, Chart, Effects, Ink, Recolor, Shape},
    StrokeStyle,
};
const CHARTS: [&str; 5] = ["column", "bar", "line", "pie", "area"];
const SHAPES: [&str; 9] = [
    "rect",
    "roundRect",
    "ellipse",
    "rightArrow",
    "leftArrow",
    "wedgeRectCallout",
    "line",
    "star5",
    "ribbon",
];
fn log_command(path: &Path, command: &str) {
    use std::io::Write as _;
    if let Ok(mut log) = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
    {
        let _ = writeln!(log, "nosos::drawing {command}");
    }
}

fn index(list: &[&str], s: &str) -> i32 {
    list.iter().position(|v| *v == s).unwrap_or_default() as i32
}
fn digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
            '٫' => '.',
            '؛' => ';',
            '−' => '-',
            _ => c,
        })
        .collect()
}
fn amount(s: &str, min: f32, max: f32) -> Option<f32> {
    digits(s.trim())
        .parse::<f32>()
        .ok()
        .filter(|n| (min..=max).contains(n))
}
fn effects(form: &ArtForm, old: &Effects) -> Option<Effects> {
    let pct = |v: &str| amount(v, -100., 100.).map(|n| (n * 1000.).round() as i32);
    let mut crop = [
        pct(&form.crop_start)?,
        pct(&form.crop_top)?,
        pct(&form.crop_end)?,
        pct(&form.crop_bottom)?,
    ];
    if form.rtl {
        crop.swap(0, 2)
    }
    if crop[0] + crop[2] >= 100000 || crop[1] + crop[3] >= 100000 {
        return None;
    }
    let width = amount(&form.weight, 0., 100.)?;
    Some(Effects {
        crop,
        brightness: pct(&form.brightness)?,
        contrast: pct(&form.contrast)?,
        rotation: (amount(&form.angle, -3600., 3600.)? * 60000.).round() as i32,
        rounded: form.rounded,
        border: if width == 0. {
            None
        } else {
            Some((inks::read(&form.outline)?, width))
        },
        recolor: match form.variant {
            1 => Recolor::Gray,
            2 => Recolor::Sepia,
            3 => Recolor::Washout,
            4 => match old.recolor {
                Recolor::Duotone(a, b) => Recolor::Duotone(a, b),
                _ => Recolor::Duotone([14, 44, 95], [239, 229, 174]),
            },
            _ => Recolor::Original,
        },
    })
}
fn distance([x, y]: [f32; 2], [a, b]: [f32; 2], [c, d]: [f32; 2]) -> f32 {
    let (u, v) = (c - a, d - b);
    let t = (((x - a) * u + (y - b) * v) / (u * u + v * v).max(0.0001)).clamp(0., 1.);
    (x - a - t * u).hypot(y - b - t * v)
}
fn crop_preview(pic: &Picture) -> Option<slint::Image> {
    let scale = (900. / pic.width).min(240. / pic.height);
    let frame = Rect {
        x: 0.,
        y: 0.,
        w: pic.width,
        h: pic.height,
    };
    let mut remaining = 18_000_000;
    let (_, image) = nosos_render::adjusted(
        pic.data.as_ref()?,
        &Effects::default(),
        frame,
        scale,
        &mut remaining,
    )
    .ok()?;
    let pixels = crate::Pixels::clone_from_slice(image.data(), image.width(), image.height());
    Some(slint::Image::from_rgba8_premultiplied(pixels))
}

fn compact(data: &[u8]) -> Option<Arc<[u8]>> {
    use image::{imageops::FilterType, DynamicImage, ImageFormat};
    let format = image::guess_format(data).ok()?;
    if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg) {
        return None;
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 << 20);
    limits.max_image_width = Some(10000);
    limits.max_image_height = Some(10000);
    reader.limits(limits);
    let mut image = reader.decode().ok()?;
    if let Some(turn) = nosos_render::orientation(data) {
        image.apply_orientation(turn);
    }
    if image.width().max(image.height()) <= 1600 {
        return None;
    }
    let image: DynamicImage = image.resize(1600, 1600, FilterType::Triangle);
    let mut dest = std::io::Cursor::new(vec![]);
    image.write_to(&mut dest, format).ok()?;
    let bytes = dest.into_inner();
    (bytes.len() < data.len()).then(|| bytes.into())
}
impl EditorController {
    fn compressed_pictures(&mut self) -> Result<usize> {
        let mut changes = vec![];
        let mut compressed = HashMap::new();
        for (at, p) in self.edit.selection_paragraphs() {
            let mut next = 0;
            for r in &p.runs {
                let offset = next;
                next += r.text.len();
                let Some(pic) = r.picture.as_ref().filter(|p| !p.locked && p.art.is_none()) else {
                    continue;
                };
                let Some(data) = &pic.data else { continue };
                let Some(smaller) = compressed
                    .entry(data.as_ptr())
                    .or_insert_with(|| compact(data))
                    .as_ref()
                else {
                    continue;
                };
                let mut pic = pic.clone();
                pic.data = Some(smaller.clone());
                pic.compressed = true;
                changes.push((at, offset, pic));
            }
        }
        let count = changes.len();
        self.edit.edit_together(|e| {
            for (at, offset, pic) in changes {
                e.change_picture(at, offset, pic)?
            }
            Ok(())
        })?;
        tracing::info!(count, "compressed document pictures after confirmation");
        Ok(count)
    }
    fn next_art(&mut self, ink: bool) -> Result<()> {
        let current = self.chosen_at();
        let mut options = vec![];
        for (at, p) in self.edit.selection_paragraphs() {
            let mut offset = 0;
            for r in &p.runs {
                if r.picture
                    .as_ref()
                    .is_some_and(|p| !ink || matches!(p.art.as_deref(), Some(Artwork::Ink(_))))
                {
                    options.push((at, offset))
                }
                offset += r.text.len();
            }
        }
        let index = options
            .iter()
            .position(|p| Some(*p) == current)
            .map_or(0, |i| i + 1);
        let &(at, offset) = options
            .get(index)
            .or_else(|| options.first())
            .ok_or(NONE_CHOSEN)?;
        self.choose(at, offset);
        Ok(())
    }
    fn selected_drawing(&self) -> Result<&Picture> {
        let (at, offset) = self.chosen_at().ok_or(NONE_CHOSEN)?;
        self.edit.picture_at(at, offset).ok_or(NONE_CHOSEN)
    }
    fn art_open(&mut self, ui: &EditorWindow, mode: &str) -> Result<()> {
        let ar = ui.get_ui_rtl();
        let mut f = ArtForm {
            mode: mode.into(),
            rtl: ui.get_state().rtl,
            fill: "dbeafe".into(),
            outline: "1e4082".into(),
            weight: "1.5".into(),
            ..Default::default()
        };
        match mode {
            "chart" => {
                f.words = if ar {
                    "يناير;فبراير;مارس\nالمبيعات;4;8;6"
                } else {
                    "Jan;Feb;Mar\nSales;4;8;6"
                }
                .into()
            }
            "pen" | "highlighter" => {
                f.mode = "pen".into();
                f.variant = i32::from(mode == "highlighter");
                let c = ui.get_pen_color();
                f.outline = if f.variant == 1 {
                    "ffdf38".into()
                } else {
                    inks::digits([c.red(), c.green(), c.blue()]).into()
                };
                f.weight = if f.variant == 1 {
                    "12".into()
                } else {
                    ui.get_pen_size().max(1.).to_string().into()
                };
            }
            "edit" | "photo" => {
                let pic = self.selected_drawing()?;
                if pic.locked {
                    return Err(if ar {
                        "يحافظ نصوص على هذا التخطيط المعقد. تعذّر ربط النص بالرسم بأمان."
                    } else {
                        "This layout is read-only. Text cannot be mapped safely to its cached drawing or linked data."
                    });
                }
                f.editing = true;
                match pic.art.as_deref() {
                    Some(Artwork::Shape(s)) => {
                        f.mode = if &*s.style.geometry == "textBox" {
                            "box"
                        } else {
                            "shape"
                        }
                        .into();
                        f.variant = index(&SHAPES, &s.style.geometry);
                        f.rtl = s.rtl;
                        f.words = s.text.as_str().into();
                        f.fill = s.style.fill.map(inks::digits).unwrap_or_default().into();
                        if let Some(line) = &s.style.stroke {
                            f.outline = inks::digits(line.color).into();
                            f.weight = line.width.to_string().into()
                        } else {
                            f.weight = "0".into()
                        }
                    }
                    Some(Artwork::Chart(c)) => {
                        f.mode = "chart".into();
                        f.variant = index(&CHARTS, &c.kind);
                        f.rtl = c.rtl;
                        f.words = c.table().into()
                    }
                    Some(Artwork::Diagram(d)) => {
                        f.mode = "diagram".into();
                        f.words = d
                            .nodes
                            .iter()
                            .filter(|(_, s)| !s.text.is_empty())
                            .map(|(_, s)| s.text.as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                            .into();
                    }
                    Some(Artwork::Ink(strokes)) => {
                        let s = strokes.first().ok_or(NONE_CHOSEN)?;
                        f.mode = "pen".into();
                        f.variant = i32::from(s.highlighter);
                        f.weight = s.width.to_string().into();
                        f.outline = inks::digits(s.color).into();
                    }
                    None => {
                        f.mode = "photo".into();
                        f.preview = crop_preview(pic).unwrap_or_default();
                        f.rtl = ar;
                        let fx = &pic.effects;
                        let pct = |n: i32| SharedString::from((n as f32 / 1000.).to_string());
                        let [l, t, r, b] = fx.crop.map(pct);
                        (f.crop_start, f.crop_end) = if ar { (r, l) } else { (l, r) };
                        f.crop_top = t;
                        f.crop_bottom = b;
                        f.brightness = pct(fx.brightness);
                        f.contrast = pct(fx.contrast);
                        f.angle = (fx.rotation as f32 / 60000.).to_string().into();
                        f.variant = match fx.recolor {
                            Recolor::Original => 0,
                            Recolor::Gray => 1,
                            Recolor::Sepia => 2,
                            Recolor::Washout => 3,
                            Recolor::Duotone(..) => 4,
                        };
                        f.rounded = fx.rounded;
                        let (color, width) = fx.border.unwrap_or(([30, 64, 130], 0.));
                        f.outline = inks::digits(color).into();
                        f.weight = width.to_string().into();
                    }
                }
            }
            "shape" if f.rtl => f.variant = 4,
            "box" | "shape" | "compress" => (),
            _ => return Err(NO_PICTURE_HERE),
        }
        ui.set_art_form(f);
        ui.set_dialog("art".into());
        if mode != "compress" {
            self.note_form(ui);
        }
        Ok(())
    }
    fn apply_art(&mut self, ui: &EditorWindow) -> Result<()> {
        if ui.get_dialog() != "art" {
            return Err(NO_PICTURE_HERE);
        }
        let f = ui.get_art_form();
        let ar = ui.get_ui_rtl();
        let bad = if ar {
            "تحقق من القيم والألوان وعدد الأعمدة في كل سطر."
        } else {
            "Check the values, HEX colors and number of columns on each line."
        };
        let mode = f.mode.as_str();
        let color = || inks::read(&f.outline).ok_or(bad);
        let width = || amount(&f.weight, 0., 96.).ok_or(bad);
        let mut art = None;
        match mode {
            "compress" => {
                let count = self.compressed_pictures()?;
                self.hint = Some(match (ar, count) {
                    (true, 0) => "لا توجد صور قابلة للتصغير",
                    (false, 0) => "No large pictures could be reduced.",
                    (true, _) => "تم ضغط الصور",
                    _ => "Pictures compressed",
                });
            }
            "pen" => {
                let [r, g, b] = color()?;
                let width = width()?.max(0.5);
                ui.set_pen_size(width);
                ui.set_pen_color(slint::Color::from_rgb_u8(r, g, b));
                if f.editing {
                    if f.variant == 2 {
                        self.remove_picture()?
                    } else {
                        self.change(|_, p| {
                            if let Some(Artwork::Ink(strokes)) = p.art.as_mut().map(Arc::make_mut) {
                                for s in strokes {
                                    s.color = [r, g, b];
                                    s.width = width;
                                    s.highlighter = f.variant == 1
                                }
                                if let Some(fl) = &mut p.floating {
                                    Arc::make_mut(fl).behind = f.variant == 1
                                }
                            }
                        })?
                    }
                } else {
                    ui.set_pen_tool(f.variant + 1);
                    self.leave_picture();
                    self.hint = Some(match (ar, f.variant) {
                        (true, 0) => "القلم نشط",
                        (true, 1) => "قلم التمييز نشط",
                        (true, _) => "الممحاة نشطة",
                        (false, 0) => "Pen active",
                        (false, 1) => "Highlighter active",
                        _ => "Stroke eraser active",
                    });
                }
            }
            "photo" => {
                let fx = effects(&f, &self.selected_drawing()?.effects).ok_or(bad)?;
                self.change(|_, p| p.effects = fx)?;
            }
            "shape" | "box" => {
                let geom = if mode == "box" {
                    "textBox"
                } else {
                    *SHAPES.get(f.variant as usize).ok_or(bad)?
                };
                if f.words.len() > 32768 {
                    return Err(bad);
                }
                let mut s = Shape::new(geom, &f.words, f.rtl);
                s.style.fill = if geom == "line" || f.fill.trim().is_empty() {
                    None
                } else {
                    Some(inks::read(&f.fill).ok_or(bad)?)
                };
                let width = width()?;
                s.style.stroke = if width > 0. {
                    Some(StrokeStyle {
                        color: color()?,
                        width,
                        dash: vec![],
                    })
                } else {
                    None
                };
                art = Some(Artwork::Shape(s));
            }
            "chart" => {
                art = Some(Artwork::Chart(
                    Chart::read(
                        CHARTS.get(f.variant as usize).ok_or(bad)?,
                        &digits(&f.words),
                        f.rtl,
                    )
                    .ok_or(bad)?,
                ))
            }
            "diagram" => {
                let Some(Artwork::Diagram(mut d)) =
                    self.selected_drawing()?.art.as_deref().cloned()
                else {
                    return Err(bad);
                };
                let mut lines = f.words.lines();
                for i in 0..d.nodes.len() {
                    if d.nodes[i].1.text.is_empty() {
                        continue;
                    }
                    let text = lines.next().filter(|s| !s.trim().is_empty()).ok_or(bad)?;
                    if !d.set_text(i, text.into()) {
                        return Err(bad);
                    }
                }
                if lines.next().is_some() {
                    return Err(bad);
                }
                art = Some(Artwork::Diagram(d));
            }
            _ => return Err(bad),
        }
        if let Some(art) = art {
            let (w, h) = if mode == "chart" {
                (320., 185.)
            } else {
                (180., 92.)
            };
            let mut pic = art.picture(w, h);
            if pic.alt.is_empty() {
                pic.alt = if ar { "شكل" } else { "Shape" }.into()
            }
            if f.editing {
                self.change(|_, p| {
                    p.art = pic.art;
                    p.alt = pic.alt
                })?
            } else {
                (pic.width, pic.height) = self.fitted(self.cursor.range.focus.block, w, h);
                self.put_picture(pic)?;
            }
        }
        tracing::debug!(mode, editing = f.editing, "applied drawing settings");
        ui.set_dialog("".into());
        Ok(())
    }
    fn stroke(&mut self, ui: &EditorWindow, arg: &str) -> Result<()> {
        let mut fields = arg.split_whitespace();
        let page = fields
            .next()
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or(NO_PICTURE_HERE)?;
        let mut points = vec![];
        while let Some(x) = fields.next() {
            let y = fields.next().ok_or(NO_PICTURE_HERE)?;
            points.push([
                amount(x, -1., 2000.).ok_or(NO_PICTURE_HERE)?,
                amount(y, -1., 2000.).ok_or(NO_PICTURE_HERE)?,
            ]);
            if points.len() > 4096 {
                return Err(NO_PICTURE_HERE);
            }
        }
        let &[first_x, first_y] = points.first().ok_or(NO_PICTURE_HERE)?;
        let ar = ui.get_ui_rtl();
        let tool = ui.get_pen_tool();
        let width = ui.get_pen_size().clamp(0.5, 96.);
        if tool == 3 {
            for (at, offset, rect) in self.pictures_on(page).into_iter().rev() {
                let Some(Artwork::Ink(strokes)) = self
                    .edit
                    .picture_at(at, offset)
                    .and_then(|p| p.art.as_deref())
                else {
                    continue;
                };
                let mut budget = 500000usize;
                let hit = strokes.iter().position(|s| {
                    points.iter().any(|[x, y]| {
                        let point = [x - rect.x, y - rect.y];
                        s.points.windows(2).take(budget).any(|pair| {
                            budget -= 1;
                            distance(point, pair[0], pair[1]) <= 0.5 * (width + s.width) + 2.
                        })
                    })
                });
                if let Some(i) = hit {
                    let last = strokes.len() == 1;
                    self.choose(at, offset);
                    if last {
                        self.remove_picture()?
                    } else {
                        self.change(|_, p| {
                            if let Some(Artwork::Ink(lines)) = p.art.as_mut().map(Arc::make_mut) {
                                lines.remove(i);
                            }
                        })?
                    }
                    self.hint = Some(if ar {
                        "مُحيت ضربة حبر"
                    } else {
                        "Ink stroke erased"
                    });
                    tracing::debug!(page, "erased ink stroke");
                    break;
                }
            }
            return Ok(());
        }
        if !matches!(tool, 1 | 2) {
            return Err(NO_PICTURE_HERE);
        }
        let line = self
            .layout
            .page_lines(page)
            .iter()
            .filter(|l| l.cell.is_none())
            .min_by(|a, b| {
                let dist = |l: &BodyLine| {
                    let line = self.line(l);
                    let r = line.bounds;
                    (first_y - r.y - r.h / 2.).abs() + line.column_distance(first_x)
                };
                dist(a).total_cmp(&dist(b))
            })
            .ok_or(NO_PICTURE_HERE)?;
        let block = line.block;
        let (_, _, left, column) = self.line(line).column;
        let top = self
            .layout
            .page_lines(page)
            .iter()
            .find(|l| l.block == block)
            .map(|l| self.line(l).bounds.y)
            .ok_or(NO_PICTURE_HERE)?;
        let at = (block, None);
        let rtl = self
            .paragraph_at(at)
            .and_then(|p| p.format.bidi)
            .or(self.section_here(block).rtl)
            .unwrap_or(false);
        if points.iter().all(|p| p == &points[0]) {
            points.push([first_x + 0.5, first_y + 0.5])
        }
        let (mut x, mut y, mut end, mut bottom) = (first_x, first_y, first_x, first_y);
        for &[a, b] in &points {
            x = x.min(a);
            end = end.max(a);
            y = y.min(b);
            bottom = bottom.max(b)
        }
        x -= width / 2.;
        y -= width / 2.;
        let (w, h) = (
            (end - x + width / 2.).max(1.),
            (bottom - y + width / 2.).max(1.),
        );
        for p in &mut points {
            p[0] -= x;
            p[1] -= y
        }
        let color = ui.get_pen_color();
        let highlighter = tool == 2;
        let stroke = Ink {
            points,
            color: [color.red(), color.green(), color.blue()],
            width,
            highlighter,
        };
        let mut pic = Artwork::Ink(vec![stroke]).picture(w, h);
        pic.anchor = Some([if rtl { left + column - w - x } else { x - left }, y - top]);
        pic.floating = Some(
            Float {
                behind: highlighter,
                z: 1,
                ..Default::default()
            }
            .into(),
        );
        let pos = self.edit.insert_picture_at(at, 0, pic)?;
        self.choose(at, pos.offset);
        self.hint = Some(if ar {
            "أُضيفت ضربة حبر"
        } else {
            "Ink stroke added"
        });
        tracing::debug!(page, block, rtl, highlighter, "inserted paragraph ink");
        Ok(())
    }
    pub(super) fn drawing_command(
        &mut self,
        ui: &EditorWindow,
        cmd: &str,
        arg: &str,
    ) -> Result<bool> {
        let ar = ui.get_ui_rtl();
        match cmd {
            "art-next" => {
                ui.set_pen_tool(0);
                self.next_art(arg == "ink")?;
                self.hint = Some(if ar {
                    "تم تحديد الرسم"
                } else {
                    "Drawing selected"
                })
            }
            "art-open" => self.art_open(ui, arg)?,
            "art-apply" => self.apply_art(ui)?,
            "art-reset" => {
                if self.selected_drawing()?.art.is_some() {
                    return Err(NONE_CHOSEN);
                }
                self.change(|_, p| p.effects = Effects::default())?;
                ui.set_dialog("".into());
                self.hint = Some(if ar {
                    "أعيد ضبط الصورة"
                } else {
                    "Picture reset"
                });
            }
            "pen-erase" => {
                ui.set_pen_tool(3);
                self.hint = Some(if ar {
                    "ممحاة الضربات نشطة"
                } else {
                    "Stroke eraser active"
                })
            }
            "pen-stop" => {
                ui.set_pen_tool(0);
                self.hint = Some(if ar {
                    "توقف الرسم"
                } else {
                    "Drawing stopped"
                })
            }
            "pen-stroke" => self.stroke(ui, arg)?,
            _ => return Ok(false),
        }
        tracing::debug!(cmd, "drawing command");
        // Only command names go to the optional diagnostic file. No document
        // text, file paths, pointer coordinates or image bytes are logged.
        if let Some(path) = std::env::var_os("NOSOS_LOG_FILE") {
            log_command(Path::new(&path), cmd);
        }
        Ok(true)
    }
}

#[test]
fn mirrored_crop_and_arabic_values() {
    let f = ArtForm {
        rtl: true,
        crop_start: "١٥".into(),
        crop_end: "0".into(),
        crop_top: "٠".into(),
        crop_bottom: "0".into(),
        angle: "٩٠".into(),
        brightness: "-١٠".into(),
        contrast: "١٥".into(),
        weight: "0".into(),
        ..Default::default()
    };
    let e = effects(&f, &Effects::default()).unwrap();
    assert_eq!(e.crop, [0, 0, 15000, 0]);
    assert_eq!(e.brightness, -10000);
    assert_eq!(e.rotation, 5400000);
}

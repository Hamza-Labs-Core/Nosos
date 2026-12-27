// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::package::{part_path, xml, Parts};
use std::collections::{BTreeMap, HashMap};
type Node<'a> = roxmltree::Node<'a, 'a>;
fn attr<'a>(n: Node<'a>, key: &str) -> &'a str {
    n.attributes()
        .find(|a| a.name() == key)
        .map_or("", |a| a.value())
}
fn find<'a>(n: Node<'a>, name: &str) -> Option<Node<'a>> {
    n.descendants().find(|x| x.tag_name().name() == name)
}
fn flag(s: &str) -> bool {
    matches!(s, "true" | "1" | "on" | "rtl" | "rev")
}
fn number(s: &str) -> Option<f32> {
    s.parse::<f32>().ok().filter(|v| v.is_finite())
}
fn rgb(s: &str) -> Option<Color> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?.to_be_bytes();
    Some([n[1], n[2], n[3]])
}
fn paint(n: Node<'_>) -> Option<Color> {
    let fill = n.children().find(|v| v.has_tag_name("solidFill"))?;
    if let Some(c) = find(fill, "srgbClr") {
        return rgb(attr(c, "val"));
    }
    Some(match attr(find(fill, "schemeClr")?, "val") {
        "accent2" => [233, 120, 52],
        "accent3" => [152, 160, 170],
        "accent4" => [250, 193, 41],
        "accent5" => [91, 155, 213],
        "accent6" => [112, 173, 71],
        "lt1" => [255; 3],
        "dk1" => [0; 3],
        _ => [93, 145, 207],
    })
}
fn stroke(n: Node<'_>) -> Option<StrokeStyle> {
    let ln = find(n, "ln")?;
    if find(ln, "noFill").is_some() {
        return None;
    }
    Some(StrokeStyle {
        color: paint(ln).unwrap_or([0; 3]),
        width: (number(attr(ln, "w")).unwrap_or(12700.) / 12700.).clamp(0.1, 100.),
        dash: vec![],
    })
}
impl Effects {
    pub(crate) fn parse(n: Node<'_>) -> Self {
        let percent = |name: &str, k: &str| {
            find(n, name).map_or(0, |node| {
                let s = attr(node, k);
                let v = if let Some(s) = s.strip_suffix('%') {
                    number(s).unwrap_or_default() * 1000.
                } else {
                    number(s).unwrap_or_default()
                };
                v.clamp(-100000., 100000.) as i32
            })
        };
        let recolor = if find(n, "grayscl").is_some() {
            Recolor::Gray
        } else if let Some(d) = find(n, "duotone") {
            let mut colors = d.children().filter_map(|v| rgb(attr(v, "val")));
            match (colors.next(), colors.next()) {
                (Some([58, 35, 17]), Some([255, 241, 197])) => Recolor::Sepia,
                (Some([185, 185, 185]), Some([255, 255, 255])) => Recolor::Washout,
                (Some(a), Some(b)) => Recolor::Duotone(a, b),
                _ => Recolor::Original,
            }
        } else {
            Recolor::Original
        };
        Self {
            crop: ["l", "t", "r", "b"].map(|k| percent("srcRect", k)),
            brightness: percent("lum", "bright"),
            contrast: percent("lum", "contrast"),
            rotation: find(n, "xfrm")
                .and_then(|v| attr(v, "rot").parse().ok())
                .unwrap_or_default(),
            recolor,
            border: stroke(n).map(|s| (s.color, s.width)),
            rounded: find(n, "prstGeom").is_some_and(|v| attr(v, "prst") == "roundRect"),
        }
    }
}
fn shape(n: Node<'_>, rtl: bool) -> Shape {
    let props = find(n, "spPr").unwrap_or(n);
    let geometry = if find(n, "cNvSpPr").is_some_and(|v| flag(attr(v, "txBox"))) {
        "textBox"
    } else {
        find(props, "prstGeom").map_or("rect", |v| attr(v, "prst"))
    };
    let paragraphs: Vec<_> = n
        .descendants()
        .filter(|p| p.has_tag_name("p"))
        .map(|p| {
            p.descendants()
                .filter(|t| t.has_tag_name("t"))
                .filter_map(|t| t.text())
                .collect::<String>()
        })
        .collect();
    let rtl = find(n, "bidi").map_or_else(
        || find(n, "pPr").map_or(rtl, |v| rtl || flag(attr(v, "rtl"))),
        |v| !matches!(attr(v, "val"), "0" | "false" | "off"),
    );
    let mut shape = Shape::new(geometry, &paragraphs.join("\n"), rtl);
    if props.children().any(|v| v.has_tag_name("noFill")) || geometry == "line" {
        shape.style.fill = None
    } else if let Some(fill) = paint(props) {
        shape.style.fill = Some(fill)
    }
    shape.style.stroke = stroke(props);
    shape
}
impl Chart {
    fn parse(root: Node<'_>) -> Option<Self> {
        let chart = root.descendants().find(|v| {
            matches!(
                v.tag_name().name(),
                "barChart" | "lineChart" | "areaChart" | "pieChart"
            )
        })?;
        let kind = match chart.tag_name().name() {
            "barChart" if find(chart, "barDir").is_some_and(|v| attr(v, "val") == "bar") => "bar",
            "barChart" => "column",
            "lineChart" => "line",
            "areaChart" => "area",
            _ => "pie",
        };
        let rtl = root.descendants().any(|v| {
            flag(attr(v, "rtl"))
                || v.has_tag_name("lang") && attr(v, "val").starts_with("ar")
                || v.has_tag_name("orientation") && attr(v, "val") == "maxMin"
        });
        let points = |n: Node<'_>| {
            n.descendants()
                .filter(|v| v.has_tag_name("pt"))
                .take(129)
                .filter_map(|p| find(p, "v")?.text().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        let categories = points(find(chart, "cat")?);
        if categories.is_empty() || categories.len() > 128 {
            return None;
        }
        let mut series = vec![];
        for ser in chart.children().filter(|v| v.has_tag_name("ser")).take(17) {
            let title = find(ser, "tx")
                .and_then(|v| find(v, "v"))
                .and_then(|v| v.text())
                .unwrap_or("Series");
            let values = points(find(ser, "val")?)
                .iter()
                .map(|v| number(v).filter(|n| n.abs() <= 1e12))
                .collect::<Option<Vec<_>>>()?;
            if values.len() != categories.len() {
                return None;
            }
            series.push((title.into(), values));
        }
        (1..=16).contains(&series.len()).then(|| Self {
            kind: kind.into(),
            categories,
            series,
            rtl,
        })
    }
}

fn traces(root: Node<'_>, w: f32, h: f32) -> Option<Vec<Ink>> {
    let mut strokes = vec![];
    let mut budget = 65536usize;
    let brushes: HashMap<_, _> = root
        .descendants()
        .filter(|v| v.has_tag_name("brush"))
        .map(|b| (attr(b, "id"), b))
        .collect();
    for trace in root
        .descendants()
        .filter(|n| n.has_tag_name("trace"))
        .take(1024)
    {
        let brush = brushes
            .get(attr(trace, "brushRef").trim_start_matches('#'))
            .or_else(|| brushes.values().next());
        let property =
            |key: &str| brush.and_then(|b| b.children().find(|n| attr(*n, "name") == key));
        let prop = |key: &str| property(key).map_or("", |p| attr(p, "value"));
        let unit = match property("width").map(|p| attr(p, "units")) {
            Some("mm") => 72. / 25.4,
            Some("cm") => 72. / 2.54,
            Some("in") => 72.,
            Some("px") => 0.75,
            _ => 1.,
        };
        let mut points = vec![];
        let mut previous = [0., 0.];
        let mut delta = [0., 0.];
        let mut mode = '!';
        for pair in trace.text()?.split(',') {
            budget = budget.checked_sub(1)?;
            let mut values = pair.split_whitespace();
            let mut point = [0.; 2];
            for (axis, coordinate) in point.iter_mut().enumerate() {
                let token = values.next()?;
                let digits = if let Some(rest) = token.strip_prefix(['!', '\'', '"']) {
                    mode = token.chars().next()?;
                    rest
                } else {
                    token
                };
                let v = number(digits)?;
                delta[axis] = match mode {
                    '\'' => v,
                    '"' => delta[axis] + v,
                    _ => v - previous[axis],
                };
                *coordinate = previous[axis] + delta[axis];
            }
            if point.iter().any(|x| !x.is_finite() || x.abs() > 1e12) {
                return None;
            }
            previous = point;
            points.push(point);
        }
        if !points.is_empty() {
            strokes.push(Ink {
                points,
                color: rgb(prop("color")).unwrap_or([0; 3]),
                width: number(prop("width"))
                    .map_or(2., |w| w * unit)
                    .clamp(0.3, 96.),
                highlighter: number(prop("transparency")).unwrap_or(0.) > 0.
                    || flag(prop("highlighter")),
            })
        }
    }
    // Word also writes absolute digitizer coordinates. Fit the entire set,
    // never each trace independently, so neighbouring strokes stay together.
    for (axis, extent) in [w, h].into_iter().enumerate() {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for p in strokes.iter().flat_map(|s| &s.points) {
            lo = lo.min(p[axis]);
            hi = hi.max(p[axis]);
        }
        if lo < 0. || hi > extent {
            for p in strokes.iter_mut().flat_map(|s| &mut s.points) {
                p[axis] = (p[axis] - lo) * extent / (hi - lo).max(1.)
            }
        }
    }
    (!strokes.is_empty()).then_some(strokes)
}

/// Keep the data order for keyboard editing. Each generation gets its own
/// band. Flat lists and cycles use a bounded grid instead of guessing a root.
fn diagram_boxes(count: usize, links: &mut Vec<(usize, usize)>, rtl: bool) -> Vec<Rect> {
    if count == 0 {
        return vec![];
    }
    let mut level = vec![0; count];
    for pass in 0..count {
        let mut changed = false;
        for &(from, to) in links.iter() {
            if level[to] <= level[from] {
                level[to] = level[from] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
        if pass == count - 1 {
            links.clear();
        }
    }
    if links.is_empty() {
        for (i, row) in level.iter_mut().enumerate() {
            *row = i / 4;
        }
    }
    let rows = level.iter().copied().max().unwrap_or_default() + 1;
    let mut widths = vec![0; rows];
    let mut used = vec![0; rows];
    for &row in &level {
        widths[row] += 1;
    }
    level
        .into_iter()
        .map(|row| {
            let cols = widths[row];
            let x = if rtl { cols - 1 - used[row] } else { used[row] };
            used[row] += 1;
            let (w, h) = (1. / cols as f32, 1. / rows as f32);
            Rect {
                x: (x as f32 + 0.04) * w,
                y: (row as f32 + 0.1) * h,
                w: w * 0.92,
                h: h * 0.8,
            }
        })
        .collect()
}

/// Some producers number cached diagrams independently from their data
/// models. Prefer the explicit relationship when it is present.
fn cached_drawing(parts: &Parts, dir: &str, name: &str, root: Node<'_>) -> Option<String> {
    let rel = attr(find(root, "dataModelExt")?, "relId");
    let rels = xml(parts.get(&format!("{dir}/_rels/{name}.rels"))?).ok()?;
    let link = rels
        .descendants()
        .find(|v| v.has_tag_name("Relationship") && attr(*v, "Id") == rel)?;
    let target = attr(link, "Target");
    if target.contains("..")
        || target.contains(':')
        || attr(link, "TargetMode").eq_ignore_ascii_case("External")
    {
        return None;
    }
    Some(part_path(dir, target))
}

fn diagram(parts: &Parts, path: &str, root: Node<'_>, rtl: bool) -> Option<Diagram> {
    let rtl = rtl
        || root.descendants().any(|v| {
            flag(attr(v, "dir"))
                || flag(attr(v, "rtl"))
                || v.has_tag_name("dir") && flag(attr(v, "val"))
        });
    let mut editable = true;
    let labels: Vec<_> = root
        .descendants()
        .filter(|v| {
            v.has_tag_name("pt")
                && !matches!(attr(*v, "type"), "doc" | "pres" | "parTrans" | "sibTrans")
        })
        .filter_map(|p| {
            // A dgm:t container may contain whitespace before the first a:p.
            // Only a:t leaves map to editable byte ranges.
            let mut runs = p.descendants().filter(|v| {
                v.has_tag_name("t") && !v.children().any(|n| n.is_element()) && v.text().is_some()
            });
            let first = runs.next()?;
            let mut label = first.text()?.to_owned();
            for run in runs {
                editable = false;
                label.push_str(run.text()?);
            }
            Some((first.range().start, label, attr(p, "modelId")))
        })
        .take(256)
        .collect();
    let by_id: HashMap<_, _> = labels
        .iter()
        .enumerate()
        .filter(|(_, v)| !v.2.is_empty())
        .map(|(i, v)| (v.2, i))
        .collect();
    let mut presentation = HashMap::new();
    let mut connectors = vec![];
    for edge in root
        .descendants()
        .filter(|v| v.has_tag_name("cxn"))
        .take(2048)
    {
        let (from, to) = (attr(edge, "srcId"), attr(edge, "destId"));
        match attr(edge, "type") {
            "presOf" => {
                presentation.insert(to, from);
            }
            "parOf" | "" => {
                if let (Some(&a), Some(&b)) = (by_id.get(from), by_id.get(to)) {
                    connectors.push((a, b))
                }
            }
            _ => (),
        }
    }
    let (dir, name) = path.rsplit_once('/')?;
    let cached = cached_drawing(parts, dir, name, root)
        .unwrap_or_else(|| format!("{dir}/{}", name.replacen("data", "drawing", 1)));
    let mut nodes = vec![];
    let mut sources = vec![];
    let drawing = parts
        .get(&cached)
        .filter(|_| {
            cached.starts_with(&format!("{dir}/")) && cached != path && cached.ends_with(".xml")
        })
        .and_then(|b| xml(b).ok());
    if let Some(tree) = drawing {
        let mut positions = vec![];
        let mut data = vec![];
        let mut right = 1_f32;
        let mut bottom = 1_f32;
        for sp in tree
            .descendants()
            .filter(|n| n.has_tag_name("sp"))
            .take(256)
        {
            let Some(transform) = find(sp, "xfrm") else {
                continue;
            };
            let (Some(off), Some(ext)) = (find(transform, "off"), find(transform, "ext")) else {
                continue;
            };
            let r = Rect {
                x: number(attr(off, "x"))?,
                y: number(attr(off, "y"))?,
                w: number(attr(ext, "cx"))?,
                h: number(attr(ext, "cy"))?,
            };
            right = right.max(r.x + r.w);
            bottom = bottom.max(r.y + r.h);
            let s = shape(sp, rtl);
            let model = attr(sp, "modelId");
            let model = presentation.get(model).copied().unwrap_or(model);
            let linked = by_id.contains_key(model);
            let mut matches = labels
                .iter()
                .filter(|(_, t, key)| t == &s.text && (!linked || *key == model));
            let source = matches.next().map_or(0, |v| v.0);
            let mut runs = sp
                .descendants()
                .filter(|v| v.has_tag_name("t") && v.text().is_some());
            let pos = runs.next().map_or(0, |t| t.range().start);
            if runs.next().is_some() {
                editable = false;
            }
            if !s.text.is_empty()
                && (source == 0 || pos == 0 || matches.next().is_some() || data.contains(&source))
            {
                editable = false
            }
            data.push(source);
            positions.push(pos);
            nodes.push((r, s));
        }
        for (r, _) in &mut nodes {
            r.x /= right;
            r.w /= right;
            r.y /= bottom;
            r.h /= bottom;
        }
        if !nodes.is_empty() {
            connectors.clear();
            sources.push((cached, positions));
            sources.push((path.into(), data));
        }
    }
    if nodes.is_empty() {
        let boxes = diagram_boxes(labels.len(), &mut connectors, rtl);
        for (rect, (_, label, _)) in boxes.into_iter().zip(&labels) {
            nodes.push((rect, Shape::new("roundRect", label, rtl)));
        }
        sources.push((path.into(), labels.iter().map(|v| v.0).collect()));
    }
    (!nodes.is_empty()).then_some(Diagram {
        nodes,
        connectors,
        editable,
        sources,
    })
}

/// A freehand DrawingML fallback can have multiple open subpaths. Keep the
/// source locked since it may also be the fallback for a richer Word object.
fn freehand(sp: Node<'_>, w: f32, h: f32) -> Option<Vec<Ink>> {
    let props = find(sp, "spPr")?;
    let pen = stroke(props)?;
    let no_fill = props.children().any(|v| v.has_tag_name("noFill"));
    let mut strokes = Vec::<Ink>::new();
    let mut budget = 65536usize;
    for path in find(props, "pathLst")?
        .children()
        .filter(|v| v.has_tag_name("path"))
    {
        if !no_fill && attr(path, "fill") != "none" {
            return None;
        }
        let sx = w / number(attr(path, "w")).filter(|v| *v > 0.)?;
        let sy = h / number(attr(path, "h")).filter(|v| *v > 0.)?;
        let point = |pt| {
            let x = number(attr(pt, "x"))? * sx;
            let y = number(attr(pt, "y"))? * sy;
            (x.abs() < 100000. && y.abs() < 100000.).then_some([x, y])
        };
        for cmd in path.children().filter(|v| v.is_element()) {
            let mut pts = cmd.children().filter(|v| v.has_tag_name("pt"));
            let a = point(pts.next()?)?;
            budget = budget.checked_sub(1)?;
            match cmd.tag_name().name() {
                "moveTo" if strokes.len() < 1024 => strokes.push(Ink {
                    points: vec![a],
                    width: pen.width,
                    color: pen.color,
                    highlighter: false,
                }),
                "lnTo" => strokes.last_mut()?.points.push(a),
                "cubicBezTo" | "quadBezTo" => {
                    let points = &mut strokes.last_mut()?.points;
                    let start = *points.last()?;
                    let b = point(pts.next()?)?;
                    let end = if cmd.has_tag_name("cubicBezTo") {
                        Some(point(pts.next()?)?)
                    } else {
                        None
                    };
                    budget = budget.checked_sub(11)?;
                    for i in 1..=12 {
                        let t = i as f32 / 12.;
                        let u = 1. - t;
                        points.push([0, 1].map(|j| match end {
                            Some(c) => {
                                u * u * u * start[j]
                                    + 3. * u * t * (u * a[j] + t * b[j])
                                    + t * t * t * c[j]
                            }
                            None => u * u * start[j] + 2. * u * t * a[j] + t * t * b[j],
                        }));
                    }
                }
                _ => return None,
            }
        }
    }
    (!strokes.is_empty()).then_some(strokes)
}

pub(crate) fn read_art(
    n: Node<'_>,
    rels: &HashMap<String, (Arc<str>, bool)>,
    parts: &Parts,
    dir: &str,
    rtl: bool,
) -> Option<(Artwork, bool)> {
    let (w, h) = find(n, "extent").map_or((240., 120.), |e| {
        (
            number(attr(e, "cx")).unwrap_or(1.) / 12700.,
            number(attr(e, "cy")).unwrap_or(1.) / 12700.,
        )
    });
    if let Some(sp) = find(n, "wsp").filter(|_| find(n, "extent").is_some()) {
        find(sp, "spPr")?;
        if let Some(ink) = freehand(sp, w, h) {
            return Some((Artwork::Ink(ink), true));
        }
        let complex = find(sp, "custGeom").is_some() || find(n, "wgp").is_some();
        return Some((Artwork::Shape(shape(sp, rtl)), complex));
    }
    let node = n.descendants().find(|v| {
        matches!(
            v.tag_name().name(),
            "chart" | "relIds" | "contentPart" | "ink"
        )
    })?;
    let name = node.tag_name().name();
    if name == "ink" {
        return Some((Artwork::Ink(traces(node, w, h)?), true));
    }
    let (target, external) = rels.get(attr(node, if name == "relIds" { "dm" } else { "id" }))?;
    if *external || target.contains("..") || target.len() > 512 {
        return None;
    }
    let path = part_path(dir, target);
    let tree = xml(parts.get(&path)?).ok()?;
    let root = tree.root_element();
    match name {
        "chart" => Some((
            Artwork::Chart(Chart::parse(root)?),
            find(root, "externalData").is_some() || find(root, "numRef").is_some(),
        )),
        "relIds" if root.has_tag_name("dataModel") => {
            let d = diagram(parts, &path, root, rtl)?;
            let locked = !d.editable;
            Some((Artwork::Diagram(d), locked))
        }
        "contentPart" if root.has_tag_name("ink") => {
            Some((Artwork::Ink(traces(root, w, h)?), false))
        }
        _ => None,
    }
}

impl Diagram {
    pub(crate) fn changes(&self, old: &Self, parts: &Parts) -> Result<BTreeMap<String, Vec<u8>>> {
        let bad = "this edit would damage an object in the text";
        if !old.editable || self.nodes.len() != old.nodes.len() {
            return Err(bad);
        }
        let mut changes = BTreeMap::new();
        for (path, indices) in &old.sources {
            let bytes = parts.get(path).ok_or(bad)?;
            let tree = xml(bytes)?;
            let mut edits = vec![];
            for ((&pos, (_, before)), (_, after)) in indices.iter().zip(&old.nodes).zip(&self.nodes)
            {
                if before.text == after.text {
                    continue;
                }
                let node = tree
                    .descendants()
                    .find(|v| v.is_element() && v.range().start == pos)
                    .ok_or(bad)?;
                let mut text = String::new();
                crate::write::escape_xml_text(&after.text, &mut text);
                edits.push((
                    node.first_child()
                        .filter(|v| v.is_text())
                        .ok_or(bad)?
                        .range(),
                    text,
                ));
            }
            if !edits.is_empty() {
                changes.insert(
                    path.clone(),
                    crate::patch::splice(tree.input_text(), edits).into_bytes(),
                );
            }
        }
        Ok(changes)
    }
}

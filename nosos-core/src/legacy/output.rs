// SPDX-License-Identifier: MPL-2.0
use super::{
    dword,
    properties::{at, Runs},
    slice, word, Fib, Properties, Result, Unit, BAD, LIMIT,
};
use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const RELS: &str =
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#;
const MAX: usize = 12 << 20;

struct Writer<'a> {
    chars: &'a Runs,
    paras: &'a Runs,
    data: &'a [u8],
    files: Vec<(String, Vec<u8>)>,
    types: String,
    rels: String,
    references: BTreeMap<usize, (&'static str, usize)>,
    lists: std::collections::BTreeSet<usize>,
    picture_budget: usize,
    work: usize,
}

fn relation(id: &str, kind: &str, target: &str) -> String {
    format!(r#"<Relationship Id="{id}" Type="{REL}/{kind}" Target="{target}"/>"#)
}

impl Writer<'_> {
    fn part(&mut self, name: &str, kind: &str, xml: String) {
        self.types += &format!(
            r#"<Override PartName="/word/{name}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#
        );
        self.files
            .push((format!("word/{name}.xml"), xml.into_bytes()));
        if name != "document" {
            self.rels += &relation(name, kind, &format!("{name}.xml"))
        }
    }
    fn picture(&mut self, offset: usize, out: &mut String) -> Result<()> {
        // PICFAndOfficeArtData. Only copy the payload of PNG/JPEG BLIPs,
        // never an OLE object's bytes or an external filename.
        let pic = slice(self.data, offset, dword(self.data, offset)?)?;
        self.picture_budget = self.picture_budget.checked_sub(pic.len()).ok_or(LIMIT)?;
        if pic.len() < 68 || word(pic, 4)? != 68 {
            return Ok(());
        }
        for (pos, h) in pic[68..].windows(8).enumerate() {
            if !matches!(word(h, 2)?, 0xf01d | 0xf01e | 0xf02a) {
                continue;
            }
            let Ok(record) = slice(pic, 76 + pos, dword(h, 4)?) else {
                continue;
            };
            let skip = if word(h, 0)? & 16 != 0 { 33 } else { 17 };
            let Some(image) = record.get(skip..) else {
                continue;
            };
            let Some((ext @ ("png" | "jpeg"), mime)) = crate::drawing::kind(image) else {
                continue;
            };
            if self.files.len() >= 512 {
                return Err(LIMIT);
            }
            let id = self.files.len() + 1;
            let name = format!("media/image{id}.{ext}");
            let rid = format!("pic{id}");
            self.types += &format!(r#"<Override PartName="/word/{name}" ContentType="{mime}"/>"#);
            self.rels += &relation(&rid, "image", &name);
            self.files.push((format!("word/{name}"), image.to_vec()));
            let picture = crate::Picture {
                width: (word(pic, 28)? as f32 / 20.).clamp(1., 2000.),
                height: (word(pic, 30)? as f32 / 20.).clamp(1., 2000.),
                ..Default::default()
            };
            *out += "<w:r>";
            *out += &crate::drawing::new(&picture, &rid, id as u32, false);
            *out += "</w:r>";
            break;
        }
        Ok(())
    }

    fn story(&mut self, text: &[Unit], kind: &str) -> Result<String> {
        self.work = self.work.checked_sub(text.len()).ok_or(LIMIT)?;
        let main = kind == "document";
        let mut out = String::new();
        let mut table = Table::default();
        let mut fields = Vec::new();
        let mut hidden = 0_usize;
        let mut cp = 0;
        for line in text.split_inclusive(|u| matches!(u.code, 7 | 13)) {
            let last = line.last().ok_or(BAD)?;
            let p = at(self.paras, last.fc);
            let cell = last.code == 7;
            let mut para = String::from("<w:p><w:pPr>");
            if p.list > 0 && p.list < 0x7fff {
                self.lists.insert(p.list);
                if self.lists.len() > 256 {
                    return Err(LIMIT);
                }
                para += &format!(
                    r#"<w:numPr><w:ilvl w:val="{}"/><w:numId w:val="{}"/></w:numPr>"#,
                    p.level, p.list
                );
            }
            if p.rtl
                || line.iter().any(|u| matches!(u.code, 0x600..=0x6ff))
                    && !line.iter().any(|u| matches!(u.code, 65..=90 | 97..=122))
            {
                para += "<w:bidi/>"
            }
            if let Some(align) = ["", "center", "right", "both"]
                .get(p.align as usize)
                .filter(|s| !s.is_empty())
            {
                para += &format!(r#"<w:jc w:val="{align}"/>"#);
            }
            para += "</w:pPr>";
            let mut pending = Vec::new();
            let mut style = Properties::default();
            for u in line {
                let props = at(self.chars, u.fc);
                if props != style || u.code < 32 {
                    flush(&mut pending, style, &mut para);
                    style = props;
                }
                let pos = cp;
                cp += 1;
                match u.code {
                    19 => {
                        fields.push(true);
                        hidden += 1
                    }
                    20 => {
                        if let Some(x) = fields.last_mut().filter(|x| **x) {
                            *x = false;
                            hidden -= 1
                        }
                    }
                    21 => hidden -= usize::from(fields.pop() == Some(true)),
                    _ if hidden > 0 => (),
                    1 if main => {
                        if let Some(offset) = style.picture {
                            self.picture(offset, &mut para)?
                        }
                    }
                    2 if main => {
                        if let Some((kind, id)) = self.references.get(&pos) {
                            para += &format!(r#"<w:r><w:{kind}Reference w:id="{id}"/></w:r>"#)
                        }
                    }
                    2 if matches!(kind, "footnote" | "endnote") => {
                        para += &format!("<w:r><w:{kind}Ref/></w:r>")
                    }
                    9 => para += "<w:r><w:tab/></w:r>",
                    11 => para += "<w:r><w:br/></w:r>",
                    12 => para += r#"<w:r><w:br w:type="page"/></w:r>"#,
                    30 => pending.push(0x2011),
                    31 => pending.push(0xad),
                    32.. => pending.push(u.code),
                    _ => (),
                }
                if para.len() > MAX {
                    return Err(LIMIT);
                }
            }
            flush(&mut pending, style, &mut para);
            para += "</w:p>";
            if cell || p.table {
                table.rtl |= p.table_rtl;
                if p.row && line.len() == 1 {
                    table.end_row()?
                } else {
                    table.cell += &para;
                    if cell {
                        table.end_cell()?
                    }
                }
            } else {
                table.finish(&mut out)?;
                out += &para;
            }
            if out.len() + table.bytes() > MAX {
                return Err(LIMIT);
            }
        }
        table.finish(&mut out)?;
        if out.is_empty() {
            out += "<w:p/>"
        }
        Ok(out)
    }
}

fn flush(text: &mut Vec<u16>, p: Properties, out: &mut String) {
    if text.is_empty() {
        return;
    }
    let s = String::from_utf16_lossy(text);
    text.clear();
    *out += "<w:r><w:rPr>";
    if p.bold {
        *out += "<w:b/><w:bCs/>"
    }
    if p.italic {
        *out += "<w:i/><w:iCs/>"
    }
    if p.strike {
        *out += "<w:strike/>"
    }
    if p.size != 0 {
        *out += &format!(r#"<w:sz w:val="{0}"/><w:szCs w:val="{0}"/>"#, p.size)
    }
    if p.underline {
        *out += r#"<w:u w:val="single"/>"#
    }
    if p.rtl {
        *out += "<w:rtl/>"
    }
    *out += r#"</w:rPr><w:t xml:space="preserve">"#;
    crate::write::escape_xml_text(&s, out);
    *out += "</w:t></w:r>";
}

#[derive(Default)]
struct Table {
    rows: String,
    row: String,
    cell: String,
    columns: usize,
    width: usize,
    rtl: bool,
}
impl Table {
    fn bytes(&self) -> usize {
        self.rows.len() + self.row.len() + self.cell.len()
    }
    fn end_cell(&mut self) -> Result<()> {
        self.columns += 1;
        if self.columns > 63 {
            return Err(LIMIT);
        }
        self.row += "<w:tc>";
        self.row += &self.cell;
        self.row += "</w:tc>";
        self.cell.clear();
        Ok(())
    }
    fn end_row(&mut self) -> Result<()> {
        if !self.cell.is_empty() {
            self.end_cell()?
        }
        if self.columns != 0 {
            self.width = self.width.max(self.columns);
            self.rows += "<w:tr>";
            self.rows += &self.row;
            self.rows += "</w:tr>";
            self.row.clear();
            self.columns = 0;
        }
        Ok(())
    }
    fn finish(&mut self, out: &mut String) -> Result<()> {
        self.end_row()?;
        if self.width != 0 {
            *out += "<w:tbl><w:tblPr>";
            if self.rtl {
                *out += "<w:bidiVisual/>"
            }
            *out += "</w:tblPr><w:tblGrid>";
            for _ in 0..self.width {
                *out += &format!(r#"<w:gridCol w:w="{}"/>"#, 9000 / self.width)
            }
            *out += "</w:tblGrid>";
            *out += &self.rows;
            *out += "</w:tbl>";
            *self = Self::default();
        }
        Ok(())
    }
}

// PlfLst has fixed LSTF records followed by one or nine variable LVLs.
// Resolve ilfo through PlfLfo, retaining the common numbering schemes.
fn list_formats(fib: &Fib<'_>) -> Result<BTreeMap<usize, Vec<u8>>> {
    let lists = fib.part(73)?;
    let overrides = fib.part(74)?;
    let mut result = BTreeMap::new();
    if lists.is_empty() || overrides.is_empty() {
        return Ok(result);
    }
    let count = word(lists, 0)?;
    let n = dword(overrides, 0)?;
    if count > 2048 || n > 4096 {
        return Err(LIMIT);
    }
    let mut levels = BTreeMap::new();
    let mut rest = fib
        .table
        .get(dword(fib.doc, 154 + 8 * 73)?..)
        .ok_or(BAD)?
        .get(2 + count * 28..)
        .ok_or(BAD)?;
    for i in 0..count {
        let record = slice(lists, 2 + 28 * i, 28)?;
        let mut formats = vec![];
        for _ in 0..if record[26] & 1 != 0 { 1 } else { 9 } {
            let lvl = slice(rest, 0, 28)?;
            formats.push(lvl[4]);
            let at = 28 + usize::from(lvl[24]) + usize::from(lvl[25]);
            rest = rest.get(at + 2 + 2 * word(rest, at)?..).ok_or(BAD)?;
        }
        levels.insert(dword(record, 0)?, formats);
    }
    for i in 0..n {
        if let Some(formats) = levels.get(&dword(overrides, 4 + 16 * i)?) {
            result.insert(i + 1, formats.clone());
        }
    }
    Ok(result)
}
fn numbering(fib: &Fib<'_>, writer: &mut Writer<'_>) -> Result<()> {
    if writer.lists.is_empty() {
        return Ok(());
    }
    let formats = list_formats(fib)?;
    let mut xml = format!("<w:numbering {NS}>");
    let mut instances = String::new();
    for id in &writer.lists {
        xml += &format!(r#"<w:abstractNum w:abstractNumId="{id}">"#);
        for i in 0..9 {
            let kind = match formats.get(id).and_then(|v| v.get(i)) {
                Some(23) => "bullet",
                Some(1) => "upperRoman",
                Some(2) => "lowerRoman",
                Some(3) => "upperLetter",
                Some(4) => "lowerLetter",
                _ => "decimal",
            };
            let label = if kind == "bullet" {
                "•".to_owned()
            } else {
                format!("%{}.", i + 1)
            };
            xml += &format!(
                r#"<w:lvl w:ilvl="{i}"><w:start w:val="1"/><w:numFmt w:val="{kind}"/><w:lvlText w:val="{label}"/></w:lvl>"#
            );
        }
        xml += "</w:abstractNum>";
        instances += &format!(r#"<w:num w:numId="{id}"><w:abstractNumId w:val="{id}"/></w:num>"#);
    }
    writer.part(
        "numbering",
        "numbering",
        xml + &instances + "</w:numbering>",
    );
    Ok(())
}

fn range<'a>(text: &'a [Unit], plc: &[u8], i: usize) -> Result<&'a [Unit]> {
    text.get(dword(plc, 4 * i)?..dword(plc, 4 * i + 4)?)
        .ok_or(BAD)
}

pub(super) fn convert(
    fib: &Fib<'_>,
    text: &[Unit],
    chars: &Runs,
    paras: &Runs,
    data: &[u8],
) -> Result<Vec<u8>> {
    let mut writer = Writer {
        chars,
        paras,
        data,
        files: vec![],
        types: r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#.into(),
        rels: RELS.to_owned(),
        references: BTreeMap::new(),
        lists: Default::default(),
        picture_budget: 24 << 20,
        work: 4 << 20,
    };
    let body = fib.story(0)?;
    let hdr = body + fib.story(1)?;
    let end = hdr + fib.story(2)? + fib.story(4)?;
    for (name, start, len, index) in [
        ("footnote", body, fib.story(1)?, 2),
        ("endnote", end, fib.story(5)?, 46),
    ] {
        if len == 0 {
            continue;
        }
        let refs = fib.part(index)?;
        let positions = fib.part(index + 1)?;
        if refs.len() % 6 != 4 {
            return Err(BAD);
        }
        let count = refs.len() / 6;
        if count > 8192 {
            return Err(LIMIT);
        }
        let mut xml = format!("<w:{name}s {NS}>");
        for i in 0..count {
            let id = i + 1;
            let cp = dword(refs, i * 4)?;
            if cp >= body || writer.references.insert(cp, (name, id)).is_some() {
                return Err(BAD);
            }
            let note = range(&text[start..start + len], positions, i)?;
            let contents = writer.story(note, name)?;
            xml += &format!(r#"<w:{name} w:id="{id}">{contents}</w:{name}>"#);
            if xml.len() > MAX {
                return Err(LIMIT);
            }
        }
        let part = format!("{name}s");
        writer.part(&part, &part, xml + &format!("</w:{part}>"));
    }
    let mut section = String::new();
    if fib.story(2)? > 0 {
        let positions = fib.part(11)?;
        let headers = &text[hdr..hdr + fib.story(2)?];
        let mut first = false;
        let mut even = false;
        for (i, kind, tag, which) in [
            (7, "header", "hdr", "default"),
            (6, "header", "hdr", "even"),
            (10, "header", "hdr", "first"),
            (9, "footer", "ftr", "default"),
            (8, "footer", "ftr", "even"),
            (11, "footer", "ftr", "first"),
        ] {
            let story = range(headers, positions, i)?;
            if story.len() <= 1 {
                continue;
            }
            let name = format!("{kind}{i}");
            let contents = writer.story(&story[..story.len() - 1], kind)?;
            writer.part(&name, kind, format!("<w:{tag} {NS}>{contents}</w:{tag}>"));
            section += &format!(r#"<w:{kind}Reference w:type="{which}" r:id="{name}"/>"#);
            first |= which == "first";
            even |= which == "even";
        }
        if even {
            writer.part(
                "settings",
                "settings",
                format!("<w:settings {NS}><w:evenAndOddHeaders/></w:settings>"),
            );
        }
        if first {
            section += "<w:titlePg/>"
        }
    }
    let contents = writer.story(&text[..body], "document")?;
    numbering(fib, &mut writer)?;
    let document = format!(
        "<w:document {NS}><w:body>{contents}<w:sectPr>{section}</w:sectPr></w:body></w:document>"
    );
    writer.part("document", "document.main", document);
    writer.files.push((
        "[Content_Types].xml".into(),
        (writer.types + "</Types>").into_bytes(),
    ));
    writer.files.push((
        "_rels/.rels".into(),
        format!(
            "{RELS}{}</Relationships>",
            relation("main", "officeDocument", "word/document.xml")
        )
        .into_bytes(),
    ));
    writer.files.push((
        "word/_rels/document.xml.rels".into(),
        (writer.rels + "</Relationships>").into_bytes(),
    ));
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut remaining = 48_usize << 20;
    for (path, bytes) in writer.files {
        remaining = remaining.checked_sub(bytes.len()).ok_or(LIMIT)?;
        zip.start_file(
            path,
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .map_err(|_| BAD)?;
        zip.write_all(&bytes).map_err(|_| BAD)?;
    }
    Ok(zip.finish().map_err(|_| BAD)?.into_inner())
}

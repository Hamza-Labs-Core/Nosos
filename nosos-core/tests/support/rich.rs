// SPDX-License-Identifier: MPL-2.0
//! Word files with one thing, or many, that an RTF file has no place for.
//! Shared by the tests of the writer and those of the window.
#![allow(dead_code)]
use std::io::{Cursor, Write};

const ROOT: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" xmlns:v="urn:schemas-microsoft-com:vml""#;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAIN: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

/// A one-pixel picture.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54,
    0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0, 0,
    0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// A part beside the body: its name, which is also the id of its relationship,
/// the kind of it, the element it is, and what is in that.
pub type Part = (&'static str, &'static str, &'static str, &'static str);
pub const HEADER_PART: Part = (
    "header1",
    "header",
    "hdr",
    "<w:p><w:r><w:t>canary header</w:t></w:r></w:p>",
);
pub const FOOTNOTES_PART: Part = (
    "footnotes",
    "footnotes",
    "footnotes",
    r#"<w:footnote w:id="2"><w:p><w:r><w:t>canary footnote</w:t></w:r></w:p></w:footnote>"#,
);
pub const ENDNOTES_PART: Part = (
    "endnotes",
    "endnotes",
    "endnotes",
    r#"<w:endnote w:id="2"><w:p><w:r><w:t>canary endnote</w:t></w:r></w:p></w:endnote>"#,
);
pub const COMMENTS_PART: Part = (
    "comments",
    "comments",
    "comments",
    r#"<w:comment w:id="0" w:author="Reviewer" w:date="2026-01-05T09:00:00Z"><w:p><w:r><w:t>canary comment</w:t></w:r></w:p></w:comment>"#,
);

pub const PLAIN: &str = r#"<w:p><w:r><w:t>letter</w:t></w:r></w:p>"#;
/// The end of the body that shows the header.
pub const HEADED: &str =
    r#"<w:sectPr><w:headerReference w:type="default" r:id="header1"/></w:sectPr>"#;
pub const PAGE: &str = r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>"#;
pub const CONTENTS: &str = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Scope 1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#;
pub const REFERENCE: &str =
    r#"<w:p><w:fldSimple w:instr=" REF scope "><w:r><w:t>Scope</w:t></w:r></w:fldSimple></w:p>"#;
pub const FOOTNOTE: &str = r#"<w:p><w:r><w:t>noted</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="2"/></w:r></w:p>"#;
pub const ENDNOTE: &str = r#"<w:p><w:r><w:t>ended</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:endnoteReference w:id="2"/></w:r></w:p>"#;
pub const COMMENT: &str = r#"<w:p><w:commentRangeStart w:id="0"/><w:r><w:t>checked</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p>"#;
pub const CHANGES: &str = r#"<w:p><w:del w:id="11" w:author="Reviewer" w:date="2026-01-05T09:00:00Z"><w:r><w:delText>old</w:delText></w:r></w:del><w:ins w:id="12" w:author="Reviewer" w:date="2026-01-05T09:00:00Z"><w:r><w:t>new</w:t></w:r></w:ins></w:p>"#;
pub const FLOATING: &str = r#"<w:p><w:r><w:t>beside</w:t></w:r><w:r><w:drawing><wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="2" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>914400</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="914400"/><wp:wrapNone/><wp:docPr id="2" name="Stamp"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="image1"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#;
pub const SHAPE: &str = r##"<w:p><w:r><w:t>shaped</w:t></w:r><w:r><w:pict><v:rect style="width:72pt;height:36pt" fillcolor="#c00000"/></w:pict></w:r></w:p>"##;
pub const EQUATION: &str = r#"<w:p><w:r><w:t xml:space="preserve">The area is </w:t></w:r><m:oMath><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:oMath></w:p>"#;

/// Only what an RTF file has a place for: a look for some of the text, two
/// directions, a table without lines, a page break and an ordinary page.
pub const SIMPLE: &str = r#"<w:p><w:pPr><w:jc w:val="center"/><w:spacing w:before="120" w:after="120"/></w:pPr><w:r><w:rPr><w:b/><w:i/><w:u w:val="single"/><w:color w:val="1F4E79"/><w:sz w:val="28"/></w:rPr><w:t>letter</w:t></w:r></w:p><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>رسالة قصيرة</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:tcPr><w:tcW w:w="2400" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>one</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="2400" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>two</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:br w:type="page"/></w:r></w:p><w:p><w:r><w:t>last</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>"#;

/// A Word file with this body and these parts beside it.
pub fn docx(body: &str, parts: &[Part]) -> Vec<u8> {
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    let mut rels =
        format!(r#"<Relationship Id="image1" Type="{REL}/image" Target="media/image1.png"/>"#);
    let mut types = String::new();
    for (name, kind, tag, inner) in parts {
        rels += &format!(r#"<Relationship Id="{name}" Type="{REL}/{kind}" Target="{name}.xml"/>"#);
        types +=
            &format!(r#"<Override PartName="/word/{name}.xml" ContentType="{MAIN}.{kind}+xml"/>"#);
        files.push((
            format!("word/{name}.xml"),
            format!("<w:{tag} {ROOT}>{inner}</w:{tag}>").into(),
        ));
    }
    let package = "http://schemas.openxmlformats.org/package/2006";
    let mut all: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".into(),
            format!(r#"<Types xmlns="{package}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="{MAIN}.document.main+xml"/>{types}</Types>"#).into(),
        ),
        (
            "_rels/.rels".into(),
            format!(r#"<Relationships xmlns="{package}/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#).into(),
        ),
        (
            "word/document.xml".into(),
            format!("<w:document {ROOT}><w:body>{body}</w:body></w:document>").into(),
        ),
        (
            "word/_rels/document.xml.rels".into(),
            format!(r#"<Relationships xmlns="{package}/relationships">{rels}</Relationships>"#)
                .into(),
        ),
        ("word/media/image1.png".into(), PNG.to_vec()),
    ];
    all.append(&mut files);
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in &all {
        zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A report with a header, fields, both kinds of notes, a comment, tracked
/// changes, a floating picture, a shape and an equation.
pub fn report() -> Vec<u8> {
    let body = [
        PLAIN, CONTENTS, PAGE, REFERENCE, FOOTNOTE, ENDNOTE, COMMENT, CHANGES, FLOATING, SHAPE,
        EQUATION, HEADED,
    ];
    docx(
        &body.concat(),
        &[HEADER_PART, FOOTNOTES_PART, ENDNOTES_PART, COMMENTS_PART],
    )
}

/// The same file with a macro project in it, which only a .docm keeps.
pub fn with_macros(docx: Vec<u8>) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new_append(Cursor::new(docx)).unwrap();
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("word/vbaProject.bin", stored).unwrap();
    zip.write_all(b"opaque project").unwrap();
    zip.finish().unwrap().into_inner()
}

/// An RTF file as another program writes it, with this among its text.
pub fn rtf(body: &str) -> String {
    format!(r"{{\rtf1\ansi\deff0{{\fonttbl{{\f0 Arial;}}}}\pard letter\par {body}\pard end\par}}")
}

/// What Word puts into every RTF file it writes, though the document has
/// nothing but text: tables of its own, an empty header, its own bookmark, and
/// a picture written twice, the second time for old programs.
pub const WORD_RTF: &str = r"{\stylesheet{\s0 Normal;}{\s1\outlinelevel0 heading 1;}{\*\cs10 Default Paragraph Font;}}{\info{\title canary title}{\*\company canary}}{\*\generator Microsoft Word 15;}{\*\themedata 504b}{\*\colorschememapping 3c3f}{\*\latentstyles\lsdstimax376}{\*\datastore 0105}{\*\xmlnstbl{\xmlns1 http://example.org}}{\*\rsidtbl\rsid1}{\*\defchp\fs22}{\*\defpap\ql}{\*\filetbl}{\*\mmathPr\mmathFont34}{\mmathPr\mmathFont34}{\*\revtbl{Unknown;}}{\*\pnseclvl1\pndec}{\header\pard\plain\par}{\footer\pard \par}{\*\bkmkstart _GoBack}{\*\bkmkend _GoBack}{\*\shppict{\pict{\*\picprop{\sp{\sn wzName}{\sv canary}}}\pngblip\picwgoal720\pichgoal360 89504e470d0a1a0a}}{\nonshppict{\pict\wmetafile8 0100}}";

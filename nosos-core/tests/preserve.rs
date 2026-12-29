// SPDX-License-Identifier: MPL-2.0
//! Saving a Word file changes what was edited and nothing else.
//!
//! The files are built here, in the style of what Word and other programs
//! write: letters, reports, reviewed drafts, forms, in English and Arabic.
use nosos_core::{
    edit::{DocPos, DocRange, EditSession, ParaFormatPatch, ParagraphAt, RunFormatPatch},
    parse,
    write::write_docx,
    Block, Document,
};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
};

const ROOT: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math" xmlns:v="urn:schemas-microsoft-com:vml" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" mc:Ignorable="w14""#;
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAIN: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

/// A one-pixel picture.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54,
    0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0, 0,
    0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

fn zip(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn unzip(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut file = zip.by_index(i).unwrap();
            let mut data = vec![];
            file.read_to_end(&mut data).unwrap();
            (file.name().unwrap().into_owned(), data)
        })
        .collect()
}
fn part(bytes: &[u8], name: &str) -> String {
    let (_, data) = unzip(bytes)
        .into_iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no {name}"));
    String::from_utf8(data).unwrap()
}
fn main_xml(bytes: &[u8]) -> String {
    part(bytes, "word/document.xml")
}

/// A package with styles, theme, settings, fonts and properties, as Word
/// writes it, and the parts the caller adds: name, relationship type, content
/// type and data. The added ones are related as rId10 and on.
fn package(body: &str, extra: &[(&str, &str, &str, &str)]) -> Vec<u8> {
    let mut rels = String::new();
    let mut types = String::new();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    let own = [
        ("styles", STYLES),
        ("settings", r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:zoom w:percent="100"/><w:rsids><w:rsidRoot w:val="00A1"/></w:rsids></w:settings>"#),
        ("numbering", NUMBERING),
        ("theme", "<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Office\"/>"),
    ];
    for (i, (name, data)) in own.iter().enumerate() {
        let path = if *name == "theme" {
            "theme/theme1.xml".to_owned()
        } else {
            format!("{name}.xml")
        };
        rels += &format!(
            r#"<Relationship Id="rId{}" Type="{REL}/{name}" Target="{path}"/>"#,
            i + 1
        );
        types += &format!(r#"<Override PartName="/word/{path}" ContentType="{MAIN}.{name}+xml"/>"#);
        parts.push((format!("word/{path}"), data.as_bytes().to_vec()));
    }
    for (i, (name, rel, kind, data)) in extra.iter().enumerate() {
        rels += &format!(
            r#"<Relationship Id="rId{}" Type="{REL}/{rel}" Target="{name}"/>"#,
            i + 10
        );
        types += &format!(r#"<Override PartName="/word/{name}" ContentType="{MAIN}.{kind}+xml"/>"#);
        parts.push((format!("word/{name}"), data.as_bytes().to_vec()));
    }
    rels += &format!(
        r#"<Relationship Id="rId5" Type="{REL}/image" Target="media/image1.png"/><Relationship Id="rId6" Type="{REL}/hyperlink" Target="https://example.org/?a=1&amp;b=2" TargetMode="External"/>"#
    );
    parts.push(("word/media/image1.png".into(), PNG.to_vec()));
    let mut all: Vec<(String, Vec<u8>)> = vec![
        ("[Content_Types].xml".into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="{MAIN}.document.main+xml"/>{types}</Types>"#).into()),
        ("_rels/.rels".into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>"#).into()),
        ("word/document.xml".into(), format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<w:document {ROOT}><w:body>{body}</w:body></w:document>").into()),
        ("word/_rels/document.xml.rels".into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#).into()),
        ("docProps/core.xml".into(), b"<coreProperties/>".to_vec()),
        ("customXml/item1.xml".into(), b"<client xmlns=\"urn:example\"><name>A &amp; B</name></client>".to_vec()),
    ];
    all.append(&mut parts);
    zip(&all)
}

const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:asciiTheme="minorHAnsi" w:hAnsiTheme="minorHAnsi" w:cstheme="minorBidi"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:rPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Titre1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr><w:rPr><w:b/><w:color w:val="2E74B5"/><w:sz w:val="32"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:pPr><w:ind w:left="720"/></w:pPr><w:rPr><w:i/><w:color w:val="404040"/></w:rPr></w:style><w:style w:type="character" w:styleId="Strong"><w:name w:val="Strong"/><w:rPr><w:b/><w:bCs/></w:rPr></w:style></w:styles>"#;
const NUMBERING: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:abstractNum w:abstractNumId="4"><w:multiLevelType w:val="multilevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1)"/><w:lvlJc w:val="left"/></w:lvl><w:lvl w:ilvl="1"><w:start w:val="1"/><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%2)"/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum><w:num w:numId="7"><w:abstractNumId w:val="4"/></w:num><w:numIdMacAtCleanup w:val="4"/></w:numbering>"#;

fn inline_picture() -> &'static str {
    r#"<w:r><w:rPr><w:noProof/></w:rPr><w:drawing><wp:inline distT="0" distB="0"><wp:extent cx="952500" cy="952500"/><wp:docPr id="1" name="Logo" descr="The logo"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="rId5"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
}
fn floating_picture() -> &'static str {
    r#"<w:r><w:drawing><wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="2" behindDoc="0" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="column"><wp:posOffset>914400</wp:posOffset></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:extent cx="914400" cy="914400"/><wp:wrapNone/><wp:docPr id="2" name="Stamp"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="rId5"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:anchor></w:drawing></w:r>"#
}
fn chart() -> &'static str {
    r#"<w:r><w:drawing><wp:inline><wp:extent cx="5486400" cy="3200400"/><wp:docPr id="3" name="Chart 1"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId10"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#
}

/// The files, by what they are like.
fn corpus() -> Vec<(&'static str, Vec<u8>)> {
    let w = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let section = r#"<w:sectPr w:rsidR="00B200C2"><w:headerReference w:type="default" r:id="rId10"/><w:footerReference w:type="default" r:id="rId11"/><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/><w:cols w:space="708"/><w:docGrid w:linePitch="360"/></w:sectPr>"#;
    let header = format!(r#"<w:hdr {w}><w:p><w:r><w:t>Company header</w:t></w:r></w:p></w:hdr>"#);
    let footer = format!(
        r#"<w:ftr {w}><w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:ftr>"#
    );
    let notes = format!(
        r#"<w:footnotes {w}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> The note.</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    );
    let comments = format!(
        r#"<w:comments {w}><w:comment w:id="0" w:author="Reviewer" w:date="2026-01-01T00:00:00Z" w:initials="R"><w:p><w:r><w:t>Please check.</w:t></w:r></w:p></w:comment></w:comments>"#
    );
    let mut out = vec![];
    out.push(("english letter", package(
        r#"<w:p w:rsidR="00A1" w:rsidRDefault="00A1" w14:paraId="1A2B3C4D" w14:textId="77777777"><w:pPr><w:pStyle w:val="Titre1"/><w:pBdr><w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr><w:spacing w:before="240" w:beforeAutospacing="0" w:after="120"/><w:rPr><w:lang w:val="en-GB"/></w:rPr></w:pPr><w:proofErr w:type="spellStart"/><w:r w:rsidRPr="00C3"><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/><w:spacing w:val="20"/><w:lang w:val="en-GB"/></w:rPr><w:t>Dear colleague</w:t></w:r><w:proofErr w:type="spellEnd"/></w:p><w:p><w:pPr><w:jc w:val="both"/></w:pPr><w:r><w:t xml:space="preserve">Thank you for </w:t></w:r><w:r><w:rPr><w:rStyle w:val="Strong"/><w:kern w:val="28"/></w:rPr><w:t>your letter</w:t></w:r><w:r><w:t xml:space="preserve"> of last week &amp; the </w:t></w:r><w:hyperlink r:id="rId6" w:history="1" w:tooltip="Open"><w:r><w:rPr><w:u w:val="dotted"/></w:rPr><w:t>attached page</w:t></w:r></w:hyperlink><w:r><w:t>.</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Quote"/></w:pPr><w:r><w:t>A quotation with a</w:t></w:r><w:r><w:tab/><w:t>tab</w:t><w:br/><w:t>and a new line</w:t></w:r></w:p><w:p/><w:sectPr><w:pgSz w:w="12240" w:h="15840"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="720" w:footer="720" w:gutter="0"/></w:sectPr>"#,
        &[])));
    out.push(("arabic letter", package(
        r#"<w:p><w:pPr><w:bidi/><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:rFonts w:hint="cs"/><w:b/><w:bCs/><w:sz w:val="36"/><w:szCs w:val="36"/><w:rtl/></w:rPr><w:t>بسم الله الرحمن الرحيم</w:t></w:r></w:p><w:p><w:pPr><w:bidi/><w:spacing w:line="360" w:lineRule="auto"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Amiri" w:hAnsi="Amiri" w:cs="Amiri"/><w:rtl/><w:lang w:bidi="ar-SA"/></w:rPr><w:t xml:space="preserve">السادة الكرام، نرفق لكم العقد رقم </w:t></w:r><w:r><w:t>2026/14</w:t></w:r><w:r><w:rPr><w:rtl/></w:rPr><w:t xml:space="preserve"> للمراجعة.</w:t></w:r></w:p><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="7"/></w:numPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>البند الأول</w:t></w:r></w:p><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="7"/></w:numPr><w:bidi/></w:pPr><w:r><w:rPr><w:rtl/></w:rPr><w:t>البند الثاني</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/><w:bidi/><w:rtlGutter/></w:sectPr>"#,
        &[])));
    let report = format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Titre1"/></w:pPr><w:bookmarkStart w:id="0" w:name="_Toc1"/><w:r><w:t>Results</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p><w:p><w:r><w:t>Sales rose</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r><w:r><w:t xml:space="preserve"> in spring, see </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> REF _Toc1 \h </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Results</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t>.</w:t></w:r></w:p><w:p><w:pPr>{section}</w:pPr><w:r><w:t>End of part one</w:t></w:r></w:p><w:p>{}<w:r><w:t xml:space="preserve"> beside the logo </w:t></w:r>{}<w:r><w:t>and the stamp</w:t></w:r></w:p>{section}"#,
        inline_picture(),
        floating_picture()
    );
    out.push((
        "report with header, footer, note and pictures",
        package(
            &report,
            &[
                ("header1.xml", "header", "header", &header),
                ("footer1.xml", "footer", "footer", &footer),
                ("footnotes.xml", "footnotes", "footnotes", &notes),
            ],
        ),
    ));
    out.push(("reviewed draft", package(
        r#"<w:p><w:r><w:t xml:space="preserve">The price is </w:t></w:r><w:del w:id="5" w:author="Reviewer" w:date="2026-01-01T00:00:00Z"><w:r><w:rPr><w:b/></w:rPr><w:delText>ten</w:delText></w:r></w:del><w:ins w:id="6" w:author="Reviewer" w:date="2026-01-01T00:00:00Z"><w:r><w:rPr><w:b/></w:rPr><w:t>twelve</w:t></w:r></w:ins><w:r><w:t xml:space="preserve"> pounds for </w:t></w:r><w:commentRangeStart w:id="0"/><w:r><w:t>each box</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:rPr><w:rStyle w:val="Strong"/></w:rPr><w:commentReference w:id="0"/></w:r><w:r><w:t>.</w:t></w:r></w:p><w:p><w:pPr><w:rPr><w:ins w:id="7" w:author="Reviewer"/></w:rPr><w:pPrChange w:id="8" w:author="Reviewer"><w:pPr><w:jc w:val="center"/></w:pPr></w:pPrChange></w:pPr><w:r><w:rPr><w:i/><w:rPrChange w:id="9" w:author="Reviewer"><w:rPr/></w:rPrChange></w:rPr><w:t>A changed paragraph.</w:t></w:r></w:p><w:moveFromRangeStart w:id="11" w:name="move1"/><w:p><w:moveFrom w:id="10" w:author="Reviewer"><w:r><w:t>Moved text.</w:t></w:r></w:moveFrom></w:p><w:moveFromRangeEnd w:id="11"/><w:p><w:r><w:t>The end.</w:t></w:r></w:p>"#,
        &[("comments.xml", "comments", "comments", &comments)])));
    let objects = format!(
        r#"<w:p><w:r><w:t>Before the chart</w:t></w:r></w:p><w:p>{}</w:p><w:p><w:r><w:t xml:space="preserve">A shape </w:t></w:r><w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor simplePos="0"><wp:extent cx="914400" cy="914400"/><wp:docPr id="9" name="Box"/><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><wps:wsp><wps:bodyPr/></wps:wsp></a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice><mc:Fallback><w:pict><v:rect style="width:72pt"/></w:pict></mc:Fallback></mc:AlternateContent></w:r><w:r><w:t>in the text</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">The area is </w:t></w:r><m:oMath><m:r><m:t>a</m:t></m:r><m:sSup><m:e><m:r><m:t>r</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup></m:oMath><w:r><w:t xml:space="preserve"> in all.</w:t></w:r></w:p><w:p><w:r><w:t>A dash</w:t><w:noBreakHyphen/><w:t>here</w:t><w:softHyphen/><w:t>and</w:t><w:sym w:font="Wingdings" w:char="F0FC"/><w:t>done</w:t></w:r></w:p>"#,
        chart()
    );
    out.push(("charts, shapes and equations", package(&objects, &[(
        "charts/chart1.xml", "chart", "chart",
        r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"/>"#,
    )])));
    out.push(("form with content controls and a table of contents", package(
        r#"<w:sdt><w:sdtPr><w:docPartObj><w:docPartGallery w:val="Table of Contents"/></w:docPartObj></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Contents</w:t></w:r></w:p><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \o "1-3" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:hyperlink w:anchor="_Toc1"><w:r><w:t>Name</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>1</w:t></w:r></w:hyperlink></w:p><w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:sdtContent></w:sdt><w:p><w:r><w:t xml:space="preserve">Name: </w:t></w:r><w:sdt><w:sdtPr><w:alias w:val="Name"/><w:dataBinding w:xpath="/client/name" w:storeItemID="{1}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>A and B</w:t></w:r></w:sdtContent></w:sdt><w:r><w:t xml:space="preserve"> Ltd</w:t></w:r></w:p><w:customXml w:uri="urn:example" w:element="clause"><w:p><w:smartTag w:uri="urn:x" w:element="place"><w:r><w:t>London</w:t></w:r></w:smartTag><w:r><w:t xml:space="preserve"> office</w:t></w:r></w:p></w:customXml><w:p><w:r><w:t>Printed on </w:t></w:r><w:fldSimple w:instr=" DATE "><w:r><w:t>1 May</w:t></w:r></w:fldSimple></w:p>"#,
        &[])));
    out.push(("tables", package(
        r#"<w:p><w:r><w:t>Above</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="5000" w:type="pct"/><w:tblLook w:val="04A0"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr w:rsidR="00A1"><w:trPr><w:tblHeader/></w:trPr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:shd w:val="clear" w:color="auto" w:fill="DDEEFF"/></w:tcPr><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/><w:smallCaps/></w:rPr><w:t>Item</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:vAlign w:val="center"/></w:tcPr><w:p><w:r><w:t>Price</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>Paper</w:t></w:r></w:p><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="500"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>Inner</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/></w:tc><w:tc><w:p><w:r><w:t>12</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>Below</w:t></w:r></w:p><w:p><w:r><w:t>Last on the page</w:t></w:r><w:r><w:br w:type="page"/></w:r></w:p><w:p><w:r><w:t>Next page</w:t></w:r></w:p>"#,
        &[])));
    // Another program's names for the same things, and the strict format.
    let other = package("<w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>Written elsewhere</w:t></w:r></w:p><w:p><w:r><w:t>Second</w:t></w:r></w:p>", &[]);
    let rename = |bytes: &[u8], change: &dyn Fn(String) -> String| {
        let mut parts = unzip(bytes);
        for (name, data) in &mut parts {
            if name == "word/document.xml" {
                *data = change(String::from_utf8(data.clone()).unwrap()).into_bytes()
            }
        }
        zip(&parts)
    };
    out.push((
        "another prefix",
        rename(&other, &|s| {
            s.replace("<w:", "<ns0:")
                .replace("</w:", "</ns0:")
                .replace("xmlns:w=", "xmlns:ns0=")
                .replace(" w:", " ns0:")
        }),
    ));
    out.push((
        "strict format",
        rename(&other, &|s| {
            s.replace(
                "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
                "http://purl.oclc.org/ooxml/wordprocessingml/main",
            )
            .replace(
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
                "http://purl.oclc.org/ooxml/officeDocument/relationships",
            )
        }),
    ));
    out
}

/// The body's elements, as they are written.
fn body(xml: &str) -> Vec<String> {
    let tree = roxmltree::Document::parse(xml).unwrap();
    let body = tree
        .root_element()
        .children()
        .find(|n| n.tag_name().name() == "body")
        .unwrap();
    body.children()
        .filter(|n| n.is_element())
        .map(|n| xml[n.range()].to_owned())
        .collect()
}
/// Everything in a piece of XML that is not text or a run: the elements with
/// their attributes, in order.
fn skeleton(xml: &str) -> Vec<String> {
    let tree = roxmltree::Document::parse(xml).unwrap();
    let mut out = vec![];
    for n in tree.descendants().filter(|n| n.is_element()) {
        let name = n.tag_name().name();
        if matches!(name, "r" | "rPr" | "t" | "delText") {
            continue;
        }
        if n.ancestors().any(|a| a.tag_name().name() == "rPr") {
            continue;
        }
        let mut line = name.to_owned();
        for a in n.attributes() {
            line += &format!(" {}={}", a.name(), a.value())
        }
        out.push(line)
    }
    out
}
fn text(doc: &Document) -> Vec<String> {
    doc.blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => p.runs.iter().map(|r| r.text.as_str()).collect(),
            Block::Table(rows) => rows
                .iter()
                .flatten()
                .flat_map(|c| &c.paragraphs)
                .flat_map(|p| &p.runs)
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>()
                .join("|"),
            Block::Break => "<page>".into(),
        })
        .collect()
}
/// The document's XML keeps the order the format asks for, its fields and
/// bookmarks are whole, and every cell ends with a paragraph.
fn check_schema(what: &str, xml: &str) {
    const PPR: &str = " pStyle keepNext keepLines pageBreakBefore framePr widowControl numPr suppressLineNumbers pBdr shd tabs suppressAutoHyphens kinsoku wordWrap overflowPunct topLinePunct autoSpaceDE autoSpaceDN bidi adjustRightInd snapToGrid spacing ind contextualSpacing mirrorIndents suppressOverlap jc textDirection textAlignment textboxTightWrap outlineLvl divId cnfStyle rPr sectPr pPrChange ";
    const RPR: &str = " ins del moveFrom moveTo rStyle rFonts b bCs i iCs caps smallCaps strike dstrike outline shadow emboss imprint noProof snapToGrid vanish webHidden color spacing w kern position sz szCs highlight u effect bdr shd fitText vertAlign rtl cs em lang eastAsianLayout specVanish oMath rPrChange ";
    let tree = roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("{what}: {e}"));
    let mut depth = 0i32;
    let mut marks: BTreeMap<(String, String), i32> = BTreeMap::new();
    for n in tree.descendants().filter(|n| n.is_element()) {
        let name = n.tag_name().name();
        let attribute = |key: &str| {
            n.attributes()
                .find(|a| a.name() == key)
                .map_or("", |a| a.value())
        };
        match name {
            "pPr" | "rPr" => {
                let order = if name == "pPr" { PPR } else { RPR };
                let mut last = 0;
                for c in n.children().filter(|c| c.is_element()) {
                    let tag = c.tag_name().name();
                    let at = order
                        .find(&format!(" {tag} "))
                        .unwrap_or_else(|| panic!("{what}: {tag} in {name}"));
                    assert!(at >= last, "{what}: {tag} is out of order in {name}");
                    assert!(at == 0 || at != last, "{what}: {tag} twice in {name}");
                    last = at
                }
                assert!(
                    n.prev_sibling_element().is_none()
                        || n.parent().unwrap().tag_name().name() == "pPr",
                    "{what}: {name} is not first"
                );
            }
            "fldChar" => {
                match attribute("fldCharType") {
                    "begin" => depth += 1,
                    "end" => depth -= 1,
                    _ => (),
                }
                assert!(depth >= 0, "{what}: a field ends before it starts")
            }
            "bookmarkStart" | "commentRangeStart" | "bookmarkEnd" | "commentRangeEnd" => {
                let (kind, step) = match name.strip_suffix("Start") {
                    Some(kind) => (kind, 1),
                    None => (name.strip_suffix("End").unwrap(), -1),
                };
                *marks
                    .entry((kind.to_owned(), attribute("id").to_owned()))
                    .or_default() += step
            }
            "tc" => assert_eq!(
                n.last_element_child().map(|c| c.tag_name().name()),
                Some("p"),
                "{what}: a cell without a paragraph at its end"
            ),
            "r" => assert!(
                n.ancestors().skip(1).all(|a| a.tag_name().name() != "r"
                    || a.descendants()
                        .any(|d| d.tag_name().name() == "txbxContent")),
                "{what}: a run in a run"
            ),
            _ => (),
        }
    }
    assert_eq!(depth, 0, "{what}: a field without its end");
    for (mark, count) in marks {
        assert_eq!(count, 0, "{what}: {mark:?} has lost its other half")
    }
    let mut ids: Vec<_> = tree
        .descendants()
        .filter_map(|n| n.attributes().find(|a| a.name() == "paraId"))
        .map(|a| a.value())
        .collect();
    let all = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(all, ids.len(), "{what}: a paragraph's identifier twice");
}
/// Every part but the main one is the same, in the same order.
fn check_parts(what: &str, before: &[u8], after: &[u8]) {
    let (before, after) = (unzip(before), unzip(after));
    let names = |p: &[(String, Vec<u8>)]| p.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&before), names(&after), "{what}");
    for ((name, a), (_, b)) in before.iter().zip(&after) {
        if name != "word/document.xml" {
            assert!(a == b, "{what}: {name} changed")
        }
    }
}

fn open(bytes: &[u8]) -> EditSession {
    let session = EditSession::open(bytes).unwrap();
    session.ensure_editable().unwrap();
    session
}
/// Where typing in the middle of a paragraph's text goes.
fn middle(text: &str) -> usize {
    let at = text.chars().count() / 2;
    text.char_indices().nth(at).map_or(text.len(), |(i, _)| i)
}
fn find(session: &EditSession, text: &str) -> DocPos {
    (0..session.block_count())
        .find_map(|b| {
            let at = session.paragraph_text(b)?.find(text)?;
            Some(DocPos::new(b, at))
        })
        .unwrap_or_else(|| panic!("no {text:?}"))
}
fn select(session: &EditSession, text: &str) -> DocRange {
    let from = find(session, text);
    DocRange::new(from, DocPos::new(from.block, from.offset + text.len()))
}
fn file(name: &str) -> Vec<u8> {
    corpus().into_iter().find(|(n, _)| *n == name).unwrap().1
}

#[test]
fn a_file_saved_without_a_change_is_the_same_file() {
    for (name, bytes) in corpus() {
        let session = open(&bytes);
        assert!(write_docx(session.document()).unwrap() == bytes, "{name}");
    }
}

#[test]
fn inline_and_display_math_keep_their_source_after_typing() {
    let math = r#"<m:oMath><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:oMath>"#;
    let bytes = package(&format!("<w:p><w:r><w:t>abc</w:t></w:r>{math}</w:p><w:p><m:oMathPara>{math}</m:oMathPara></w:p>"), &[]);
    let mut edit = open(&bytes);
    assert_eq!(edit.paragraph_text(0).unwrap(), "abc\u{fffc}");
    let pages = nosos_core::layout(edit.document()).unwrap();
    let line = &pages[0].lines[0].line;
    let before = line.carets.iter().find(|c| c.byte == 3).unwrap();
    assert_eq!(line.visual_step(*before, true).unwrap().byte, 6);
    edit.delete_range(DocRange::new(DocPos::new(0, 3), DocPos::new(0, 6)))
        .unwrap();
    assert_eq!(edit.paragraph_text(0).unwrap(), "abc");
    assert!(edit.undo());
    assert_eq!(edit.paragraph_text(0).unwrap(), "abc\u{fffc}");
    assert!(nosos_core::write::write_odt(edit.document()).is_err());
    assert_eq!(
        pages[0]
            .items
            .iter()
            .filter(|i| matches!(i, nosos_core::Item::Line(..)))
            .count(),
        2
    );
    edit.insert_text(DocPos::new(0, 1), "Z", None, false)
        .unwrap();
    assert_eq!(
        main_xml(&write_docx(edit.document()).unwrap())
            .matches(math)
            .count(),
        2
    );
}

#[test]
fn typing_in_one_paragraph_changes_that_paragraph_only() {
    let mut edited = 0;
    for (name, bytes) in corpus() {
        let before = body(&main_xml(&bytes));
        let count = open(&bytes).block_count();
        for block in 0..count {
            let mut session = open(&bytes);
            let Some(old) = session.paragraph_text(block).filter(|t| !t.is_empty()) else {
                continue;
            };
            let what = format!("{name}, block {block} {old:?}");
            session
                .insert_text(DocPos::new(block, middle(&old)), "Zث", None, false)
                .unwrap();
            let saved = write_docx(session.document()).unwrap_or_else(|e| panic!("{what}: {e}"));
            check_parts(&what, &bytes, &saved);
            let xml = main_xml(&saved);
            check_schema(&what, &xml);
            let after = body(&xml);
            assert_eq!(before.len(), after.len(), "{what}");
            let changed: Vec<_> = (0..before.len())
                .filter(|i| before[*i] != after[*i])
                .collect();
            assert_eq!(changed.len(), 1, "{what}");
            let root = |part: &str| {
                let xml = main_xml(&bytes);
                let start = xml.find("document ").unwrap() + 9;
                let end = start + xml[start..].find('>').unwrap();
                // The main prefix is declared when the file had none.
                let own = if xml[start..end].contains("xmlns:w=") {
                    ""
                } else {
                    r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#
                };
                format!("<x {own} {}>{part}</x>", &xml[start..end])
            };
            let i = changed[0];
            let kept = |xml: &str| {
                let mut s = skeleton(&root(xml));
                // A spelling mark or a tab beside the text may go or move.
                s.retain(|l| !l.starts_with("proofErr"));
                // Text typed into deleted text is not deleted, so it stands
                // between two halves of the mark. Each half is a change with
                // a number of its own.
                let unnumbered = |l: &str| {
                    l.split(' ')
                        .filter(|w| !w.starts_with("id="))
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                s.dedup_by(|a, b| a.starts_with("moveFrom ") && unnumbered(a) == unnumbered(b));
                s
            };
            assert_eq!(kept(&before[i]), kept(&after[i]), "{what}");
            assert_eq!(
                text(&parse(&saved).unwrap()),
                text(session.document()),
                "{what}"
            );
            edited += 1
        }
    }
    assert!(edited > 30, "only {edited} paragraphs were edited");
}

#[test]
fn bookmark_only_changes_and_range_edits_preserve_imported_ids() {
    let start = r#"<w:bookmarkStart w:id="41" w:name="Place" w:colFirst="0" w:colLast="1"/>"#;
    let end = r#"<w:bookmarkEnd w:id="41"/>"#;
    let second = r#"<w:p><w:bookmarkStart w:id="91" w:name="_GoBack"/><w:bookmarkEnd w:id="91"/><w:r><w:t>Other</w:t></w:r></w:p>"#;
    let bytes = package(
        &format!("<w:p>{start}<w:r><w:t>Text</w:t></w:r>{end}</w:p>{second}"),
        &[],
    );
    let mut session = open(&bytes);
    session
        .set_bookmark("NewMark", Some(((0, None), 2)))
        .unwrap();
    let added = write_docx(session.document()).unwrap();
    let xml = main_xml(&added);
    assert!(xml.contains(r#"<w:bookmarkStart w:id="92" w:name="NewMark"/>"#));
    assert!(xml.contains(second));
    let mut reopened = open(&added);
    assert_eq!(reopened.link_position("NewMark"), Some(((0, None), 2)));
    reopened.set_bookmark("NewMark", None).unwrap();
    let deleted = write_docx(reopened.document()).unwrap();
    assert!(!main_xml(&deleted).contains("NewMark"));
    assert!(open(&deleted).link_position("NewMark").is_none());

    let mut edited = open(&bytes);
    edited
        .insert_text(DocPos::new(0, 2), "X", None, false)
        .unwrap();
    let xml = main_xml(&write_docx(edited.document()).unwrap());
    for tag in [start, end, second] {
        assert!(xml.contains(tag), "{xml}");
    }
}

#[test]
fn typed_text_keeps_the_properties_the_editor_does_not_know() {
    let bytes = file("english letter");
    let mut session = open(&bytes);
    let at = find(&session, "colleague");
    session.insert_text(at, "kind ", None, false).unwrap();
    let xml = main_xml(&write_docx(session.document()).unwrap());
    assert!(xml.contains(r#"<w:r w:rsidRPr="00C3"><w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/><w:spacing w:val="20"/><w:lang w:val="en-GB"/></w:rPr><w:t xml:space="preserve">Dear kind colleague</w:t></w:r>"#), "{xml}");
}

#[test]
fn bold_is_added_to_the_run_and_nothing_else_is_touched() {
    let bytes = file("english letter");
    let mut session = open(&bytes);
    let range = select(&session, "colleague");
    session
        .apply_run_format(
            range,
            &RunFormatPatch {
                italic: Some(true),
                size: Some(20.),
                ..Default::default()
            },
        )
        .unwrap();
    let xml = main_xml(&write_docx(session.document()).unwrap());
    check_schema("bold", &xml);
    assert!(
        xml.contains(r#"<w:rPr><w:rFonts w:ascii="Georgia" w:hAnsi="Georgia"/><w:i/>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<w:spacing w:val="20"/><w:sz w:val="40"/>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<w:t xml:space="preserve">Dear </w:t>"#),
        "{xml}"
    );
    let again = parse(&write_docx(session.document()).unwrap()).unwrap();
    let Block::Paragraph(p) = &again.blocks[0] else {
        panic!()
    };
    let run = p.runs.iter().find(|r| r.text == "colleague").unwrap();
    assert!(run.format.italic && run.format.bold && run.format.size == Some(20.));
}

#[test]
fn paragraph_formatting_keeps_borders_and_styles() {
    let bytes = file("english letter");
    let mut session = open(&bytes);
    session
        .apply_paragraph_format(
            0,
            0,
            &ParaFormatPatch {
                align: Some("center".into()),
                spacing: Some([Some(6.), Some(6.), None]),
                ..Default::default()
            },
        )
        .unwrap();
    let saved = write_docx(session.document()).unwrap();
    let xml = main_xml(&saved);
    check_schema("paragraph", &xml);
    assert!(
        xml.contains(r#"<w:pStyle w:val="Titre1"/><w:pBdr>"#),
        "{xml}"
    );
    assert!(xml.contains(r#"<w:jc w:val="center"/><w:rPr>"#), "{xml}");
    assert!(
        xml.contains(r#"w:before="120""#) && !xml.contains(r#"beforeAutospacing="1""#),
        "{xml}"
    );
    // The heading level of another paragraph uses the file's own style.
    let at = find(&session, "quotation").block;
    session
        .apply_paragraph_format(
            at,
            at,
            &ParaFormatPatch {
                heading: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
    session
        .apply_paragraph_format(
            1,
            1,
            &ParaFormatPatch {
                heading: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
    let saved = write_docx(session.document()).unwrap();
    assert_eq!(
        main_xml(&saved)
            .matches(r#"<w:pStyle w:val="Titre1"/>"#)
            .count(),
        2
    );
    let styles = part(&saved, "word/styles.xml");
    assert!(styles.contains(r#"w:styleId="Heading2""#));
    assert_eq!(
        styles.replace(
            &styles[styles
                .find("<w:style w:type=\"paragraph\" w:styleId=\"Heading2\"")
                .unwrap()..styles.len() - "</w:styles>".len()],
            ""
        ),
        STYLES,
    );
}

#[test]
fn enter_and_backspace_keep_identifiers_sections_and_pictures() {
    let bytes = file("report with header, footer, note and pictures");
    let mut session = open(&bytes);
    let at = find(&session, "of part one");
    session.split_paragraph(at).unwrap();
    let saved = write_docx(session.document()).unwrap();
    check_parts("split", &bytes, &saved);
    let xml = main_xml(&saved);
    check_schema("split", &xml);
    assert_eq!(xml.matches("<w:sectPr").count(), 2);
    let tree = body(&xml);
    assert!(
        tree.iter().position(|p| p.contains("End "))
            < tree.iter().position(|p| p.contains("of part one"))
    );
    assert!(
        tree.iter()
            .any(|p| p.contains("of part one") && p.contains("<w:sectPr")),
        "the section ends after the new paragraph"
    );
    // And joined again, the text is where it was.
    session.merge_with_previous(at.block + 1).unwrap();
    let xml = main_xml(&write_docx(session.document()).unwrap());
    check_schema("joined", &xml);
    assert_eq!(xml.matches("<w:sectPr").count(), 2);
    assert_eq!(text(&parse(&bytes).unwrap()), text(session.document()));
}

#[test]
fn deleting_text_keeps_the_marks_around_it() {
    // The heading keeps its bookmark when its text is replaced.
    let bytes = file("report with header, footer, note and pictures");
    let mut session = open(&bytes);
    let range = select(&session, "Results");
    session.replace_selection(range, "Findings", None).unwrap();
    let xml = main_xml(&write_docx(session.document()).unwrap());
    check_schema("replaced", &xml);
    assert!(xml.contains("Findings"), "{xml}");
    // A deleted note mark takes nothing else.
    let mut session = open(&bytes);
    let from = find(&session, "Sales rose");
    let text_now = session.paragraph_text(from.block).unwrap();
    let to = text_now.find(" in spring").unwrap();
    session
        .delete_range(DocRange::new(
            DocPos::new(from.block, "Sales rose".len()),
            DocPos::new(from.block, to),
        ))
        .unwrap();
    let saved = write_docx(session.document()).unwrap();
    let xml = main_xml(&saved);
    check_parts("note", &bytes, &saved);
    check_schema("note", &xml);
    assert!(
        !xml.contains("footnoteReference") && xml.contains("REF _Toc1"),
        "{xml}"
    );
}

#[test]
fn review_marks_survive_an_edit_beside_them() {
    let bytes = file("reviewed draft");
    let mut session = open(&bytes);
    let at = find(&session, " pounds");
    session.insert_text(at, "!", None, false).unwrap();
    let saved = write_docx(session.document()).unwrap();
    let xml = main_xml(&saved);
    check_schema("review", &xml);
    for mark in [
        "<w:delText>ten</w:delText>",
        "<w:del w:id=\"5\"",
        "<w:ins w:id=\"6\"",
        "commentRangeStart",
        "pPrChange",
        "rPrChange",
        "moveFrom ",
    ] {
        assert_eq!(
            xml.matches(mark).count(),
            main_xml(&bytes).matches(mark).count(),
            "{mark}"
        );
    }
}

#[test]
fn typing_beside_a_field_stays_out_of_it() {
    let bytes = file("report with header, footer, note and pictures");
    let mut session = open(&bytes);
    let at = find(&session, "see Results");
    session
        .insert_text(
            DocPos::new(at.block, at.offset + "see Results".len()),
            " too",
            None,
            false,
        )
        .unwrap();
    let xml = main_xml(&write_docx(session.document()).unwrap());
    check_schema("field", &xml);
    let end = xml.rfind(r#"w:fldCharType="end""#).unwrap();
    assert!(xml.find(" too").unwrap() > end, "{xml}");
}

#[test]
fn links_and_lists_are_added_to_the_file() {
    let bytes = file("english letter");
    let mut session = open(&bytes);
    let range = select(&session, "last week");
    session
        .apply_run_format(
            range,
            &RunFormatPatch {
                link: Some(Some("https://example.com/a?b=1&c={}".into())),
                ..Default::default()
            },
        )
        .unwrap();
    let quote = find(&session, "quotation").block;
    session
        .apply_paragraph_format(
            quote,
            quote,
            &ParaFormatPatch {
                list: Some("bullet".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let saved = write_docx(session.document()).unwrap();
    let xml = main_xml(&saved);
    check_schema("links", &xml);
    assert!(xml.contains("<w:hyperlink r:id=\"rId"), "{xml}");
    assert!(
        part(&saved, "word/_rels/document.xml.rels").contains("https://example.com/a?b=1&amp;c=")
    );
    let numbering = part(&saved, "word/numbering.xml");
    assert!(
        numbering.contains(r#"<w:num w:numId="7">"#)
            && numbering.contains(r#"<w:num w:numId="8">"#),
        "{numbering}"
    );
    assert!(numbering.find("numIdMacAtCleanup").unwrap() > numbering.rfind("<w:num ").unwrap());
    let again = parse(&saved).unwrap();
    let Block::Paragraph(p) = &again.blocks[1] else {
        panic!()
    };
    assert!(p
        .runs
        .iter()
        .any(|r| r.text == "last week" && r.format.link.is_some()));
    let Block::Paragraph(p) = &again.blocks[quote] else {
        panic!()
    };
    assert!(p.runs[0].format.generated_marker);
}

#[test]
fn a_cell_edit_keeps_the_table_and_its_inner_table() {
    let bytes = file("tables");
    let mut session = open(&bytes);
    let block = (0..session.block_count())
        .find(|b| matches!(session.document().blocks[*b], Block::Table(_)))
        .unwrap();
    session.set_cell_text(block, 0, 1, "Cost").unwrap();
    let saved = write_docx(session.document()).unwrap();
    check_parts("cell", &bytes, &saved);
    let xml = main_xml(&saved);
    check_schema("cell", &xml);
    assert_eq!(
        xml.replace(
            r#"<w:t xml:space="preserve">Cost</w:t>"#,
            "<w:t>Price</w:t>"
        )
        .len(),
        main_xml(&bytes).len(),
        "{xml}"
    );
    for kept in [
        "<w:tblLook",
        "<w:smallCaps/>",
        "<w:vAlign",
        "Inner",
        "w:tblHeader",
    ] {
        assert!(xml.contains(kept), "{kept}")
    }
}

#[test]
fn an_edit_in_a_content_control_stays_in_it() {
    let bytes = file("form with content controls and a table of contents");
    let mut session = open(&bytes);
    let range = select(&session, "A and B");
    session.replace_selection(range, "C", None).unwrap();
    let xml = main_xml(&write_docx(session.document()).unwrap());
    check_schema("control", &xml);
    assert!(xml.contains("w:dataBinding"), "{xml}");
    // Cutting one in two would leave two controls for one value. Enter in
    // a field of one line does nothing, as in Word, and it still saves.
    let mut session = open(&bytes);
    let at = find(&session, "and B");
    let revision = session.revision();
    assert_eq!(session.split_paragraph(at).unwrap(), at);
    assert_eq!(session.revision(), revision);
    session.insert_text(at, "x", None, false).unwrap();
    let xml = main_xml(&write_docx(session.document()).unwrap());
    check_schema("control", &xml);
    assert_eq!(xml.matches("<w:sdt>").count(), 2, "{xml}");
}

/// A table with merged cells, and in its cells several paragraphs, a list, a
/// link, a note, a comment, a picture, tracked changes and another table.
fn full_cells() -> Vec<u8> {
    let w = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    let notes = format!(
        r#"<w:footnotes {w}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:id="1"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> The note.</w:t></w:r></w:p></w:footnote></w:footnotes>"#
    );
    let comments = format!(
        r#"<w:comments {w}><w:comment w:id="0" w:author="Reviewer" w:date="2026-01-01T00:00:00Z" w:initials="R"><w:p><w:r><w:t>Please check.</w:t></w:r></w:p></w:comment></w:comments>"#
    );
    let run = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
    let cell = |props: &str, inside: &str| {
        format!(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/>{props}</w:tcPr>{inside}</w:tc>"#)
    };
    let by = r#"w:author="Someone" w:date="2026-01-01T00:00:00Z""#;
    let rows = [
        cell(
            r#"<w:gridSpan w:val="2"/>"#,
            &format!(
                "<w:p>{}</w:p><w:p><w:pPr><w:keepNext/></w:pPr>{}</w:p>",
                run("Wide one"),
                run("Wide two")
            ),
        ) + &cell(r#"<w:vMerge w:val="restart"/>"#, &format!("<w:p>{}</w:p>", run("Tall"))),
        cell(
            "",
            &format!(
                r#"<w:p>{}<w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r>{}</w:p>"#,
                run("Noted"),
                run(" after")
            ),
        ) + &cell(
            "",
            &format!(
                r#"<w:p>{}{}{}</w:p><w:p><w:commentRangeStart w:id="0"/>{}<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p>"#,
                run("Logo "),
                inline_picture(),
                run(" here"),
                run("Commented")
            ),
        ) + &cell("<w:vMerge/>", "<w:p/>"),
        cell(
            "",
            &format!(
                r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="7"/></w:numPr></w:pPr>{}</w:p><w:p>{}<w:hyperlink r:id="rId6" w:tooltip="Open">{}</w:hyperlink>{}</w:p>"#,
                run("Listed"),
                run("see "),
                run("the page"),
                run(" now")
            ),
        ) + &cell(
            "",
            &format!(
                r#"<w:p>{}</w:p><w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="500"/></w:tblGrid><w:tr><w:tc><w:p>{}</w:p></w:tc></w:tr></w:tbl><w:p/>"#,
                run("Outer"),
                run("Inner")
            ),
        ) + &cell(
            "",
            &format!(
                r#"<w:p>{}<w:del w:id="21" {by}><w:r><w:delText xml:space="preserve">gone </w:delText></w:r></w:del><w:ins w:id="22" {by}>{}</w:ins></w:p>"#,
                run("Kept "),
                run("new")
            ),
        ),
    ]
    .map(|cells| format!("<w:tr>{cells}</w:tr>"))
    .concat();
    package(
        &format!(
            r#"<w:p>{}</w:p><w:tbl><w:tblPr><w:tblW w:w="9000" w:type="dxa"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>{rows}</w:tbl><w:p>{}</w:p>"#,
            run("Above"),
            run("Below")
        ),
        &[
            ("footnotes.xml", "footnotes", "footnotes", &notes),
            ("comments.xml", "comments", "comments", &comments),
        ],
    )
}
/// The place of the paragraph of a cell that has this text in it, and all of
/// its text.
fn in_cell(session: &EditSession, text: &str) -> (ParagraphAt, String) {
    for (b, block) in session.document().blocks.iter().enumerate() {
        let Block::Table(rows) = block else { continue };
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                for (p, para) in cell.paragraphs.iter().enumerate() {
                    let all: String = para.runs.iter().map(|r| r.text.as_str()).collect();
                    if all.contains(text) {
                        return ((b, Some((r, c, p))), all);
                    }
                }
            }
        }
    }
    panic!("no {text}")
}
/// The text of a paragraph of a cell.
fn text_at(session: &EditSession, at: ParagraphAt) -> String {
    let (block, Some((r, c, p))) = at else {
        panic!()
    };
    let Block::Table(rows) = &session.document().blocks[block] else {
        panic!()
    };
    let runs = &rows[r][c].paragraphs[p].runs;
    runs.iter().map(|r| r.text.as_str()).collect()
}
/// What a save must not take away from `full_cells`.
const IN_CELLS: [&str; 11] = [
    r#"<w:gridSpan w:val="2"/>"#,
    r#"<w:vMerge w:val="restart"/>"#,
    "<w:keepNext/>",
    r#"<w:footnoteReference w:id="1"/>"#,
    r#"<w:commentRangeStart w:id="0"/>"#,
    r#"<w:commentReference w:id="0"/>"#,
    r#"r:embed="rId5""#,
    r#"<w:numId w:val="7"/>"#,
    r#"w:tooltip="Open""#,
    "Inner",
    "gone ",
];

#[test]
fn typing_in_a_cell_keeps_everything_else_in_it() {
    let bytes = full_cells();
    for word in [
        "Wide one",
        "Wide two",
        "Tall",
        "Noted",
        " after",
        "Logo ",
        " here",
        "Commented",
        "Listed",
        "see ",
        "the page",
        " now",
        "Outer",
        "Kept ",
        "new",
    ] {
        for (from, to, value) in [
            (0, 0, "XY"),
            (1, 1, "XY"),
            (word.len(), word.len(), "XY"),
            (0, 1, "XY"),
            (1, word.len(), ""),
        ] {
            let what = format!("{word:?} {from}..{to} {value:?}");
            let mut session = open(&bytes);
            let (at, all) = in_cell(&session, word);
            let start = all.find(word).unwrap();
            let part = start + from..start + to;
            let words = session.word_count();
            let next = session
                .replace_cell_text(at, part.clone(), value, None)
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(next, part.start + value.len(), "{what}");
            let mut expected = all.clone();
            expected.replace_range(part, value);
            assert_eq!(text_at(&session, at), expected, "{what}");
            let saved = write_docx(session.document()).unwrap_or_else(|e| panic!("{what}: {e}"));
            check_parts(&what, &bytes, &saved);
            let xml = main_xml(&saved);
            check_schema(&what, &xml);
            for kept in IN_CELLS {
                assert!(xml.contains(kept), "{what}: {kept} in {xml}")
            }
            assert_eq!(open(&saved).full_text(), session.full_text(), "{what}");
            assert!(session.undo());
            assert_eq!(session.word_count(), words, "{what}");
            assert!(write_docx(session.document()).unwrap() == bytes, "{what}");
        }
    }
}

#[test]
fn formatting_in_a_cell_keeps_everything_else_in_it() {
    let bytes = full_cells();
    let run = RunFormatPatch {
        bold: Some(true),
        size: Some(15.),
        ..Default::default()
    };
    let paragraph = ParaFormatPatch {
        align: Some("center".into()),
        ..Default::default()
    };
    for word in [
        "Wide one",
        "Wide two",
        "Tall",
        "Noted",
        "Logo",
        "here",
        "Commented",
        "Listed",
        "the page",
        "Outer",
        "Kept",
        "new",
    ] {
        let mut session = open(&bytes);
        let (at, all) = in_cell(&session, word);
        let start = all.find(word).unwrap();
        // The whole paragraph once, with the objects in it, then the word.
        for part in [start..start + word.len(), 0..all.len()] {
            session.format_cell_text(at, part, &run).unwrap();
            session.format_cell_paragraph(at, &paragraph).unwrap();
            let saved = write_docx(session.document()).unwrap_or_else(|e| panic!("{word}: {e}"));
            check_parts(word, &bytes, &saved);
            let xml = main_xml(&saved);
            check_schema(word, &xml);
            for kept in IN_CELLS {
                assert!(xml.contains(kept), "{word}: {kept} in {xml}")
            }
            assert!(xml.contains(r#"<w:sz w:val="30"/>"#), "{word}: {xml}");
            let again = open(&saved);
            assert_eq!(again.full_text(), session.full_text(), "{word}");
            let (at, _) = in_cell(&again, word);
            let (block, Some((r, c, p))) = at else {
                panic!()
            };
            let Block::Table(rows) = &again.document().blocks[block] else {
                panic!()
            };
            let para = &rows[r][c].paragraphs[p];
            assert_eq!(&*para.format.align, "center", "{word}");
            let bold = para.runs.iter().filter(|r| r.format.bold);
            let bold: String = bold.map(|r| r.text.as_str()).collect();
            assert!(bold.contains(word), "{word}: {bold}");
        }
    }
}

#[test]
fn a_note_and_a_picture_of_a_cell_can_be_deleted() {
    let bytes = full_cells();
    for (before, after, gone) in [
        ("Noted", " after", "footnoteReference"),
        ("Logo ", " here", r#"r:embed="rId5""#),
    ] {
        let mut session = open(&bytes);
        let (at, all) = in_cell(&session, before);
        let part = all.find(before).unwrap() + before.len()..all.find(after).unwrap();
        session.replace_cell_text(at, part, "", None).unwrap();
        let saved = write_docx(session.document()).unwrap();
        let xml = main_xml(&saved);
        check_schema(gone, &xml);
        assert!(!xml.contains(gone), "{gone} in {xml}");
        assert_eq!(in_cell(&open(&saved), before).1, format!("{before}{after}"));
    }
    // Text deleted in review stays marked as deleted.
    let mut session = open(&bytes);
    let (at, all) = in_cell(&session, "Kept ");
    session
        .replace_cell_text(at, 0..all.len(), "", None)
        .unwrap();
    assert_eq!(text_at(&session, at), "gone ");
    let xml = main_xml(&write_docx(session.document()).unwrap());
    assert!(
        xml.contains("<w:delText") && !xml.contains("Kept "),
        "{xml}"
    );
}

#[test]
fn a_cell_refuses_what_it_cannot_hold() {
    let mut session = open(&full_cells());
    let (at, all) = in_cell(&session, "Tall");
    let revision = session.revision();
    assert!(session.replace_cell_text(at, 0..0, "a\nb", None).is_err());
    assert!(session
        .replace_cell_text(at, 0..all.len() + 1, "a", None)
        .is_err());
    assert!(session
        .replace_cell_text((at.0, Some((0, 9, 0))), 0..0, "a", None)
        .is_err());
    assert!(session
        .replace_cell_text(at, 0..0, &"a".repeat(200_000), None)
        .is_err());
    assert_eq!(session.revision(), revision);
    // The number of a list is not text.
    let (at, all) = in_cell(&session, "Listed");
    let next = session.replace_cell_text(at, 0..0, "X", None).unwrap();
    assert_eq!(next, all.find("Listed").unwrap() + 1);
}

/// New paragraphs and lists in the cells of a file, also where something else
/// is in the cell, and all of it back again.
#[test]
fn paragraphs_and_lists_in_a_cell_keep_everything_else_in_it() {
    let bytes = full_cells();
    for word in [
        "Wide one", "Wide two", "Tall", "Noted", "Logo ", "Listed", "see ", "Outer", "Inner",
        "Kept ",
    ] {
        for kind in ["split", "lines", "bullet", "decimal"] {
            let what = format!("{word:?} {kind}");
            let mut session = open(&bytes);
            let ((block, cell), all) = in_cell(&session, word);
            let (r, c, p) = cell.unwrap();
            let at = DocPos::new(p, all.find(word).unwrap() + 2);
            session
                .edit_cell(block, (r, c), |cell| match kind {
                    "split" => cell.split_paragraph(at).map(drop),
                    "lines" => cell
                        .replace_selection(DocRange::collapsed(at), "x\ny\nz", None)
                        .map(drop),
                    kind => cell.set_list(p, p, kind),
                })
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            let saved = write_docx(session.document()).unwrap_or_else(|e| panic!("{what}: {e}"));
            let xml = main_xml(&saved);
            check_schema(&what, &xml);
            for kept in IN_CELLS {
                // Another list, or two halves of the word.
                let changed = kept.contains("numId") && word == "Listed"
                    || kept == "Inner" && word == "Inner";
                assert!(changed || xml.contains(kept), "{what}: {kept} in {xml}")
            }
            assert_eq!(open(&saved).full_text(), session.full_text(), "{what}");
            assert!(session.undo());
            assert!(!session.can_undo(), "{what}: one step");
            assert!(write_docx(session.document()).unwrap() == bytes, "{what}");
        }
    }
}

/// Paragraphs of a cell become one, but not those of a table inside it.
#[test]
fn paragraphs_of_a_cell_join_unless_a_table_is_between_them() {
    let bytes = full_cells();
    for (first, joins) in [("Wide one", true), ("Outer", false), ("Inner", false)] {
        let mut session = open(&bytes);
        let (at, _) = in_cell(&session, first);
        assert_eq!(session.joins_in_cell(at), joins, "{first}");
        if !joins {
            continue;
        }
        let (block, Some((r, c, p))) = at else {
            panic!()
        };
        session
            .edit_cell(block, (r, c), |cell| cell.merge_with_previous(p + 1))
            .unwrap();
        assert_eq!(text_at(&session, at), "Wide oneWide two");
        let saved = write_docx(session.document()).unwrap();
        let xml = main_xml(&saved);
        check_schema(first, &xml);
        assert!(xml.contains(r#"<w:gridSpan w:val="2"/>"#));
        assert_eq!(open(&saved).full_text(), session.full_text());
    }
    // Two paragraphs of the inner cell can be one again.
    let mut session = open(&bytes);
    let ((block, cell), _) = in_cell(&session, "Inner");
    let (r, c, p) = cell.unwrap();
    session
        .edit_cell(block, (r, c), |cell| {
            cell.split_paragraph(DocPos::new(p, 2))
        })
        .unwrap();
    let mut again = open(&write_docx(session.document()).unwrap());
    assert!(again.joins_in_cell((block, cell)));
    again
        .edit_cell(block, (r, c), |cell| cell.merge_with_previous(p + 1))
        .unwrap();
    let xml = main_xml(&write_docx(again.document()).unwrap());
    check_schema("inner", &xml);
    assert_eq!(xml.matches("<w:tbl>").count(), 2, "{xml}");
}

/// The numbers of a list go on from the page into the cells and out again.
#[test]
fn a_list_is_numbered_through_the_cells() {
    let item = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="7"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let table = format!(
        r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>"#,
        item("second")
    );
    let bytes = package(&(item("first") + &table + &item("last")), &[]);
    let mut session = open(&bytes);
    let label = |session: &EditSession, block: usize| {
        let Block::Paragraph(p) = &session.document().blocks[block] else {
            panic!()
        };
        p.runs[0].text.clone()
    };
    let before = label(&session, 2);
    let ((block, cell), _) = in_cell(&session, "second");
    let (r, c, p) = cell.unwrap();
    session
        .edit_cell(block, (r, c), |cell| {
            cell.split_paragraph(DocPos::new(p, 99))
        })
        .unwrap();
    let after = label(&session, 2);
    assert_ne!(after, before);
    let again = open(&write_docx(session.document()).unwrap());
    assert_eq!(label(&again, 2), after);
    assert_eq!(again.full_text(), session.full_text());
    session.undo();
    assert_eq!(label(&session, 2), before);
    session.redo();
    assert_eq!(label(&session, 2), after);
}

/// A small generator with a fixed seed, so a failure can be repeated.
struct Random(u64);
impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

/// What each paragraph with text looks like, and each character of it.
fn look(doc: &Document) -> Vec<String> {
    let mut out = vec![];
    for block in &doc.blocks {
        let Block::Paragraph(p) = block else { continue };
        // An empty paragraph may only be there to end a section.
        if p.runs.iter().all(|r| r.format.generated_marker) {
            continue;
        }
        let f = &p.format;
        out.push(format!(
            "{} {:?} {} {} {:?}",
            f.heading,
            f.align,
            !f.list.is_empty() && &*f.list != "0",
            f.bidi == Some(true),
            f.spacing
        ));
        for r in p.runs.iter().filter(|r| !r.format.generated_marker) {
            let f = &r.format;
            // An object has the look it was made with.
            if f.object != 0 {
                continue;
            }
            for c in r.text.chars() {
                out.push(format!(
                    "{c:?} {} {} {} {:?} {:?} {:?} size {:?}",
                    f.bold, f.italic, f.underline, f.color, f.font, f.link, f.size
                ))
            }
        }
    }
    out
}

#[test]
fn many_edits_save_and_read_back_1() {
    many_edits(1..=100)
}
#[test]
fn many_edits_save_and_read_back_2() {
    many_edits(101..=200)
}
#[test]
fn many_edits_save_and_read_back_3() {
    many_edits(201..=300)
}
#[test]
fn many_edits_save_and_read_back_4() {
    many_edits(301..=400)
}
fn many_edits(seeds: std::ops::RangeInclusive<u64>) {
    let corpus = corpus();
    let mut saves = 0;
    for seed in seeds {
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let (name, bytes) = &corpus[seed as usize % corpus.len()];
        let mut session = open(bytes);
        let mut steps = vec![];
        // A paragraph made a heading takes the look of the file's own style.
        let headings = seed % 2 == 0;
        for _ in 0..1 + random.below(8) {
            let block = random.below(session.block_count());
            let Some(line) = session.paragraph_text(block) else {
                continue;
            };
            let spot = |random: &mut Random| {
                let i = random.below(line.chars().count() + 1);
                line.char_indices().nth(i).map_or(line.len(), |(i, _)| i)
            };
            let (a, b) = (spot(&mut random), spot(&mut random));
            let at = DocPos::new(block, a);
            let range = DocRange::new(at, DocPos::new(block, b));
            let kind = random.below(11);
            steps.push((kind, block, a, b));
            // An edit the session refuses changes nothing.
            let _ = match kind {
                0 | 1 => session.insert_text(at, "x ي\t\n", None, false).map(|_| ()),
                2 => session.split_paragraph(at).map(|_| ()),
                3 => session.merge_with_previous(block).map(|_| ()),
                4 | 5 => session.delete_range(range).map(|_| ()),
                6 => {
                    let last = random.below(session.block_count());
                    session
                        .delete_range(DocRange::new(at, DocPos::new(last, 0)))
                        .map(|_| ())
                }
                7 => session.apply_run_format(
                    range,
                    &RunFormatPatch {
                        bold: Some(random.below(2) == 0),
                        color: Some(Some([1, 2, 3])),
                        ..Default::default()
                    },
                ),
                8 => session
                    .apply_paragraph_format(
                        block,
                        block,
                        &ParaFormatPatch {
                            align: Some("center".into()),
                            rtl: Some(random.below(2) == 0),
                            list: Some(["", "bullet", "decimal"][random.below(3)].into()),
                            heading: headings.then(|| random.below(3) as u8),
                            ..Default::default()
                        },
                    )
                    .map(|_| ()),
                9 => session.insert_page_break(block).map(|_| ()),
                _ => session.insert_table(block, 2, 2).map(|_| ()),
            };
        }
        let what = format!("seed {seed}, {name}, {steps:?}");
        match write_docx(session.document()) {
            Ok(saved) => {
                saves += 1;
                let xml = main_xml(&saved);
                check_schema(&what, &xml);
                let again = parse(&saved).unwrap();
                let (a, b) = (look(session.document()), look(&again));
                for (a, b) in a.iter().zip(&b) {
                    // Text in a paragraph the editor added has no size of
                    // its own, and takes the size the file starts from.
                    let a = a.strip_suffix("size None").unwrap_or(a);
                    if !headings || !a.starts_with('\'') {
                        assert!(b.starts_with(a), "{what}\n{a}\n{b}\n{xml}")
                    }
                }
                for object in ["<c:chart ", "<wps:wsp>"] {
                    assert_eq!(
                        xml.matches(object).count(),
                        main_xml(bytes).matches(object).count(),
                        "{what}"
                    )
                }
                // Saved again without a change, it stays as it is.
                assert!(write_docx(&again).unwrap() == saved, "{what}");
                for name in [
                    "word/theme/theme1.xml",
                    "word/settings.xml",
                    "customXml/item1.xml",
                    "docProps/core.xml",
                ] {
                    assert!(part(&saved, name) == part(bytes, name), "{what}")
                }
            }
            // An edit the session took is one the file can hold.
            Err(error) => panic!("{what}: the save failed: {error}"),
        }
    }
    assert!(saves > 75, "{saves} saved");
}

/// The time to save grows with the text, not with its square: looking from each letter
/// through all that follow took minutes for this one.
#[test]
fn a_long_text_is_saved_in_seconds() {
    let paragraph = |text: &str| format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>");
    for word in ["river", "نهر"] {
        let line = format!("{word} ").repeat(120_000 / (word.len() + 1));
        let mut session =
            EditSession::open(&package(&(paragraph(word) + &paragraph("After")), &[])).unwrap();
        let mut at = DocPos::new(0, word.len());
        for _ in 0..5 {
            let text = format!("\n{}", line.trim_end());
            at = session
                .replace_selection(DocRange::new(at, at), &text, None)
                .unwrap();
        }
        let started = std::time::Instant::now();
        let saved = write_docx(session.document()).unwrap();
        let took = started.elapsed();
        let texts: Vec<String> = parse(&saved)
            .unwrap()
            .blocks
            .iter()
            .map(|block| match block {
                Block::Paragraph(p) => p.runs.iter().map(|r| r.text.as_str()).collect(),
                _ => panic!("not a paragraph"),
            })
            .collect();
        assert_eq!(texts.len(), 7);
        assert!(texts[0] == word && texts[6] == "After");
        assert!(texts[1..6].iter().all(|text| text == line.trim_end()));
        // The bound is for a release build. A debug build is many times slower.
        let most = if cfg!(debug_assertions) { 600 } else { 20 };
        assert!(took.as_secs() < most, "{word}: {took:?}");
    }
}

#[test]
fn refresh_complex_and_simple_fields_preserves_unknown_codes_and_bookmarks() {
    let original = package(
        r#"<w:p><w:pPr><w:pStyle w:val="Normal"/></w:pPr><w:r><w:t>Before</w:t></w:r><w:bookmarkStart w:id="7" w:name="City"/><w:r><w:t>Amman</w:t></w:r><w:bookmarkEnd w:id="7"/></w:p>
    <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> FILE</w:instrText></w:r><w:r><w:instrText>NAME </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>stale</w:t></w:r><w:r><w:t>.txt</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>
    <w:fldSimple w:instr=" REF City "><w:r><w:t>here</w:t></w:r></w:fldSimple>
    <w:fldSimple w:instr=" STYLEREF Normal "><w:r><w:t>was</w:t></w:r></w:fldSimple>
    <w:fldSimple w:instr=" MYSTERY "><w:r><w:t>keep</w:t></w:r></w:fldSimple></w:p>"#,
        &[],
    );
    let mut edit = open(&original);
    let range = DocRange::new(
        DocPos::new(1, 0),
        DocPos::new(1, edit.paragraph_text(1).unwrap().len()),
    );
    edit.update_fields(range, "new.docx", false).unwrap();
    let expected = "new.docxAmmanBeforeAmmankeep";
    assert_eq!(edit.paragraph_text(1).unwrap(), expected);
    let saved = write_docx(edit.document()).unwrap();
    let xml = main_xml(&saved);
    for code in [" FILE", "NAME ", "REF City", "STYLEREF Normal", "MYSTERY"] {
        assert!(xml.contains(code), "{xml}");
    }
    assert_eq!(open(&saved).paragraph_text(1).unwrap(), expected);
    assert!(edit.undo());
    assert_eq!(edit.paragraph_text(1).unwrap(), "stale.txtherewaskeep");
}

#[test]
fn read_document_properties_and_insert_a_complex_field_in_existing_word_file() {
    let mut parts = unzip(&package("<w:p><w:r><w:t>!</w:t></w:r></w:p>", &[]));
    let core = parts
        .iter_mut()
        .find(|(path, _)| path == "docProps/core.xml")
        .unwrap();
    core.1 =
        b"<coreProperties><creator>Ada</creator><title>Report</title></coreProperties>".to_vec();
    parts.push((
        "docProps/custom.xml".into(),
        br#"<Properties><property name="Case ID"><lpwstr>A&amp;B</lpwstr></property></Properties>"#
            .to_vec(),
    ));
    let mut edit = open(&zip(&parts));
    let mut pos = DocPos::new(0, 0);
    for code in ["AUTHOR", "TITLE", r#"DOCPROPERTY "Case ID""#] {
        pos = edit.insert_document_field(pos, code, "", false).unwrap();
    }
    let saved = write_docx(edit.document()).unwrap();
    assert_eq!(open(&saved).paragraph_text(0).unwrap(), "AdaReportA&B!");
    let xml = main_xml(&saved);
    assert_eq!(xml.matches("w:fldCharType=\"separate\"").count(), 3);
    assert!(xml.contains("A&amp;B"));
}

#[test]
fn reviewing_does_not_rewrite_word_history() {
    use nosos_core::review::{Kind, Review, View};
    let bytes = package(
        r#"<w:p><w:moveFrom w:id="1" w:author="نور" w:date="2026-01-01T12:03:04+03:00"><w:r><w:delText>old</w:delText></w:r></w:moveFrom><w:r><w:rPr><w:b/><w:rPrChange w:id="2" w:author="Lee"><w:rPr/></w:rPrChange></w:rPr><w:t>now</w:t></w:r><w:moveTo w:id="3" w:author="نور"><w:r><w:t>new</w:t></w:r></w:moveTo></w:p>"#,
        &[],
    );
    let d = parse(&bytes).unwrap();
    for (view, want) in [
        (View::All, "oldnownew"),
        (View::Simple, "nownew"),
        (View::Final, "nownew"),
        (View::Original, "oldnow"),
    ] {
        let r = Review::new(&d, view);
        assert_eq!(
            r.entries.iter().map(|e| e.info.kind).collect::<Vec<_>>(),
            [Kind::From, Kind::Formatting, Kind::To]
        );
        assert_eq!(&*r.entries[0].info.date, "2026-01-01T12:03:04+03:00");
        assert_eq!(r.entries[0].color, r.entries[2].color);
        assert_ne!(r.entries[0].color, r.entries[1].color);
        let Block::Paragraph(p) = &r.document.blocks[0] else {
            panic!()
        };
        assert_eq!(
            p.runs.iter().map(|r| r.text.as_str()).collect::<String>(),
            want
        );
        assert_eq!(
            p.runs.iter().find(|r| r.text == "now").unwrap().format.bold,
            view != View::Original
        );
    }
    assert_eq!(main_xml(&write_docx(&d).unwrap()), main_xml(&bytes));
}

#[test]
fn odt_history_survives_review_and_save() {
    use nosos_core::review::{Kind, Review, View};
    let xml = r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/"><office:body><office:text><text:tracked-changes><text:changed-region text:id="a"><text:insertion><office:change-info><dc:creator>علي</dc:creator><dc:date>2025-01-02T12:00:00Z</dc:date></office:change-info></text:insertion></text:changed-region><text:changed-region text:id="d"><text:deletion><office:change-info><dc:creator>Mia</dc:creator></office:change-info><text:p>old</text:p></text:deletion></text:changed-region><text:changed-region text:id="f"><text:format-change><office:change-info><dc:creator>Sam</dc:creator></office:change-info></text:format-change></text:changed-region></text:tracked-changes><text:p>A<text:change-start text:change-id="a"/>B<text:change-end text:change-id="a"/><text:change text:change-id="d"/><text:change-start text:change-id="f"/>C<text:change-end text:change-id="f"/></text:p></office:text></office:body></office:document-content>"#;
    let bytes = zip(&[
        (
            "mimetype".into(),
            b"application/vnd.oasis.opendocument.text".to_vec(),
        ),
        ("content.xml".into(), xml.as_bytes().to_vec()),
    ]);
    let d = parse(&bytes).unwrap();
    let r = Review::new(&d, View::Original);
    assert_eq!(r.entries[0].info.kind, Kind::Insertion);
    assert_eq!(r.entries[0].sample, "B");
    assert_eq!(r.entries[1].info.kind, Kind::Deletion);
    assert_eq!(r.entries[2].info.kind, Kind::Formatting);
    assert!(!d.incomplete());
    assert_eq!(text(&r.document), ["AoldC"]);
    let saved = nosos_core::write::write_odt(&d).unwrap();
    let reopened = Review::new(&parse(&saved).unwrap(), View::All);
    assert_eq!(&*reopened.entries[0].info.author, "علي");
    assert_eq!(&*reopened.entries[0].info.date, "2025-01-02T12:00:00Z");
}

#[test]
fn overlapping_paragraph_and_run_changes_share_a_hit_target() {
    use nosos_core::review::{Review, View};
    let bytes = package(
        r#"<w:p><w:pPr><w:pPrChange w:id="1" w:author="A"><w:pPr/></w:pPrChange></w:pPr><w:r><w:rPr><w:rPrChange w:id="2" w:author="B"><w:rPr/></w:rPrChange></w:rPr><w:t>one</w:t><w:t>two</w:t></w:r></w:p>"#,
        &[],
    );
    let d = parse(&bytes).unwrap();
    let review = Review::new(&d, View::All);
    assert_eq!(review.entries.len(), 2);
    assert!(review.entries.iter().all(|e| e.sample == "onetwo"));
    let Block::Paragraph(p) = &review.document.blocks[0] else {
        panic!()
    };
    assert_eq!(p.runs[0].format.link.as_deref(), Some("review:0:1"));
}

#[test]
fn review_ink_never_replaces_word_run_formatting() {
    use nosos_core::review::{Review, View};
    let bytes = package(
        r#"<w:p><w:del w:id="5" w:author="Reviewer"><w:r><w:rPr><w:color w:val="010203"/></w:rPr><w:delText>ten</w:delText></w:r></w:del><w:ins w:id="6" w:author="Reviewer"><w:r><w:rPr><w:color w:val="00734E"/></w:rPr><w:t>twelve</w:t></w:r></w:ins></w:p>"#,
        &[],
    );
    let mut session = open(&bytes);
    let runs = |doc: &Document| {
        let Block::Paragraph(p) = &doc.blocks[0] else {
            panic!()
        };
        p.runs
            .iter()
            .map(|r| (r.format.color, r.format.underline, r.format.strike))
            .collect::<Vec<_>>()
    };
    let ink = Some([1, 2, 3]);
    assert_eq!(
        runs(session.document()),
        [(ink, false, false), (Some([0, 115, 78]), false, false)]
    );
    let range = select(&session, "twelve");
    session
        .apply_run_format(
            range,
            &RunFormatPatch {
                color: Some(ink),
                ..Default::default()
            },
        )
        .unwrap();
    let all = Review::new(session.document(), View::All);
    let author = Some(all.entries[0].color);
    assert_eq!(
        runs(&all.document),
        [(author, false, true), (author, true, false)]
    );
    for view in [View::Original, View::Final, View::Simple] {
        assert_eq!(
            runs(&Review::new(session.document(), view).document),
            [(ink, false, false)]
        );
    }
    let saved = write_docx(session.document()).unwrap();
    let reopened = parse(&saved).unwrap();
    assert_eq!(runs(&reopened), [(ink, false, false); 2]);
    assert_eq!(runs(session.document()), runs(&reopened));
}

#[test]
fn office_svg_is_preferred_and_its_preview_survives_typing() {
    let svg =
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><circle r="5"/></svg>"#;
    let both = r#"<a:blip r:embed="rId5"><a:extLst><a:ext uri="svg"><asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rId10"/></a:ext></a:extLst></a:blip>"#;
    let drawing = inline_picture().replace(r#"<a:blip r:embed="rId5"/>"#, both);
    let body = format!("<w:p><w:r><w:t>abc</w:t></w:r>{drawing}</w:p>");
    let bytes = package(&body, &[("media/logo.svg", "image", "svg", svg)]);
    let mut edit = open(&bytes);
    let Block::Paragraph(p) = &edit.document().blocks[0] else {
        panic!()
    };
    let pic = p.runs.iter().find_map(|r| r.picture.as_ref()).unwrap();
    assert_eq!(pic.data.as_deref(), Some(svg.as_bytes()));
    assert_eq!(&*pic.alt, "The logo");
    edit.insert_text(DocPos::new(0, 1), "Z", None, false)
        .unwrap();
    let saved = write_docx(edit.document()).unwrap();
    assert!(main_xml(&saved).contains(both));
    for name in [
        "word/media/image1.png",
        "word/media/logo.svg",
        "word/_rels/document.xml.rels",
    ] {
        let entry = |data: &[u8]| {
            unzip(data)
                .into_iter()
                .find(|(path, _)| path == name)
                .unwrap()
                .1
        };
        assert_eq!(entry(&saved), entry(&bytes));
    }
}

#[test]
fn physical_edges_and_word_box_survive_edit_and_save() {
    use nosos_core::{Border, BorderStyle};
    let bytes = package(
        r#"<w:p><w:pPr><w:pBdr><w:left w:val="single" w:shadow="1"/><w:bar w:val="single"/></w:pBdr><w:shd w:val="diagCross" w:fill="FFFFFF" w:color="223344"/><w:bidi/></w:pPr><w:r><w:t>word rest</w:t></w:r></w:p>"#,
        &[],
    );
    let mut s = open(&bytes);
    let line = Border {
        style: BorderStyle::Dashed,
        width: 1.5,
        space: 3.,
        color: [17, 34, 51],
    };
    let mut patch = ParaFormatPatch::default();
    patch.borders[3] = Some(Some(line));
    s.apply_paragraph_format(0, 0, &patch).unwrap();
    let range = select(&s, "word");
    s.apply_run_format(
        range,
        &RunFormatPatch {
            border: Some(Some(line)),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(s.undo());
    assert!(s.redo());
    let saved = write_docx(s.document()).unwrap();
    let xml = main_xml(&saved);
    assert!(
        xml.contains("w:shadow") && xml.contains("<w:bar") && xml.contains("diagCross"),
        "{xml}"
    );
    let pages = nosos_core::layout(s.document()).unwrap();
    let strokes: Vec<_> = pages
        .iter()
        .flat_map(|p| &p.items)
        .filter_map(|item| match item {
            nosos_core::Item::Path {
                stroke: Some(s), ..
            } => Some(s),
            _ => None,
        })
        .collect();
    assert!(strokes.iter().any(|s| s.color == [34, 51, 68]));
    assert!(
        strokes
            .iter()
            .filter(|s| s.color == line.color && !s.dash.is_empty())
            .count()
            >= 5
    );
    for file in [saved, nosos_core::write::write_odt(s.document()).unwrap()] {
        let doc = parse(&file).unwrap();
        let Block::Paragraph(p) = &doc.blocks[0] else {
            panic!()
        };
        let frame = p.format.frame.as_ref().unwrap();
        assert_eq!(frame.borders[3], Some(line));
        assert_eq!(frame.borders[1], None);
        assert_eq!(p.runs[0].format.run_border, Some(line));
        assert_eq!(p.runs.last().unwrap().format.run_border, None);
    }
}

#[test]
fn automatic_rule_and_enter_are_one_change() {
    use nosos_core::BorderStyle;
    for (text, style) in [("---", BorderStyle::Single), ("===", BorderStyle::Double)] {
        let mut s = EditSession::new_blank(true);
        let at = s.insert_text(DocPos::new(0, 0), text, None, false).unwrap();
        s.split_paragraph(at).unwrap();
        assert_eq!(s.paragraph_text(0).as_deref(), Some(""));
        assert!(s.undo());
        assert_eq!(s.paragraph_text(0).as_deref(), Some(text));
        assert!(s.redo());
        let doc = parse(&write_docx(s.document()).unwrap()).unwrap();
        let Block::Paragraph(p) = &doc.blocks[0] else {
            panic!()
        };
        assert_eq!(
            p.format.frame.as_ref().unwrap().borders[2].unwrap().style,
            style
        );
    }
}

#[test]
fn editing_a_cell_keeps_conditional_styles_and_table_properties_verbatim() {
    let properties = r#"<w:tblPr><w:tblStyle w:val="Custom"/>  <w:bidiVisual/><w:tblLayout w:type="fixed"/><w:tblLook w:val="04A0" w:firstRow="1"/></w:tblPr>"#;
    let style = r#"<w:style w:type="table" w:styleId="Custom"><w:name w:val="Custom"/><w:tblStylePr w:type="firstRow"><w:rPr><w:b/></w:rPr><w:tcPr><w:tcMar><w:left w:w="200" w:type="dxa"/></w:tcMar></w:tcPr></w:tblStylePr><w:tblStylePr w:type="nwCell"><w:tcPr><w:shd w:val="clear" w:fill="123456"/></w:tcPr></w:tblStylePr></w:style>"#;
    let body = format!(
        r#"<w:tbl>{properties}<w:tblGrid><w:gridCol w:w="1800"/><w:gridCol w:w="1800"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>First</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcMar><w:left w:w="60" w:type="dxa"/></w:tcMar></w:tcPr><w:p><w:r><w:t>Last</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
    );
    let mut parts = unzip(&package(&body, &[]));
    let styles = STYLES.replace("</w:styles>", &format!("{style}</w:styles>"));
    parts
        .iter_mut()
        .find(|p| p.0 == "word/styles.xml")
        .unwrap()
        .1 = styles.as_bytes().to_vec();
    let mut session = open(&zip(&parts));
    let Block::Table(rows) = &session.document().blocks[0] else {
        panic!()
    };
    assert!(rows[0][0].mirrored);
    assert_eq!(rows[0][0].fill, Some([0x12, 0x34, 0x56]));
    assert_eq!(rows[0][0].cell_margins.unwrap()[3], 10.);
    assert_eq!(rows[0][1].cell_margins.unwrap()[3], 3.);
    session.set_cell_text(0, 0, 1, "Updated").unwrap();
    let bytes = write_docx(session.document()).unwrap();
    assert!(main_xml(&bytes).contains(properties));
    assert_eq!(part(&bytes, "word/styles.xml"), styles);
}

#[test]
fn ruler_edits_keep_style_clears_and_unselected_paragraphs() {
    use nosos_core::edit::TabEdit;
    use nosos_text::{TabAlignment, TabLeader, TabStop};
    let untouched = r#"<w:p w:rsidR="00000012"><w:r><w:t>Unchanged</w:t></w:r></w:p>"#;
    let bytes = package(
        &format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Quote"/><w:tabs><w:tab w:val="clear" w:pos="360"/></w:tabs><w:bidi/></w:pPr><w:r><w:t>First</w:t></w:r></w:p>{untouched}"#
        ),
        &[],
    );
    let mut parts = unzip(&bytes);
    let styles = parts
        .iter_mut()
        .find(|(name, _)| name == "word/styles.xml")
        .unwrap();
    styles.1 = STYLES.replace(r#"<w:ind w:left="720"/>"#,r#"<w:tabs><w:tab w:val="left" w:pos="360"/><w:tab w:val="right" w:pos="720"/></w:tabs><w:ind w:left="720"/>"#).into_bytes();
    let bytes = zip(&parts);
    let mut session = open(&bytes);
    let stop = TabStop {
        position: 72.,
        alignment: TabAlignment::Decimal,
        leader: Some(TabLeader::Solid),
    };
    session
        .apply_paragraph_format(
            0,
            0,
            &ParaFormatPatch {
                tab: Some(TabEdit::Set {
                    previous: Some(36.),
                    stop,
                }),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(session.undo());
    assert!(session.redo());
    let saved = write_docx(session.document()).unwrap();
    let xml = main_xml(&saved);
    assert!(xml.contains(untouched), "{xml}");
    for pos in [360, 720] {
        assert!(
            xml.contains(&format!(r#"w:val="clear" w:pos="{pos}""#)),
            "{xml}"
        );
    }
    assert!(xml.contains(r#"w:leader="underscore""#));
    let reopened = parse(&saved).unwrap();
    let Block::Paragraph(p) = &reopened.blocks[0] else {
        panic!()
    };
    assert_eq!(p.format.tab_stops.as_deref().unwrap(), &[stop]);
}

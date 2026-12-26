// SPDX-License-Identifier: MPL-2.0
use nosos_core::{
    edit::{list_kind, EditSession},
    parse, rtf,
    write::{write_docx, write_template},
    Block, Document, Paragraph,
};
use std::io::{Cursor, Read};

fn first(doc: &Document) -> &Paragraph {
    let Block::Paragraph(p) = &doc.blocks[0] else {
        panic!("expected a paragraph")
    };
    p
}
#[test]
fn scoped_rtf_formatting_unicode_and_destinations() {
    let doc=parse(br"{\rtf1\ansi{\fonttbl{\f1\fnil Tahoma;}}{\colortbl ;\red10\green20\blue30;}{\*\unknown secret}{\info hidden}\pard\rtlpar\qr{\f1\fs28\b\i\ul\strike\rtlch\cf1\highlight1 \u1587?\u-10179?\u-8704?}plain\par\pard a\{b\}\\c\par}").unwrap();
    let bytes = rtf::write(&doc).unwrap();
    assert!(bytes.is_ascii());
    for d in [&doc, &parse(&bytes).unwrap()] {
        assert_eq!(d.blocks.len(), 2);
        let p = first(d);
        assert_eq!(p.format.bidi, Some(true));
        assert_eq!(&*p.format.align, "right");
        assert_eq!(p.runs[0].text, "س😀");
        let f = &p.runs[0].format;
        assert!(f.bold && f.italic && f.underline && f.strike && f.rtl);
        assert_eq!(f.size, Some(14.));
        assert_eq!(&*f.font, "Tahoma");
        assert_eq!(f.color, Some([10, 20, 30]));
        assert_eq!(f.highlight, f.color);
        assert_eq!(p.runs[1].text, "plain");
        assert!(!p.runs[1].format.bold);
        let Block::Paragraph(last) = &d.blocks[1] else {
            panic!()
        };
        assert_eq!(last.runs[0].text, r"a{b}\c");
    }
}
#[test]
fn arabic_code_pages_and_scoped_fallback_counts() {
    for input in [
        br"{\rtf1\ansi\ansicpg1256 \'d3\'e1\'c7\'e3}".as_slice(),
        br"{\rtf1{\fonttbl{\f7\fcharset178 Arabic;}}\f7 \'d3\'e1\'c7\'e3}",
        b"{\\rtf1\\ansicpg1256 \xd3\xe1\xc7\xe3}",
        br"{\rtf1\uc2\u1587??{\uc0\u1604}\u1575??\u1605??}",
    ] {
        let edit = EditSession::open(input).unwrap();
        assert_eq!(edit.full_text(), "سلام");
        assert_eq!(
            EditSession::open(&rtf::write(edit.document()).unwrap())
                .unwrap()
                .full_text(),
            "سلام"
        );
    }
}
#[test]
fn lists_cells_and_inline_pictures_reopen() {
    let d=parse(br"{\rtf1\pard\ls1{\listtext\bullet\tab}item\par\pard\ls2{\listtext 1.\tab}number\par\trowd\cellx1440\cellx4320\pard\intbl A\cell\pard\intbl B\cell\row\pard{\pict\pngblip\picwgoal720\pichgoal360 89504e470d0a1a0a0000000d4948445200000001000000010804000000b51c0c020000000b4944415478da6364f80f00010501012718e3660000000049454e44ae426082}\par}").unwrap();
    let bytes = rtf::write(&d).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains(r"\listoverridetable"));
    let doc = parse(&bytes).unwrap();
    assert_eq!(list_kind(&doc, first(&doc)), "bullet");
    let Block::Paragraph(second) = &doc.blocks[1] else {
        panic!()
    };
    assert_eq!(list_kind(&doc, second), "decimal");
    let Block::Table(t) = &doc.blocks[2] else {
        panic!()
    };
    assert_eq!(t[0].len(), 2);
    assert_eq!(t[0][1].width, Some(144.));
    assert_eq!(t[0][1].paragraphs[0].runs[0].text, "B");
    let Block::Paragraph(p) = &doc.blocks[3] else {
        panic!()
    };
    let pic = p.runs[0].picture.as_ref().unwrap();
    assert_eq!((pic.width, pic.height), (36., 18.));
    assert!(pic.data.as_deref().unwrap().starts_with(b"\x89PNG"));
}
#[test]
fn rejects_truncated_groups_binary_and_bad_escapes() {
    for bytes in [
        r"{\rtf1",
        r"{\rtf1 \'zz}",
        r"{\rtf1\bin90 a}",
        r"{\rtf1{\pict abc}}",
        r"{\rtf1}trailing",
    ] {
        assert!(parse(bytes.as_bytes()).is_err())
    }
    assert!(parse(format!("{{\\rtf1{}", "{".repeat(150)).as_bytes()).is_err());
}
fn types(bytes: &[u8]) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name("[Content_Types].xml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}
#[test]
fn template_content_type_is_reversible() {
    let doc = EditSession::new_blank(false);
    for (macros, kind) in [
        (false, "wordprocessingml.template.main+xml"),
        (true, "ms-word.template.macroEnabledTemplate.main+xml"),
    ] {
        let bytes = write_template(doc.document(), macros).unwrap();
        assert!(types(&bytes).contains(kind));
        let instance = parse(&bytes).unwrap();
        let saved = write_docx(&instance).unwrap();
        assert!(!types(&saved).contains(kind));
        assert!(parse(&saved).is_ok());
    }
}

#[test]
fn macro_template_preserves_the_project_and_refuses_dotx() {
    use std::io::Write;
    let doc = EditSession::new_blank(false);
    let mut zip =
        zip::ZipWriter::new_append(Cursor::new(write_docx(doc.document()).unwrap())).unwrap();
    zip.start_file(
        "word/vbaProject.bin",
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
    )
    .unwrap();
    zip.write_all(b"opaque project").unwrap();
    let doc = parse(&zip.finish().unwrap().into_inner()).unwrap();
    assert!(write_template(&doc, false).is_err());
    let template = write_template(&doc, true).unwrap();
    let saved = write_docx(&parse(&template).unwrap()).unwrap();
    assert!(types(&saved).contains("ms-word.document.macroEnabled.main+xml"));
    let mut zip = zip::ZipArchive::new(Cursor::new(saved)).unwrap();
    let mut project = Vec::new();
    zip.by_name("word/vbaProject.bin")
        .unwrap()
        .read_to_end(&mut project)
        .unwrap();
    assert_eq!(project, b"opaque project");
}

#[test]
fn list_override_without_cached_text_and_binary_image() {
    let d=parse(br"{\rtf1{\*\listtable{\list{\listlevel\levelnfc23}\listid77}}{\*\listoverridetable{\listoverride\listid77\ls3}}\pard\ls3 text\par}").unwrap();
    assert_eq!(list_kind(&d, first(&d)), "bullet");
    let d = parse(b"{\\rtf1{\\pict\\jpegblip\\bin6 \xff\xd8{}\\x}}").unwrap();
    assert_eq!(
        first(&d).runs[0].picture.as_ref().unwrap().data.as_deref(),
        Some(b"\xff\xd8{}\\x".as_slice())
    );
}

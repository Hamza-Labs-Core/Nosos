// SPDX-License-Identifier: MPL-2.0
use nosos_core::{
    edit::{DocPos, EditSession},
    merge::{letters, marker, Recipients},
    write::write_docx,
};
use std::io::{Cursor, Read, Write};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

fn package(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(vec![]));
    for &(path, xml) in files {
        zip.start_file(path, SimpleFileOptions::default()).unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn body(bytes: &[u8]) -> String {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    zip.by_name("word/document.xml")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[test]
fn quoted_lists_and_invalid_sources() {
    let list = Recipients::read(
        b"\xef\xbb\xbfName,Email\r\n\"A, \"\"B\"\"\",a@b\r\n\"Two\nLines\",b@c",
        "CSV",
    )
    .unwrap();
    assert_eq!(list.value(0, "name", false).unwrap(), "A, \"B\"");
    assert_eq!(list.matching("lines"), [1]);
    assert_eq!(list.email(1), Some("b@c"));
    for data in [
        "Name\n",
        "Name,name\nA,B",
        "x,y\nA",
        "x,\nA,B",
        "NososGreeting\nx",
    ] {
        assert!(Recipients::read(data.as_bytes(), "csv").is_err());
    }
    assert!(Recipients::read(b"not a workbook", "xlsx").is_err());
    assert!(Recipients::read(b"\xff\n1", "csv").is_err());
}

#[test]
fn arabic_tsv_greeting_address_and_digits() {
    let data = "الاسم\tالجنس\tالعنوان\tالمدينة\nليلى\tأنثى\tشارع 12\tعمان\nزيد\tذكر\tدار 5\tمكة";
    let list = Recipients::read(data.as_bytes(), "tsv").unwrap();
    assert_eq!(
        list.value(0, "NososGreeting", true).unwrap(),
        "السيدة ليلى المحترمة،"
    );
    assert_eq!(
        list.value(1, "NososGreeting", true).unwrap(),
        "السيد زيد المحترم،"
    );
    assert_eq!(
        list.value(0, "NososAddress", true).unwrap(),
        "ليلى\nشارع ١٢\nعمان"
    );
    assert_eq!(list.matching("مكة"), [1]);
}

#[test]
fn word_template_round_trip_and_independent_letters() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(
        DocPos::new(0, 0),
        &format!("Hi {}!", marker("Full Name")),
        None,
        false,
    )
    .unwrap();
    let template = write_docx(edit.document()).unwrap();
    let reopened = EditSession::open(&template).unwrap();
    let again = write_docx(reopened.document()).unwrap();
    assert_eq!(body(&again).matches("w:instr=\" MERGEFIELD").count(), 1);
    let list = Recipients::read("Full Name\nA & <B>\nليلى".as_bytes(), "csv").unwrap();
    let first = letters(&again, &list, &[0], false).unwrap();
    assert_eq!(
        EditSession::open(&first).unwrap().full_text(),
        "Hi A & <B>!"
    );
    let both = body(&letters(&again, &list, &[1, 0], false).unwrap());
    assert!(both.contains("ليلى") && both.contains("A &amp; &lt;B&gt;"));
    assert_eq!(both.matches("w:type=\"page\"").count(), 1);
    assert!(!both.contains("MERGEFIELD"));
    assert!(letters(&again, &list, &[], false).is_err());
    assert!(letters(&again, &list, &[2], false).is_err());
    assert!(!body(&again).contains("ليلى"));
}

#[test]
fn split_instruction_and_cached_result_are_replaced_once() {
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> MERGE</w:instrText></w:r><w:r><w:instrText>FIELD "الاسم" \* MERGEFORMAT </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>cached</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>9</w:t></w:r></w:fldSimple></w:p></w:body></w:document>"#;
    let input = package(&[("word/document.xml", xml)]);
    let list = Recipients::read("الاسم\nنور".as_bytes(), "csv").unwrap();
    let result = body(&letters(&input, &list, &[0], true).unwrap());
    assert!(result.contains("<w:b/>") && result.contains(" PAGE "));
    assert_eq!(result.matches("نور").count(), 1);
    assert!(!result.contains("cached"));
    let wrong = Recipients::read(b"other\nx", "csv").unwrap();
    assert_eq!(
        letters(&input, &wrong, &[0], false).unwrap_err(),
        "unknown merge field"
    );
}

#[test]
fn spreadsheet_first_sheet() {
    let xlsx = package(&[
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
        ),
        (
            "xl/workbook.xml",
            r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="People" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
        (
            "xl/worksheets/sheet1.xml",
            r#"<worksheet><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Name</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>نور</t></is></c></row></sheetData></worksheet>"#,
        ),
    ]);
    let ods = package(&[
        ("mimetype", "application/vnd.oasis.opendocument.spreadsheet"),
        ("META-INF/manifest.xml", "<manifest/>"),
        (
            "content.xml",
            r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:spreadsheet><table:table table:name="People"><table:table-row><table:table-cell office:value-type="string"><text:p>Name</text:p></table:table-cell></table:table-row><table:table-row><table:table-cell office:value-type="string"><text:p>نور</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document-content>"#,
        ),
    ]);
    for (data, ext) in [(xlsx, "xlsx"), (ods, "ods")] {
        let list = Recipients::read(&data, ext).unwrap();
        assert_eq!(list.value(0, "Name", false).unwrap(), "نور");
    }
}

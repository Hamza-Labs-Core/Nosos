// SPDX-License-Identifier: MPL-2.0
//! Page setup, headers, footers and page numbers: edited, undone, saved and
//! read again.
use nosos_core::{
    edit::{
        digits, DocPos, DocRange, EditSession, PageSetup, ParaFormatPatch, StoryAt, TextMatch,
        EVEN, EVERY, FIRST, NO_ROOM,
    },
    parse, story_layout, Block, DocumentLayout, PageField,
};
use std::io::{Cursor, Read, Write};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

fn zip(parts: &[(&str, String)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
fn part(bytes: &[u8], name: &str) -> String {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    out
}

const HEADER: &str = r#"<w:p><w:pPr><w:pStyle w:val="Header"/><w:tabs><w:tab w:val="center" w:pos="4513"/></w:tabs></w:pPr><w:r><w:rPr><w:kern w:val="20"/></w:rPr><w:t>Annual report</w:t></w:r></w:p><w:p><w:r><w:t>Second line</w:t></w:r></w:p>"#;
const FOOTER: &str = r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:rPr><w:b/><w:noProof/></w:rPr><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> of </w:t></w:r><w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>9</w:t></w:r></w:fldSimple></w:p>"#;

/// Before every page, also while they are laid out again for the number of
/// pages, and with a footnote, when they are all laid out in one go.
#[test]
fn laying_out_all_pages_can_be_given_up_before_each_page() {
    use std::cell::Cell;
    let mut plain = parse(&report()).unwrap();
    for _ in 0..4 {
        plain.blocks.extend([Block::Break, plain.blocks[0].clone()]);
    }
    let mut noted = plain.clone();
    let Block::Paragraph(note) = &plain.blocks[0] else {
        panic!()
    };
    noted.footnotes = vec![(**note).clone()];
    let texts = |layout: &DocumentLayout| -> Vec<String> {
        layout.pages().iter().map(|p| p.text.clone()).collect()
    };
    for doc in [plain, noted] {
        let mut whole = DocumentLayout::new(&doc, true).unwrap();
        whole.ensure_all(&doc).unwrap();
        let pages = whole.pages().len();
        assert!(pages >= 6);
        let asked = Cell::new(0);
        let run = |most: usize| {
            asked.set(0);
            let go_on = || {
                asked.set(asked.get() + 1);
                asked.get() <= most
            };
            let mut layout = DocumentLayout::new(&doc, true).unwrap();
            let done = layout.ensure_all_while(&doc, &go_on).unwrap();
            (done, layout)
        };
        let (done, layout) = run(usize::MAX);
        assert!(done && layout.is_finished());
        assert_eq!(texts(&layout), texts(&whole));
        let times = asked.get();
        assert!(times >= 2 * pages, "{times} times for {pages} pages");
        for most in 0..times {
            assert!(!run(most).0, "{most}");
            assert_eq!(asked.get(), most + 1);
        }
        assert!(run(times).0);
    }
}

/// Two sections. The second says nothing of headers, so it shows those of the
/// first, and it is on its side.
fn report() -> Vec<u8> {
    let first = r#"<w:sectPr w:rsidR="00B200C2"><w:headerReference w:type="default" r:id="rId3"/><w:footerReference w:type="default" r:id="rId4"/><w:pgSz w:w="11906" w:h="16838" w:code="9"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1300" w:header="708" w:footer="708" w:gutter="140"/><w:cols w:space="708"/><w:docGrid w:linePitch="360"/></w:sectPr>"#;
    let last = r#"<w:sectPr><w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/><w:lnNumType w:countBy="5"/></w:sectPr>"#;
    let body = format!(
        r#"<w:p><w:r><w:t>Part one</w:t></w:r></w:p><w:p><w:pPr>{first}</w:pPr><w:r><w:t>Its end</w:t></w:r></w:p><w:p><w:r><w:t>Part two</w:t></w:r></w:p><w:p><w:r><w:t>More of it</w:t></w:r></w:p>{last}"#
    );
    let rel = |id: &str, kind: &str, target: &str| {
        format!(r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#)
    };
    let rels = |inner: String| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{inner}</Relationships>"#
        )
    };
    let xml = |tag: &str, inner: &str| {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:{tag} xmlns:w="{W}" xmlns:r="{R}">{inner}</w:{tag}>"#
        )
    };
    let over = |name: &str, kind: &str| {
        format!(r#"<Override PartName="/word/{name}" ContentType="{TYPE}.{kind}+xml"/>"#)
    };
    zip(&[
        (
            "[Content_Types].xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>{}{}{}{}{}</Types>"#,
                over("document.xml", "document.main"),
                over("styles.xml", "styles"),
                over("settings.xml", "settings"),
                over("header1.xml", "header"),
                over("footer1.xml", "footer"),
            ),
        ),
        (
            "_rels/.rels",
            rels(rel("rId1", "officeDocument", "word/document.xml")),
        ),
        (
            "word/document.xml",
            xml("document", &format!("<w:body>{body}</w:body>")),
        ),
        (
            "word/_rels/document.xml.rels",
            rels(
                rel("rId1", "styles", "styles.xml")
                    + &rel("rId2", "settings", "settings.xml")
                    + &rel("rId3", "header", "header1.xml")
                    + &rel("rId4", "footer", "footer1.xml"),
            ),
        ),
        (
            "word/styles.xml",
            xml(
                "styles",
                r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Header"><w:name w:val="header"/></w:style>"#,
            ),
        ),
        (
            "word/settings.xml",
            xml(
                "settings",
                r#"<w:zoom w:percent="100"/><w:defaultTabStop w:val="720"/><w:characterSpacingControl w:val="doNotCompress"/>"#,
            ),
        ),
        ("word/header1.xml", xml("hdr", HEADER)),
        ("word/footer1.xml", xml("ftr", FOOTER)),
    ])
}

fn at(section: usize, header: bool, which: usize) -> StoryAt {
    StoryAt {
        section,
        header,
        which,
    }
}
fn save(edit: &EditSession) -> Vec<u8> {
    nosos_core::write::write_docx(edit.document()).unwrap()
}
/// Open a header, change it, and put it back.
fn change(edit: &mut EditSession, at: StoryAt, change: impl FnOnce(&mut EditSession)) -> String {
    let (name, story) = edit.open_story(at, 3, 12).unwrap();
    let mut own = EditSession::from_document(story.doc.clone());
    change(&mut own);
    edit.put_story(at, name.clone(), &story, own.document().clone())
        .unwrap();
    name
}
fn text(edit: &EditSession, name: &str) -> String {
    edit.document().running[name]
        .iter()
        .flat_map(|p| p.runs.iter().map(|r| r.text.as_str()).chain(["|"]))
        .collect()
}

#[test]
fn a_header_is_edited_in_its_own_markup() {
    let bytes = report();
    let mut edit = EditSession::open(&bytes).unwrap();
    let name = change(&mut edit, at(0, true, EVERY), |own| {
        own.insert_text(DocPos::new(0, 6), " financial", None, false)
            .unwrap();
    });
    assert_eq!(name, "word/header1.xml");
    let saved = save(&edit);
    let header = part(&saved, "word/header1.xml");
    assert!(
        header.contains("Annual financial report"),
        "one run stays one: {header}"
    );
    assert!(header.contains(r#"<w:kern w:val="20"/>"#) && header.contains(r#"w:pos="4513""#));
    assert!(header.contains("<w:hdr ") && header.ends_with("</w:hdr>"));
    // Everything else is as it was.
    for name in [
        "word/document.xml",
        "word/footer1.xml",
        "word/settings.xml",
        "word/styles.xml",
        "[Content_Types].xml",
        "word/_rels/document.xml.rels",
    ] {
        assert_eq!(part(&saved, name), part(&bytes, name), "{name}");
    }
    let read = EditSession::open(&saved).unwrap();
    assert_eq!(text(&read, &name), "Annual financial report|Second line|");
    // Undone, the file is written as it was.
    assert!(edit.undo());
    assert_eq!(save(&edit), bytes);
    assert!(edit.redo());
    assert_eq!(save(&edit), saved);
}

#[test]
fn page_numbers_show_the_page_and_are_kept_whole() {
    let mut edit = EditSession::open(&report()).unwrap();
    let name = change(&mut edit, at(1, false, EVERY), |own| {
        assert_eq!(own.paragraph_text(0).unwrap(), "Page 3 of 12");
        // Half of a number cannot go.
        own.delete_range(DocRange::new(DocPos::new(0, 11), DocPos::new(0, 12)))
            .unwrap();
        assert_eq!(own.paragraph_text(0).unwrap(), "Page 3 of ");
        assert!(own.undo());
        assert!(own.set_field_digits(true).unwrap());
        assert_eq!(own.paragraph_text(0).unwrap(), "Page ٣ of ١٢");
    });
    assert_eq!(
        name, "word/footer1.xml",
        "the section shows the first one's"
    );
    let saved = save(&edit);
    let footer = part(&saved, "word/footer1.xml");
    assert!(footer.contains(r#"<w:instrText xml:space="preserve"> PAGE </w:instrText>"#));
    assert!(footer.contains(r#"<w:fldSimple w:instr=" NUMPAGES ">"#));
    assert!(footer.contains("<w:b/><w:noProof/>") && footer.contains("<w:t>٣</w:t>"));
    // Each page shows its own number, in the same digits.
    let doc = parse(&saved).unwrap();
    let mut layout = DocumentLayout::new(&doc, true).unwrap();
    layout.ensure_all(&doc).unwrap();
    assert!(layout.pages()[0].text.contains("Page ١ of ٢"));
    assert!(layout.pages()[1].text.contains("Page ٢ of ٢"));
}

#[test]
fn a_new_page_number_is_a_field() {
    for rtl in [false, true] {
        let mut edit = EditSession::new_blank(rtl);
        edit.insert_text(DocPos::new(0, 0), "Text", None, false)
            .unwrap();
        let name = change(&mut edit, at(0, false, EVERY), |own| {
            let end = own
                .insert_text(DocPos::new(0, 0), "– ", None, false)
                .unwrap();
            let end = own
                .insert_page_field(end, PageField::Page, &digits("3", rtl))
                .unwrap();
            own.insert_text(end, " –", None, false).unwrap();
        });
        assert_eq!(name, "word/footer1.xml");
        let saved = save(&edit);
        let footer = part(&saved, &name);
        assert!(footer.contains(" PAGE </w:instrText>"), "{footer}");
        // It runs the way the document does.
        assert_eq!(footer.contains("<w:bidi/>"), rtl, "{footer}");
        let number = if rtl { "٣" } else { "3" };
        let mut read = EditSession::open(&saved).unwrap();
        assert_eq!(text(&read, &name), format!("– {number} –|"));
        let shown = read.document().running[&name][0]
            .runs
            .iter()
            .find(|r| r.format.field == Some(PageField::Page));
        assert_eq!(shown.unwrap().text, number);
        // The page number goes with one Backspace.
        change(&mut read, at(0, false, EVERY), |own| {
            let end = 4 + number.len();
            own.delete_range(DocRange::new(DocPos::new(0, end - 1), DocPos::new(0, end)))
                .unwrap();
        });
        let footer = part(&save(&read), &name);
        assert!(
            !footer.contains("fldChar") && !footer.contains("PAGE"),
            "{footer}"
        );
    }
}

#[test]
fn the_first_page_and_even_pages_have_their_own() {
    let mut edit = EditSession::open(&report()).unwrap();
    edit.set_first_page(0, true).unwrap();
    edit.set_even_pages(true).unwrap();
    let cover = change(&mut edit, at(0, true, FIRST), |own| {
        own.insert_text(DocPos::new(0, 0), "Cover", None, false)
            .unwrap();
    });
    let even = change(&mut edit, at(1, true, EVEN), |own| {
        own.insert_text(DocPos::new(0, 0), "Even", None, false)
            .unwrap();
    });
    assert_eq!((&*cover, &*even), ("word/header2.xml", "word/header3.xml"));
    let saved = save(&edit);
    let settings = part(&saved, "word/settings.xml");
    let place = |s: &str| settings.find(s).unwrap();
    assert!(
        place("defaultTabStop") < place("evenAndOddHeaders")
            && place("evenAndOddHeaders") < place("characterSpacingControl")
    );
    let main = part(&saved, "word/document.xml");
    assert_eq!(main.matches("<w:titlePg/>").count(), 1);
    assert!(main.contains(r#"<w:cols w:space="708"/><w:titlePg/><w:docGrid"#));
    assert_eq!(main.matches(r#"w:type="even""#).count(), 1, "{main}");
    assert!(part(&saved, "[Content_Types].xml").contains(r#"PartName="/word/header2.xml""#));

    let doc = parse(&saved).unwrap();
    let mut layout = DocumentLayout::new(&doc, true).unwrap();
    layout.ensure_all(&doc).unwrap();
    assert!(layout.pages()[0].text.contains("Cover"));
    assert!(!layout.pages()[0].text.contains("Annual"));
    assert!(layout.pages()[1].text.contains("Even"));
    assert_eq!(layout.story_on(&doc, 0, true), Some(at(0, true, FIRST)));
    assert_eq!(layout.story_on(&doc, 1, false), Some(at(1, false, EVEN)));
    // Each step is undone, and the last one leaves the file as it was.
    for _ in 0..4 {
        assert!(edit.undo());
    }
    assert!(!edit.undo());
    assert_eq!(save(&edit), report());
}

#[test]
fn a_section_can_leave_the_header_of_the_one_before() {
    let mut edit = EditSession::open(&report()).unwrap();
    let place = at(1, true, EVERY);
    assert!(edit.linked(place));
    edit.set_linked(place, false).unwrap();
    assert!(!edit.linked(place));
    let own = change(&mut edit, place, |own| {
        assert_eq!(own.paragraph_text(0).unwrap(), "Annual report");
        own.insert_text(DocPos::new(0, 0), "Annex. ", None, false)
            .unwrap();
    });
    let saved = save(&edit);
    let read = EditSession::open(&saved).unwrap();
    assert_eq!(
        text(&read, "word/header1.xml"),
        "Annual report|Second line|"
    );
    assert_eq!(text(&read, &own), "Annex. Annual report|Second line|");
    assert!(!read.linked(place));
    // And go back to it.
    let mut read = read;
    read.set_linked(place, true).unwrap();
    assert!(read.linked(place));
    let read = EditSession::open(&save(&read)).unwrap();
    assert!(read.linked(place));
}

#[test]
fn paper_and_margins_are_set_by_section() {
    let bytes = report();
    let mut edit = EditSession::open(&bytes).unwrap();
    let old = PageSetup::of(edit.section(0));
    let turned = old.turned();
    assert!(turned.width > turned.height);
    let back = turned.turned();
    assert_eq!(back, old);
    edit.set_page_setup(0..=0, turned).unwrap();
    let saved = save(&edit);
    let main = part(&saved, "word/document.xml");
    assert!(
        main.contains(r#"<w:pgSz w:w="16838" w:h="11906" w:orient="landscape"/>"#),
        "{main}"
    );
    // The last section, with what the engine does not know, is as it was.
    let last = |s: &str| s[s.rfind("<w:sectPr").unwrap()..].to_owned();
    assert_eq!(last(&main), last(&part(&bytes, "word/document.xml")));
    assert!(main.contains(r#"<w:cols w:space="708"/>"#) && main.contains(r#"w:rsidR="00B200C2""#));
    let read = parse(&saved).unwrap();
    for (a, b) in read.sections[0].1.margins.iter().zip(turned.margins) {
        assert!((a - b).abs() < 0.06, "{:?}", read.sections[0].1.margins);
    }

    let narrow = PageSetup {
        margins: [72., 300., 72., 300.],
        ..old
    };
    assert_eq!(edit.set_page_setup(0..=1, narrow), Err(NO_ROOM));
    let even = PageSetup {
        margins: [36.; 4],
        width: 612.,
        height: 792.,
        ..old
    };
    edit.set_page_setup(0..=1, even).unwrap();
    let read = parse(&save(&edit)).unwrap();
    assert_eq!(read.section.margins, [36.; 4]);
    assert_eq!((read.section.width, read.section.height), (612., 792.));
}

#[test]
fn a_new_section_starts_at_a_paragraph() {
    let mut edit = EditSession::open(&report()).unwrap();
    assert_eq!(edit.start_section(2), Ok(1), "one starts there already");
    assert_eq!(edit.start_section(3), Ok(2));
    let wide = PageSetup::of(edit.section(2)).turned();
    edit.set_page_setup(2..=2, wide).unwrap();
    let saved = save(&edit);
    let main = part(&saved, "word/document.xml");
    assert_eq!(main.matches("<w:sectPr").count(), 3, "{main}");
    let read = EditSession::open(&saved).unwrap();
    let doc = read.document();
    assert_eq!(
        doc.sections.iter().map(|(end, _)| *end).collect::<Vec<_>>(),
        [2, 3]
    );
    assert!(doc.section.width < doc.section.height);
    assert!(read.linked(at(2, true, EVERY)) && read.linked(at(1, true, EVERY)));
    // Another change to the file that was saved.
    let mut read = read;
    read.set_first_page(1, true).unwrap();
    let again = parse(&save(&read)).unwrap();
    assert!(again.sections[1].1.first && !again.section.first);

    // After a table, a paragraph has to carry the end of the section.
    let mut edit = EditSession::new_blank(true);
    edit.insert_text(DocPos::new(0, 0), "أول", None, false)
        .unwrap();
    edit.insert_table(0, 1, 2).unwrap();
    let blocks = edit.block_count();
    let table = edit
        .document()
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Table(_)))
        .unwrap();
    let mut edit = EditSession::open(&save(&edit)).unwrap();
    if table + 1 < blocks {
        edit.start_section(table + 1).unwrap();
        let read = parse(&save(&edit)).unwrap();
        assert_eq!(read.sections.len(), 1);
        assert_eq!(read.sections[0].1.rtl, Some(true));
    }
}

#[test]
fn the_open_header_stands_where_the_page_has_it() {
    let doc = parse(&report()).unwrap();
    let edit = EditSession::from_document(doc.clone());
    let mut layout = DocumentLayout::new(&doc, true).unwrap();
    layout.ensure_all(&doc).unwrap();
    for (page, header) in [(0, true), (0, false), (1, true), (1, false)] {
        let place = layout.story_on(&doc, page, header).unwrap();
        let (_, story) = edit.open_story(place, page + 1, 2).unwrap();
        let under = &layout.pages()[page];
        let open = story_layout(under, edit.section(place.section), header, &story.doc).unwrap();
        assert_eq!(open.pages().len(), 1);
        let lines = &open.pages()[0].lines;
        let words = if header { "Annual" } else { "Page" };
        let shown = under
            .lines
            .iter()
            .find(|l| under.text[l.start..].starts_with(words))
            .unwrap();
        assert!(
            (lines[0].bounds.y - shown.bounds.y).abs() < 1.
                && (lines[0].bounds.x - shown.bounds.x).abs() < 1.,
            "page {page}: {:?} {:?}",
            lines[0].bounds,
            shown.bounds
        );
        // The rest of the page is drawn around it, once.
        assert_eq!(open.pages()[0].items.len(), under.items.len());
        let [top, bottom] = under.story_band(header).unwrap();
        assert!(top < shown.bounds.y + shown.bounds.h && bottom > shown.bounds.y);
    }
}

#[test]
fn a_document_that_was_never_saved_keeps_its_pages() {
    let mut edit = EditSession::new_blank(true);
    edit.insert_text(DocPos::new(0, 0), "غلاف", None, false)
        .unwrap();
    edit.split_paragraph(DocPos::new(0, 8)).unwrap();
    edit.insert_text(DocPos::new(1, 0), "متن", None, false)
        .unwrap();
    edit.set_first_page(0, true).unwrap();
    assert_eq!(edit.start_section(1), Ok(1));
    let wide = PageSetup::of(edit.section(1)).turned();
    edit.set_page_setup(1..=1, wide).unwrap();
    let name = change(&mut edit, at(0, true, EVERY), |own| {
        own.insert_text(DocPos::new(0, 0), "تقرير", None, false)
            .unwrap();
    });
    let saved = save(&edit);
    let read = EditSession::open(&saved).unwrap();
    assert_eq!(text(&read, &name), "تقرير|");
    let doc = read.document();
    assert_eq!(doc.sections.len(), 1);
    assert!(doc.sections[0].1.first && doc.section.width > doc.section.height);
    assert!(read.linked(at(1, true, EVERY)));
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("pages-new.docx"), &saved).unwrap();
        let mut edit = EditSession::open(&report()).unwrap();
        edit.set_first_page(0, true).unwrap();
        edit.set_even_pages(true).unwrap();
        change(&mut edit, at(0, false, FIRST), |own| {
            own.insert_page_field(DocPos::new(0, 0), PageField::Page, "1")
                .unwrap();
        });
        edit.start_section(3).unwrap();
        edit.set_linked(at(2, true, EVERY), false).unwrap();
        std::fs::write(folder.join("pages-report.docx"), save(&edit)).unwrap();
    }
}

#[test]
fn a_new_header_runs_the_way_the_text_does() {
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::new(0, 0), "نص", None, false)
        .unwrap();
    let mut doc = edit.document().clone();
    let Block::Paragraph(p) = &mut doc.blocks[0] else {
        panic!("no paragraph")
    };
    p.format.bidi = Some(true);
    // The paragraph says so, and the section does not.
    let bytes = nosos_core::write::write_docx(&doc).unwrap();
    let mut edit = EditSession::open(&bytes).unwrap();
    assert_ne!(edit.document().section.rtl, Some(true));
    let name = change(&mut edit, at(0, true, EVERY), |own| {
        own.insert_text(DocPos::new(0, 0), "تقرير", None, false)
            .unwrap();
    });
    let header = part(&save(&edit), &name);
    assert!(header.contains("<w:bidi/>"), "{header}");
}

/// The report with some parts replaced.
fn with_parts(parts: &[(&str, String)]) -> Vec<u8> {
    let bytes = report();
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes[..])).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut data = String::new();
        file.read_to_string(&mut data).unwrap();
        if let Some((_, new)) = parts.iter().find(|(part, _)| *part == name) {
            data = new.clone()
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(data.as_bytes()).unwrap();
    }
    out.finish().unwrap().into_inner()
}
fn story(tag: &str, inner: &str) -> String {
    format!(r#"<w:{tag} xmlns:w="{W}" xmlns:r="{R}">{inner}</w:{tag}>"#)
}

/// B1. A Word page number in an inline content control.
#[test]
fn a_page_number_in_a_content_control_does_not_block_saving() {
    let footer = r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:sdt><w:sdtPr><w:id w:val="5"/><w:docPartObj><w:docPartGallery w:val="Page Numbers (Bottom of Page)"/><w:docPartUnique/></w:docPartObj></w:sdtPr><w:sdtContent><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:sdtContent></w:sdt></w:p>"#;
    let bytes = with_parts(&[("word/footer1.xml", story("ftr", footer))]);
    let mut edit = EditSession::open(&bytes).unwrap();
    // `change` opens it as page 3; the file has 7.
    let name = change(&mut edit, at(0, false, EVERY), |own| {
        own.insert_text(DocPos::new(0, 0), "Draft ", None, false)
            .unwrap();
    });
    let saved = nosos_core::write::write_docx(edit.document());
    assert!(saved.is_ok(), "{:?}", saved.err());
    let read = EditSession::open(&saved.unwrap()).unwrap();
    assert!(text(&read, &name).starts_with("Draft Page "));
}

/// B2. A header table with a cell-level content control, as in Word's galleries.
#[test]
fn a_header_table_with_a_cell_in_a_content_control_can_be_edited() {
    let header = r#"<w:tbl><w:tblPr/><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>Company</w:t></w:r></w:p></w:tc><w:sdt><w:sdtPr><w:alias w:val="Title"/><w:text/></w:sdtPr><w:sdtContent><w:tc><w:p><w:r><w:t>Annual title</w:t></w:r></w:p></w:tc></w:sdtContent></w:sdt></w:tr></w:tbl><w:p><w:r><w:t>Below</w:t></w:r></w:p>"#;
    let bytes = with_parts(&[("word/header1.xml", story("hdr", header))]);
    let mut edit = EditSession::open(&bytes).unwrap();
    let name = change(&mut edit, at(0, true, EVERY), |own| {
        own.insert_text(DocPos::new(1, 0), "Text ", None, false)
            .unwrap();
    });
    assert!(
        text(&edit, &name).contains("Annual title"),
        "still shown after the edit"
    );
    let saved = nosos_core::write::write_docx(edit.document());
    assert!(saved.is_ok(), "{:?}", saved.err());
    assert!(part(&saved.unwrap(), &name).contains("Annual title"));
}

/// B3a. "From here on" in text that follows a page break in its own paragraph.
#[test]
fn a_section_can_start_after_a_page_break_in_a_paragraph() {
    let body = r#"<w:body><w:p><w:r><w:t>One</w:t></w:r></w:p><w:p><w:r><w:br w:type="page"/></w:r><w:r><w:t>Chapter 2</w:t></w:r></w:p><w:sectPr/></w:body>"#;
    let bytes = with_parts(&[("word/document.xml", story("document", body))]);
    let mut edit = EditSession::open(&bytes).unwrap();
    // Blocks: "One", the break, "Chapter 2".
    assert_eq!(edit.paragraph_text(2).unwrap(), "Chapter 2");
    let wide = PageSetup::of(edit.section(0)).turned();
    edit.set_page_setup_from(2, wide).unwrap();
    let saved = nosos_core::write::write_docx(edit.document());
    assert!(saved.is_ok(), "{:?}", saved.err());
    let read = parse(&saved.unwrap()).unwrap();
    assert_eq!(read.sections.len(), 1);
    assert!(read.section.width > read.section.height);
}

/// B3b. A new section whose only paragraph is deleted again.
#[test]
fn a_new_section_that_was_emptied_does_not_block_saving() {
    let mut edit = EditSession::open(&report()).unwrap();
    assert_eq!(edit.start_section(3), Ok(2));
    let end = |edit: &EditSession, b| DocPos::new(b, edit.paragraph_text(b).unwrap().len());
    let range = DocRange::new(end(&edit, 1), end(&edit, 2));
    edit.delete_range(range).unwrap();
    let saved = nosos_core::write::write_docx(edit.document());
    assert!(saved.is_ok(), "{:?}", saved.err());
}

/// A tracked page number, and "page of pages" in one control.
#[test]
fn page_numbers_in_other_wrappers_do_not_block_saving() {
    let field = |code: &str, now: u8| {
        format!(
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> {code} </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>{now}</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#
        )
    };
    let both = field("PAGE", 7)
        + r#"<w:r><w:t xml:space="preserve"> of </w:t></w:r>"#
        + &field("NUMPAGES", 9);
    let dated = r#"w:id="8" w:author="A" w:date="2026-01-01T00:00:00Z""#;
    for inner in [
        format!("<w:sdt><w:sdtPr/><w:sdtContent>{both}</w:sdtContent></w:sdt>"),
        format!("<w:ins {dated}>{both}</w:ins>"),
    ] {
        let footer =
            format!(r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r>{inner}</w:p>"#);
        let bytes = with_parts(&[("word/footer1.xml", story("ftr", &footer))]);
        let mut edit = EditSession::open(&bytes).unwrap();
        let name = change(&mut edit, at(0, false, EVERY), |own| {
            own.insert_text(DocPos::new(0, 0), "Draft ", None, false)
                .unwrap();
        });
        let saved = nosos_core::write::write_docx(edit.document());
        assert!(saved.is_ok(), "{:?} {inner}", saved.err());
        let saved = saved.unwrap();
        let written = part(&saved, &name);
        assert!(
            written.contains("Draft ") && written.contains(" NUMPAGES "),
            "{written}"
        );
    }
}

/// A paragraph with two page breaks is cut where a section ends inside it.
#[test]
fn a_section_can_end_inside_a_paragraph_with_page_breaks() {
    let body = r#"<w:body><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>One</w:t><w:br w:type="page"/><w:t>Two</w:t><w:br w:type="page"/><w:t>Three</w:t></w:r></w:p><w:sectPr/></w:body>"#;
    let bytes = with_parts(&[("word/document.xml", story("document", body))]);
    let whole = EditSession::open(&bytes).unwrap();
    // One, a break, Two, a break, Three.
    assert_eq!(whole.block_count(), 5);
    for block in 1..5 {
        let mut edit = whole.clone();
        edit.start_section(block).unwrap();
        // The section takes the place of a page break right before it.
        let text = edit.full_text().replace('\n', "");
        let saved = nosos_core::write::write_docx(edit.document());
        assert!(saved.is_ok(), "{block}: {:?}", saved.err());
        let read = EditSession::open(&saved.unwrap()).unwrap();
        assert_eq!(read.document().sections.len(), 1, "{block}");
        assert_eq!(read.full_text().replace('\n', ""), text, "{block}");
    }
}

#[test]
fn a_file_without_last_section_properties_takes_page_setup() {
    let first = r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rId3"/></w:sectPr></w:pPr><w:r><w:t>One</w:t></w:r></w:p>"#;
    let body = format!("<w:body>{first}<w:p><w:r><w:t>Two</w:t></w:r></w:p></w:body>");
    let bytes = with_parts(&[("word/document.xml", story("document", &body))]);
    for sections in [0..=0, 1..=1, 0..=1] {
        let mut edit = EditSession::open(&bytes).unwrap();
        assert!(edit.linked(at(1, true, EVERY)));
        let turned = PageSetup::of(edit.section(1)).turned();
        edit.set_page_setup(sections.clone(), turned).unwrap();
        let saved = nosos_core::write::write_docx(edit.document());
        assert!(saved.is_ok(), "{sections:?}: {:?}", saved.err());
        let read = EditSession::open(&saved.unwrap()).unwrap();
        for i in 0..2 {
            let s = read.section(i);
            assert_eq!(
                s.width > s.height,
                sections.contains(&i),
                "{i} {sections:?}"
            );
        }
    }
}

#[test]
fn an_exact_margin_stays_exact() {
    let body = r#"<w:body><w:p><w:r><w:t>One</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="-1440" w:right="1440" w:bottom="1440" w:left="1440" w:header="708" w:footer="708" w:gutter="0"/></w:sectPr></w:body>"#;
    let bytes = with_parts(&[("word/document.xml", story("document", body))]);
    let mut edit = EditSession::open(&bytes).unwrap();
    let mut setup = PageSetup::of(edit.section(0));
    setup.margins[3] = 36.;
    edit.set_page_setup(0..=0, setup).unwrap();
    let main = part(&save(&edit), "word/document.xml");
    assert!(
        main.contains(r#"w:top="-1440""#) && main.contains(r#"w:left="720""#),
        "{main}"
    );
}

/// A file in the strict form of the format, with no headers.
#[test]
fn a_strict_file_gets_a_header_in_its_own_namespaces() {
    const STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
    const KINDS: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
    let body = format!(
        r#"<w:document xmlns:w="{STRICT}"><w:body><w:p><w:r><w:t>One</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:body></w:document>"#
    );
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{KINDS}/officeDocument" Target="word/document.xml"/></Relationships>"#
    );
    let bytes = zip(&[
        ("[Content_Types].xml", types.into()),
        ("_rels/.rels", rels),
        ("word/document.xml", body),
    ]);
    let mut edit = EditSession::open(&bytes).unwrap();
    let name = change(&mut edit, at(0, true, EVERY), |own| {
        own.insert_text(DocPos::new(0, 0), "New", None, false)
            .unwrap();
    });
    let saved = nosos_core::write::write_docx(edit.document());
    assert!(saved.is_ok(), "{:?}", saved.err());
    let saved = saved.unwrap();
    let header = part(&saved, &name);
    assert!(header.contains(STRICT) && !header.contains(W), "{header}");
    let main = part(&saved, "word/document.xml");
    assert!(main.contains(KINDS) && !main.contains(R), "{main}");
}

/// Two headers that each need the lists of the document.
#[test]
fn relationships_shared_by_headers_have_ids_of_their_own() {
    let body = r#"<w:body><w:p><w:r><w:t>One</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rId3"/><w:footerReference w:type="default" r:id="rId4"/></w:sectPr></w:body>"#;
    let bytes = with_parts(&[("word/document.xml", story("document", body))]);
    let mut edit = EditSession::open(&bytes).unwrap();
    for header in [true, false] {
        change(&mut edit, at(0, header, EVERY), |own| {
            let list = ParaFormatPatch {
                list: Some("bullet".into()),
                ..Default::default()
            };
            own.apply_paragraph_format(0, 0, &list).unwrap();
        });
    }
    let saved = nosos_core::write::write_docx(edit.document());
    assert!(saved.is_ok(), "{:?}", saved.err());
    let rels = part(&saved.unwrap(), "word/_rels/document.xml.rels");
    let mut ids: Vec<&str> = rels
        .split(" Id=\"")
        .skip(1)
        .filter_map(|r| r.split('"').next())
        .collect();
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count, "{rels}");
}

#[test]
fn table_fields_follow_the_page_and_its_section() {
    let table = r#"<w:tbl><w:tblGrid><w:gridCol w:w="6000"/></w:tblGrid><w:tr><w:trPr><w:trHeight w:val="2000" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:shd w:fill="CC8844"/></w:tcPr><w:p><w:fldSimple w:instr="PAGE"><w:r><w:t>٩</w:t></w:r></w:fldSimple><w:r><w:t>/</w:t></w:r><w:fldSimple w:instr="NUMPAGES"><w:r><w:t>٩</w:t></w:r></w:fldSimple><w:r><w:t>/</w:t></w:r><w:fldSimple w:instr="SECTIONPAGES"><w:r><w:t>٩</w:t></w:r></w:fldSimple></w:p></w:tc></w:tr></w:tbl>"#;
    let bytes = with_parts(&[
        ("word/header1.xml", story("hdr", table)),
        ("word/footer1.xml", story("ftr", table)),
    ]);
    let doc = parse(&bytes).unwrap();
    for editing in [false, true] {
        let mut layout = DocumentLayout::new(&doc, editing).unwrap();
        layout.ensure_all(&doc).unwrap();
        assert_eq!(layout.pages().len(), 2);
        for (page, expected) in layout.pages().iter().zip(["١/٢/١", "٢/٢/١"]) {
            assert_eq!(page.text.matches(expected).count(), 2, "{}", page.text);
            let [_, h] = page.story_band(true).unwrap();
            let [f, _] = page.story_band(false).unwrap();
            assert!(h >= 135. && f <= page.height - 135.);
            let body = page
                .lines
                .iter()
                .find(|l| page.text[l.start..].starts_with("Part"))
                .unwrap();
            assert!(body.bounds.y >= h - 0.1);
        }
    }
    let saved = nosos_core::write::write_docx(&doc).unwrap();
    for name in ["word/header1.xml", "word/footer1.xml"] {
        assert_eq!(part(&bytes, name), part(&saved, name));
    }
    // Both table stories inherit the outer page's numbering, even though
    // their cells are laid out in separate one-page documents.
    let mut restarted = doc;
    restarted.section.page_start = Some(4);
    restarted.section.page_format = Some("upperRoman");
    let mut layout = DocumentLayout::new(&restarted, true).unwrap();
    layout.ensure_all(&restarted).unwrap();
    assert_eq!(layout.pages()[1].text.matches("IV/II/I").count(), 2);
}

#[test]
fn odt_running_tables_keep_their_variants_and_original_styles() {
    let content = r#"<office:document-content xmlns:office="urn:office" xmlns:text="urn:text"><office:body><office:text><text:p>Body</text:p></office:text></office:body></office:document-content>"#;
    let mut master = String::new();
    for name in ["header", "header-left", "header-first", "footer"] {
        master.push_str(&format!(r#"<style:{name}><table:table><table:table-row><table:table-cell><text:p>{name}</text:p></table:table-cell><table:table-cell><text:p>Right</text:p></table:table-cell></table:table-row></table:table></style:{name}>"#));
    }
    let styles = format!(
        r#"<office:document-styles xmlns:office="urn:office" xmlns:text="urn:text" xmlns:style="urn:style" xmlns:table="urn:table"><office:master-styles><style:master-page style:name="Standard">{master}</style:master-page></office:master-styles></office:document-styles>"#
    );
    let bytes = zip(&[
        ("content.xml", content.into()),
        ("styles.xml", styles.clone()),
    ]);
    let mut doc = parse(&bytes).unwrap();
    assert_eq!(doc.running_blocks.len(), 4);
    let saved = nosos_core::write::write_odt(&doc).unwrap();
    assert_eq!(part(&saved, "styles.xml"), styles);
    for _ in 0..2 {
        doc.blocks.push(Block::Break);
        doc.blocks.push(Block::Paragraph(Box::default()));
    }
    let pages = nosos_core::layout(&doc).unwrap();
    assert_eq!(pages.len(), 3);
    for (page, name) in pages.iter().zip(["header-first", "header-left", "header"]) {
        assert!(page.text.lines().any(|line| line == name), "{}", page.text);
        assert!(page.text.contains("footer"));
        assert!(page.lines[1].bounds.x > page.lines[0].bounds.x);
        assert!((page.lines[1].bounds.y - page.lines[0].bounds.y).abs() < 0.1);
    }
}

#[test]
fn title_even_and_odd_table_heights_are_local_to_their_pages() {
    let body = r#"<w:body><w:p><w:r><w:t>A</w:t><w:br w:type="page"/><w:t>B</w:t><w:br w:type="page"/><w:t>C</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="first" r:id="first"/><w:headerReference w:type="even" r:id="even"/><w:headerReference w:type="default" r:id="odd"/><w:titlePg/></w:sectPr></w:body>"#;
    let mut links = String::new();
    let mut parts = vec![
        ("word/document.xml", story("document", body)),
        (
            "word/settings.xml",
            story("settings", "<w:evenAndOddHeaders/>"),
        ),
    ];
    for (id, height, path) in [
        ("first", 30000, "word/first.xml"),
        ("even", 2400, "word/even.xml"),
        ("odd", 1400, "word/odd.xml"),
    ] {
        links.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{R}/header" Target="{id}.xml"/>"#
        ));
        parts.push((path,story("hdr",&format!(r#"<w:tbl><w:tr><w:trPr><w:trHeight w:val="{height}" w:hRule="exact"/></w:trPr><w:tc><w:tcPr><w:shd w:fill="663399"/></w:tcPr><w:p><w:r><w:t>{id}</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#))));
    }
    parts.push((
        "word/_rels/document.xml.rels",
        format!("<Relationships>{links}</Relationships>"),
    ));
    let doc = parse(&zip(&parts)).unwrap();
    let pages = nosos_core::layout(&doc).unwrap();
    assert_eq!(pages.len(), 3);
    for (page, label) in pages.iter().zip(["first", "even", "odd"]) {
        assert!(page.text.contains(label), "{}", page.text);
        let end = page.story_band(true).unwrap()[1];
        assert!(end < page.height * 0.55);
        assert!(page.lines.last().unwrap().bounds.y >= end - 0.1);
    }
    assert!(pages[0].story_band(true).unwrap()[1] > pages[1].story_band(true).unwrap()[1]);
    assert!(pages[1].story_band(true).unwrap()[1] > pages[2].story_band(true).unwrap()[1]);
}

#[test]
fn column_changes_are_undoable_and_patch_only_the_requested_section() {
    let bytes = report();
    let mut edit = EditSession::open(&bytes).unwrap();
    edit.set_columns(0..=0, 4, true, true).unwrap();
    assert!(edit.undo());
    assert!(!edit.section(0).column_separator);
    assert!(edit.redo());
    let saved = save(&edit);
    let section = &parse(&saved).unwrap().sections[0].1;
    assert_eq!(section.columns, Some(2));
    assert_eq!(section.rtl, Some(true));
    assert!(section.column_separator);
    assert!(section.column_sizes[0].0 > section.column_sizes[1].0);
    let last = |b: &[u8]| {
        part(b, "word/document.xml")
            .rsplit_once("<w:sectPr")
            .unwrap()
            .1
            .to_owned()
    };
    assert_eq!(last(&bytes), last(&saved));
}

#[test]
fn section_options_preserve_other_sections_and_restart_dynamic_fields() {
    let bytes = report();
    let mut edit = EditSession::open(&bytes).unwrap();
    edit.set_section_options(1, 2, Some("lowerRoman"), Some(1), "center")
        .unwrap();
    assert!(edit.undo());
    assert_eq!(edit.section(1).page_start, None);
    assert!(edit.redo());
    let saved = save(&edit);
    let xml = part(&saved, "word/document.xml");
    assert!(xml.contains(r#"<w:lnNumType w:countBy="5"/>"#));
    assert_eq!(
        xml.split_once("</w:sectPr>").unwrap().0,
        part(&bytes, "word/document.xml")
            .split_once("</w:sectPr>")
            .unwrap()
            .0
    );
    let doc = parse(&saved).unwrap();
    assert_eq!(doc.section.break_type(), "oddPage");
    assert_eq!(doc.section.vertical, "center");
    let mut layout = DocumentLayout::new(&doc, true).unwrap();
    layout.ensure_all(&doc).unwrap();
    assert_eq!(layout.pages().len(), 3);
    assert!(layout.pages()[1].text.is_empty());
    assert!(layout.pages()[2].text.contains("Page i of iii"));
}

#[test]
fn a_header_that_is_not_searched_to_its_end_stops_every_replacement() {
    let mut edit = EditSession::open(&report()).unwrap();
    let (text, revision) = (edit.full_text(), edit.revision());
    let file = save(&edit);
    let found = [TextMatch {
        at: (0, None),
        start: 0,
        end: 4,
    }];
    assert!(edit.can_replace(&found[0]));
    let plain = edit.replace_everywhere(&found, |_| Err("cut"), |_, _| "Item".into());
    assert_eq!(plain.err(), Some("cut"));
    let dressed = edit.replace_and_format(
        &found,
        |_| Err("cut"),
        |_, _| "Item".into(),
        |_, _, _| Ok(()),
    );
    assert_eq!(dressed.err(), Some("cut"));
    assert_eq!((edit.full_text(), edit.revision()), (text, revision));
    assert!(!edit.can_undo());
    assert_eq!(save(&edit), file);
    // The search that ends replaces, and sees the paragraph around a match.
    edit.replace_everywhere(
        &found,
        |_| Ok(vec![]),
        |text, range| {
            assert_eq!(&text[range.clone()], "Part");
            text[range.end..].trim().to_uppercase()
        },
    )
    .unwrap();
    assert!(edit.full_text().starts_with("ONE one"));
    assert!(edit.undo() && !edit.can_undo());
}

#[test]
fn deleting_a_section_boundary_is_undoable() {
    let mut edit = EditSession::open(&report()).unwrap();
    edit.set_section_options(1, 4, None, None, "top").unwrap();
    assert!(edit.document().sections.is_empty());
    assert!(edit.undo());
    assert_eq!(edit.document().sections.len(), 1);
    assert!(edit.redo());
    assert!(parse(&save(&edit)).unwrap().sections.is_empty());
}

#[test]
fn running_table_respects_hidden_text_visibility_on_each_page() {
    let table = r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Public</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>Private</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let bytes = with_parts(&[("word/header1.xml", story("hdr", table))]);
    let doc = parse(&bytes).unwrap();
    for (editing, reveal) in [(false, false), (true, false), (true, true)] {
        let mut layout = DocumentLayout::with_hidden(&doc, editing, reveal).unwrap();
        layout.ensure_all(&doc).unwrap();
        assert_eq!(layout.pages().len(), 2);
        for page in layout.pages() {
            assert!(page.text.contains("Public"));
            assert_eq!(page.text.contains("Private"), reveal);
        }
    }
}

// SPDX-License-Identifier: MPL-2.0
use nosos_core::{
    edit::EditSession,
    parse,
    write::{write_docx, write_odt},
    PageDesign, Watermark,
};

#[test]
fn page_design_history_and_formats() {
    let mut edit = EditSession::new_blank(true);
    let design = PageDesign {
        paper: Some([241, 242, 243]),
        border: Some([1, 2, 3]),
        watermark: Some(Watermark::Text("مسودة & <DRAFT>".into())),
    };
    edit.set_page_design(design.clone()).unwrap();
    assert!(edit.undo());
    assert_eq!(edit.document().design, PageDesign::default());
    assert!(edit.redo());
    for save in [write_docx, write_odt] {
        let mut reopened = parse(&save(edit.document()).unwrap()).unwrap();
        assert_eq!(reopened.design, design);
        reopened.design = PageDesign::default();
        assert_eq!(
            parse(&save(&reopened).unwrap()).unwrap().design,
            PageDesign::default()
        );
    }
}

#[test]
fn picture_replaces_text_and_stays_behind_every_page() {
    use nosos_core::{layout, Block, Item};
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.blocks.push(Block::Break);
    doc.blocks.push(doc.blocks[0].clone());
    doc.design.watermark = Some(Watermark::Text("DRAFT".into()));
    let data: std::sync::Arc<[u8]> = vec![
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4,
        0, 0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5,
        1, 1, 39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ]
    .into();
    for save in [write_docx, write_odt] {
        let mut opened = parse(&save(&doc).unwrap()).unwrap();
        opened.design.watermark = Some(Watermark::Picture(data.clone()));
        let reopened = parse(&save(&opened).unwrap()).unwrap();
        assert_eq!(reopened.design, opened.design);
        let pages = layout(&reopened).unwrap();
        assert!(pages.len() >= 2);
        for page in pages {
            assert!(matches!(page.items.first(),Some(Item::Image(_,Some(bytes))) if bytes==&data));
            assert!(!page.text.contains("DRAFT"));
        }
    }
}

#[test]
fn arabic_mark_is_vector_art_below_text_and_not_searchable() {
    use nosos_core::{layout, Item};
    let mut doc = EditSession::new_blank(true).document().clone();
    doc.design.watermark = Some(Watermark::Text("مسودة".into()));
    let page = layout(&doc).unwrap().remove(0);
    assert!(matches!(page.items.first(),Some(Item::Path{commands,..}) if !commands.is_empty()));
    assert!(!page.text.contains("مسودة"));
}

#[test]
fn word_header_has_the_builtin_watermark_identity() {
    use std::io::Read;
    let mut doc = EditSession::new_blank(false).document().clone();
    doc.design.watermark = Some(Watermark::Text("A & B".into()));
    let bytes = write_docx(&doc).unwrap();
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut header = String::new();
    zip.by_name("word/headerNososMark.xml")
        .unwrap()
        .read_to_string(&mut header)
        .unwrap();
    let xml = roxmltree::Document::parse(&header).unwrap();
    let shape = xml
        .descendants()
        .find(|n| n.tag_name().name() == "shape")
        .unwrap();
    assert!(shape
        .attribute("id")
        .unwrap()
        .starts_with("PowerPlusWaterMarkObject"));
    assert!(shape.attribute("style").unwrap().contains("z-index:-"));
}

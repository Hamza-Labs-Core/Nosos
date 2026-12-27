// SPDX-License-Identifier: MPL-2.0
use nosos_core::{
    edit::EditSession,
    properties::Properties,
    write::{write_docx, write_odt},
};
use std::io::{Cursor, Read};

fn part(bytes: &[u8], name: &str) -> String {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut value = String::new();
    archive
        .by_name(name)
        .unwrap()
        .read_to_string(&mut value)
        .unwrap();
    value
}

#[test]
fn edit_convert_and_scrub_properties_with_undo() {
    let props = Properties {
        title: "تقرير A & B".into(),
        author: "محررة Test".into(),
        subject: "فصل <1>".into(),
        keywords: "first, ثان".into(),
        comments: "سطر\nNext".into(),
        custom: [("رقم \"A\"".into(), "ABC ٣".into())].into(),
        ..Default::default()
    };
    let mut edit = EditSession::new_blank(true);
    edit.set_properties(props.clone()).unwrap();
    assert!(edit.is_dirty());
    assert!(edit.undo());
    assert_eq!(edit.document().properties, Properties::default());
    assert!(edit.redo());
    let docx = write_docx(edit.document()).unwrap();
    assert!(part(&docx, "_rels/.rels").contains("docProps/custom.xml"));
    assert!(part(&docx, "[Content_Types].xml").contains("/docProps/core.xml"));
    let mut current = EditSession::open(&docx).unwrap();
    for save in [write_odt, write_docx, write_docx] {
        current = EditSession::open(&save(current.document()).unwrap()).unwrap();
        assert_eq!(current.document().properties, props);
        assert_eq!(current.document().field_properties["author"], props.author);
        current.remove_personal_details().unwrap();
        let clean = EditSession::open(&save(current.document()).unwrap()).unwrap();
        assert!(clean.document().properties.author.is_empty());
        assert!(clean.document().properties.custom.is_empty());
        assert_eq!(clean.document().properties.title, props.title);
        assert!(current.undo());
    }
}

#[test]
fn scrub_removes_personal_values_from_all_serialized_parts() {
    let mut edit = EditSession::new_blank(false);
    let props = Properties {
        title: "مستند".into(),
        author: "First Writer".into(),
        last_modified_by: "Last Writer".into(),
        company: "Studio A".into(),
        manager: "Editor B".into(),
        revision: "17".into(),
        editing_time: "59".into(),
        custom: [("معرّف".into(), "Personal value".into())].into(),
        ..Default::default()
    };
    edit.set_properties(props).unwrap();
    for save in [write_docx, write_odt] {
        let source = save(edit.document()).unwrap();
        let mut copy = EditSession::open(&source).unwrap();
        let p = &copy.document().properties;
        assert_eq!(p.author, "First Writer");
        assert_eq!(p.last_modified_by, "Last Writer");
        assert_eq!(p.company, "Studio A");
        assert_eq!(p.manager, "Editor B");
        assert_eq!(p.revision, "17");
        assert!(matches!(p.editing_time.as_str(), "PT59M" | "59"));
        copy.remove_personal_details().unwrap();
        assert!(!copy.document().field_properties.contains_key("lastsavedby"));
        let saved = save(copy.document()).unwrap();
        let names: &[&str] = if copy.document().odt_origin.is_some() {
            &["meta.xml"]
        } else {
            &[
                "docProps/core.xml",
                "docProps/app.xml",
                "docProps/custom.xml",
            ]
        };
        for name in names {
            let raw = part(&saved, name);
            for removed in [
                "First Writer",
                "Last Writer",
                "Studio A",
                "Editor B",
                "Personal value",
                "TotalTime",
                "lastModifiedBy",
                "editing-duration",
                "editing-cycles",
                "revision>",
            ] {
                assert!(!raw.contains(removed), "{name}");
            }
        }
        let again = EditSession::open(&saved).unwrap();
        assert_eq!(
            again.document().properties,
            Properties {
                title: "مستند".into(),
                ..Default::default()
            }
        );
    }
}

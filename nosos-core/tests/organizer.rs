// SPDX-License-Identifier: MPL-2.0
//! The styles of a document and those of its template: compared, copied with
//! all that they need, renamed and deleted.
#[path = "support/rich.rs"]
mod rich;
use nosos_core::{
    edit::EditSession,
    organizer::{copy_styles, delete_style, file_styles, rename_style, FileStyle, FileStyleKind},
    write::write_docx,
};
use std::io::{Cursor, Read};

const TAKEN: &str = "style name already exists";
const BUILT_IN: &str = "built-in styles cannot be renamed or deleted";
const LINKED: &str = "the list of this style cannot be copied";
const BODY: &str = r#"<w:p><w:pPr><w:pStyle w:val="Own"/></w:pPr><w:r><w:rPr><w:rStyle w:val="Marked"/></w:rPr><w:t>text</w:t></w:r></w:p><w:p><w:pPr><w:pStyle w:val="Under"/></w:pPr><w:r><w:t>more</w:t></w:r></w:p>"#;
const STYLES: &str = r#"<w:docDefaults/><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:sz w:val="22"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Own"><w:name w:val="Own"/><w:basedOn w:val="Normal"/><w:rPr><w:b/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Under"><w:name w:val="Under"/><w:basedOn w:val="Own"/><w:next w:val="Own"/></w:style><w:style w:type="character" w:customStyle="1" w:styleId="Marked"><w:name w:val="Marked"/><w:rPr><w:i/></w:rPr></w:style>"#;
/// "Clause" needs three others and a list; "Own" is another one here, and the
/// name "Normal" has another id, as in the files of other languages.
const TEMPLATE: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="a"><w:name w:val="Normal"/><w:rPr><w:sz w:val="30"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Own"><w:name w:val="Own"/><w:basedOn w:val="a"/><w:rPr><w:u w:val="single"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Base"><w:name w:val="Clause base"/><w:basedOn w:val="a"/><w:rPr><w:color w:val="1F4E79"/></w:rPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Clause"><w:name w:val="بند العقد"/><w:basedOn w:val="Base"/><w:next w:val="After"/><w:link w:val="ClauseChar"/><w:pPr><w:numPr><w:numId w:val="7"/></w:numPr></w:pPr></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="After"><w:name w:val="After clause"/><w:basedOn w:val="a"/></w:style><w:style w:type="character" w:customStyle="1" w:styleId="ClauseChar"><w:name w:val="Clause letters"/><w:link w:val="Clause"/></w:style>"#;
const NUMBERING: &str = r#"<w:abstractNum w:abstractNumId="4"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:pStyle w:val="Clause"/><w:lvlText w:val="Clause %1"/><w:lvlJc w:val="left"/></w:lvl></w:abstractNum><w:num w:numId="7"><w:abstractNumId w:val="4"/></w:num>"#;

fn document() -> Vec<u8> {
    rich::docx(BODY, &[("styles", "styles", "styles", STYLES)])
}
fn template() -> Vec<u8> {
    rich::docx(
        "<w:p/>",
        &[
            ("styles", "styles", "styles", TEMPLATE),
            ("numbering", "numbering", "numbering", NUMBERING),
        ],
    )
}
fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut text = String::new();
    zip.by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    roxmltree::Document::parse(&text).unwrap();
    text
}
fn styles_of(edit: &EditSession) -> String {
    part(&write_docx(edit.document()).unwrap(), "word/styles.xml")
}
/// The style with this name, as the file has it.
fn style(xml: &str, name: &str) -> String {
    let tree = roxmltree::Document::parse(xml).unwrap();
    let mut all = tree.root_element().children();
    let own = all.find(|s| {
        s.children().any(|n| {
            let called = n.attributes().find(|a| a.name() == "val");
            n.tag_name().name() == "name" && called.is_some_and(|a| a.value() == name)
        })
    });
    xml[own.expect(name).range()].to_owned()
}
fn named<'a>(all: &'a [FileStyle], name: &str) -> &'a FileStyle {
    all.iter().find(|s| s.name == name).expect(name)
}
fn ids(all: &[&str]) -> Vec<String> {
    all.iter().map(|id| (*id).to_owned()).collect()
}
// The CI Open XML SDK validator reads these.
fn validate(edit: &EditSession, name: &str) {
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join(format!("organizer-{name}.docx"));
        std::fs::write(path, write_docx(edit.document()).unwrap()).unwrap();
    }
}

#[test]
fn two_files_are_compared() {
    let (own, other) = (
        file_styles(&document()).unwrap(),
        file_styles(&template()).unwrap(),
    );
    assert_eq!((own.len(), other.len()), (4, 6));
    assert_eq!(named(&own, "Marked").kind, FileStyleKind::Character);
    assert!(named(&own, "Own").custom && !named(&own, "Normal").custom);
    let (a, b) = (named(&own, "Normal"), named(&other, "Normal"));
    assert_ne!(a.id, b.id);
    assert!(a.is_called_as(b) && !a.looks_like(b) && a.looks_like(a));
    assert!(!a.is_called_as(named(&other, "Own")));
    // A file without styles has none, and what is no Word file is refused.
    assert!(file_styles(&rich::docx("<w:p/>", &[])).unwrap().is_empty());
    assert!(file_styles(b"text").is_err());
}

#[test]
fn a_style_comes_with_all_that_it_needs() {
    let mut edit = EditSession::open(&document()).unwrap();
    let before = styles_of(&edit);
    let count = edit
        .take_styles(&template(), &ids(&["Clause"]), false)
        .unwrap();
    // The usual style is here already and stays as it is.
    assert_eq!(count, 4);
    let after = styles_of(&edit);
    assert_eq!(style(&after, "Normal"), style(&before, "Normal"));
    assert_eq!(style(&after, "Own"), style(&before, "Own"));
    let clause = style(&after, "بند العقد");
    for part in [
        r#"<w:basedOn w:val="Base"/>"#,
        r#"<w:next w:val="After"/>"#,
        r#"<w:link w:val="ClauseChar"/>"#,
    ] {
        assert!(clause.contains(part), "{part} is not in {clause}");
    }
    assert!(style(&after, "Clause base").contains(r#"<w:basedOn w:val="Normal"/>"#));
    // Its list came along, with a number that this file has for it.
    let bytes = write_docx(edit.document()).unwrap();
    let lists = part(&bytes, "word/numbering.xml");
    assert!(lists.contains("Clause %1") && lists.contains(r#"<w:pStyle w:val="Clause"/>"#));
    let number = clause.split("<w:numId w:val=\"").nth(1).unwrap();
    let number = number.split('"').next().unwrap();
    assert!(lists.contains(&format!(r#"<w:num w:numId="{number}">"#)));
    assert_eq!(edit.full_text(), "text\nmore");
    validate(&edit, "copied");

    assert!(edit.undo());
    assert_eq!(styles_of(&edit), before);
    assert!(edit.redo());
    assert_eq!(styles_of(&edit), after);
}

#[test]
fn a_style_of_the_same_name_is_replaced_only_when_asked() {
    let mut edit = EditSession::open(&document()).unwrap();
    let before = styles_of(&edit);
    let own = ids(&["Own"]);
    assert_eq!(edit.take_styles(&template(), &own, false), Err(TAKEN));
    assert_eq!(styles_of(&edit), before);
    assert!(!edit.can_undo());
    assert_eq!(edit.take_styles(&template(), &own, true), Ok(1));
    let after = styles_of(&edit);
    let own = style(&after, "Own");
    assert!(own.contains(r#"<w:u w:val="single"/>"#) && !own.contains("<w:b/>"));
    assert!(own.contains(r#"<w:basedOn w:val="Normal"/>"#));
    // The usual one of the other file keeps the id and the place it has here.
    assert_eq!(edit.take_styles(&template(), &ids(&["a"]), true), Ok(1));
    let normal = style(&styles_of(&edit), "Normal");
    assert!(normal.contains(r#"w:styleId="Normal""#) && normal.contains(r#"w:default="1""#));
    assert!(normal.contains(r#"<w:sz w:val="30"/>"#));
    validate(&edit, "replaced");
    assert!(edit.take_styles(&template(), &ids(&["No"]), true).is_err());
    assert!(edit.take_styles(&template(), &[], true).is_err());
}

#[test]
fn styles_go_to_a_file_without_any() {
    let edit = EditSession::open(&document()).unwrap();
    let empty = rich::docx("<w:p/>", &[]);
    let next = edit.give_styles(&empty, &ids(&["Under"]), false).unwrap();
    let all = file_styles(&next).unwrap();
    assert_eq!(all.len(), 3);
    assert!(part(&next, "[Content_Types].xml").contains("/word/styles.xml"));
    assert!(EditSession::open(&next).is_ok());
    // The file it was copied from is not touched.
    assert!(!edit.can_undo());
}

#[test]
fn a_list_that_needs_more_than_itself_is_refused() {
    let with = |old: &str, new: &str| {
        let list: &'static str = NUMBERING.replace(old, new).leak();
        assert_ne!(list, NUMBERING);
        rich::docx(
            "<w:p/>",
            &[
                ("styles", "styles", "styles", TEMPLATE),
                ("numbering", "numbering", "numbering", list),
            ],
        )
    };
    let kind = r#"<w:multiLevelType w:val="singleLevel"/>"#;
    let text = r#"<w:lvlText w:val="Clause %1"/>"#;
    let number = r#"<w:abstractNumId w:val="4"/>"#;
    let picture = r#"<w:lvlPicBulletId w:val="0"/>"#;
    let own = format!(
        r#"{number}<w:lvlOverride w:ilvl="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/>{picture}</w:lvl></w:lvlOverride>"#
    );
    for (what, from) in [
        (
            "another style defines it",
            with(kind, &format!(r#"{kind}<w:numStyleLink w:val="Listed"/>"#)),
        ),
        (
            "it defines a style of lists",
            with(kind, &format!(r#"{kind}<w:styleLink w:val="Listed"/>"#)),
        ),
        (
            "a picture is its bullet",
            with(text, &format!("{text}{picture}")),
        ),
        ("one level has a picture", with(number, &own)),
    ] {
        let clause = ids(&["Clause"]);
        let mut edit = EditSession::open(&document()).unwrap();
        let before = write_docx(edit.document()).unwrap();
        for replace in [false, true] {
            assert_eq!(
                edit.take_styles(&from, &clause, replace),
                Err(LINKED),
                "{what}"
            );
            let given = copy_styles(&document(), &from, &clause, replace);
            assert_eq!(given.err(), Some(LINKED), "{what}");
            let other = EditSession::open(&from).unwrap();
            let given = other.give_styles(&document(), &clause, replace);
            assert_eq!(given.err(), Some(LINKED), "{what}");
        }
        // One among others stops them all, and nothing is half done.
        let some = ids(&["Own", "Clause"]);
        assert_eq!(edit.take_styles(&from, &some, true), Err(LINKED), "{what}");
        assert_eq!(write_docx(edit.document()).unwrap(), before, "{what}");
        assert!(!edit.can_undo(), "{what}");
        // A style without a list still comes over.
        assert_eq!(edit.take_styles(&from, &ids(&["Own"]), true), Ok(1));
    }
}

#[test]
fn a_style_without_anything_in_it_gets_a_name() {
    let styles: &'static str =
        format!(r#"{STYLES}<w:style w:type="paragraph" w:customStyle="1" w:styleId="Bare"/>"#)
            .leak();
    let file = rich::docx(BODY, &[("styles", "styles", "styles", styles)]);
    let named = rename_style(&file, "Bare", "نص & أكثر").unwrap();
    let xml = part(&named, "word/styles.xml");
    let own = style(&xml, "نص & أكثر");
    assert!(own.contains(r#"w:styleId="Bare""#), "{own}");
    assert!(own.ends_with("</w:style>"), "{own}");
    assert_eq!(xml.matches("<w:style ").count(), 5);
    // The others are as they were, and the file opens.
    assert!(xml.contains(STYLES), "{xml}");
    let all = file_styles(&named).unwrap();
    assert!(all.iter().any(|s| s.id == "Bare" && s.name == "نص & أكثر"));
    let edit = EditSession::open(&named).unwrap();
    assert_eq!(edit.full_text(), "text\nmore");
    validate(&edit, "named");
}

#[test]
fn a_circle_of_styles_is_refused() {
    const LOOP: &str = r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="A"><w:name w:val="A"/><w:basedOn w:val="B"/></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="B"><w:name w:val="B"/><w:basedOn w:val="A"/></w:style>"#;
    let from = rich::docx("<w:p/>", &[("styles", "styles", "styles", LOOP)]);
    assert_eq!(
        copy_styles(&document(), &from, &ids(&["A"]), false).err(),
        Some("style inheritance cycle")
    );
}

#[test]
fn a_style_gets_another_name() {
    let mut edit = EditSession::open(&document()).unwrap();
    let before = styles_of(&edit);
    edit.rename_file_style("Own", " نص <1> & \"2\" ").unwrap();
    let all = edit.organized_styles().unwrap();
    assert_eq!(named(&all, "نص <1> & \"2\"").id, "Own");
    assert_eq!(edit.rename_file_style("Under", "marked"), Err(TAKEN));
    assert_eq!(edit.rename_file_style("Normal", "Mine"), Err(BUILT_IN));
    assert!(edit.rename_file_style("Under", "  ").is_err());
    assert!(rename_style(&document(), "No", "Mine").is_err());
    assert!(edit.undo());
    assert_eq!(styles_of(&edit), before);
}

#[test]
fn a_deleted_style_leaves_the_text_and_the_others() {
    let mut edit = EditSession::open(&document()).unwrap();
    edit.delete_file_style("Own").unwrap();
    let after = styles_of(&edit);
    let under = style(&after, "Under");
    // It goes on from what the deleted one was based on.
    assert!(under.contains(r#"<w:basedOn w:val="Normal"/>"#) && !under.contains("<w:next"));
    let main = part(&write_docx(edit.document()).unwrap(), "word/document.xml");
    assert!(!main.contains(r#"w:val="Own""#));
    assert!(main.contains(r#"<w:rStyle w:val="Marked"/>"#));
    assert_eq!(edit.full_text(), "text\nmore");
    validate(&edit, "deleted");
    assert_eq!(edit.delete_file_style("Normal"), Err(BUILT_IN));
    assert!(delete_style(&document(), "No").is_err());
    assert!(edit.undo());
    let main = part(&write_docx(edit.document()).unwrap(), "word/document.xml");
    assert!(main.contains(r#"<w:pStyle w:val="Own"/>"#));
}

#[test]
fn a_template_is_attached_and_taken_off() {
    let mut edit = EditSession::open(&document()).unwrap();
    assert_eq!(edit.attached_template(), None);
    for path in [r"C:\My files\قالب #1 100%.dotx", "/home/a b/letter.dotx"] {
        edit.attach_template(Some(path)).unwrap();
        let bytes = write_docx(edit.document()).unwrap();
        let saved = EditSession::open(&bytes).unwrap();
        assert_eq!(saved.attached_template().as_deref(), Some(path));
        let rels = part(&bytes, "word/_rels/settings.xml.rels");
        assert_eq!(rels.matches("/attachedTemplate").count(), 1);
        assert!(rels.contains(r#"TargetMode="External""#));
        assert_eq!(
            part(&bytes, "word/settings.xml")
                .matches("attachedTemplate")
                .count(),
            1
        );
    }
    validate(&edit, "attached");
    edit.attach_template(None).unwrap();
    assert_eq!(edit.attached_template(), None);
    assert!(edit.undo());
    assert!(edit.attached_template().is_some());
    assert!(edit.attach_template(Some("")).is_err());
    assert!(edit.attach_template(Some("a\nb")).is_err());
}

#[test]
fn a_document_of_another_format_has_no_organizer() {
    let mut edit = EditSession::new_blank(false);
    let odt = nosos_core::write::write_odt(edit.document()).unwrap();
    let mut open = EditSession::from_document(nosos_core::parse(&odt).unwrap());
    assert_eq!(
        open.take_styles(&template(), &ids(&["Clause"]), false),
        Err("styles require DOCX")
    );
    // A new document gets styles as one that was opened does.
    assert_eq!(
        edit.take_styles(&template(), &ids(&["Clause"]), false),
        Ok(4)
    );
}

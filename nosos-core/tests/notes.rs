// SPDX-License-Identifier: MPL-2.0
//! Footnotes and endnotes of several paragraphs: read, changed in the files
//! that others wrote, written here, saved in both formats and laid out.
#[path = "support/rich.rs"]
mod rich;
use nosos_core::{
    edit::{DocPos, EditSession},
    layout, parse,
    write::{write_docx, write_odt},
};
use std::io::{Cursor, Read, Write};

const NOTE: &str = r#"<w:KIND w:id="2"><w:p><w:pPr><w:spacing w:after="40"/></w:pPr><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:KINDRef/></w:r><w:r><w:t xml:space="preserve"> First </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r></w:p><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:rPr><w:i/></w:rPr><w:t>Second</w:t></w:r></w:p></w:KIND><w:KIND w:id="3"><w:p><w:r><w:t>another</w:t></w:r></w:p></w:KIND>"#;

fn part(edit: &EditSession, name: &str) -> String {
    let bytes = write_docx(edit.document()).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut text = String::new();
    zip.by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    roxmltree::Document::parse(&text).unwrap();
    text
}
fn reopened(edit: &EditSession) -> EditSession {
    EditSession::open(&write_docx(edit.document()).unwrap()).unwrap()
}
// The CI Open XML SDK validator reads these.
fn validate(edit: &EditSession, name: &str) {
    if let Some(folder) = std::env::var_os("NOSOS_PACKAGES") {
        std::fs::create_dir_all(&folder).unwrap();
        let path = std::path::Path::new(&folder).join(format!("notes-{name}.docx"));
        std::fs::write(path, write_docx(edit.document()).unwrap()).unwrap();
    }
}
/// The text of the note whose mark is the first thing after four letters.
fn noted(edit: &EditSession) -> String {
    edit.note_at((0, None), 4).unwrap().1
}

#[test]
fn a_note_of_another_program_is_changed_where_it_differs() {
    for (kind, id, body) in [
        ("footnote", "2", rich::FOOTNOTE),
        ("endnote", "end:2", rich::ENDNOTE),
    ] {
        let inner: &'static str = Box::leak(NOTE.replace("KIND", kind).into_boxed_str());
        let name: &'static str = if kind == "footnote" {
            "footnotes"
        } else {
            "endnotes"
        };
        let file = rich::docx(body, &[(name, name, name, inner)]);
        let mut edit = EditSession::open(&file).unwrap();
        let path = format!("word/{name}.xml");
        let before = part(&edit, &path);
        assert_eq!(edit.note_text(id).unwrap(), "First bold\nSecond");
        // The mark is after the five letters of the text.
        let (found, text) = edit.note_at((0, None), 5).unwrap();
        assert_eq!((&*found, &*text), (id, "First bold\nSecond"));
        assert!(edit.note_at((0, None), 1).is_none());

        edit.set_note(id, "First new bold\nSecond\nThird").unwrap();
        let after = part(&edit, &path);
        for kept in [
            r#"<w:spacing w:after="40"/>"#,
            "<w:rPr><w:b/></w:rPr><w:t>bold</w:t>",
            "<w:rPr><w:i/></w:rPr><w:t>Second</w:t>",
            "<w:t>another</w:t>",
        ] {
            assert!(after.contains(kept), "{kept} is not in {after}");
        }
        // The new paragraph goes on in the look of the one before.
        assert_eq!(after.matches(r#"<w:jc w:val="center"/>"#).count(), 2);
        assert_eq!(after.matches("<w:i/>").count(), 2);
        assert_eq!(after.matches(&format!("<w:{kind}Ref/>")).count(), 1);
        let saved = reopened(&edit);
        assert_eq!(
            saved.note_text(id).unwrap(),
            "First new bold\nSecond\nThird"
        );
        validate(&edit, kind);

        // Two paragraphs that become one, as Backspace does it.
        edit.set_note(id, "First new boldSecond").unwrap();
        assert_eq!(
            reopened(&edit).note_text(id).unwrap(),
            "First new boldSecond"
        );
        assert!(edit.undo() && edit.undo());
        assert_eq!(part(&edit, &path), before);
        assert!(!edit.undo());
        assert!(edit.redo());
        assert_eq!(edit.note_text(id).unwrap(), "First new bold\nSecond\nThird");
        // The same text is no change, and no text is no note.
        edit.set_note(id, "First new bold\nSecond\nThird").unwrap();
        assert!(edit.redo());
        assert!(edit.set_note(id, " \n ").is_err());
        assert!(edit.set_note("99", "text").is_err());
    }
}

/// The file with data that its controls can be bound to.
fn with_data(bytes: &[u8], data: &str) -> Vec<u8> {
    const NAMES: &str = r#"<ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID="{ABC}"/>"#;
    let mut source = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut all = vec![
        ("customXml/itemProps1.xml".to_owned(), NAMES.into()),
        ("customXml/item1.xml".to_owned(), data.into()),
    ];
    for i in 0..source.len() {
        let mut part = source.by_index(i).unwrap();
        let mut own: Vec<u8> = vec![];
        part.read_to_end(&mut own).unwrap();
        all.push((part.name().unwrap().into_owned(), own));
    }
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, own) in all {
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&own).unwrap();
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn text_typed_over_a_prompt_in_a_note_goes_to_its_data() {
    const EMPTY: &str = r#"<form xmlns="urn:test" note=""><answer></answer></form>"#;
    // The notes written here have a style of their own, and are saved in
    // another way than those of other programs.
    const OWN: &str = r#"<w:pPr><w:pStyle w:val="NososFootnote"/></w:pPr>"#;
    const TYPED: &str = "نعم & no";
    for (kind, name, id, body, look) in [
        ("footnote", "footnotes", "2", rich::FOOTNOTE, ""),
        ("endnote", "endnotes", "end:2", rich::ENDNOTE, ""),
        ("footnote", "footnotes", "2", rich::FOOTNOTE, OWN),
    ] {
        for numbered in [false, true] {
            let what = format!("{kind} {look} {numbered}");
            let note = |id: usize, path: &str, words: &str| {
                let number = if numbered {
                    format!(r#"<w:id w:val="7{id}"/>"#)
                } else {
                    String::new()
                };
                let tab = if look.is_empty() {
                    ""
                } else {
                    "<w:r><w:tab/></w:r>"
                };
                format!(
                    r#"<w:{kind} w:id="{id}"><w:p>{look}<w:r><w:{kind}Ref/></w:r>{tab}<w:sdt><w:sdtPr>{number}<w:showingPlcHdr/><w:dataBinding w:prefixMappings="xmlns:t='urn:test'" w:xpath="{path}" w:storeItemID="{{ABC}}"/><w:text/></w:sdtPr><w:sdtContent><w:r><w:t>{words}</w:t></w:r></w:sdtContent></w:sdt></w:p></w:{kind}>"#
                )
            };
            let inner = note(2, "/t:form[1]/t:answer[1]", "Your name")
                + &note(3, "/t:form[1]/@note", "Your city");
            let inner: &'static str = Box::leak(inner.into_boxed_str());
            let body = format!("{body}{}", body.replace(r#"w:id="2""#, r#"w:id="3""#));
            let file = with_data(&rich::docx(&body, &[(name, name, name, inner)]), EMPTY);
            let mut edit = EditSession::open(&file).unwrap();
            let path = format!("word/{name}.xml");
            let prompts = |edit: &EditSession| -> Vec<bool> {
                let notes = part(edit, &path);
                let controls = notes.split("<w:sdt>").skip(1);
                controls.map(|c| c.contains("<w:showingPlcHdr/>")).collect()
            };
            assert_eq!(edit.note_text(id).unwrap(), "Your name", "{what}");
            assert_eq!(prompts(&edit), [true, true], "{what}");

            if look.is_empty() {
                edit.set_note(id, TYPED).unwrap();
            } else {
                edit.footnote(DocPos::new(0, 5), TYPED, true).unwrap();
            }
            for edit in [&edit, &reopened(&edit)] {
                assert_eq!(edit.note_text(id).unwrap(), TYPED, "{what}");
                assert_eq!(prompts(edit), [false, true], "{what}");
                let data = part(edit, "customXml/item1.xml");
                let now = EMPTY.replace("<answer>", "<answer>نعم &amp; no");
                assert_eq!(data, now, "{what}");
            }
            assert!(edit.undo());
            assert_eq!(prompts(&edit), [true, true], "{what}");
            assert_eq!(part(&edit, "customXml/item1.xml"), EMPTY, "{what}");
        }
    }
}

/// What each control of a part says, and whether that is a prompt.
fn controls_of(edit: &EditSession, path: &str) -> Vec<(String, bool)> {
    let notes = part(edit, path);
    let tree = roxmltree::Document::parse(&notes).unwrap();
    let controls = tree.descendants().filter(|n| n.tag_name().name() == "sdt");
    controls
        .map(|control| {
            let all = control.descendants();
            let words = all.filter(|n| n.tag_name().name() == "t");
            let words = words.filter_map(|n| n.text()).collect();
            let mut all = control.descendants();
            (words, all.any(|n| n.tag_name().name() == "showingPlcHdr"))
        })
        .collect()
}

const ANSWERS: &str = r#"<form xmlns="urn:test" note="Sam"><answer></answer></form>"#;
/// The notes of other programs, and one written here: its kind, its part, its
/// id and the text with its mark.
const PLACES: [(&str, &str, &str, &str, bool); 3] = [
    ("footnote", "footnotes", "2", rich::FOOTNOTE, false),
    ("endnote", "endnotes", "end:2", rich::ENDNOTE, false),
    ("footnote", "footnotes", "2", rich::FOOTNOTE, true),
];
/// A run with this text, or none.
fn words(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    format!(
        r#"<w:r><w:rPr><w:sz w:val="20"/><w:szCs w:val="20"/></w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#
    )
}
/// A control that shows this data of the file, and a prompt when it has none.
fn bound(path: &str, text: &str, asks: bool) -> String {
    let (mark, style) = if asks {
        (
            "<w:showingPlcHdr/>",
            r#"<w:rPr><w:rStyle w:val="PlaceholderText"/>"#,
        )
    } else {
        ("", "<w:rPr>")
    };
    let text = words(text).replace("<w:rPr>", style);
    format!(
        r#"<w:sdt><w:sdtPr>{mark}<w:dataBinding w:prefixMappings="xmlns:t='urn:test'" w:xpath="/t:form[1]/{path}" w:storeItemID="{{ABC}}"/><w:text/></w:sdtPr><w:sdtContent>{text}</w:sdtContent></w:sdt>"#
    )
}
/// The same with elements without text in it, as other programs leave them.
fn hollow(control: &str) -> String {
    let none = "<w:r><w:t/></w:r>".repeat(2);
    control
        .replace("<w:sdtContent>", &format!("<w:sdtContent>{none}"))
        .replace("</w:sdtContent>", &format!("{none}</w:sdtContent>"))
}
/// A file with a note in one of the [`PLACES`] that says this.
fn with_note(place: usize, inner: &str) -> EditSession {
    let (kind, name, _, body, own) = PLACES[place];
    let (look, tab) = if own {
        (
            r#"<w:pPr><w:pStyle w:val="NososFootnote"/></w:pPr>"#,
            "<w:r><w:tab/></w:r>",
        )
    } else {
        ("", "")
    };
    let inner = format!(
        r#"<w:{kind} w:id="2"><w:p>{look}<w:r><w:{kind}Ref/></w:r>{tab}{inner}</w:p></w:{kind}>"#
    );
    let inner: &'static str = Box::leak(inner.into_boxed_str());
    let file = with_data(&rich::docx(body, &[(name, name, name, inner)]), ANSWERS);
    EditSession::open(&file).unwrap()
}
/// Give that note this text, and look at it here and in the saved file: what
/// its controls say, whether they are prompts, and the first of the answers.
fn give(edit: &mut EditSession, place: usize, typed: &str, now: &[(&str, bool)], answer: &str) {
    let (kind, name, id, _, own) = PLACES[place];
    let path = format!("word/{name}.xml");
    let controls = |edit: &EditSession| controls_of(edit, &path);
    let data = |edit: &EditSession| part(edit, "customXml/item1.xml");
    let what = format!("{kind} {own} {typed}");
    let (old, before) = (edit.note_text(id).unwrap(), controls(edit));
    let prompts = part(edit, &path).matches("PlaceholderText").count();

    if own {
        edit.footnote(DocPos::new(0, 5), typed, true).unwrap();
    } else {
        edit.set_note(id, typed).unwrap();
    }
    let now: Vec<_> = now.iter().map(|(s, asks)| (s.to_string(), *asks)).collect();
    for edit in [&*edit, &reopened(edit)] {
        assert_eq!(edit.note_text(id).unwrap(), typed, "{what}");
        assert_eq!(controls(edit), now, "{what}");
        let stored = ANSWERS.replace("<answer>", &format!("<answer>{answer}"));
        assert_eq!(data(edit), stored, "{what}");
        // Text beside a prompt does not look like one.
        let styled = part(edit, &path).matches("PlaceholderText").count();
        assert_eq!(styled, prompts, "{what}");
    }
    assert!(edit.undo());
    assert_eq!(edit.note_text(id).unwrap(), old, "{what}");
    assert_eq!(controls(edit), before, "{what}");
    assert_eq!(data(edit), ANSWERS, "{what}");
}

#[test]
fn text_typed_over_a_prompt_after_other_words_of_a_note_goes_into_the_control() {
    for place in 0..PLACES.len() {
        for (before, after, typed, held) in [
            // Over all of the prompt, over some of it, and all of it gone.
            ("Name: ", " please", "Name: Sam please", "Sam"),
            (
                "Name: ",
                " please",
                "Name: Your friend please",
                "Your friend",
            ),
            ("Name: ", " please", "Name:  please", ""),
            // In the middle of it.
            ("Name: ", "", "Name: Your own name", "Your own name"),
        ] {
            let prompt = bound("t:answer[1]", "Your name", true);
            let mut edit = with_note(place, &(words(before) + &prompt + &words(after)));
            give(&mut edit, place, typed, &[(held, false)], held);
        }
    }
}

#[test]
fn text_typed_beside_a_prompt_of_a_note_leaves_it_a_prompt() {
    for place in 0..PLACES.len() {
        for (before, after, typed) in [
            ("Name: ", " please", "Name: Dr Your name please"),
            ("Name: ", " please", "Who: Your name please"),
            // Right after it, with other words there and at the end.
            ("Name: ", " please", "Name: Your name, please"),
            ("Name: ", " please", "Name: Your name!"),
            ("Name: ", "", "Name: Your name?"),
            ("", "", "Your name!"),
            // Right before it, at the beginning.
            ("", "", "*Your name"),
            ("", " please", "*Your name please"),
            // What is new, or gone, begins with the same letter.
            ("Name: ", " please", "Name: Yes, Your name please"),
            ("", "", "Yes, Your name"),
            ("Y: ", "", "Your name"),
        ] {
            let prompt = bound("t:answer[1]", "Your name", true);
            for prompt in [hollow(&prompt), prompt] {
                let mut edit = with_note(place, &(words(before) + &prompt + &words(after)));
                give(&mut edit, place, typed, &[("Your name", true)], "");
            }
        }
    }
}

#[test]
fn text_typed_over_words_beside_an_empty_prompt_of_a_note_leaves_it_empty() {
    const TAB: &str = "<w:r><w:tab/></w:r>";
    for place in 0..PLACES.len() {
        let empty = bound("t:answer[1]", "-", true).replace(">-<", "><");
        let inner = words("To") + TAB + &empty + TAB + &words("Sam");
        let mut edit = with_note(place, &inner);
        give(&mut edit, place, "To: Sam", &[("", true)], "");
    }
}

/// Text is only kept out of an answer when another control is right there.
#[test]
fn text_typed_at_the_end_of_an_answer_in_a_note_goes_on_with_it() {
    for place in 0..PLACES.len() {
        let inner = words("Name: ") + &bound("t:answer[1]", "Sam", false) + &words(" please");
        let mut edit = with_note(place, &inner);
        let now = [("Samuel", false)];
        give(&mut edit, place, "Name: Samuel please", &now, "Samuel");
    }
}

#[test]
fn text_typed_between_two_controls_of_a_note_changes_neither() {
    for place in 0..PLACES.len() {
        for (first, next, typed) in [
            (("Your name", true), ("Sam", false), "Your name, Sam"),
            (("Sam", false), ("Your name", true), "Sam, Your name"),
            (("Sam", false), ("Kim", false), "Sam, Kim"),
            (
                ("Your name", true),
                ("Your town", true),
                "Your name, Your town",
            ),
            // What is new begins or ends with the letters of one of them.
            (
                ("Your name", true),
                ("Your town", true),
                "Your nameYes Your town",
            ),
            (("Your name", true), ("Sam", false), "Your nameSir Sam"),
            (("Sam", false), ("Your name", true), "Sam am Your name"),
            (("Sam", false), ("Kim", false), "SamKit Kim"),
            (("Sam", false), ("a", false), "Samaa"),
        ] {
            let one = bound("t:answer[1]", first.0, first.1);
            let two = bound("@note", next.0, next.1);
            for inner in [
                format!("{one}{two}"),
                format!("{one}{}", hollow(&two)),
                format!("{}{two}", hollow(&one)),
                format!("{}{}", hollow(&one), hollow(&two)),
            ] {
                // Alone, and with other words around them.
                let mut edit = with_note(place, &inner);
                give(&mut edit, place, typed, &[first, next], "");
                let mut edit = with_note(place, &(words("To ") + &inner + &words(".")));
                let typed = format!("To {typed}.");
                give(&mut edit, place, &typed, &[first, next], "");
            }
        }
    }
}

#[test]
fn what_is_more_than_text_is_not_lost_from_a_note() {
    const INNER: &str = r#"<w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> See</w:t></w:r></w:p><w:p><m:oMath><m:r><m:t>x</m:t></m:r></m:oMath></w:p><w:p><w:r><w:t>End</w:t></w:r></w:p></w:footnote>"#;
    let file = rich::docx(
        rich::FOOTNOTE,
        &[("footnotes", "footnotes", "footnotes", INNER)],
    );
    let mut edit = EditSession::open(&file).unwrap();
    let before = part(&edit, "word/footnotes.xml");
    assert!(edit.set_note("2", "See").is_err());
    assert_eq!(part(&edit, "word/footnotes.xml"), before);
    assert!(!edit.can_undo());
}

#[test]
fn a_mark_of_its_own_goes_with_the_note_to_the_other_kind() {
    const MARKED: &str = r#"<w:p><w:r><w:t>noted</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:customMarkFollows="1" w:id="2"/><w:t>*</w:t></w:r></w:p>"#;
    let mut edit = EditSession::open(&rich::docx(MARKED, &[rich::FOOTNOTES_PART])).unwrap();
    edit.convert_notes(false, None).unwrap();
    for (from_end, now, gone) in [
        (true, "endnote", "footnote"),
        (false, "footnote", "endnote"),
    ] {
        let main = part(&edit, "word/document.xml");
        let at = main.find(&format!("<w:{now}Reference")).expect(now);
        let reference = &main[at..at + main[at..].find('>').unwrap() + 1];
        assert!(
            reference.contains(r#" w:customMarkFollows="1""#) && reference.contains(" w:id="),
            "{reference}"
        );
        assert_eq!(reference.matches("w:id=").count(), 1, "{reference}");
        // The mark is still the text right after it.
        assert!(main[at..].starts_with(&format!("{reference}<w:t>*</w:t>")));
        assert!(!main.contains(&format!("<w:{gone}Reference")));
        let notes = part(&edit, &format!("word/{now}s.xml"));
        assert!(notes.contains("canary footnote"), "{notes}");
        assert!(reopened(&edit).full_text().ends_with('*'));
        validate(&edit, &format!("own-mark-{now}"));
        if from_end {
            edit.convert_notes(from_end, None).unwrap();
        }
    }
    assert!(edit.undo());
    assert!(edit.undo());
    assert!(part(&edit, "word/document.xml").contains(MARKED));
}

#[test]
fn a_note_written_here_has_its_paragraphs_in_both_formats() {
    for (rtl, first, next) in [
        (false, "one\ntwo & <2>", "one\nmiddle\ntwo & <2>"),
        (true, "أول\nثان", "أول\nوسط\nثان"),
    ] {
        let mut edit = EditSession::new_blank(rtl);
        edit.insert_text(DocPos::default(), "Text", None, false)
            .unwrap();
        // What is pasted may have the line ends of any system.
        let pasted = first.replace('\n', "\r\n");
        edit.footnote(DocPos::new(0, 4), &pasted, false).unwrap();
        assert_eq!(noted(&edit), first);
        assert_eq!(edit.document().footnotes.len(), 2);
        // Only the first paragraph has the number.
        let label = |i: usize| edit.document().footnotes[i].runs[0].text.trim().to_owned();
        assert!(!label(0).is_empty() && label(1).is_empty());

        let mut word = reopened(&edit);
        assert_eq!(noted(&word), first);
        validate(&word, if rtl { "arabic" } else { "english" });
        let id = word.note_at((0, None), 4).unwrap().0;
        word.set_note(&id, next).unwrap();
        assert_eq!(noted(&reopened(&word)), next);
        assert!(word.undo());
        assert_eq!(noted(&word), first);

        let odt = write_odt(edit.document()).unwrap();
        let mut open = EditSession::from_document(parse(&odt).unwrap());
        assert_eq!(noted(&open), first);
        let id = open.note_at((0, None), 4).unwrap().0;
        open.set_note(&id, next).unwrap();
        assert_eq!(noted(&open), next);
        let odt = write_odt(open.document()).unwrap();
        assert_eq!(
            noted(&EditSession::from_document(parse(&odt).unwrap())),
            next
        );
        assert!(open.undo());
        assert_eq!(noted(&open), first);
        assert!(open.redo());
        assert_eq!(noted(&open), next);

        assert!(edit.undo());
        assert_eq!(edit.full_text(), "Text");
        assert!(edit.document().footnotes.is_empty());
    }
}

#[test]
fn typing_goes_on_after_the_mark_of_a_new_footnote() {
    for (rtl, word, more) in [(false, "Text", " more"), (true, "نص", " آخر")] {
        let mut edit = EditSession::new_blank(rtl);
        edit.insert_text(DocPos::default(), word, None, false)
            .unwrap();
        let mut at = DocPos::new(0, word.len());
        // The tenth mark has two digits.
        for i in 1..=10 {
            let next = edit.footnote(at, "note", false).unwrap();
            assert_eq!(next.block, 0);
            assert_eq!(next.offset, edit.paragraph_text(0).unwrap().len(), "{i}");
            assert!(next.offset > at.offset);
            edit.insert_text(next, more, None, false).unwrap();
            at = DocPos::new(0, next.offset + more.len());
        }
        let text = edit.paragraph_text(0).unwrap();
        assert!(text.starts_with(word) && text.ends_with(more), "{text}");
        assert_eq!(text.matches(more).count(), 10, "{text}");
        assert!(!text.contains(&more.repeat(2)), "{text}");
        // A changed note leaves the caret where it was.
        let mark = DocPos::new(0, word.len());
        assert_eq!(edit.footnote(mark, "other", true).unwrap(), mark);
    }
}

#[test]
fn an_endnote_written_here_has_its_paragraphs() {
    let mut edit = EditSession::new_blank(true);
    edit.insert_text(DocPos::default(), "Text", None, false)
        .unwrap();
    edit.insert_note(DocPos::new(0, 4), true, "أول\nثان")
        .unwrap();
    assert_eq!(noted(&edit), "أول\nثان");
    let notes = part(&edit, "word/endnotes.xml");
    assert_eq!(notes.matches("<w:endnoteRef/>").count(), 1);
    assert_eq!(notes.matches("<w:p><w:pPr><w:bidi/></w:pPr>").count(), 2);
    let id = edit.note_at((0, None), 4).unwrap().0;
    assert!(id.starts_with("end:"));
    edit.set_note(&id, "أول\nثان\nثالث").unwrap();
    validate(&edit, "arabic-endnote");
    assert_eq!(noted(&reopened(&edit)), "أول\nثان\nثالث");
    assert!(edit.undo() && edit.undo());
    assert_eq!(edit.full_text(), "Text");
}

#[test]
fn a_page_shows_every_paragraph_of_its_notes() {
    let lines: Vec<String> = (1..=12).map(|i| format!("line{i}end")).collect();
    let text = lines.join("\n");
    for end in [false, true] {
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::default(), "Text", None, false)
            .unwrap();
        edit.insert_note(DocPos::new(0, 4), end, &text).unwrap();
        for doc in [edit.document(), reopened(&edit).document()] {
            let pages = layout(doc).unwrap();
            let all: String = pages.iter().map(|p| p.text.as_str()).collect();
            for line in &lines {
                assert_eq!(all.matches(line.as_str()).count(), 1, "{line} in {all}");
            }
        }
    }
    // The same for one that is not saved yet.
    let mut edit = EditSession::new_blank(false);
    edit.insert_text(DocPos::default(), "Text", None, false)
        .unwrap();
    edit.footnote(DocPos::new(0, 4), &text, false).unwrap();
    let pages = layout(edit.document()).unwrap();
    assert!(lines.iter().all(|line| pages[0].text.contains(line)));
}

// SPDX-License-Identifier: MPL-2.0
use nosos_slint::{
    nosos_core::{edit::EditSession, Block},
    EditorController, EditorWindow,
};
use slint::{ComponentHandle, Model};

#[test]
fn bilingual_commands_and_template_copy() {
    i_slint_backend_testing::init_no_event_loop();
    for rtl in [false, true] {
        let ui = EditorWindow::new().unwrap();
        ui.set_ui_rtl(rtl);
        let editor = EditorController::new(EditSession::new_blank(rtl), None)
            .unwrap()
            .attach(&ui);
        ui.show().unwrap();
        let send = |name: &str, arg: &str| ui.invoke_dispatch(name.into(), arg.into());
        send("highlight-colors", "");
        assert_eq!(ui.get_dialog(), "highlight-colors");
        send("cancel", "");
        send("templates", "");
        assert_eq!(ui.get_dialog(), "templates");
        send("template", if rtl { "ar2" } else { "en2" });
        assert_eq!(ui.get_dialog(), "");
        assert!(ui.get_state().dirty && !ui.get_state().stored);
        assert!(editor
            .borrow()
            .session()
            .document()
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Table(_))));
        send("save", "");
        assert_eq!(ui.get_dialog(), "save");
        ui.hide().unwrap();
    }
}

#[test]
fn command_ids_index_their_actions_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = EditorWindow::new().unwrap();
    ui.show().unwrap();
    for arabic in [false, true] {
        ui.set_ui_rtl(arabic);
        let commands = ui.get_commands();
        assert!(commands.row_count() >= 281);
        for (index, command) in commands.iter().enumerate() {
            assert!(!command.ar.is_empty() && !command.en.is_empty());
            assert_eq!(command.id, index as i32, "{}", command.en);
        }
        for (index, en, ar) in [
            (190, "Table: Header row", "الجدول: صف العنوان"),
            (191, "Table: Total row", "الجدول: صف المجموع"),
            (192, "Table: Banded rows", "الجدول: صفوف متناوبة"),
            (193, "Table: First column", "الجدول: العمود الأول"),
            (194, "Table: Last column", "الجدول: العمود الأخير"),
            (195, "Table: Banded columns", "الجدول: أعمدة متناوبة"),
            (196, "Table: Fixed layout", "الجدول: تخطيط ثابت"),
            (197, "Table: AutoFit", "الجدول: احتواء تلقائي"),
            (
                237,
                "Line numbers and hyphenation…",
                "أرقام الأسطر والوصل التلقائي…",
            ),
            (238, "Insert optional hyphen", "إدراج واصلة اختيارية"),
            (198, "Show or hide rulers", "إظهار المساطر أو إخفاؤها"),
            (
                199,
                "Tabs, indents and margins…",
                "علامات الجدولة والمسافات البادئة والهوامش…",
            ),
            (
                200,
                "Insert the number of pages in this section",
                "إدراج عدد صفحات المقطع",
            ),
            (
                201,
                "Section break and page numbering…",
                "فاصل مقطعي وترقيم الصفحات…",
            ),
            (202, "Text Highlight Color", "لون تمييز النص"),
            (203, "Clear Highlight", "مسح تمييز النص"),
            (204, "Increase Indent", "زيادة المسافة البادئة"),
            (205, "Decrease Indent", "إنقاص المسافة البادئة"),
            (206, "New from Template", "جديد من قالب"),
            (207, "Add Comment", "إضافة تعليق"),
            (208, "Comments", "التعليقات"),
            (209, "Track Changes", "تعقّب التغييرات"),
            (210, "Accept Change", "قبول التغيير"),
            (211, "Reject Change", "رفض التغيير"),
            (212, "Accept All Changes", "قبول كل التغييرات"),
            (213, "Reject All Changes", "رفض كل التغييرات"),
            (214, "Insert Table of Contents", "إدراج جدول المحتويات"),
            (215, "Update Table of Contents", "تحديث جدول المحتويات"),
            (216, "Insert Footnote", "إدراج حاشية سفلية"),
            (217, "Edit Footnote", "تحرير الحاشية السفلية"),
            (218, "Insert chart…", "إدراج مخطط…"),
            (230, "Select next ink stroke", "تحديد ضربة الحبر التالية"),
            (231, "Text language…", "لغة النص…"),
            (232, "Check grammar…", "تدقيق القواعد…"),
            (233, "Thesaurus and synonyms…", "قاموس المرادفات…"),
            (234, "Word count…", "إحصاء الكلمات…"),
            (235, "Document properties…", "خصائص المستند…"),
            (236, "Remove personal details", "إزالة البيانات الشخصية"),
            (278, "Format of new documents…", "صيغة المستندات الجديدة…"),
            (279, "Content controls…", "عناصر تحكم المحتوى…"),
            (280, "Style organizer…", "منظّم الأنماط…"),
        ] {
            let item = commands.row_data(index).unwrap();
            assert_eq!(item.en, en);
            assert_eq!(item.ar, ar);
        }
        let typing = commands.row_data(144).unwrap();
        assert_eq!(commands.row_data(145).unwrap().en, "Underline · None");
        assert_eq!(commands.row_data(175).unwrap().en, "Show hidden text");
        assert_eq!(commands.row_data(176).unwrap().en, "Bookmarks…");
        assert_eq!(commands.row_data(177).unwrap().en, "Object: Square wrap");
        assert_eq!(commands.row_data(188).unwrap().en, "Object: Send to back");
        let similar = commands.row_data(189).unwrap();
        assert_eq!(typing.en, "AutoCorrect and typing options…");
        assert_eq!(similar.en, "Select Similar Formatting");
        assert_eq!(similar.ar, "تحديد النص ذي التنسيق المماثل");
    }
}

#[test]
fn editor_actions_match_their_palette_rows() {
    let source = include_str!("../ui/editor.slint");
    let rows = source
        .split_once("commands: [")
        .unwrap()
        .1
        .split_once("];")
        .unwrap()
        .0;
    let actions = source
        .split_once(" actions: [")
        .unwrap()
        .1
        .split_once("];")
        .unwrap()
        .0;
    let ids: Vec<usize> = rows
        .lines()
        .filter_map(|s| s.trim().strip_prefix("{ id: "))
        .map(|s| s.split_once(',').unwrap().0.parse().unwrap())
        .collect();
    assert_eq!(ids, (0..ids.len()).collect::<Vec<_>>());
    let commands: Vec<_> = actions
        .lines()
        .filter_map(|line| line.trim().strip_prefix(r#"{ id: ""#))
        .map(|line| line.split_once('"').unwrap().0)
        .collect();
    assert_eq!(ids.len(), commands.len());
    assert_eq!(
        &commands[173..177],
        &["change-case", "hidden", "show-hidden", "bookmarks",]
    );
    assert_eq!(&commands[177..189], &["picture-float"; 12]);
    assert_eq!(commands[189], "select-similar");
    assert_eq!(&commands[190..198], &["table-paint"; 8]);
    assert_eq!(
        &commands[198..207],
        &[
            "rulers",
            "tabs",
            "page-section-count",
            "page-section-setup",
            "highlight-colors",
            "highlight",
            "indent",
            "outdent",
            "templates"
        ]
    );
    assert_eq!(
        &commands[207..214],
        &[
            "new-comment",
            "comments",
            "track-changes",
            "accept-change",
            "reject-change",
            "accept-all",
            "reject-all",
        ]
    );
    assert!(rows.contains("Ctrl+Alt+M") && rows.contains("Ctrl+Shift+E"));
}

#[test]
fn palette_ids_index_the_actions_in_order() {
    let source = include_str!("../ui/editor.slint");
    let list = |name: &str| {
        source
            .split_once(name)
            .unwrap()
            .1
            .split_once("];")
            .unwrap()
            .0
    };
    let ids: Vec<_> = list("commands: [")
        .lines()
        .filter_map(|l| l.trim().strip_prefix("{ id: "))
        .map(|l| l.split_once(',').unwrap().0.parse::<usize>().unwrap())
        .collect();
    let actions: Vec<_> = list("actions: [")
        .lines()
        .filter_map(|l| l.trim().strip_prefix("{ id: \""))
        .map(|l| l.split_once('"').unwrap().0)
        .collect();
    assert_eq!(ids, (0..actions.len()).collect::<Vec<_>>());
    assert_eq!(actions[176], "bookmarks");
    assert_eq!(&actions[177..189], ["picture-float"; 12]);
    assert_eq!(actions[189], "select-similar");
    assert_eq!(&actions[190..198], ["table-paint"; 8]);
    // The ribbon must dispatch the same actions as the palette.
    let references: Vec<_> = source
        .split_once("references-menu := PopupWindow")
        .unwrap()
        .1
        .split_once("for index[i] in [")
        .unwrap()
        .1
        .split_once(']')
        .unwrap()
        .0
        .split(',')
        .map(|id| actions[id.trim().parse::<usize>().unwrap()])
        .collect();
    assert_eq!(
        references,
        ["toc", "toc-update", "footnote", "footnote-edit"]
    );
}

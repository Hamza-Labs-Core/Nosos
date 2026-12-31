// SPDX-License-Identifier: MPL-2.0
//! The ribbon, pane, status-bar and dialog buttons of the
//! editor are icons with tooltips: each has its tooltip text as accessible
//! name, in Arabic and English, and the tooltip shows on hover (after the
//! delay) and at once on keyboard focus. Pointer and key events go to the
//! window (never the system cursor), with the testing backend's mock clock.
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    input::FocusReason,
    items::{AccessibleRole, ItemRc},
    window::WindowInner,
};
use maktab_kit::{settings, shared::Choices};
use nosos_core::edit::EditSession;
use nosos_slint::{EditorController, EditorWindow, KitText, TooltipState};
use slint::{
    platform::{Key, WindowEvent},
    ComponentHandle, LogicalPosition, LogicalSize,
};
use std::{ops::ControlFlow, time::Duration};

/// The button with exactly this accessible name.
fn button(window: &slint::Window, label: &str) -> ItemRc {
    let inner = WindowInner::from_pub(window);
    ItemRc::new_root(inner.component())
        .visit_descendants(|item| {
            let named = item.accessible_role() == AccessibleRole::Button
                && item
                    .accessible_string_property(AccessibleStringProperty::Label)
                    .is_some_and(|s| s == label);
            if named && item.is_visible() {
                ControlFlow::Break(item.clone())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap_or_else(|| panic!("no button named {label:?}"))
}

fn center(item: &ItemRc) -> LogicalPosition {
    let middle = item.map_to_native_window(item.geometry().center());
    LogicalPosition::new(middle.x, middle.y)
}

fn wait(ms: u64) {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(ms));
}

fn tip<C: ComponentHandle>(ui: &C) -> Option<String>
where
    for<'a> TooltipState<'a>: slint::Global<'a, C>,
{
    let state = ui.global::<TooltipState>();
    state.get_visible().then(|| state.get_text().to_string())
}

fn hover<C: ComponentHandle>(ui: &C, label: &str) {
    let at = center(&button(ui.window(), label));
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
}

/// Give keyboard focus to the button, as Tab would.
fn focus(window: &slint::Window, label: &str) {
    let scope = button(window, label)
        .visit_descendants(|item| {
            if item.downcast::<i_slint_core::items::FocusScope>().is_some() {
                ControlFlow::Break(item.clone())
            } else {
                ControlFlow::Continue(())
            }
        })
        .expect("a focus scope in the button");
    WindowInner::from_pub(window).set_focus_item(&scope, true, FocusReason::TabNavigation);
    // Let the change handlers run.
    wait(1);
}

/// The path the button's icon draws now, as parsed by the renderer.
fn drawn(window: &slint::Window, label: &str) -> String {
    button(window, label)
        .visit_descendants(|item| match item.downcast::<i_slint_core::items::Path>() {
            Some(path) => ControlFlow::Break(format!("{:?}", path.as_pin_ref().elements())),
            None => ControlFlow::Continue(()),
        })
        .expect("an icon in the button")
}

fn editor() -> EditorWindow {
    i_slint_backend_testing::init_no_event_loop();
    // In memory: never the settings of the person at this computer.
    settings::start_in(None, Choices::default());
    let ui = EditorWindow::new().unwrap();
    // Leaked on purpose: the controller lives as long as the test.
    std::mem::forget(
        EditorController::new(EditSession::new_blank(true), None)
            .unwrap()
            .attach(&ui),
    );
    ui.show().unwrap();
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui
}

const EDITOR_EN: &[&str] = &[
    "Format Painter",
    "Clear All Formatting",
    "Undo",
    "Redo",
    "Bold",
    "Italic",
    "Underline",
    "Text color",
    "Select Similar Formatting",
    "Text Highlight Color",
    "Increase Indent",
    "Decrease Indent",
    "Common sizes",
    "More colors",
    "Strikethrough",
    "Superscript",
    "Subscript",
    "All capitals",
    "Small capitals",
    "Align start",
    "Center",
    "Align end",
    "Justify",
    "Right to left",
    "Left to right",
    "Bulleted list",
    "Numbered list",
    "Insert table",
    "Insert symbol",
    "Insert chart",
    "Insert shape",
    "Insert text box",
    "Draw with ink",
    "Line numbers and hyphenation",
    "Save selection as building block…",
    "Insert building block…",
    "Cover page…",
    "Sort paragraphs or rows…",
    "Table formula…",
    "Text to table…",
    "Table to text…",
    "Drop cap and text frame…",
    "Envelopes…",
    "Label sheets…",
    "Footnotes and endnotes",
    "Sources and citations",
    "Index entries",
    "Table of authorities",
    "Insert or edit an equation",
    "Clean up text and vowel marks",
    "Quick macros",
    "Page break",
    "Export",
    "Outline",
    "Pages",
    "Inspector",
    "Formatting marks",
    "Comments",
    "Track Changes",
    "Zoom out",
    "Zoom in",
];

const EDITOR_AR: &[&str] = &[
    "نسخ التنسيق",
    "مسح كل التنسيق",
    "تراجع",
    "إعادة",
    "غامق",
    "مائل",
    "تسطير",
    "لون النص",
    "تحديد النص ذي التنسيق المماثل",
    "لون تمييز النص",
    "زيادة المسافة البادئة",
    "إنقاص المسافة البادئة",
    "أحجام شائعة",
    "ألوان أخرى",
    "يتوسطه خط",
    "مرتفع",
    "منخفض",
    "أحرف لاتينية كبيرة",
    "أحرف لاتينية كبيرة مصغّرة",
    "محاذاة إلى البداية",
    "توسيط",
    "محاذاة إلى النهاية",
    "ضبط النص",
    "من اليمين إلى اليسار",
    "من اليسار إلى اليمين",
    "قائمة نقطية",
    "قائمة مرقمة",
    "إدراج جدول",
    "إدراج رمز",
    "إدراج مخطط",
    "إدراج شكل",
    "إدراج مربع نص",
    "الرسم بالحبر",
    "أرقام الأسطر والوصل التلقائي",
    "حفظ التحديد ككتلة نصية…",
    "إدراج كتلة نصية…",
    "صفحة الغلاف…",
    "فرز الفقرات أو الصفوف…",
    "صيغة الجدول…",
    "تحويل النص إلى جدول…",
    "تحويل الجدول إلى نص…",
    "حرف استهلالي وإطار نص…",
    "المظاريف…",
    "أوراق الملصقات…",
    "الحواشي السفلية والختامية",
    "المصادر والاستشهادات",
    "مدخلات الفهرس",
    "جدول المراجع القانونية",
    "إدراج معادلة أو تحريرها",
    "تنظيف النص والتشكيل",
    "وحدات الماكرو السريعة",
    "فاصل صفحة",
    "تصدير",
    "المخطط",
    "الصفحات",
    "تنسيق",
    "علامات التنسيق",
    "التعليقات",
    "تعقّب التغييرات",
    "تصغير العرض",
    "تكبير العرض",
];

#[test]
fn editor_buttons_are_named_by_their_tooltips_in_both_languages() {
    let ui = editor();
    ui.set_more_open(true);
    ui.set_inspector_open(true);
    for (rtl, labels) in [(true, EDITOR_AR), (false, EDITOR_EN)] {
        ui.set_ui_rtl(rtl);
        for label in labels {
            button(ui.window(), label);
        }
    }
    // The buttons of a dialog keep their words.
    ui.invoke_dispatch("export".into(), "".into());
    button(ui.window(), "Cancel");
    button(ui.window(), "Export");
    ui.invoke_dispatch("cancel".into(), "".into());
    ui.set_ui_rtl(true);
    ui.invoke_dispatch("save".into(), "".into());
    button(ui.window(), "إلغاء");
    button(ui.window(), "حفظ");
    ui.invoke_dispatch("cancel".into(), "".into());
    ui.hide().unwrap();
}

/// The words drawn on the button.
fn words(window: &slint::Window, label: &str) -> Vec<String> {
    words_on(&button(window, label))
}

fn words_on(button: &ItemRc) -> Vec<String> {
    let mut words = Vec::new();
    button.visit_descendants(|item| {
        if let Some(text) = item.downcast::<i_slint_core::items::ComplexText>() {
            words.push(text.as_pin_ref().text().to_string());
        }
        if let Some(text) = item.downcast::<i_slint_core::items::SimpleText>() {
            words.push(text.as_pin_ref().text().to_string());
        }
        ControlFlow::<()>::Continue(())
    });
    words.retain(|text| !text.is_empty());
    words
}

#[test]
fn title_bar_and_ribbon_buttons_are_icons_named_without_shortcuts() {
    let ui = editor();
    ui.set_more_open(true);
    ui.set_dark(true);
    // Something to undo: a disabled button takes no focus.
    ui.invoke_dispatch("text".into(), "a".into());
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        for (en, ar) in [
            ("File", "ملف"),
            ("Save", "حفظ"),
            ("White page", "صفحة بيضاء"),
            ("Page view", "عرض الصفحة"),
            ("Help", "المساعدة"),
            ("Settings", "الإعدادات"),
            ("More", "المزيد"),
            ("Export", "تصدير"),
            ("Undo", "تراجع"),
            ("Bold", "غامق"),
            ("Save as", "حفظ باسم"),
            ("Footnotes and endnotes", "الحواشي السفلية والختامية"),
            ("Sources and citations", "المصادر والاستشهادات"),
            ("Index entries", "مدخلات الفهرس"),
            ("Table of authorities", "جدول المراجع القانونية"),
            ("Insert or edit an equation", "إدراج معادلة أو تحريرها"),
            ("Open a document", "فتح مستند"),
            ("Find in document", "بحث في المستند"),
            ("Compare documents", "مقارنة مستندين"),
            ("Combine tracked changes", "دمج التغييرات المتعقّبة"),
            ("Insert text from file", "إدراج نص من ملف"),
            ("Save embedded file", "حفظ ملف مضمّن"),
            ("Save Copy Without Macros", "حفظ نسخة بلا وحدات ماكرو"),
        ] {
            let label = if rtl { ar } else { en };
            assert_eq!(
                words(ui.window(), label),
                Vec::<String>::new(),
                "{label} is an icon"
            );
            focus(ui.window(), label);
            assert_eq!(tip(&ui).as_deref(), Some(label));
        }
        // The choosers show their value, and their name as the tooltip.
        let label = if rtl {
            "نوع الخط"
        } else {
            "Font family"
        };
        assert!(!words(ui.window(), label).is_empty(), "{label}");
        focus(ui.window(), label);
        assert_eq!(tip(&ui).as_deref(), Some(label));
    }
    ui.hide().unwrap();
}

/// Every button in sight, with all panes and rows open: only the app button,
/// the command field and the choosers of a value show words.
#[test]
fn only_choosers_show_words_and_no_button_is_named_with_its_shortcut() {
    let ui = editor();
    ui.set_more_open(true);
    ui.set_inspector_open(true);
    ui.set_dark(true);
    for (rtl, choosers) in [
        (
            false,
            [
                "Font family",
                "Paragraph style",
                "Line spacing",
                "Text position",
                "Underline",
                "Underline color",
                "Letter spacing",
                "Horizontal scale",
                "Kerning from",
            ],
        ),
        (
            true,
            [
                "نوع الخط",
                "نمط الفقرة",
                "تباعد الأسطر",
                "موضع النص من السطر",
                "التسطير",
                "لون التسطير",
                "تباعد الأحرف",
                "العرض الأفقي",
                "تقنين الأحرف بدءًا من",
            ],
        ),
    ] {
        ui.set_ui_rtl(rtl);
        wait(1);
        let text = ui.global::<KitText>();
        let field = text.get_command_field().to_string();
        let mut expected = vec![text.get_switch_apps().to_string(), field.clone()];
        expected.extend(choosers.map(String::from));
        let outline_start = if rtl {
            "1. بداية المستند"
        } else {
            "1. Document start"
        };
        let mut found_start = false;
        let mut worded = Vec::new();
        let mut count = 0;
        let inner = WindowInner::from_pub(ui.window());
        ItemRc::new_root(inner.component()).visit_descendants(|item| {
            if item.accessible_role() == AccessibleRole::ListItem && item.is_visible() {
                found_start |= item
                    .accessible_string_property(AccessibleStringProperty::Label)
                    .is_some_and(|name| name == outline_start);
            }
            if item.accessible_role() == AccessibleRole::Button && item.is_visible() {
                let name = item
                    .accessible_string_property(AccessibleStringProperty::Label)
                    .unwrap_or_default()
                    .to_string();
                assert!(!name.is_empty(), "a button without a name, rtl={rtl}");
                assert!(!name.contains("Ctrl"), "{name}");
                if !words_on(item).is_empty() && !worded.contains(&name) {
                    worded.push(name);
                }
                count += 1;
            }
            ControlFlow::<()>::Continue(())
        });
        assert!(count > 40, "{count} buttons");
        assert!(found_start, "missing outline list item {outline_start}");
        let tools = if rtl {
            ["مراجع", "تحديد النص ذي التنسيق المماثل"]
        } else {
            ["References", "Select Similar Formatting"]
        };
        for label in tools {
            assert!(words(ui.window(), label).is_empty());
            assert!(!drawn(ui.window(), label).is_empty());
        }
        expected.sort();
        worded.sort();
        assert_eq!(worded, expected);
    }
    ui.hide().unwrap();
}

#[test]
fn editor_tooltips_show_on_hover_after_the_delay_and_on_focus() {
    let ui = editor();
    ui.set_more_open(true);
    ui.set_ui_rtl(false);
    let delay = ui.global::<TooltipState>().get_delay() as u64;

    hover(&ui, "Bold");
    wait(delay / 2);
    assert_eq!(tip(&ui), None, "no tooltip before the delay");
    wait(delay);
    assert_eq!(tip(&ui).as_deref(), Some("Bold"));
    // On to the next button: one bubble, now for that button.
    hover(&ui, "Italic");
    wait(delay + 50);
    assert_eq!(tip(&ui).as_deref(), Some("Italic"));
    ui.window().dispatch_event(WindowEvent::PointerExited);
    wait(delay * 2);
    assert_eq!(tip(&ui), None, "the tooltip leaves with the pointer");

    // A disabled button still explains itself.
    hover(&ui, "Redo");
    wait(delay + 50);
    assert_eq!(tip(&ui).as_deref(), Some("Redo"));
    ui.window().dispatch_event(WindowEvent::PointerExited);
    wait(delay);

    // Keyboard focus shows it at once; Esc hides it.
    focus(ui.window(), "Insert table");
    assert_eq!(tip(&ui).as_deref(), Some("Insert table"));
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Escape.into(),
    });
    wait(1);
    assert_eq!(tip(&ui), None, "Esc hides the tooltip");

    // In Arabic, the same in Arabic.
    ui.set_ui_rtl(true);
    focus(ui.window(), "فاصل صفحة");
    assert_eq!(tip(&ui).as_deref(), Some("فاصل صفحة"));
    ui.hide().unwrap();
}

#[test]
fn a_click_on_an_icon_button_runs_its_command() {
    let ui = editor();
    ui.set_more_open(true);
    ui.set_ui_rtl(false);
    assert!(!ui.get_inspector_open());
    let at = center(&button(ui.window(), "Inspector"));
    for event in [
        WindowEvent::PointerMoved { position: at },
        WindowEvent::PointerPressed {
            position: at,
            button: slint::platform::PointerEventButton::Left,
        },
        WindowEvent::PointerReleased {
            position: at,
            button: slint::platform::PointerEventButton::Left,
        },
    ] {
        ui.window().dispatch_event(event);
    }
    assert!(ui.get_inspector_open(), "the format panel opened");
    ui.hide().unwrap();
}

#[test]
fn painter_clicks_arm_lock_and_cancel() {
    let ui = editor();
    ui.set_ui_rtl(false);
    ui.invoke_dispatch("text".into(), "test".into());
    let at = center(&button(ui.window(), "Format Painter"));
    let click = || {
        for event in [
            WindowEvent::PointerMoved { position: at },
            WindowEvent::PointerPressed {
                position: at,
                button: slint::platform::PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position: at,
                button: slint::platform::PointerEventButton::Left,
            },
        ] {
            ui.window().dispatch_event(event);
        }
    };
    click();
    assert!(ui.get_state().painting && !ui.get_state().paint_locked);
    wait(50);
    click();
    assert!(ui.get_state().paint_locked);
    wait(1000);
    click();
    assert!(!ui.get_state().painting);
    ui.hide().unwrap();
}

#[test]
fn directional_icons_mirror_in_arabic_only() {
    let ui = editor();
    ui.set_more_open(true);
    ui.set_ui_rtl(false);
    let undo = drawn(ui.window(), "Undo");
    let list = drawn(ui.window(), "Bulleted list");
    let bold = drawn(ui.window(), "Bold");
    let marks = drawn(ui.window(), "Formatting marks");
    let comments = drawn(ui.window(), "Comments");
    let tracking = drawn(ui.window(), "Track Changes");
    ui.set_ui_rtl(true);
    assert_ne!(drawn(ui.window(), "تراجع"), undo);
    assert_ne!(drawn(ui.window(), "قائمة نقطية"), list);
    assert_eq!(drawn(ui.window(), "غامق"), bold);
    assert_ne!(drawn(ui.window(), "علامات التنسيق"), marks);
    assert_ne!(drawn(ui.window(), "التعليقات"), comments);
    assert_ne!(drawn(ui.window(), "تعقّب التغييرات"), tracking);
    // Undo in Arabic is the English redo, pointing the other way.
    ui.set_ui_rtl(false);
    let redo = drawn(ui.window(), "Redo");
    ui.set_ui_rtl(true);
    assert_eq!(drawn(ui.window(), "تراجع"), redo);
    ui.hide().unwrap();
}

// Original command IDs and labels, before the ribbon was split into two rows.
// Both states must expose the same ordered actions to Alt+Q.
#[test]
fn ribbon_preserves_quick_commands() {
    use slint::Model;
    let ui = editor();
    ui.set_ui_rtl(false);
    ui.set_dark(false);
    let before = [
        (0, "Save"),
        (1, "Export…"),
        (2, "Undo"),
        (3, "Redo"),
        (4, "Cut"),
        (5, "Copy"),
        (6, "Paste"),
        (7, "Select all"),
        (8, "Bold"),
        (9, "Italic"),
        (10, "Underline"),
        (11, "Strikethrough"),
        (12, "Paragraph style: Normal"),
        (13, "Paragraph style: Heading 1"),
        (14, "Paragraph style: Heading 2"),
        (15, "Paragraph style: Heading 3"),
        (16, "Paragraph style: Heading 4"),
        (17, "Paragraph style: Heading 5"),
        (18, "Paragraph style: Heading 6"),
        (19, "Align start"),
        (20, "Center"),
        (21, "Align end"),
        (22, "Justify"),
        (23, "Paragraph direction: right to left"),
        (24, "Paragraph direction: left to right"),
        (25, "Bulleted list"),
        (26, "Numbered list"),
        (27, "Insert table"),
        (28, "Page break"),
        (29, "Show or hide the outline"),
        (30, "Pages"),
        (31, "Show or hide the format panel"),
        (32, "Zoom in"),
        (33, "Zoom out"),
        (34, "Dark theme"),
        (35, "العربية · Switch to Arabic"),
        (36, "Open Maktab"),
        (37, "Open Jadawel"),
        (38, "Open Shara2e7"),
        (39, "Open Wathaeq"),
        (40, "Open Rosoom"),
        (41, "Open Bareed"),
        (42, "Minimize window"),
        (43, "Maximize window"),
        (44, "Close"),
        (45, "Save as…"),
        (46, "Author name for tracked changes…"),
    ];
    for expanded in [false, true] {
        ui.set_more_open(expanded);
        let model = ui.get_commands();
        let arabic: Vec<_> = model
            .iter()
            .skip(177)
            .map(|item| item.ar.to_string())
            .collect();
        assert_eq!(
            arabic,
            [
                "العنصر: التفاف مربع",
                "العنصر: التفاف محكم",
                "العنصر: التفاف عبر العنصر",
                "العنصر: أعلى وأسفل",
                "العنصر: خلف النص",
                "العنصر: أمام النص",
                "العنصر: تحريك مع النص",
                "العنصر: تثبيت الموضع في الصفحة",
                "العنصر: إحضار إلى المقدمة",
                "العنصر: تقديم خطوة",
                "العنصر: إرسال خطوة للخلف",
                "العنصر: إرسال إلى الخلف",
                "تحديد النص ذي التنسيق المماثل",
                "الجدول: صف العنوان",
                "الجدول: صف المجموع",
                "الجدول: صفوف متناوبة",
                "الجدول: العمود الأول",
                "الجدول: العمود الأخير",
                "الجدول: أعمدة متناوبة",
                "الجدول: تخطيط ثابت",
                "الجدول: احتواء تلقائي",
                "إظهار المساطر أو إخفاؤها",
                "علامات الجدولة والمسافات البادئة والهوامش…",
                "إدراج عدد صفحات المقطع",
                "فاصل مقطعي وترقيم الصفحات…",
                "لون تمييز النص",
                "مسح تمييز النص",
                "زيادة المسافة البادئة",
                "إنقاص المسافة البادئة",
                "جديد من قالب",
                "إضافة تعليق",
                "التعليقات",
                "تعقّب التغييرات",
                "قبول التغيير",
                "رفض التغيير",
                "قبول كل التغييرات",
                "رفض كل التغييرات",
                "إدراج جدول المحتويات",
                "تحديث جدول المحتويات",
                "إدراج حاشية سفلية",
                "تحرير الحاشية السفلية",
                "إدراج مخطط…",
                "إدراج مربع نص…",
                "إدراج شكل…",
                "تحرير رسم أو نص SmartArt…",
                "اقتصاص الصورة وتدويرها وضبطها…",
                "إعادة ضبط الصورة",
                "ضغط الصور…",
                "الرسم بالقلم…",
                "قلم التمييز…",
                "ممحاة الضربات",
                "إيقاف الرسم",
                "تحديد الرسم التالي",
                "تحديد ضربة الحبر التالية",
                "لغة النص…",
                "تدقيق القواعد…",
                "قاموس المرادفات…",
                "إحصاء الكلمات…",
                "خصائص المستند…",
                "إزالة البيانات الشخصية",
                "أرقام الأسطر والوصل التلقائي…",
                "إدراج واصلة اختيارية",
                "حفظ التحديد ككتلة نصية…",
                "إدراج كتلة نصية…",
                "صفحة الغلاف…",
                "فرز الفقرات أو الصفوف…",
                "صيغة الجدول…",
                "تحويل النص إلى جدول…",
                "تحويل الجدول إلى نص…",
                "حرف استهلالي وإطار نص…",
                "المظاريف…",
                "أوراق الملصقات…",
                "تأثيرات النص وورد آرت وميزات الخط…",
                "عرض الطباعة",
                "عرض القراءة",
                "عرض الويب",
                "عرض المسودة",
                "تقسيم أفقي",
                "مقارنة جنبًا إلى جنب",
                "تمرير متزامن",
                "جزء واحد",
                "قراءة بصوت عالٍ",
                "إملاء دون اتصال",
                "أصوات القراءة وسرعتها…",
                "إيقاف الصوت",
                "مقارنة مستندين…",
                "دمج التغييرات المتعقّبة…",
                "إدراج نص من ملف…",
                "حفظ ملف مضمّن…",
                "حفظ نسخة بلا وحدات ماكرو…",
                "الحواشي السفلية والختامية…",
                "المصادر والاستشهادات…",
                "مدخلات الفهرس…",
                "جدول المراجع القانونية…",
                "إدراج معادلة أو تحريرها…",
                "التشكيل: تشكيل الكلمات الشائعة",
                "التشكيل: إزالة التشكيل",
                "تنظيف النص: إزالة الكشيدة",
                "تنظيف النص: إزالة المسافات الزائدة",
                "تنظيف النص: تصحيح علامات الترقيم العربية",
                "وحدات الماكرو السريعة…",
                "صيغة المستندات الجديدة…",
                "عناصر تحكم المحتوى…",
                "منظّم الأنماط…",
            ]
        );
        let after: Vec<_> = model
            .iter()
            .map(|item| (item.id, item.en.to_string()))
            .collect();
        // Each command ID indexes the matching action in both ribbon states.
        for (index, (id, label)) in after.iter().enumerate() {
            assert_eq!(*id as usize, index, "{label}");
        }
        for (id, label) in before {
            assert!(
                after.iter().any(|(key, text)| *key == id && text == label),
                "{label}"
            );
        }
        let added: Vec<_> = after[before.len()..]
            .iter()
            .map(|(_, label)| label.as_str())
            .collect();
        assert_eq!(
            added,
            [
                "Check for updates",
                "Open a document…",
                "Find in document…",
                "Next match",
                "Previous match",
                "Fit width",
                "Open the link at the cursor…",
                "About Nosos",
                "Replace…",
                "Add or edit a link…",
                "Remove link",
                "Insert a picture…",
                "Picture: in line with text",
                "Picture: left, text beside it",
                "Picture: right, text beside it",
                "Picture: description…",
                "Picture: replace…",
                "New document",
                "Header",
                "Footer",
                "Insert the page number",
                "Insert the number of pages",
                "Page numbers: Arabic or Western digits",
                "Different first page header",
                "Different even page headers",
                "Page setup…",
                "Check spelling",
                "Turn the lines under misspelled words on or off",
                "Superscript",
                "Subscript",
                "All capitals",
                "Small capitals",
                "Pages side by side",
                "Start of the document",
                "End of the document",
                "Insert a symbol…",
                "Character from its code, or the code",
                "Raise text by 1 pt",
                "Lower text by 1 pt",
                "Put text back on the line",
                "Paragraph settings…",
                "Font…",
                "Text color…",
                "Larger text by 1 pt",
                "Smaller text by 1 pt",
                "Styles…",
                "Clear formatting",
                "Print or save as PDF…",
                "Table: add a row above",
                "Table: add a row below",
                "Table: add a column to the left",
                "Table: add a column to the right",
                "Table: delete the row",
                "Table: delete the column",
                "Table: delete the table",
                "Table: move the row up",
                "Table: move the row down",
                "Table: move the column left",
                "Table: move the column right",
                "Table: select the cell",
                "Table: select the row",
                "Table: select the column",
                "Table: select all of it",
                "List levels and numbering…",
                "Paste as plain text",
                "Paste and match destination",
                "Paste options: keep source formatting",
                "Paste options: match destination",
                "Paste options: text only",
                "Mail merge…",
                "Check accessibility",
                "Insert field…",
                "Update selected fields",
                "Show field code",
                "Insert figure caption above",
                "Insert figure caption below",
                "Insert table caption above",
                "Insert table caption below",
                "Insert list of figures",
                "Insert list of tables",
                "Insert cross-reference…",
                "Update captions, references and lists",
                "Go to…",
                "Move chapter up",
                "Move chapter down",
                "Raise heading level",
                "Lower heading level",
                "Review tracked changes…",
                "Fill forms and insert fields",
                "Format Painter",
                "Lock Format Painter",
                "Copy Formatting",
                "Apply Formatting",
                "Clear Character Formatting",
                "Clear Paragraph Formatting",
                "Clear All Formatting",
                "Show or hide formatting marks",
                "AutoCorrect and typing options…",
                "Underline · None",
                "Underline · Single",
                "Underline · Double",
                "Underline · Dotted",
                "Underline · Dashed",
                "Underline · Wavy",
                "Underline · Thick",
                "Underline · Words only",
                "Underline color · Automatic",
                "Underline color · Black",
                "Underline color · Blue",
                "Underline color · Red",
                "Underline color · Green",
                "Underline color · Purple",
                "Letter spacing · -1 pt",
                "Letter spacing · 0 pt",
                "Letter spacing · 1 pt",
                "Horizontal scale · 75%",
                "Horizontal scale · 100%",
                "Horizontal scale · 125%",
                "Kerning from · Off",
                "Kerning from · 1 pt",
                "Kerning from · 12 pt",
                "Change case · Sentence case",
                "Change case · lowercase",
                "Change case · UPPERCASE",
                "Change case · Capitalize Each Word",
                "Change case · tOGGLE cASE",
                "Cycle case",
                "Hidden text",
                "Show hidden text",
                "Bookmarks…",
                "Object: Square wrap",
                "Object: Tight wrap",
                "Object: Through wrap",
                "Object: Top and bottom",
                "Object: Behind text",
                "Object: In front of text",
                "Object: Move with text",
                "Object: Fix position on page",
                "Object: Bring to front",
                "Object: Bring forward",
                "Object: Send backward",
                "Object: Send to back",
                "Select Similar Formatting",
                "Table: Header row",
                "Table: Total row",
                "Table: Banded rows",
                "Table: First column",
                "Table: Last column",
                "Table: Banded columns",
                "Table: Fixed layout",
                "Table: AutoFit",
                "Show or hide rulers",
                "Tabs, indents and margins…",
                "Insert the number of pages in this section",
                "Section break and page numbering…",
                "Text Highlight Color",
                "Clear Highlight",
                "Increase Indent",
                "Decrease Indent",
                "New from Template",
                "Add Comment",
                "Comments",
                "Track Changes",
                "Accept Change",
                "Reject Change",
                "Accept All Changes",
                "Reject All Changes",
                "Insert Table of Contents",
                "Update Table of Contents",
                "Insert Footnote",
                "Edit Footnote",
                "Insert chart…",
                "Insert text box…",
                "Insert shape…",
                "Edit drawing or SmartArt text…",
                "Crop, rotate and adjust picture…",
                "Reset Picture",
                "Compress Pictures…",
                "Draw with pen…",
                "Highlighter…",
                "Stroke eraser",
                "Stop drawing",
                "Select next drawing",
                "Select next ink stroke",
                "Text language…",
                "Check grammar…",
                "Thesaurus and synonyms…",
                "Word count…",
                "Document properties…",
                "Remove personal details",
                "Line numbers and hyphenation…",
                "Insert optional hyphen",
                "Save selection as building block…",
                "Insert building block…",
                "Cover page…",
                "Sort paragraphs or rows…",
                "Table formula…",
                "Text to table…",
                "Table to text…",
                "Drop cap and text frame…",
                "Envelopes…",
                "Label sheets…",
                "Text effects, WordArt and OpenType…",
                "Print view",
                "Reading view",
                "Web view",
                "Draft view",
                "Split horizontally",
                "Compare side by side",
                "Sync scrolling",
                "One pane",
                "Read aloud",
                "Dictate offline",
                "Speech voices and speed…",
                "Stop speech",
                "Compare documents…",
                "Combine tracked changes…",
                "Insert text from file…",
                "Save embedded file…",
                "Save Copy Without Macros…",
                "Footnotes and endnotes…",
                "Sources and citations…",
                "Index entries…",
                "Table of authorities…",
                "Insert or edit an equation…",
                "Tashkeel: mark common words",
                "Tashkeel: remove vowel marks",
                "Clean up text: remove kashida (tatweel)",
                "Clean up text: remove extra spaces",
                "Clean up text: fix Arabic punctuation",
                "Quick macros…",
                "Format of new documents…",
                "Content controls…",
                "Style organizer…",
            ]
        );
    }
}

#[test]
fn mail_merge_previews_and_exports_only_included_rows() {
    let ui = editor();
    ui.set_ui_rtl(false);
    let dir = std::env::temp_dir().join(format!(
        "nosos-merge-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("people.csv");
    std::fs::write(&source, "Name,Email\nAna,a@example.org\nZaid,z@example.org").unwrap();
    let command = |action: &str| ui.invoke_command("mail-merge".into(), action.into());
    command("");
    ui.set_merge_source(source.to_str().unwrap().into());
    command("load");
    assert!(ui.get_merge_preview().contains("Ana"));
    ui.set_merge_field("Name".into());
    command("insert");
    command("");
    assert!(ui.get_merge_preview().ends_with("Ana"));
    command("toggle");
    command("next");
    assert!(ui.get_merge_preview().ends_with("Zaid"));
    let path = dir.join("letter.docx");
    ui.set_merge_output(path.to_str().unwrap().into());
    command("docx");
    let text = EditSession::open(&std::fs::read(&path).unwrap())
        .unwrap()
        .full_text();
    assert_eq!(text, "Zaid");
    command("each");
    assert!(!dir.join("letter-0001.docx").exists());
    assert!(dir.join("letter-0002.docx").exists());
    command("pdf");
    assert!(std::fs::read(dir.join("letter.pdf"))
        .unwrap()
        .starts_with(b"%PDF"));
    // A label sheet uses exactly the same filtered, included recipients.
    ui.invoke_dispatch("cancel".into(), "".into());
    ui.invoke_dispatch("word-tools".into(), "labels".into());
    let mut form = ui.get_word_form();
    form.source = 4;
    form.rtl = true;
    let sheet = dir.join("labels.docx");
    form.output = sheet.to_str().unwrap().into();
    ui.set_word_form(form);
    ui.invoke_dispatch("word-apply".into(), "".into());
    let labels = EditSession::open(&std::fs::read(&sheet).unwrap()).unwrap();
    assert!(labels.table(0).unwrap()[0][0].mirrored);
    assert!(labels.full_text().contains("Zaid"));
    assert!(!labels.full_text().contains("Ana"));
    command("email");
    assert_eq!(ui.get_dialog(), "link");
    assert!(ui.get_destination().starts_with("mailto:z@example.org?"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn rich_text_and_template_choices_have_localized_names_and_keyboard_focus() {
    let ui = editor();
    for ar in [false, true] {
        ui.set_ui_rtl(ar);
        ui.invoke_dispatch("save-as".into(), "".into());
        for (ext, en, arabic) in [
            ("rtf", "Rich Text Format RTF", "نص منسق RTF"),
            ("dotx", "Word template DOTX", "قالب Word DOTX"),
            (
                "dotm",
                "Word macro-enabled template DOTM",
                "قالب Word يدعم وحدات الماكرو DOTM",
            ),
        ] {
            focus(ui.window(), if ar { arabic } else { en });
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: " ".into() });
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text: " ".into() });
            assert!(ui.get_destination().ends_with(ext));
        }
        ui.invoke_dispatch("cancel".into(), "".into());
    }
    ui.hide().unwrap();
}

#[test]
fn word_tools_open_by_keyboard_and_escape_restores_editor() {
    let ui = editor();
    ui.set_more_open(true);
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        let labels = if rtl { EDITOR_AR } else { EDITOR_EN };
        let first = EDITOR_EN
            .iter()
            .position(|label| *label == "Save selection as building block…")
            .unwrap();
        let tools = &labels[first..first + 10];
        for label in tools {
            focus(ui.window(), label);
            for key in [slint::SharedString::from(" "), Key::Escape.into()] {
                ui.window()
                    .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
                ui.window()
                    .dispatch_event(WindowEvent::KeyReleased { text: key.clone() });
                wait(10);
                assert_eq!(
                    ui.get_dialog(),
                    if key == " " { "word-tools" } else { "" },
                    "{label}"
                );
            }
        }
    }
    ui.hide().unwrap();
}

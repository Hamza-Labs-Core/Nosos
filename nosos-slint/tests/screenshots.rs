// SPDX-License-Identifier: MPL-2.0
//! Screenshots of the editor, drawn by the app's own software
//! renderer without opening a window:
//!
//! `NOSOS_SHOTS=<folder> cargo test -p nosos-slint --test screenshots -- --ignored`
//!
//! Arabic and English, dark and light, and a tooltip on a ribbon button.
use i_slint_core::{accessibility::AccessibleStringProperty, items::ItemRc, window::WindowInner};
use maktab_kit::{
    settings,
    shared::{Choices, Language, Theme},
};
use nosos_core::{edit::EditSession, Block};
use nosos_slint::{EditorController, EditorWindow};
use slint::{
    platform::{
        software_renderer::{MinimalSoftwareWindow, RepaintBufferType},
        Platform, PlatformError, WindowAdapter, WindowEvent,
    },
    ComponentHandle, LogicalPosition, PhysicalSize, Rgb8Pixel,
};
use std::{ops::ControlFlow, path::Path, rc::Rc, time::Duration};

const WIDTH: u32 = 1440;
const HEIGHT: u32 = 900;

thread_local! {
    static CLOCK: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

struct Headless(Rc<MinimalSoftwareWindow>);
impl Platform for Headless {
    fn duration_since_start(&self) -> Duration {
        CLOCK.get()
    }

    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

fn save(window: &MinimalSoftwareWindow, path: &Path) {
    slint::platform::update_timers_and_animations();
    let size = window.size();
    let (width, height) = (size.width, size.height);
    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    let file = std::fs::File::create(path).expect("create screenshot");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(&bytes))
        .expect("write screenshot");
    println!("{}", path.display());
}

/// The middle of the first visible element whose accessible label starts
/// with `label`.
fn find(window: &slint::Window, label: &str) -> Option<(f32, f32)> {
    let inner = WindowInner::from_pub(window);
    ItemRc::new_root(inner.component()).visit_descendants(|item| {
        let named = item
            .accessible_string_property(AccessibleStringProperty::Label)
            .is_some_and(|s| s.starts_with(label));
        if named && item.is_visible() {
            let middle = item.map_to_native_window(item.geometry().center());
            ControlFlow::Break((middle.x, middle.y))
        } else {
            ControlFlow::Continue(())
        }
    })
}

/// Rest the pointer on the control for longer than the tooltip delay.
fn hover(window: &slint::Window, label: &str) {
    let (x, y) = find(window, label).unwrap_or_else(|| panic!("no control {label:?}"));
    window.dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(x, y),
    });
    slint::platform::update_timers_and_animations();
    CLOCK.set(CLOCK.get() + Duration::from_millis(700));
    slint::platform::update_timers_and_animations();
}

/// What Settings says, for the windows from here on.
fn look(rtl: bool, dark: bool) {
    let choices = Choices {
        language: Some(if rtl {
            Language::Arabic
        } else {
            Language::English
        }),
        theme: Some(if dark { Theme::Dark } else { Theme::Light }),
        ..Choices::default()
    };
    settings::start_in(None, choices);
    settings::change(choices);
}

fn away(window: &slint::Window) {
    window.dispatch_event(WindowEvent::PointerExited);
    slint::platform::update_timers_and_animations();
}

#[test]
#[ignore = "writes PNG files; set NOSOS_SHOTS"]
fn screenshots() {
    let Some(folder) = std::env::var_os("NOSOS_SHOTS") else {
        return;
    };
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder).unwrap();
    let surface = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(surface.clone()))).unwrap();
    surface.set_size(PhysicalSize::new(WIDTH, HEIGHT));

    // Kept in memory, as in the app from then on: one look for every window.
    look(false, false);
    let editor = EditorWindow::new().unwrap();
    let controller = EditorController::new(EditSession::new_blank(true), None)
        .unwrap()
        .attach(&editor);
    let view = editor.global::<nosos_slint::PageView>();
    view.on_remember(|_| {});
    view.set_choice(-1);
    editor.show().unwrap();
    for text in [
        "مكتبة الواحة  |  تقرير الربع الأول",
        "Oasis Library   •   First quarter review",
        "شهدت فروع المكتبة زيادة في الإقبال بعد تمديد ساعات العمل مساءً.",
        "Visits rose across the network after evening hours were extended.",
        "القراءة في الحي  |  Community reading",
        "استضافت الفروع ثماني ورش للقراءة شارك فيها ٢٤٠ طالبًا.",
        "Eight workshops brought 240 students to their local branches.",
        "الإعارة  |  Circulation",
        "ارتفعت إعارة الكتب من ٣٢٠٠ كتاب في يناير إلى ٤١٠٠ في مارس.",
        "Loans climbed from 3,200 books in January to 4,100 in March.",
        "خطة الربع القادم  |  Next quarter",
        "تبدأ خدمة المكتبة المتنقلة في أبريل بزيارة ثلاث مدارس كل أسبوع.",
        "In April the mobile library will visit three schools each week.",
    ] {
        let rtl = !text.is_ascii() && !text.starts_with("Oasis");
        editor.invoke_dispatch(if rtl { "rtl" } else { "ltr" }.into(), "".into());
        let heading = if text.contains("  |  ") { "2" } else { "0" };
        editor.invoke_dispatch("heading".into(), heading.into());
        editor.invoke_dispatch("text".into(), text.into());
        editor.invoke_dispatch("enter".into(), "".into());
    }
    let outputs = || {
        use nosos_core::write::{export_text, write_docx, ExportFormat};
        let state = controller.borrow();
        let doc = state.session().document();
        (
            write_docx(doc).unwrap(),
            export_text(doc, ExportFormat::Html).unwrap(),
            state.session().full_text(),
        )
    };
    let original = outputs();
    for (name, rtl, dark) in [
        ("ar-dark", true, true),
        ("ar-light", true, false),
        ("en-dark", false, true),
        ("en-light", false, false),
    ] {
        if editor.get_ui_rtl() != rtl {
            editor.invoke_dispatch("language".into(), "".into());
        }
        if editor.get_dark() != dark {
            editor.invoke_dispatch("theme".into(), "".into());
        }
        slint::platform::update_timers_and_animations();
        CLOCK.set(CLOCK.get() + Duration::from_millis(250));
        view.set_choice(if dark { 1 } else { -1 });
        let path = folder.join(format!("library-{name}.png"));
        save(&surface, &path);
        assert!(original == outputs());
        if dark {
            let state = editor.get_state();
            for id in 1..=3 {
                view.invoke_choose(id);
                slint::platform::update_timers_and_animations();
                assert_eq!(view.get_active(), id);
                let after = editor.get_state();
                assert_eq!(
                    (state.page, state.x, state.y),
                    (after.page, after.x, after.y)
                );
                assert!(original == outputs());
                view.invoke_choose(0);
                slint::platform::update_timers_and_animations();
                assert_eq!(view.get_active(), 0);
            }
        }
        if !dark {
            let tokens = editor.global::<nosos_slint::Tokens>();
            let shipped = std::fs::read(&path).unwrap();
            // Document windows have readable colours of their own for the app's
            // accent. With the Kit's accent, nothing at all may differ.
            let accent = tokens.get_accent();
            tokens.set_accent(slint::Color::from_rgb_u8(0x6d, 0x8e, 0xf0));
            save(&surface, &path);
            let actual = std::fs::read(&path).unwrap();
            tokens.set_document_chrome(false);
            save(&surface, &path);
            assert!(actual == std::fs::read(&path).unwrap());
            tokens.set_document_chrome(true);
            tokens.set_accent(accent);
            std::fs::write(&path, shipped).unwrap();
        }
    }
    hover(editor.window(), "Bold");
    save(&surface, &folder.join("editor-en-light-tooltip.png"));
    away(editor.window());
    editor.invoke_dispatch("language".into(), "".into());
    editor.set_more_open(true);
    hover(editor.window(), "تراجع");
    save(&surface, &folder.join("editor-ar-light-tooltip.png"));
    away(editor.window());
    editor.hide().unwrap();
    buttons(&surface, folder);
    menus(&surface, folder);
    reports(&surface, folder);
    samples(&surface, folder);
    matches(&surface, folder);
    updates(&surface, folder);
    copies(&surface, folder);
    together(&surface, folder);
    tables(&surface, folder);
}

/// A table with its tools, selected rows and cells, and the size of a new one.
fn tables(surface: &MinimalSoftwareWindow, folder: &Path) {
    for (lang, rtl) in [("ar", true), ("en", false)] {
        look(rtl, true);
        let ui = EditorWindow::new().unwrap();
        let controller = EditorController::new(EditSession::new_blank(rtl), None)
            .unwrap()
            .attach(&ui);
        let view = ui.global::<nosos_slint::PageView>();
        view.on_remember(|_| {});
        ui.show().unwrap();
        ui.set_more_open(true);
        let send = |command: &str, value: &str| {
            ui.invoke_dispatch(command.into(), value.into());
            assert_eq!(ui.get_notice(), "", "{command}");
        };
        let words = if rtl {
            [
                "الفرع",
                "الزوار",
                "الإعارة",
                "الواحة",
                "1,240",
                "410",
                "النخيل",
                "980",
                "355",
                "الميناء",
                "1,515",
                "620",
            ]
        } else {
            [
                "Branch", "Visitors", "Loans", "Oasis", "1,240", "410", "Palms", "980", "355",
                "Harbor", "1,515", "620",
            ]
        };
        send("table", "4x3");
        for (i, word) in words.into_iter().enumerate() {
            if i > 0 {
                send("next", "")
            }
            send("text", word)
        }
        let table = {
            let editor = controller.borrow();
            let blocks = &editor.session().document().blocks;
            let found = blocks.iter().position(|b| matches!(b, Block::Table(_)));
            found.unwrap().to_string()
        };
        send("block", &table);
        send("table-select-row", "");
        send("bold", "");
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            let shot = |name: &str| {
                CLOCK.set(CLOCK.get() + Duration::from_millis(400));
                save(
                    surface,
                    &folder.join(format!("feature-table-{name}-{lang}-{theme}.png")),
                )
            };
            send("block", &table);
            for _ in 0..4 {
                send("next", "")
            }
            shot("caret");
            send("table-select-row", "");
            shot("row");
            send("table-select-cell", "");
            ui.invoke_dispatch("down".into(), "extend".into());
            // With the format panel the tools of the table have two rows.
            surface.set_size(PhysicalSize::new(900, 700));
            ui.set_inspector_open(true);
            shot("narrow");
            ui.set_inspector_open(false);
            surface.set_size(PhysicalSize::new(WIDTH, HEIGHT));
            send("tables", "");
            for key in [
                slint::platform::Key::DownArrow,
                slint::platform::Key::DownArrow,
            ] {
                let text = slint::SharedString::from(key);
                ui.window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                ui.window()
                    .dispatch_event(WindowEvent::KeyReleased { text });
            }
            shot("size");
            send("cancel", "");
        }
        ui.hide().unwrap();
    }
}

/// The window as the app starts it, on a new document, with every row and pane
/// open and the name of a title bar button.
fn buttons(surface: &MinimalSoftwareWindow, folder: &Path) {
    for (lang, rtl) in [("ar", true), ("en", false)] {
        look(rtl, true);
        let ui = EditorWindow::new().unwrap();
        let _controller = EditorController::new(EditSession::new_blank(rtl), None)
            .unwrap()
            .attach(&ui);
        let view = ui.global::<nosos_slint::PageView>();
        view.on_remember(|_| {});
        ui.show().unwrap();
        ui.set_more_open(true);
        ui.set_inspector_open(true);
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            let state = ui.get_state();
            assert_eq!((state.rtl, state.align.as_str()), (rtl, "start"));
            for (button, ar, en) in [
                ("help", "المساعدة", "Help"),
                ("settings", "الإعدادات", "Settings"),
            ] {
                hover(ui.window(), if rtl { ar } else { en });
                save(
                    surface,
                    &folder.join(format!("buttons-{button}-{lang}-{theme}.png")),
                );
                away(ui.window());
            }
        }
        ui.hide().unwrap();
    }
}

/// The File menu with recent files, the same files in the command field, and
/// the question about one that is gone.
fn menus(surface: &MinimalSoftwareWindow, folder: &Path) {
    let data = std::env::temp_dir().join(format!("nosos-menus-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    // These files are not on this computer, and nothing is to say so.
    maktab_kit::files::stand_in_disk(|_| true);
    let store = maktab_kit::recent::Store::at(&data);
    for path in [
        "/home/sara/المراسلات/رسالة شكر.odt",
        "/home/sara/Projects/Team/Meeting notes.docx",
        "/home/sara/المشاريع/التقارير/تقرير المبيعات الربع الثالث.docx",
        "/home/sara/Projects/Finance/Budget proposal.docx",
        "/home/sara/المشاريع/التخطيط/خطة العمل 2027.docx",
    ] {
        store.opened(Path::new(path)).unwrap();
    }
    let plan = store.read().files[0].path.clone();
    store.pin(&plan, true).unwrap();
    for (lang, rtl) in [("ar", true), ("en", false)] {
        for (theme, dark) in [("dark", true), ("light", false)] {
            look(rtl, dark);
            let ui = EditorWindow::new().unwrap();
            let _controller = EditorController::new(EditSession::new_blank(rtl), None)
                .unwrap()
                .with_recent(&data)
                .attach(&ui);
            let view = ui.global::<nosos_slint::PageView>();
            view.on_remember(|_| {});
            view.set_choice(if dark { 1 } else { -1 });
            ui.show().unwrap();
            slint::platform::update_timers_and_animations();
            let shot = |name: &str| folder.join(format!("menu-{name}-{lang}-{theme}.png"));
            let (x, y) = find(ui.window(), if rtl { "ملف" } else { "File" }).unwrap();
            let position = LogicalPosition::new(x, y);
            let button = slint::platform::PointerEventButton::Left;
            for event in [
                WindowEvent::PointerMoved { position },
                WindowEvent::PointerPressed { position, button },
                WindowEvent::PointerReleased { position, button },
            ] {
                ui.window().dispatch_event(event);
            }
            save(surface, &shot("file"));
            let text = slint::platform::Key::Escape;
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.into() });
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text: text.into() });
            away(ui.window());
            ui.invoke_open_palette();
            for letter in if rtl { "تقرير" } else { "docx" }.chars() {
                let text = slint::SharedString::from(letter);
                ui.window()
                    .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                ui.window()
                    .dispatch_event(WindowEvent::KeyReleased { text });
            }
            save(surface, &shot("search"));
            maktab_kit::window::close_popups(ui.window());
            ui.global::<nosos_slint::RecentFiles>()
                .set_missing("Meeting notes.docx".into());
            save(surface, &shot("missing"));
            ui.hide().unwrap();
        }
    }
    std::fs::remove_dir_all(&data).unwrap();
}

/// A sample report with a header, a footnote on its introduction and a comment
/// on its last paragraph, as Word stores them.
fn annotated(report: &[u8], rtl: bool, [header, note, comment]: [&str; 3]) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};
    const MAIN: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let paragraph = |text: &str| {
        let (bidi, side) = if rtl {
            ("<w:bidi/>", "start")
        } else {
            ("", "left")
        };
        format!(
            r#"<w:p><w:pPr>{bidi}<w:spacing w:before="0" w:after="60"/><w:jc w:val="{side}"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Alexandria" w:hAnsi="Alexandria" w:cs="Alexandria"/><w:color w:val="304964"/><w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let part = |root: &str, inside: String| {
        format!(r#"<w:{root} xmlns:w="{MAIN}" xmlns:r="{RELS}">{inside}</w:{root}>"#)
    };
    let mut from = zip::ZipArchive::new(Cursor::new(report)).unwrap();
    let mut to = zip::ZipWriter::new(Cursor::new(vec![]));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..from.len() {
        let mut file = from.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut bytes = vec![];
        file.read_to_end(&mut bytes).unwrap();
        let edited = |edit: &dyn Fn(String) -> String| {
            edit(String::from_utf8(bytes.clone()).unwrap()).into_bytes()
        };
        let bytes = match name.as_str() {
            "[Content_Types].xml" => edited(&|xml| {
                let kinds = ["header", "footnotes", "comments"].map(|kind| {
                    format!(r#"<Override PartName="/word/{kind}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#)
                });
                xml.replace("</Types>", &(kinds.concat() + "</Types>"))
            }),
            "word/_rels/document.xml.rels" => {
                edited(&|xml| {
                    let rels = ["header", "footnotes", "comments"].map(|kind| {
                    format!(r#"<Relationship Id="{kind}" Type="{RELS}/{kind}" Target="{kind}.xml"/>"#)
                });
                    xml.replace("</Relationships>", &(rels.concat() + "</Relationships>"))
                })
            }
            "word/document.xml" => edited(&|xml| {
                let mut xml = xml
                    .replace(r#"w:h="12000""#, r#"w:h="15000""#)
                    .replace(r#"w:top="460""#, r#"w:top="1300""#)
                    .replace(r#"w:bottom="460""#, r#"w:bottom="800""#)
                    .replace(r#"w:header="720""#, r#"w:header="600""#);
                // The introduction is the third paragraph.
                let third = xml.match_indices("</w:p>").nth(2).unwrap().0;
                xml.insert_str(third, r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#);
                let section = xml.rfind("<w:sectPr").unwrap();
                let head = r#"<w:headerReference w:type="default" r:id="header"/>"#;
                let inside = section + xml[section..].find('>').unwrap() + 1;
                xml.insert_str(inside, head);
                let last = xml[..section].rfind("</w:p>").unwrap();
                xml.insert_str(last, r#"<w:r><w:commentReference w:id="1"/></w:r>"#);
                xml
            }),
            _ => bytes,
        };
        to.start_file(name, stored).unwrap();
        to.write_all(&bytes).unwrap();
    }
    for (name, xml) in [
        ("header", part("hdr", paragraph(header))),
        (
            "footnotes",
            part(
                "footnotes",
                format!(r#"<w:footnote w:id="1">{}</w:footnote>"#, paragraph(note)),
            ),
        ),
        (
            "comments",
            part(
                "comments",
                format!(
                    r#"<w:comment w:id="1" w:author="Studio">{}</w:comment>"#,
                    paragraph(comment)
                ),
            ),
        ),
    ] {
        to.start_file(format!("word/{name}.xml"), stored).unwrap();
        to.write_all(xml.as_bytes()).unwrap();
    }
    to.finish().unwrap().into_inner()
}

/// Find, stopped at a match in a header, a footnote and a comment.
fn matches(surface: &MinimalSoftwareWindow, folder: &Path) {
    for (lang, name, bytes, word, texts) in [
        (
            "ar",
            "دار الخزف.docx",
            include_bytes!("../../docs/دار الخزف.docx").as_slice(),
            "المطاعم",
            [
                "تقرير المبيعات وطلبات المطاعم",
                "تشمل المبيعات طلبات المطاعم وما بيع في الفروع الثلاثة.",
                "هل نضيف قائمة المطاعم إلى هذا التقرير؟",
            ],
        ),
        (
            "en",
            "Loom Yard.docx",
            include_bytes!("../../docs/Loom Yard.docx").as_slice(),
            "Saturday",
            [
                "Saturday workshops report",
                "A Saturday booking is one seat in one session.",
                "Confirm the Saturday teachers before the Sunday class opens.",
            ],
        ),
    ] {
        let session = EditSession::open(&annotated(bytes, lang == "ar", texts)).unwrap();
        let pages = nosos_core::layout(session.document()).unwrap();
        assert_eq!(pages.len(), 1, "{name}");
        let ui = EditorWindow::new().unwrap();
        let controller = EditorController::new(session, Some(name.into()))
            .unwrap()
            .with_spelling(false)
            .attach(&ui);
        let view = ui.global::<nosos_slint::PageView>();
        view.on_remember(|_| {});
        ui.show().unwrap();
        if ui.get_ui_rtl() != (lang == "ar") {
            ui.invoke_dispatch("language".into(), "".into());
        }
        let size = slint::LogicalSize::new(1280., 800.);
        surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
        surface.set_size(size.to_physical(2.));
        surface.dispatch_event(WindowEvent::Resized { size });
        ui.invoke_dispatch("find".into(), "".into());
        ui.set_find_text(word.into());
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            for (place, text) in ["header", "footnote", "comment"].iter().zip(texts) {
                let there = (0..12).any(|_| {
                    ui.invoke_dispatch("find-next".into(), "".into());
                    let state = ui.get_state();
                    let line = pages[0].lines.iter().find(|l| l.bounds.y == state.y);
                    let end = line.map_or(0, |l| l.start);
                    state.caret_height == 0.
                        && pages[0].text[end..].lines().next().unwrap().contains(text)
                });
                assert!(there, "{lang} {place}");
                ui.invoke_command("paper-preview".into(), "".into());
                CLOCK.set(CLOCK.get() + Duration::from_millis(400));
                save(
                    surface,
                    &folder.join(format!("find-{place}-{lang}-{theme}.png")),
                );
            }
        }
        ui.set_replacing(true);
        ui.set_replace_text(
            if lang == "ar" {
                "المقاهي"
            } else {
                "Sunday"
            }
            .into(),
        );
        ui.set_find_whole(true);
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            for step in ["one", "all"] {
                let command = if step == "one" {
                    "find-next"
                } else {
                    "replace-all"
                };
                ui.invoke_command(command.into(), word.into());
                CLOCK.set(CLOCK.get() + Duration::from_millis(400));
                save(
                    surface,
                    &folder.join(format!("feature-replace-{step}-{lang}-{theme}.png")),
                );
            }
            ui.invoke_dispatch("undo".into(), "".into());
        }
        // The dialog of a link, for the match that is selected.
        ui.invoke_dispatch("find-close".into(), "".into());
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            ui.invoke_dispatch("link-edit".into(), "".into());
            assert_eq!(ui.get_dialog(), "link-edit", "{}", ui.get_notice());
            ui.set_link_place(1);
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-link-{lang}-{theme}.png")),
            );
            ui.invoke_dispatch("link-save".into(), "".into());
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-link-done-{lang}-{theme}.png")),
            );
            ui.invoke_dispatch("undo".into(), "".into());
        }
        // A picture beside the introduction, chosen.
        let photo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/library.jpg");
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            ui.invoke_dispatch("block".into(), "2".into());
            ui.invoke_dispatch("drop".into(), photo.to_str().unwrap().into());
            assert!(ui.get_picture().shown, "{}", ui.get_notice());
            let side = if lang == "ar" { "left" } else { "right" };
            ui.invoke_dispatch(format!("picture-{side}").into(), "".into());
            ui.invoke_dispatch("picture-centimeters".into(), "4.5".into());
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-picture-{lang}-{theme}.png")),
            );
            ui.invoke_dispatch("picture-describe".into(), "".into());
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-picture-words-{lang}-{theme}.png")),
            );
            ui.invoke_dispatch("cancel".into(), "".into());
            for _ in 0..3 {
                ui.invoke_dispatch("undo".into(), "".into());
            }
        }
        // Words that may be wrong, and what may have been meant.
        ui.invoke_dispatch("block".into(), "2".into());
        ui.invoke_dispatch("end".into(), "".into());
        for letter in if lang == "ar" {
            " اجتمعت اللجنه في المدرصة أمس."
        } else {
            " The comittee will recieve teh report."
        }
        .chars()
        {
            ui.invoke_dispatch("text".into(), letter.to_string().into());
        }
        nosos_slint::nosos_spell::Language::Arabic.load();
        nosos_slint::nosos_spell::Language::English.load();
        controller.borrow_mut().check_spelling(true);
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            ui.invoke_dispatch("block".into(), "2".into());
            ui.invoke_dispatch("spelling-next".into(), "".into());
            // The words come from another thread.
            for _ in 0..2_000 {
                if !ui.get_spelling().waiting {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
                ui.invoke_command("spelling-words".into(), "".into());
            }
            assert!(ui.get_spelling().shown, "{}", ui.get_notice());
            assert!(!ui.get_spelling().waiting);
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-spelling-{lang}-{theme}.png")),
            );
            ui.invoke_dispatch("spelling-close".into(), "".into());
        }
        controller.borrow_mut().check_spelling(false);
        ui.invoke_dispatch("undo".into(), "".into());
        // Superscript, subscript and capitals, with their buttons.
        ui.invoke_dispatch("block".into(), "2".into());
        ui.invoke_dispatch("end".into(), "".into());
        let words = ui.get_state().words;
        for (look, letters) in [
            (
                "",
                if lang == "ar" {
                    " المساحة 120 م"
                } else {
                    " Area 120 m"
                },
            ),
            ("superscript", "2"),
            (
                "superscript",
                if lang == "ar" {
                    " والماء H"
                } else {
                    " and H"
                },
            ),
            ("subscript", "2"),
            ("subscript", "O "),
            ("small-caps", "Oasis Library "),
        ] {
            if !look.is_empty() {
                ui.invoke_dispatch(look.into(), "".into());
            }
            for letter in letters.chars() {
                ui.invoke_dispatch("text".into(), letter.to_string().into());
            }
        }
        // And some of it above the line and under it.
        ui.invoke_dispatch("small-caps".into(), "".into());
        for (points, word) in [
            (
                "6",
                if lang == "ar" {
                    "مرفوع "
                } else {
                    "raised "
                },
            ),
            (
                "-6",
                if lang == "ar" {
                    "مخفوض "
                } else {
                    "lowered "
                },
            ),
        ] {
            ui.invoke_dispatch("position".into(), points.into());
            for letter in word.chars() {
                ui.invoke_dispatch("text".into(), letter.to_string().into());
            }
        }
        ui.invoke_dispatch("inspector".into(), "".into());
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-letters-{lang}-{theme}.png")),
            );
        }
        ui.invoke_dispatch("inspector".into(), "".into());
        while ui.get_state().undo && ui.get_state().words > words {
            ui.invoke_dispatch("undo".into(), "".into());
        }
        // Text in a cell of a table, with looks of its own.
        let table = {
            let editor = controller.borrow();
            let blocks = &editor.session().document().blocks;
            // The first one is a quote in a box.
            let found = blocks.iter().rposition(|b| matches!(b, Block::Table(_)));
            found.unwrap()
        };
        ui.invoke_dispatch("block".into(), table.to_string().into());
        ui.invoke_dispatch("next".into(), "".into());
        ui.invoke_dispatch("all".into(), "".into());
        let looks = [
            ("center", ""),
            ("italic", ""),
            ("underline", ""),
            ("raise", ""),
            ("bullet", ""),
        ];
        for (command, value) in looks {
            ui.invoke_dispatch(command.into(), value.into());
            assert_eq!(ui.get_notice(), "", "{command}");
        }
        // One cell, and nothing around it.
        let raised = {
            let editor = controller.borrow();
            let blocks = &editor.session().document().blocks;
            let is_raised =
                |p: &nosos_core::Paragraph| p.runs.iter().any(|r| r.format.raised != 0.);
            let count = |b: &Block| match b {
                Block::Paragraph(p) => usize::from(is_raised(p)),
                Block::Table(rows) => {
                    let cells = rows.iter().flatten().flat_map(|c| &c.paragraphs);
                    cells.filter(|p| is_raised(p)).count()
                }
                Block::Break => 0,
            };
            (
                count(&blocks[table]),
                blocks.iter().map(count).sum::<usize>(),
            )
        };
        assert_eq!(raised, (1, 1));
        ui.invoke_dispatch("inspector".into(), "".into());
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-cells-{lang}-{theme}.png")),
            );
        }
        ui.invoke_dispatch("inspector".into(), "".into());
        for _ in looks {
            ui.invoke_dispatch("undo".into(), "".into());
        }
        // Lists made on the page, of numbers and of bullets.
        let count = || controller.borrow().session().block_count();
        let blocks = count();
        ui.invoke_dispatch("block".into(), "2".into());
        ui.invoke_dispatch("end".into(), "".into());
        let steps = if lang == "ar" {
            ["افتتاح الفرع", "تدريب الفريق", "استلام الطلبات"]
        } else {
            ["Open the studio", "Train the team", "Take bookings"]
        };
        for command in ["decimal", "bullet"] {
            ui.invoke_dispatch("enter".into(), "".into());
            ui.invoke_dispatch(command.into(), "".into());
            ui.invoke_dispatch("commit".into(), steps.join("\n").into());
            assert_eq!(ui.get_state().list, command);
            assert_eq!(ui.get_notice(), "", "{command}");
        }
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-lists-{lang}-{theme}.png")),
            );
        }
        while ui.get_state().undo && count() > blocks {
            ui.invoke_dispatch("undo".into(), "".into());
        }
        // The window of symbols, with a group and with what was searched for.
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            ui.invoke_dispatch("symbols".into(), "".into());
            ui.set_symbol_group(1);
            ui.set_symbol_chosen(0);
            ui.invoke_command("symbols-show".into(), "".into());
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-symbols-{lang}-{theme}.png")),
            );
            ui.set_symbol_query(if lang == "ar" { "سهم" } else { "arrow" }.into());
            ui.invoke_command("symbols-show".into(), "".into());
            save(
                surface,
                &folder.join(format!("feature-symbols-found-{lang}-{theme}.png")),
            );
            ui.invoke_dispatch("cancel".into(), "".into());
        }
        // The fonts of the computer and what a search finds, and the colours.
        nosos_slint::use_installed_fonts();
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            for (panel, query) in [
                ("fonts", ""),
                ("fonts", "sans"),
                ("styles", ""),
                ("styles", "2"),
                ("colors", ""),
            ] {
                // The field of the style is in the second row.
                ui.set_more_open(panel == "styles");
                ui.invoke_dispatch(panel.into(), "".into());
                assert_eq!(ui.get_dialog(), panel, "{}", ui.get_notice());
                if !query.is_empty() {
                    ui.set_font_query(query.into());
                    ui.set_style_query(query.into());
                    ui.invoke_command(format!("{panel}-show").into(), "".into());
                }
                CLOCK.set(CLOCK.get() + Duration::from_millis(400));
                let found = if query.is_empty() { "" } else { "-found" };
                save(
                    surface,
                    &folder.join(format!("feature-{panel}{found}-{lang}-{theme}.png")),
                );
                ui.invoke_dispatch("cancel".into(), "".into());
            }
        }
        ui.set_more_open(false);
        // The settings of a paragraph of the text.
        ui.invoke_dispatch("block".into(), "0".into());
        ui.invoke_dispatch("paragraph".into(), "".into());
        assert_eq!(ui.get_dialog(), "paragraph", "{}", ui.get_notice());
        let label = if lang == "ar" {
            "بالضبط"
        } else {
            "Exactly"
        };
        let (x, y) = find(ui.window(), label).unwrap();
        let position = LogicalPosition::new(x, y);
        let button = slint::platform::PointerEventButton::Left;
        for event in [
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            ui.window().dispatch_event(event)
        }
        assert_eq!(ui.get_paragraph_form().rule, 2);
        let mut form = ui.get_paragraph_form();
        (form.before, form.after) = ("12".into(), "6".into());
        (form.next, form.together) = (1, 2);
        (form.special, form.by) = (1, "1.27".into());
        ui.set_paragraph_form(form);
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-paragraph-{lang}-{theme}.png")),
            );
        }
        ui.invoke_dispatch("cancel".into(), "".into());
        // The footer open on the page with its number, and the page setup.
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            ui.invoke_dispatch("page-number".into(), "".into());
            let margin = ui.get_margin();
            assert!(margin.shown && !margin.header, "{}", ui.get_notice());
            assert!(!margin.arabic, "the digits are 123 until others are chosen");
            for place in ["footer", "header"] {
                if place == "header" {
                    ui.invoke_dispatch("margin-other".into(), "".into());
                }
                CLOCK.set(CLOCK.get() + Duration::from_millis(400));
                save(
                    surface,
                    &folder.join(format!("feature-pages-{place}-{lang}-{theme}.png")),
                );
            }
            ui.invoke_dispatch("page-setup".into(), "".into());
            assert_eq!(ui.get_dialog(), "page-setup", "{}", ui.get_notice());
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-pages-setup-{lang}-{theme}.png")),
            );
            ui.invoke_dispatch("cancel".into(), "".into());
            ui.invoke_dispatch("undo".into(), "".into());
        }
        surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1. });
        surface.set_size(PhysicalSize::new(WIDTH, HEIGHT));
        ui.hide().unwrap();
    }
}

/// What "Update now" shows with several windows open: the question about
/// unsaved changes, what it waits for and why it stopped. Then the window that
/// could not bring its document back.
fn updates(surface: &MinimalSoftwareWindow, folder: &Path) {
    use maktab_kit::update::{
        peers::{Progress, Stopped},
        Lang,
    };
    use nosos_slint::UpdatePhase;
    let config = nosos_slint::update::default_update_config().unwrap();
    for (lang, name, bytes) in [
        (
            Lang::Ar,
            "دار الخزف.docx",
            include_bytes!("../../docs/دار الخزف.docx").as_slice(),
        ),
        (
            Lang::En,
            "Loom Yard.docx",
            include_bytes!("../../docs/Loom Yard.docx").as_slice(),
        ),
    ] {
        let rtl = lang == Lang::Ar;
        let locale = if rtl { "ar" } else { "en" };
        for (theme, dark) in [("dark", true), ("light", false)] {
            let show = |editor: EditorController| {
                look(rtl, dark);
                let ui = EditorWindow::new().unwrap();
                let editor = editor.attach(&ui);
                let view = ui.global::<nosos_slint::PageView>();
                view.on_remember(|_| {});
                ui.show().unwrap();
                view.set_choice(if dark { 1 } else { -1 });
                slint::platform::update_timers_and_animations();
                (ui, editor)
            };
            let shot = |name: &str| {
                slint::platform::update_timers_and_animations();
                CLOCK.set(CLOCK.get() + Duration::from_millis(400));
                let file = format!("update-{name}-{locale}-{theme}.png");
                save(surface, &folder.join(file));
            };
            let session = EditSession::open(bytes).unwrap();
            let (ui, _editor) = show(EditorController::new(session, Some(name.into())).unwrap());
            for (name, phase, message) in [
                (
                    "waiting",
                    UpdatePhase::Waiting,
                    Progress::CloseOthers.message(&config, lang),
                ),
                (
                    "stopped",
                    UpdatePhase::Blocked,
                    Stopped::Refused.message(&config, lang),
                ),
            ] {
                ui.set_update_phase(phase);
                ui.set_update_message(message.into());
                shot(name);
            }
            ui.set_update_phase(UpdatePhase::Idle);
            ui.set_asking_update(true);
            ui.set_dialog("close".into());
            shot("question");
            ui.hide().unwrap();
            let gone = folder.join("no such folder").join(name);
            let (ui, _editor) = show(EditorController::reopened(&gone, "", rtl).unwrap());
            shot("missing");
            ui.hide().unwrap();
        }
    }
}

/// The copy that is offered when the file cannot take the changes.
fn copies(surface: &MinimalSoftwareWindow, folder: &Path) {
    surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
    surface.set_size(PhysicalSize::new(2 * WIDTH, 2 * HEIGHT));
    for (lang, name, bytes) in [
        (
            "ar",
            "/مستندات/دار الخزف.docx",
            include_bytes!("../../docs/دار الخزف.docx").as_slice(),
        ),
        (
            "en",
            "/Documents/Loom Yard.docx",
            include_bytes!("../../docs/Loom Yard.docx").as_slice(),
        ),
    ] {
        for (theme, dark) in [("dark", true), ("light", false)] {
            let mut doc = nosos_core::parse(bytes).unwrap();
            // An end of a section that the file does not know of.
            doc.sections.push((1, Default::default()));
            let edit = EditSession::from_document(doc);
            look(lang == "ar", dark);
            let ui = EditorWindow::new().unwrap();
            let _editor = EditorController::new(edit, Some(name.into()))
                .unwrap()
                .attach(&ui);
            let view = ui.global::<nosos_slint::PageView>();
            view.on_remember(|_| {});
            ui.show().unwrap();
            view.set_choice(if dark { 1 } else { -1 });
            slint::platform::update_timers_and_animations();
            ui.invoke_dispatch("text".into(), "A".into());
            ui.invoke_dispatch("save-as".into(), "".into());
            let path = folder.join("refused.docx");
            ui.invoke_dispatch("write".into(), path.to_str().unwrap().into());
            assert_eq!(ui.get_dialog(), "save-copy", "{}", ui.get_notice());
            // The folder of the computer that draws this is nobody's.
            ui.set_destination(name.replace(".docx", "-edited.docx").into());
            CLOCK.set(CLOCK.get() + Duration::from_millis(400));
            save(
                surface,
                &folder.join(format!("feature-save-copy-{lang}-{theme}.png")),
            );
            ui.hide().unwrap();
        }
    }
    surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1. });
    surface.set_size(PhysicalSize::new(WIDTH, HEIGHT));
}

/// A document of several pages, scrolled with the bar and side by side.
fn together(surface: &MinimalSoftwareWindow, folder: &Path) {
    use slint::platform::PointerEventButton;
    for (lang, name, bytes) in [
        (
            "ar",
            "دار الخزف.docx",
            include_bytes!("../../docs/دار الخزف.docx").as_slice(),
        ),
        (
            "en",
            "Loom Yard.docx",
            include_bytes!("../../docs/Loom Yard.docx").as_slice(),
        ),
    ] {
        let mut doc = EditSession::open(bytes).unwrap().document().clone();
        let one = doc.blocks.clone();
        for _ in 1..4 {
            doc.blocks.push(nosos_core::Block::Break);
            doc.blocks.extend(one.iter().cloned());
        }
        let ui = EditorWindow::new().unwrap();
        let _controller = EditorController::new(EditSession::from_document(doc), Some(name.into()))
            .unwrap()
            .with_spelling(false)
            .attach(&ui);
        let view = ui.global::<nosos_slint::PageView>();
        view.on_remember(|_| {});
        ui.show().unwrap();
        if ui.get_ui_rtl() != (lang == "ar") {
            ui.invoke_dispatch("language".into(), "".into());
        }
        let size = slint::LogicalSize::new(1280., 800.);
        surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
        surface.set_size(size.to_physical(2.));
        surface.dispatch_event(WindowEvent::Resized { size });
        let drawn = || {
            for _ in 0..400 {
                CLOCK.set(CLOCK.get() + Duration::from_millis(20));
                slint::platform::update_timers_and_animations();
                if !ui.get_drawing() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("the pages are never all drawn");
        };
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            view.set_choice(if dark { 1 } else { -1 });
            ui.invoke_dispatch("document-start".into(), "".into());
            drawn();
            // Between two pages, with the scroll bar held.
            let bar = if lang == "ar" {
                "التمرير بين الصفحات"
            } else {
                "Scroll through the pages"
            };
            let (x, y) = find(ui.window(), bar).unwrap();
            let button = PointerEventButton::Left;
            let mut held = slint::LogicalPosition::new(x, y);
            // Each click goes a window further, until the pointer is on it.
            for _ in 0..8 {
                ui.window().dispatch_event(WindowEvent::PointerPressed {
                    position: held,
                    button,
                });
                ui.window().dispatch_event(WindowEvent::PointerReleased {
                    position: held,
                    button,
                });
                drawn();
            }
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: held,
                button,
            });
            held.y += 12.;
            ui.window()
                .dispatch_event(WindowEvent::PointerMoved { position: held });
            drawn();
            save(
                surface,
                &folder.join(format!("feature-flow-{lang}-{theme}.png")),
            );
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: held,
                button,
            });
            away(ui.window());
            ui.invoke_dispatch("document-start".into(), "".into());
            drawn();
            ui.invoke_dispatch("side-by-side".into(), "".into());
            drawn();
            save(
                surface,
                &folder.join(format!("feature-side-by-side-{lang}-{theme}.png")),
            );
            ui.invoke_dispatch("side-by-side".into(), "".into());
        }
        ui.hide().unwrap();
    }
    surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1. });
    surface.set_size(PhysicalSize::new(WIDTH, HEIGHT));
}

// The JPEG is an original, generated illustration for this fictional report.
fn samples(surface: &MinimalSoftwareWindow, folder: &Path) {
    use nosos_core::{Block, Cell, Format, Paragraph, Picture, Run};
    use slint::platform::{Key, PointerEventButton};
    let mut doc = EditSession::new_blank(false).document().clone();
    let para = |text: &str, format: Format| Paragraph {
        format: Format::default(),
        runs: vec![Run {
            text: text.into(),
            format,
            picture: None,
        }],
    };
    let heading = |text: &str, size, color| {
        Block::Paragraph(Box::new(para(
            text,
            Format {
                size: Some(size),
                color: Some(color),
                bold: true,
                ..Default::default()
            },
        )))
    };
    let rows = [
        ["Month   /   الشهر", "Loans   /   الإعارة"],
        ["January   /   يناير", "3,200"],
        ["February   /   فبراير", "3,650"],
        ["March   /   مارس", "4,100"],
    ];
    let table = rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            row.into_iter()
                .enumerate()
                .map(|(column, s)| Cell {
                    column,
                    span: 1,
                    rows: 1,
                    width: Some(210.),
                    border: Some([83, 121, 151]),
                    fill: Some(if i == 0 {
                        [177, 209, 232]
                    } else if i % 2 == 1 {
                        [219, 237, 246]
                    } else {
                        [234, 244, 241]
                    }),
                    paragraphs: vec![para(
                        s,
                        Format {
                            bold: i == 0,
                            ..Default::default()
                        },
                    )],
                    ..Default::default()
                })
                .collect()
        })
        .collect();
    let mut photo = para("￼", Format::default());
    photo.runs[0].picture = Some(Picture {
        data: Some(include_bytes!("library.jpg").as_slice().into()),
        width: 186.,
        height: 124.,
        anchor: None,
        source: "library.jpg".into(),
        ..Default::default()
    });
    doc.blocks = vec![
        heading("مكتبة الواحة  |  Oasis Library", 22., [21, 58, 104]),
        heading(
            "تقرير الربع الأول  |  First quarter review",
            16.,
            [9, 98, 90],
        ),
        Block::Paragraph(Box::new(para(
            "Visits rose after evening hours were extended.",
            Format::default(),
        ))),
        Block::Paragraph(Box::new(photo)),
        heading("الإعارة  |  Books borrowed", 15., [34, 76, 152]),
        Block::Table(table),
        Block::Paragraph(Box::new(para(
            "Monthly loans grew by 28%.",
            Format {
                highlight: Some([255, 238, 110]),
                ..Default::default()
            },
        ))),
        Block::Paragraph(Box::new(para(
            "مواعيد الورش  |  Workshop calendar",
            Format {
                link: Some("https://example.org/library".into()),
                underline: true,
                color: Some([5, 62, 180]),
                ..Default::default()
            },
        ))),
    ];
    let ui = EditorWindow::new().unwrap();
    let ctrl = EditorController::new(EditSession::from_document(doc), None)
        .unwrap()
        .with_spelling(false)
        .attach(&ui);
    let view = ui.global::<nosos_slint::PageView>();
    view.on_remember(|_| {});
    view.set_choice(-1);
    ui.show().unwrap();
    if !ui.get_dark() {
        ui.invoke_dispatch("theme".into(), "".into());
    }
    let original = || {
        let c = ctrl.borrow();
        let doc = c.session().document();
        let page = nosos_core::layout(doc).unwrap();
        nosos_render::render_checked(&page[0], 1., &std::sync::atomic::AtomicBool::new(false))
            .unwrap()
            .pixmap
            .data()
            .to_vec()
    };
    let baseline = original();
    let source = || {
        let c = ctrl.borrow();
        let doc = c.session().document();
        let Block::Paragraph(p) = &doc.blocks[3] else {
            unreachable!()
        };
        let photo = p.runs[0].picture.as_ref().unwrap();
        assert_eq!(
            photo.data.as_deref().unwrap(),
            include_bytes!("library.jpg").as_slice()
        );
        c.session().full_text()
    };
    let copied = source();
    for (lang, rtl) in [("en", false), ("ar", true)] {
        if ui.get_ui_rtl() != rtl {
            ui.invoke_dispatch("language".into(), "".into());
        }
        view.set_choice(-1);
        for (id, name) in [
            (-1, "white"),
            (1, "graphite"),
            (2, "slate"),
            (3, "warm-charcoal"),
        ] {
            view.set_choice(id);
            save(surface, &folder.join(format!("paper-{lang}-{name}.png")));
            assert!(original() == baseline);
            assert_eq!(source(), copied);
        }
        let (x, y) = find(
            ui.window(),
            if rtl {
                "عرض الصفحة"
            } else {
                "Page view"
            },
        )
        .unwrap();
        let position = LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        ui.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        ui.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
        save(surface, &folder.join(format!("paper-{lang}-menu.png")));
        ui.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Escape.into(),
        });
        ui.window().dispatch_event(WindowEvent::KeyReleased {
            text: Key::Escape.into(),
        });
    }
    ui.hide().unwrap();
}

// Open the same files that readers can try, choosing Graphite only in dark captures.
fn reports(surface: &MinimalSoftwareWindow, folder: &Path) {
    for (lang, name, bytes) in [
        (
            "ar",
            "دار الخزف.docx",
            include_bytes!("../../docs/دار الخزف.docx").as_slice(),
        ),
        (
            "en",
            "Loom Yard.docx",
            include_bytes!("../../docs/Loom Yard.docx").as_slice(),
        ),
    ] {
        let session = EditSession::open(bytes).unwrap();
        let pages = nosos_core::layout(session.document()).unwrap();
        assert_eq!(pages.len(), 1, "{name}");
        let ui = EditorWindow::new().unwrap();
        let _controller = EditorController::new(session, Some(name.into()))
            .unwrap()
            .with_spelling(false)
            .attach(&ui);
        let view = ui.global::<nosos_slint::PageView>();
        view.on_remember(|_| {});
        view.set_choice(-1);
        ui.show().unwrap();
        if ui.get_ui_rtl() != (lang == "ar") {
            ui.invoke_dispatch("language".into(), "".into());
        }
        for (theme, dark) in [("dark", true), ("light", false)] {
            if ui.get_dark() != dark {
                ui.invoke_dispatch("theme".into(), "".into());
            }
            let mode = if dark { 1 } else { -1 };
            view.set_choice(mode);
            let size = slint::LogicalSize::new(1280., 800.);
            for (view_name, scale_factor) in [("editor", 1.), ("retina", 2.)] {
                surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
                let physical = size.to_physical(scale_factor);
                surface.set_size(physical);
                surface.dispatch_event(WindowEvent::Resized { size });
                ui.invoke_command("paper-preview".into(), "".into());
                save(
                    surface,
                    &folder.join(format!("{view_name}-{lang}-{theme}.png")),
                );
                assert_eq!(surface.size(), physical);
                let scale = 1.24 * scale_factor;
                assert_eq!(
                    ui.get_paper().size().width,
                    (pages[0].width * scale).ceil() as u32
                );
            }
            assert_eq!(view.get_active(), mode.max(0));
            let stop = std::sync::atomic::AtomicBool::new(false);
            let rendered = match maktab_kit::paper::theme(mode) {
                None => nosos_render::render_checked(&pages[0], 4., &stop),
                Some(p) => nosos_render::render_display(
                    &pages[0],
                    4.,
                    &stop,
                    p.page,
                    |c, marked| if marked { p.marked_ink(c) } else { p.ink(c) },
                    |c, marked| {
                        if marked {
                            p.marker(c)
                        } else {
                            nosos_render::dark_shading(p.page, c)
                        }
                    },
                ),
            }
            .unwrap();
            assert!(!rendered.partial);
            let page = rendered.pixmap;
            assert_eq!((page.width(), page.height()), (2480, 2400));
            let file =
                std::fs::File::create(folder.join(format!("report-{lang}-{theme}.png"))).unwrap();
            let mut encoder =
                png::Encoder::new(std::io::BufWriter::new(file), page.width(), page.height());
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(page.data())
                .unwrap();
            // Fit this report in the short window with the editor's zoom commands.
            let compact = slint::LogicalSize::new(1024., 700.);
            surface.set_size(compact.to_physical(2.));
            surface.dispatch_event(WindowEvent::Resized { size: compact });
            for _ in 0..3 {
                ui.invoke_dispatch("zoom".into(), "-10".into());
            }
            assert_eq!(ui.get_state().zoom, 70);
            save(surface, &folder.join(format!("compact-{lang}-{theme}.png")));
            assert_eq!(surface.size(), PhysicalSize::new(2048, 1400));
            surface.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1. });
            for _ in 0..3 {
                ui.invoke_dispatch("zoom".into(), "10".into());
            }
            assert_eq!(ui.get_state().zoom, 100);
            surface.set_size(PhysicalSize::new(WIDTH, HEIGHT));
        }
        ui.hide().unwrap();
    }
}

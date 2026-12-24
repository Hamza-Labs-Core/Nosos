// SPDX-License-Identifier: MPL-2.0
//! What the Maktab title bar asks of Nosos, answered by the kit: window
//! actions, the suite switcher, the command field's filter and Snap Layouts.
use crate::{EditorWindow, PaletteItem};
use maktab_kit::{commands, snap, suite, window, App};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

/// This app, in the suite switcher.
pub const APP: App = App::Nosos;

/// The palette rows that match the words typed, in either language or by
/// their shortcut.
pub fn filter(items: &ModelRc<PaletteItem>, query: &str) -> ModelRc<PaletteItem> {
    commands::filter(items, query, |c: &PaletteItem| {
        [c.ar.clone(), c.en.clone(), c.keys.clone()]
    })
}

/// All the rows found, first the one with exactly the name that was typed:
/// "Settings" is that window, not the settings of a paragraph.
pub fn order(found: ModelRc<PaletteItem>, query: &str) -> ModelRc<PaletteItem> {
    let plain = |s: &str| s.trim().trim_end_matches('…').to_lowercase();
    let typed = plain(query);
    if typed.is_empty() {
        return found;
    }
    let mut rows: Vec<_> = found.iter().collect();
    rows.sort_by_key(|c| ![&c.ar, &c.en, &c.keys].iter().any(|s| plain(s) == typed));
    ModelRc::new(VecModel::from(rows))
}

/// A window of Nosos with the kit's title bar in it.
pub trait Chrome: ComponentHandle + 'static {
    fn set_installed_apps(&self, apps: ModelRc<bool>);
    fn on_chrome_action(&self, f: impl FnMut(SharedString) + 'static);
    fn on_launch_app(&self, f: impl FnMut(i32) + 'static);
    fn invoke_chrome_action(&self, action: SharedString);
    fn maximize_rect(&self) -> snap::ButtonRect;
    fn show_maximize(&self, hovered: bool, pressed: bool);
    /// Follow the system's reduce-motion setting (the loading spinner).
    fn follow_reduced_motion(&self);
}

macro_rules! chrome {
    ($window:ty) => {
        impl Chrome for $window {
            fn set_installed_apps(&self, apps: ModelRc<bool>) {
                self.set_installed(apps);
            }
            fn on_chrome_action(&self, f: impl FnMut(SharedString) + 'static) {
                self.on_chrome(f);
            }
            fn on_launch_app(&self, f: impl FnMut(i32) + 'static) {
                self.on_launch(f);
            }
            fn invoke_chrome_action(&self, action: SharedString) {
                self.invoke_chrome(action);
            }
            fn maximize_rect(&self) -> snap::ButtonRect {
                snap::ButtonRect {
                    x: self.get_maximize_x(),
                    y: self.get_maximize_y(),
                    width: self.get_maximize_width(),
                    height: self.get_maximize_height(),
                }
            }
            fn show_maximize(&self, hovered: bool, pressed: bool) {
                self.set_maximize_hovered(hovered);
                self.set_maximize_pressed(pressed);
            }
            fn follow_reduced_motion(&self) {
                self.global::<crate::Tokens>()
                    .set_reduced_motion(maktab_kit::motion::reduced());
            }
        }
    };
}
chrome!(EditorWindow);

/// Connects the title bar and the resize frame of a window to the kit.
pub fn attach<W: Chrome>(ui: &W) {
    ui.set_installed_apps(suite::installed_model(APP));
    ui.follow_reduced_motion();
    let weak = ui.as_weak();
    ui.on_chrome_action(move |action| {
        if let Some(ui) = weak.upgrade() {
            window::act(&ui, &action);
        }
    });
    ui.on_launch_app(|index| suite::launch(APP, index));
    snap::install(
        ui,
        snap::Hooks {
            rect: |ui: &W| ui.maximize_rect(),
            state: |ui: &W, hovered, pressed| ui.show_maximize(hovered, pressed),
            toggle: |ui: &W| ui.invoke_chrome_action("maximize".into()),
            // Dialogs open under the title bar, never over it.
            covered: |_| false,
        },
    );
}

#[test]
fn commands_match_either_language_and_shortcut() {
    let item = PaletteItem {
        id: 0,
        ar: "نمط الفقرة: عنوان 1".into(),
        en: "Paragraph style: Heading 1".into(),
        keys: "Ctrl+S".into(),
    };
    let rows = ModelRc::new(slint::VecModel::from(vec![item]));
    let matches = |query| filter(&rows, query).row_count() == 1;
    assert!(matches("heading 1"));
    assert!(matches("عنوان"));
    assert!(matches("ctrl+s"));
    assert!(matches(""));
    assert!(!matches("italic"));
}

#[test]
fn the_command_with_the_name_that_was_typed_comes_first() {
    let names = [
        ("إعدادات الفقرة…", "Paragraph settings…"),
        ("حفظ باسم", "Save as"),
        // The kit adds this one after the commands of the app.
        ("الإعدادات", "Settings"),
        ("حفظ", "Save"),
        ("تصدير…", "Export…"),
    ];
    let items = names.map(|(ar, en)| PaletteItem {
        ar: ar.into(),
        en: en.into(),
        ..Default::default()
    });
    let rows = ModelRc::new(VecModel::from(items.to_vec()));
    let found = |query| -> Vec<_> {
        order(filter(&rows, query), query)
            .iter()
            .map(|c| c.en)
            .collect()
    };
    assert_eq!(found(" settings"), ["Settings", "Paragraph settings…"]);
    assert_eq!(found("الإعدادات"), ["Settings"]);
    assert_eq!(found("حفظ"), ["Save", "Save as"]);
    assert_eq!(found("export"), ["Export…"]);
    // Anything else stays in the order of the app.
    assert_eq!(found("sav"), ["Save as", "Save"]);
    assert_eq!(found(""), names.map(|n| n.1));
}

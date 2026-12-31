// SPDX-License-Identifier: MPL-2.0
//! The dialog that brings the styles of the document and those of a template
//! together. No name of a style and no path is logged.
use super::*;
use crate::OrganizerForm;
use nosos_core::organizer::{self, FileStyle, FileStyleKind};
use std::io::Read;

pub(super) const NOT_A_TEMPLATE: &str = "choose a Word template or document";
pub(super) const SAME_FILE: &str = "the organizer needs another file";
pub(super) const ALL_THERE: &str = "every style is there already";
/// The path was changed after its file was opened.
pub(super) const NOT_OPEN: &str = "the other file is not open";
const BAD: &str = "invalid style settings";
/// More than a file that can be read has.
const LARGEST: u64 = 64 * 1024 * 1024;

/// What the two lists show.
#[derive(Default)]
pub(super) struct Shelf {
    path: PathBuf,
    /// The other file as it was read, or nothing before one is open.
    bytes: Option<Vec<u8>>,
    own: Vec<FileStyle>,
    other: Vec<FileStyle>,
}

fn kind_name(kind: FileStyleKind, arabic: bool) -> &'static str {
    match (kind, arabic) {
        (FileStyleKind::Paragraph, true) => "نمط فقرة",
        (FileStyleKind::Paragraph, false) => "Paragraph style",
        (FileStyleKind::Character, true) => "نمط أحرف",
        (FileStyleKind::Character, false) => "Character style",
        (FileStyleKind::Table, true) => "نمط جدول",
        (FileStyleKind::Table, false) => "Table style",
        (FileStyleKind::List, true) => "نمط قائمة",
        (FileStyleKind::List, false) => "List style",
    }
}
/// How a style compares with the one of its name in the other file.
fn compared(style: &FileStyle, others: &[FileStyle], arabic: bool) -> &'static str {
    let there = others.iter().find(|o| o.is_called_as(style));
    match (there.map(|o| o.looks_like(style)), arabic) {
        (Some(true), true) => "متطابق",
        (Some(true), false) => "the same",
        (Some(false), true) => "مختلف",
        (Some(false), false) => "different",
        (None, true) => "هنا فقط",
        (None, false) => "only here",
    }
}
fn rows(
    styles: &[FileStyle],
    others: &[FileStyle],
    open: bool,
    arabic: bool,
) -> ModelRc<SharedString> {
    let row = |style: &FileStyle| -> SharedString {
        if open {
            format!("{} · {}", style.name, compared(style, others, arabic)).into()
        } else {
            style.name.as_str().into()
        }
    };
    model(styles.iter().map(row).collect())
}
fn place_of(styles: &[FileStyle], name: &str) -> i32 {
    let at = styles
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(name));
    at.map_or(-1, |i| i as i32)
}

/// The path is on this computer. A document can name a template on a server,
/// which is not to be asked before somebody chooses it.
fn is_local(path: &str) -> bool {
    let slashes = path.chars().take(2).filter(|c| matches!(c, '/' | '\\'));
    slashes.count() < 2 && !path.contains("://")
}

/// The file that a typed path names.
fn typed_path(text: &str) -> PathBuf {
    let path = PathBuf::from(text.trim().trim_matches('"'));
    std::path::absolute(&path).unwrap_or(path)
}

impl Shelf {
    /// Forget the other file, which no path names any more.
    fn close(&mut self) {
        self.path = PathBuf::new();
        self.bytes = None;
        self.other.clear();
    }
}

impl EditorController {
    /// Read the other file.
    fn open_shelf(&mut self, path: &str) -> Result<()> {
        self.shelf.close();
        let path = typed_path(path);
        if !has_extension(&path, &["dotx", "dotm", "docx", "docm"]) {
            return Err(NOT_A_TEMPLATE);
        }
        if self
            .place()
            .is_some_and(|own| same_file_identity(own, &path))
        {
            return Err(SAME_FILE);
        }
        let mut bytes = vec![];
        std::fs::File::open(&path)
            .and_then(|file| file.take(LARGEST + 1).read_to_end(&mut bytes))
            .map_err(|_| NOT_A_TEMPLATE)?;
        if bytes.len() as u64 > LARGEST {
            return Err(NOT_A_TEMPLATE);
        }
        self.shelf.other = organizer::file_styles(&bytes).map_err(|_| NOT_A_TEMPLATE)?;
        self.shelf.path = path;
        self.shelf.bytes = Some(bytes);
        Ok(())
    }

    /// Show both lists, with the style of this name chosen on this side.
    fn show_shelf(&self, ui: &EditorWindow, other: bool, name: &str) {
        let arabic = ui.get_ui_rtl();
        let shelf = &self.shelf;
        let open = shelf.bytes.is_some();
        ui.set_own_styles(rows(&shelf.own, &shelf.other, open, arabic));
        ui.set_other_styles(rows(&shelf.other, &shelf.own, open, arabic));
        let mut form = ui.get_organizer();
        form.open = open;
        let attached = self.edit.attached_template();
        form.attached = match (&attached, open) {
            (Some(path), true) => {
                Path::new(path) == shelf.path
                    || is_local(path) && same_file_identity(Path::new(path), &shelf.path)
            }
            (Some(_), false) => true,
            (None, _) => false,
        };
        form.own = if other {
            -1
        } else {
            place_of(&shelf.own, name)
        };
        form.other = if other {
            place_of(&shelf.other, name)
        } else {
            -1
        };
        ui.set_organizer(form);
        self.tell_style(ui);
    }

    /// What is known of the chosen style.
    fn tell_style(&self, ui: &EditorWindow) {
        let arabic = ui.get_ui_rtl();
        let form = ui.get_organizer();
        let shelf = &self.shelf;
        let (from, to, at) = if form.other >= 0 {
            (&shelf.other, &shelf.own, form.other)
        } else {
            (&shelf.own, &shelf.other, form.own)
        };
        let about = usize::try_from(at).ok().and_then(|at| from.get(at));
        let about = about.map_or_else(String::new, |style| {
            let made = match (style.custom, arabic) {
                (true, true) => "مخصص",
                (true, false) => "custom",
                (false, true) => "مضمّن",
                (false, false) => "built-in",
            };
            let mut told = format!("{} · {made}", kind_name(style.kind, arabic));
            if shelf.bytes.is_some() {
                told.push_str(" · ");
                told.push_str(compared(style, to, arabic));
            }
            told
        });
        ui.set_style_about(about.into());
    }

    /// Put the other file in its place with this in it.
    fn write_shelf(&mut self, ui: &EditorWindow, next: Vec<u8>) -> Result<()> {
        let path = self.shelf.path.clone();
        if self.is_in_managed_install_dir(&path) {
            return Err(INSTALL_DIR_SAVE_ERROR);
        }
        let old = self.shelf.bytes.as_deref().ok_or(BAD)?;
        if nosos_core::is_signed(old) && !self.signature_told {
            self.signature_told = true;
            return Err(SIGN_FIRST);
        }
        let done = crate::saving::save(&path, &next, FileStamp::of(old), ui.get_ui_rtl());
        let refused = done.err();
        if matches!(refused, None | Some(Refused::Kept(_))) {
            self.shelf.other = organizer::file_styles(&next)?;
            self.shelf.bytes = Some(next);
        }
        let Some(refused) = refused else {
            return Ok(());
        };
        let reason = crate::saving::reason_elsewhere(&refused);
        self.save_refused = Some(refused);
        self.show_shelf(ui, true, "");
        Err(reason)
    }

    /// Change the styles of the document, as one step to undo.
    fn change_own(&mut self, change: impl FnOnce(&mut EditSession) -> Result<()>) -> Result<()> {
        if !self.signature_told && self.edit.document().is_signed() {
            self.signature_told = true;
            return Err(SIGN_FIRST);
        }
        self.keep_place(|e| change(&mut e.edit))?;
        self.typing = None;
        self.shelf.own = self.edit.organized_styles()?;
        Ok(())
    }

    fn copy_between(&mut self, ui: &EditorWindow, ids: &[String], from_other: bool) -> Result<()> {
        let replace = ui.get_organizer().replace;
        if from_other {
            let bytes = self.shelf.bytes.take().ok_or(BAD)?;
            let done = self.change_own(|e| e.take_styles(&bytes, ids, replace).map(|_| ()));
            self.shelf.bytes = Some(bytes);
            done
        } else {
            let to = self.shelf.bytes.as_deref().ok_or(BAD)?;
            let next = self.edit.give_styles(to, ids, replace)?;
            self.write_shelf(ui, next)
        }
    }

    pub(super) fn organizer_command(
        &mut self,
        ui: &EditorWindow,
        open: bool,
        action: &str,
    ) -> Result<()> {
        if self.in_margin() || self.restricted || self.view_only.is_some() {
            return Err(RESTRICTED);
        }
        if open {
            if self.edit.document().odt_origin.is_some() {
                return Err("styles require DOCX");
            }
            self.leave_picture();
            self.shelf = Shelf {
                own: self.edit.organized_styles()?,
                ..Default::default()
            };
            let path = self.edit.attached_template().unwrap_or_default();
            // A template that is gone or elsewhere can be chosen again.
            let found = is_local(&path) && self.open_shelf(&path).is_ok();
            ui.set_organizer(OrganizerForm {
                path: path.as_str().into(),
                own: -1,
                other: -1,
                ..Default::default()
            });
            let first = self
                .shelf
                .own
                .first()
                .map_or("", |s| s.name.as_str())
                .to_owned();
            self.show_shelf(ui, false, &first);
            tracing::info!(
                own = self.shelf.own.len(),
                other = self.shelf.other.len(),
                attached = !path.is_empty(),
                found,
                "opened the style organizer"
            );
            ui.set_dialog("organizer".into());
            return Ok(());
        }
        let form = ui.get_organizer();
        let other = form.other >= 0;
        // The lists and the buttons are for the file at the path that is
        // shown, and nothing is written into another one.
        let moved = self.shelf.bytes.is_some() && typed_path(&form.path) != self.shelf.path;
        if moved || matches!(action, "path" | "open") {
            let name = usize::try_from(form.own)
                .ok()
                .and_then(|at| self.shelf.own.get(at))
                .map_or_else(String::new, |s| s.name.clone());
            self.shelf.close();
            self.show_shelf(ui, false, &name);
        }
        let needs = matches!(action, "attach" | "copy" | "copy-all");
        if self.shelf.bytes.is_none() && (needs || other && matches!(action, "rename" | "delete")) {
            return Err(NOT_OPEN);
        }
        let at = usize::try_from(form.own.max(form.other)).ok();
        let from = if other {
            &self.shelf.other
        } else {
            &self.shelf.own
        };
        let style = at.and_then(|at| from.get(at)).cloned();
        let mut name = style.as_ref().map_or_else(String::new, |s| s.name.clone());
        let mut shown = other;
        let arabic = ui.get_ui_rtl();
        let said = match action {
            "select" | "path" => {
                self.tell_style(ui);
                return Ok(());
            }
            "open" => {
                self.open_shelf(&form.path)?;
                None
            }
            "attach" => {
                let path = self.shelf.path.to_string_lossy().into_owned();
                self.change_own(|e| e.attach_template(Some(&path)))?;
                Some(("The template is attached.", "أُرفق القالب."))
            }
            "detach" => {
                self.change_own(|e| e.attach_template(None))?;
                Some(("The template is detached.", "فُصل القالب."))
            }
            "copy" => {
                let style = style.ok_or(BAD)?;
                self.copy_between(ui, &[style.id], other)?;
                shown = !other;
                Some(("Style copied.", "نُسخ النمط."))
            }
            "copy-all" => {
                let to = if other {
                    &self.shelf.own
                } else {
                    &self.shelf.other
                };
                let ids: Vec<String> = from
                    .iter()
                    .filter(|s| s.custom)
                    .filter(|s| form.replace || !to.iter().any(|t| t.is_called_as(s)))
                    .map(|s| s.id.clone())
                    .collect();
                if ids.is_empty() {
                    return Err(ALL_THERE);
                }
                self.copy_between(ui, &ids, other)?;
                Some(("Styles copied.", "نُسخت الأنماط."))
            }
            "rename" | "delete" => {
                let style = style.ok_or(BAD)?;
                let rename = action == "rename";
                name = if rename {
                    form.name.trim().to_owned()
                } else {
                    String::new()
                };
                if other {
                    let bytes = self.shelf.bytes.as_deref().ok_or(BAD)?;
                    let next = if rename {
                        organizer::rename_style(bytes, &style.id, &name)?
                    } else {
                        organizer::delete_style(bytes, &style.id)?
                    };
                    self.write_shelf(ui, next)?;
                } else if rename {
                    self.change_own(|e| e.rename_file_style(&style.id, &name))?;
                } else {
                    self.change_own(|e| e.delete_file_style(&style.id))?;
                }
                Some(if rename {
                    ("Style renamed.", "تغيّر اسم النمط.")
                } else {
                    ("Style deleted.", "حُذف النمط.")
                })
            }
            _ => return Err(BAD),
        };
        self.show_shelf(ui, shown, &name);
        self.hint = said.map(|(en, ar)| if arabic { ar } else { en });
        Ok(())
    }
}

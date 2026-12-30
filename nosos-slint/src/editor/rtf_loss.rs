// SPDX-License-Identifier: MPL-2.0
//! An RTF file has no place for some of a document. Nothing is written until
//! the user has read what would go, and has agreed.
use super::EditorController;
use crate::EditorWindow;
use nosos_core::{
    rtf::{rtf_losses, RtfLoss},
    store::FileStamp,
    write::same_file_identity,
    Document, Result,
};
use slint::ComponentHandle;
use std::path::{Path, PathBuf};

/// The dialog that asks.
pub(super) const DIALOG: &str = "rtf-loss";
/// Why the save stopped. What the user reads is in `about_loss`.
pub(super) const ASKS: &str = "an RTF file loses some of the document";

/// How the file was named, so that the save goes on in the same way.
#[derive(Clone, Copy)]
pub(super) enum Way {
    /// It is the open one.
    InPlace,
    /// Its path was typed, to save there or only to export (`true`).
    Typed(bool),
    /// It was chosen in the system's window, with what it held then.
    Chosen(bool, Option<FileStamp>),
}
pub(super) struct Ask {
    path: PathBuf,
    way: Way,
}
/// What is known of the loss of one file.
pub(super) struct Answer {
    path: PathBuf,
    lost: Vec<RtfLoss>,
    agreed: bool,
}

/// What an RTF file does not keep, in words.
fn name(lost: RtfLoss, arabic: bool) -> &'static str {
    let (ar, en) = match lost {
        RtfLoss::Headers => ("الترويسات والتذييلات", "headers and footers"),
        RtfLoss::Fields => (
            "تحديث الحقول مثل أرقام الصفحات والفهارس والإحالات (يبقى نصها الحالي)",
            "fields such as page numbers, contents lists and cross-references (their current text stays)",
        ),
        RtfLoss::Notes => ("الحواشي السفلية والختامية", "footnotes and endnotes"),
        RtfLoss::Comments => ("التعليقات", "comments"),
        RtfLoss::Changes => (
            "سجل التغييرات المتعقّبة (يعود النص المحذوف نصًا عاديًا)",
            "the record of tracked changes (deleted text comes back as ordinary text)",
        ),
        RtfLoss::Drawings => (
            "الرسوم والكائنات ومواضع الصور وتأثيراتها",
            "drawings and objects, and the places and effects of pictures",
        ),
        RtfLoss::Equations => ("المعادلات", "equations"),
        RtfLoss::Links => ("الروابط والإشارات المرجعية", "links and bookmarks"),
        RtfLoss::Forms => ("حقول النماذج", "form fields"),
        RtfLoss::Macros => ("وحدات الماكرو", "macros"),
        RtfLoss::Layout => (
            "إعداد الصفحة والمقاطع والأعمدة وفواصلها",
            "page setup, sections, columns and their breaks",
        ),
        RtfLoss::Headings => ("مستويات العناوين", "heading levels"),
        RtfLoss::Lists => (
            "ترقيم القوائم والرموز النقطية المخصّصة",
            "custom list numbering and bullets",
        ),
        RtfLoss::Tables => (
            "حدود الجداول وتظليلها وخلاياها المدمجة وتكرار صفوف العنوان وترتيب أعمدتها من اليمين",
            "table borders, shading, merged cells, repeating header rows and right-to-left columns",
        ),
        RtfLoss::Hidden => (
            "إخفاء النص المخفي (سيظهر)",
            "the hiding of hidden text (it will show)",
        ),
        RtfLoss::Formatting => (
            "بعض تنسيق النص، مثل النص المرتفع والحدود والتأثيرات",
            "some text formatting, such as superscript, borders and effects",
        ),
    };
    if arabic {
        ar
    } else {
        en
    }
}

/// The kind of Word file that keeps all of the document.
fn keeps_all(doc: &Document) -> &'static str {
    if doc.has_macros() {
        ".docm"
    } else {
        ".docx"
    }
}

/// What the command line says after it wrote this document as RTF: how many
/// kinds of things are not in the file, and no more than that. `None` when all
/// that matters is there.
pub fn rtf_export_note(doc: &Document) -> Option<String> {
    let lost = rtf_losses(doc).len();
    if lost == 0 {
        return None;
    }
    tracing::warn!(losses = lost, "RTF export left out part of the document");
    let kinds = if lost == 1 { "kind" } else { "kinds" };
    let word = keeps_all(doc);
    let advice = if doc.rtf_unread.is_empty() {
        format!("To keep everything, export as {word}.")
    } else {
        format!("Keep the original file: it has things that Nosos did not read. Export as {word} to lose no more.")
    };
    Some(format!(
        "warning: saving as RTF in Nosos left out {lost} {kinds} of content. {advice}"
    ))
}

impl EditorController {
    /// Stop a save that would lose something the user has not agreed to for
    /// this file.
    pub(super) fn agreed_to_lose(&mut self, path: &Path, lost: Vec<RtfLoss>) -> Result<()> {
        let agreed = self.rtf_answer.as_ref().is_some_and(|answer| {
            answer.agreed
                && answer.path == path
                && lost.iter().all(|lost| answer.lost.contains(lost))
        });
        if lost.is_empty() || agreed {
            return Ok(());
        }
        tracing::warn!(losses = lost.len(), "RTF save needs an answer");
        self.rtf_answer = Some(Answer {
            path: path.to_owned(),
            lost,
            agreed: false,
        });
        Err(ASKS)
    }

    /// Ask, when that is why the save stopped.
    pub(super) fn ask_about_loss(
        &mut self,
        ui: &EditorWindow,
        error: &'static str,
        path: &Path,
        way: Way,
    ) -> &'static str {
        if error == ASKS {
            self.rtf_ask = Some(Ask {
                path: path.to_owned(),
                way,
            });
            ui.set_dialog(DIALOG.into());
        }
        error
    }

    /// The user has read what goes and saves all the same.
    pub(super) fn save_with_loss(&mut self, ui: &EditorWindow) -> Result<()> {
        let Ask { path, way } = self.rtf_ask.take().ok_or("no destination")?;
        if let Some(answer) = &mut self.rtf_answer {
            answer.agreed = true;
            tracing::info!(losses = answer.lost.len(), "RTF save goes on");
        }
        self.unwritten = None;
        ui.set_dialog("".into());
        let saved = match way {
            Way::InPlace => self.save_in_place(ui),
            Way::Chosen(aside, stamp) => self.save_over(ui, &path, aside, stamp),
            Way::Typed(aside) => self.save(&path, aside).map_err(|error| {
                // Another name can be typed.
                ui.set_dialog(if aside { "export" } else { "save" }.into());
                self.ask_about_loss(ui, error, &path, way)
            }),
        };
        // The answer holds for the open file alone, as long as it is that.
        let own = self
            .place()
            .is_some_and(|own| same_file_identity(own, &path));
        if self.rtf_ask.is_none() && (saved.is_err() || !own) {
            self.rtf_answer = None
        }
        let saved = saved.map_err(|error| self.offer_copy(ui, error));
        if saved.is_err() && ui.get_dialog().is_empty() {
            self.closing = false
        }
        saved?;
        if self.closing && !self.dirty() {
            ui.hide().map_err(|_| "could not close editor")?
        } else if ui.get_dialog().is_empty() {
            ui.invoke_focus_editor()
        }
        Ok(())
    }

    /// What to tell in the dialog. Nothing while it does not ask.
    pub(super) fn about_loss(&self, arabic: bool) -> String {
        let (Some(_), Some(answer)) = (&self.rtf_ask, &self.rtf_answer) else {
            return String::new();
        };
        let lost = &answer.lost;
        let doc = self.edit.document();
        let word = keeps_all(doc);
        // What was not read from the file is in that file alone.
        let unread = !doc.rtf_unread.is_empty();
        let names: Vec<&str> = lost.iter().map(|lost| name(*lost, arabic)).collect();
        if arabic {
            let advice = if unread {
                "لم يقرأ نصوص كل ما في الملف الأصلي، فهو وحده يضم كل شيء. لتركه كما هو، ألغِ واحفظ عملك بصيغة"
            } else {
                "للإبقاء على كل شيء، ألغِ واحفظ بصيغة"
            };
            format!(
                "لا يحتفظ الحفظ بصيغة RTF في نصوص بكل ما في هذا المستند. سيُفقد منه: {}.\nلم يُكتب شيء بعد. {advice} \u{200e}{word}.",
                names.join("، ")
            )
        } else {
            let advice = if unread {
                "Nosos did not read all of the original file, so only that file has everything. To leave it as it is, cancel and save your work as"
            } else {
                "To keep everything, cancel and save as"
            };
            format!(
                "Saving as RTF in Nosos can't keep everything in this document. It would lose: {}.\nNothing has been written yet. {advice} {word}.",
                names.join("; ")
            )
        }
    }
}

// SPDX-License-Identifier: MPL-2.0
//! Native pickers and keyboard-editable paths use the same guarded commands.
use super::*;
use nosos_core::{
    automation,
    compare::{self, Options},
};

fn say(ui: &EditorWindow, en: &str, ar: &str) -> SharedString {
    if ui.get_ui_rtl() { ar } else { en }.into()
}

impl EditorController {
    /// Never include a path, document text, reviewer name or object label.
    pub(super) fn log_exchange(&self, action: &str, success: bool) {
        let event = match action {
            "compare" => "compare",
            "combine" => "combine",
            "clean" => "save_without_macros",
            "insert" => "insert_file",
            "extract" => "extract_file",
            "warning" => "embedded_file_warning",
            "automation" => "automation_disabled",
            _ => return,
        };
        tracing::info!(event, success, "Document file command");
        if let Some(folder) = &self.settings {
            let path = folder.join("document-operations.log");
            crate::update::append_event(
                Some(&path),
                if success { "INFO" } else { "WARN" },
                event,
                if success { "ok" } else { "refused" },
            );
        }
    }

    pub(super) fn show_exchange(&mut self, ui: &EditorWindow, task: &str) -> Result<()> {
        ui.set_file_warning_accepted(false);
        ui.set_file_error("".into());
        ui.set_file_original("".into());
        ui.set_file_revised("".into());
        ui.set_file_output("".into());
        ui.set_file_task(task.into());
        if task == "extract" {
            let files = self.body().document().embedded_files()?;
            ui.set_embedded_names(ModelRc::new(VecModel::from(
                files
                    .into_iter()
                    .map(|file| SharedString::from(file.name.as_str()))
                    .collect::<Vec<_>>(),
            )));
            ui.set_embedded_index(0);
            self.log_exchange("warning", true);
        }
        ui.set_dialog("file-tools".into());
        Ok(())
    }

    pub(super) fn browse_exchange(shared: &Rc<RefCell<Self>>, ui: &EditorWindow, field: &str) {
        let template = field == "template";
        let dialog = if template { "organizer" } else { "file-tools" };
        if ui.get_dialog() != dialog {
            return;
        }
        let task = ui.get_file_task();
        let output = matches!(field, "output" | "clean");
        let insert = task == "insert";
        let extract = task == "extract";
        let title = match field {
            "original" if insert => say(ui, "Insert text from file", "إدراج نص من ملف"),
            "original" => say(ui, "Original document", "المستند الأصلي"),
            "revised" => say(ui, "Revised document", "المستند المنقّح"),
            "template" => say(ui, "Word template or document", "قالب أو مستند Word"),
            _ if extract => say(ui, "Save embedded file", "حفظ الملف المضمّن"),
            _ => say(ui, "Save a new Word document", "حفظ مستند Word جديد"),
        }
        .to_string();
        let folder = shared.borrow().recent.folder();
        let weak = ui.as_weak();
        let controller = shared.clone();
        let target = field.to_owned();
        let finish = move |answer| {
            let Some(ui) = weak.upgrade() else { return };
            if ui.get_dialog() != dialog
                || ui.get_file_task() != task
                || controller.borrow().is_update_installing(&ui)
            {
                return;
            }
            match answer {
                Answer::Files(paths) => {
                    let Some(path) = paths.first() else { return };
                    let path = SharedString::from(path.to_string_lossy().as_ref());
                    match target.as_str() {
                        "original" => ui.set_file_original(path),
                        "revised" => ui.set_file_revised(path),
                        "template" => {
                            let mut form = ui.get_organizer();
                            form.path = path;
                            ui.set_organizer(form);
                            ui.invoke_command("organizer-action".into(), "open".into());
                        }
                        "clean" => {
                            ui.set_file_output(path);
                            let mut e = controller.borrow_mut();
                            let done = e.apply_exchange(&ui);
                            e.sync(&ui, done.err());
                        }
                        _ => ui.set_file_output(path),
                    }
                }
                Answer::Cancelled if target == "clean" => ui.set_dialog("".into()),
                Answer::Cancelled | Answer::Unavailable => (),
            }
            ui.invoke_focus_dialog();
        };
        if output {
            let (label, ext, name) = if extract {
                (say(ui, "All files", "كل الملفات"), "*", "")
            } else {
                (
                    say(ui, "Word document", "مستند Word"),
                    "docx",
                    if field == "clean" {
                        "Copy.docx"
                    } else {
                        "Comparison.docx"
                    },
                )
            };
            files::save(
                ui.window(),
                Save {
                    title,
                    kinds: vec![(label.to_string(), vec![ext.to_owned()])],
                    folder,
                    name: name.to_owned(),
                },
                finish,
            );
        } else {
            let extensions: &[&str] = if insert {
                &["docx", "odt", "fodt", "ott", "md", "markdown", "txt"]
            } else if template {
                &["dotx", "dotm", "docx", "docm"]
            } else {
                &["docx", "docm", "dotm"]
            };
            files::open(
                ui.window(),
                Ask {
                    title,
                    kinds: vec![(
                        say(ui, "Documents", "المستندات").to_string(),
                        extensions.iter().map(|&ext| ext.to_owned()).collect(),
                    )],
                    folder,
                    many: false,
                },
                finish,
            );
        }
    }

    pub(super) fn apply_exchange(&mut self, ui: &EditorWindow) -> Result<()> {
        if ui.get_dialog() != "file-tools" {
            return Err("unknown command");
        }
        let task = ui.get_file_task();
        let result = self.exchange(ui, &task);
        self.log_exchange(&task, result.is_ok());
        if let Err(error) = result {
            let message = match error {
                "warning required" => say(
                    ui,
                    "Review the security warning before saving.",
                    "راجع تحذير الأمان قبل الحفظ.",
                ),
                "invalid text file" => say(
                    ui,
                    "Choose a DOCX, ODT, FODT, OTT, Markdown or UTF-8 text file.",
                    "اختر ملف DOCX أو ODT أو FODT أو OTT أو Markdown أو نصًا بترميز UTF-8.",
                ),
                "invalid embedded file" => say(
                    ui,
                    "Could not read this embedded file.",
                    "تعذّرت قراءة الملف المضمّن.",
                ),
                _ => explained(error, ui.get_ui_rtl())
                    .map(SharedString::from)
                    .unwrap_or_else(|| {
                        say(
                            ui,
                            "Check the input files and choose a new output name.",
                            "تحقّق من ملفات الإدخال واختر اسمًا جديدًا للنسخة.",
                        )
                    }),
            };
            ui.set_file_error(message);
        } else {
            ui.set_file_warning_accepted(false);
            ui.set_dialog("".into());
        }
        result
    }

    fn exchange(&mut self, ui: &EditorWindow, task: &str) -> Result<()> {
        let source = ui.get_file_original();
        let source = Path::new(source.trim());
        let read = |path: &Path| crate::desktop::read(path).map_err(|_| FILE_UNREADABLE);
        if task == "insert" {
            if self.has_cells() {
                return Err("invalid selection");
            }
            let ext = source
                .extension()
                .and_then(|v| v.to_str())
                .ok_or("invalid text file")?;
            let data = read(source)?;
            self.leave_picture();
            let range = self.cursor.range;
            if let Some((_, _, p)) = self.cursor.cell {
                let (a, b) = range.ordered();
                let inner = DocRange::new(DocPos::new(p, a.offset), DocPos::new(p, b.offset));
                self.in_cell(|e| e.insert_file(inner, &data, ext))?;
            } else {
                self.cursor = Cursor::at(self.edit.insert_file(range, &data, ext)?);
            }
            self.typing = None;
            return Ok(());
        }
        let dest = ui.get_file_output();
        let dest = Path::new(dest.trim());
        if dest.as_os_str().is_empty() {
            return Err("no destination");
        }
        if self.is_in_managed_install_dir(dest) {
            return Err(INSTALL_DIR_SAVE_ERROR);
        }
        if task != "extract" && !has_extension(dest, &["docx"]) {
            return Err("save as .docx");
        }
        let revised = ui.get_file_revised();
        let revised = Path::new(revised.trim());
        let bytes = match task {
            "compare" | "combine" => {
                let opts = Options {
                    combine: task == "combine",
                    ignore_marks: ui.get_ignore_marks(),
                    ignore_tatweel: ui.get_ignore_tatweel(),
                    body: ui.get_compare_body(),
                    tables: ui.get_compare_tables(),
                    notes: ui.get_compare_notes(),
                    headers_footers: ui.get_compare_headers(),
                };
                compare::compare(&read(source)?, &read(revised)?, opts)?
            }
            "extract" => {
                if !ui.get_file_warning_accepted() {
                    return Err("warning required");
                }
                let files = self.body().document().embedded_files()?;
                let file = files
                    .get(ui.get_embedded_index() as usize)
                    .ok_or("invalid embedded file")?;
                tracing::info!("Embedded file warning accepted");
                file.payload()?
            }
            "clean" => {
                let bytes = automation::without_macros(self.edit.document())?;
                self.security.encode(bytes)?
            }
            _ => return Err("unknown command"),
        };
        write_new_file(&bytes, dest)?;
        if matches!(task, "compare" | "combine") {
            Mark::of(revised).settle(dest, &bytes);
            Mark::of(source).add_to(dest);
        } else {
            self.mark.settle(dest, &bytes);
        }
        Ok(())
    }
}

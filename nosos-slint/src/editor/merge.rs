// SPDX-License-Identifier: MPL-2.0
use super::*;
use nosos_core::merge::{discover, letters, letters_odt, marker, Place, Recipients};
use std::collections::HashSet;

const PDF_FAILED: &str = "could not render merged PDF";

#[derive(Default)]
pub(super) struct Session {
    list: Option<Recipients>,
    path: String,
    filter: String,
    index: usize,
    excluded: HashSet<usize>,
}

impl Session {
    pub(super) fn addresses(&self, arabic: bool) -> Result<Vec<String>> {
        let list = self.list.as_ref().ok_or("invalid recipient list")?;
        let rows: Vec<_> = list
            .matching(&self.filter)
            .into_iter()
            .filter(|i| !self.excluded.contains(i))
            .collect();
        list.addresses(&rows, arabic)
    }
}

/// The fields of a template and the places each one is in, in a line. A field
/// that is no column of the list is told apart.
fn fields_told(fields: &[(String, Vec<Place>)], list: &Recipients, ar: bool) -> String {
    let place = |place: &Place| match (place, ar) {
        (Place::Body, true) => "النص",
        (Place::Header, true) => "الترويسة",
        (Place::Footer, true) => "التذييل",
        (Place::Body, false) => "text",
        (Place::Header, false) => "header",
        (Place::Footer, false) => "footer",
    };
    let told = fields.iter().map(|(key, places)| {
        let known = matches!(key.as_str(), "NososGreeting" | "NososAddress")
            || list.headers.iter().any(|h| h.eq_ignore_ascii_case(key));
        let places: Vec<_> = places.iter().map(place).collect();
        let missing = match (known, ar) {
            (true, _) => "",
            (false, true) => " ✕ ليس في القائمة",
            (false, false) => " ✕ not in the list",
        };
        let and = if ar { "، " } else { ", " };
        format!("{key} ({}){missing}", places.join(and))
    });
    let title = if ar { "الحقول:" } else { "Fields:" };
    let told: Vec<_> = told.collect();
    format!("{title} {}", told.join(" · "))
}

/// The words of a merged letter with what is at the top and the foot of its
/// pages, each of them once.
fn letter_text(doc: &Document) -> String {
    let words = |all: &[Paragraph]| -> Vec<String> {
        all.iter()
            .map(|p| p.runs.iter().map(|r| r.text.as_str()).collect::<String>())
            .filter(|line| !line.trim().is_empty())
            .collect()
    };
    let mut aside: Vec<String> = vec![];
    let mut names: Vec<_> = doc.running.keys().collect();
    names.sort();
    let running = names.into_iter().flat_map(|name| words(&doc.running[name]));
    let first = words(&doc.header).into_iter().chain(words(&doc.footer));
    for line in first.chain(running) {
        if !aside.contains(&line) {
            aside.push(line)
        }
    }
    aside.join("\n")
}

fn draft(address: &str, subject: &str, body: &str) -> Result<String> {
    let (user, domain) = address.split_once('@').ok_or(LINK_REFUSED)?;
    if user.is_empty()
        || domain.is_empty()
        || !user
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
        || !domain
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c))
        || subject.chars().any(char::is_control)
    {
        return Err(LINK_REFUSED);
    }
    let encode = |s: &str| {
        url::form_urlencoded::byte_serialize(s.as_bytes())
            .collect::<String>()
            .replace('+', "%20")
    };
    Ok(format!(
        "mailto:{address}?subject={}&body={}",
        encode(subject),
        encode(&body.replace("\r\n", "\n").replace('\n', "\r\n"))
    ))
}

impl EditorController {
    pub(super) fn merge_command(&mut self, ui: &EditorWindow, action: &str) -> Result<()> {
        ui.set_dialog("merge".into());
        let ar = ui.get_ui_rtl();
        let msg = |en: &str, arabic: &str| SharedString::from(if ar { arabic } else { en });
        ui.set_merge_status("".into());
        ui.set_merge_fields("".into());
        ui.set_merge_preview("".into());
        if action.is_empty() && self.merge.list.is_none() {
            ui.set_merge_arabic(ar);
            return Ok(());
        }
        if matches!(action, "insert" | "greeting" | "address") {
            let key = match action {
                "greeting" => "NososGreeting".into(),
                "address" => "NososAddress".into(),
                _ => ui.get_merge_field(),
            };
            if self
                .merge
                .list
                .as_ref()
                .is_some_and(|l| l.headers.iter().any(|h| h == key.as_str()))
                || matches!(key.as_str(), "NososGreeting" | "NososAddress")
            {
                self.leave_picture();
                self.replace(self.cursor.range, &marker(&key))?;
                ui.set_dialog("".into());
            } else {
                ui.set_merge_status(msg("Choose a field.", "اختر حقلاً."))
            }
            return Ok(());
        }
        let result = self.merge_output(ui, action);
        tracing::info!(success = result.is_ok(), "mail merge operation completed");
        if let Err(reason) = result {
            ui.set_merge_status(match reason {
                "invalid recipient list" => msg(
                    "Check the list path, headers and rows.",
                    "تحقق من مسار القائمة والعناوين والصفوف.",
                ),
                "unknown merge field" => msg(
                    "A column is missing. Check field names.",
                    "عمود مفقود. راجع أسماء الحقول.",
                ),
                LINK_REFUSED => msg(
                    "Check the Email column and subject.",
                    "راجع عمود البريد والموضوع.",
                ),
                PDF_FAILED | "partial merge" => msg(
                    "Nosos could not render the complete PDF. Try exporting as DOCX.",
                    "تعذّر إنشاء ملف PDF كاملاً. جرّب التصدير بصيغة DOCX.",
                ),
                "invalid merge template" => msg(
                    "Insert a field and include at least one row.",
                    "أدرج حقلاً واختر صفاً واحداً على الأقل.",
                ),
                _ => msg(
                    "Could not finish. Check the list and use a new output name.",
                    "تعذر الإكمال. تحقق من القائمة واختر اسم ملف جديداً.",
                ),
            });
        }
        Ok(())
    }

    fn merge_output(&mut self, ui: &EditorWindow, action: &str) -> Result<()> {
        let ar = ui.get_ui_rtl();
        let path = ui.get_merge_source().to_string();
        if action == "load" {
            self.merge = Session::default();
            ui.set_merge_headers(ModelRc::default());
            let file = Path::new(path.trim());
            let data = crate::desktop::read(file).map_err(|_| "invalid recipient list")?;
            let list = Recipients::read(
                &data,
                file.extension().and_then(|e| e.to_str()).unwrap_or(""),
            )?;
            ui.set_merge_headers(ModelRc::new(VecModel::from(
                list.headers
                    .iter()
                    .map(|s| SharedString::from(s.as_str()))
                    .collect::<Vec<_>>(),
            )));
            ui.set_merge_field(list.headers[0].as_str().into());
            self.merge.path = path.clone();
            self.merge.list = Some(list);
        }
        let session = &mut self.merge;
        let list = session
            .list
            .as_ref()
            .filter(|_| session.path == path)
            .ok_or("invalid recipient list")?;
        let filter = ui.get_merge_filter().to_string();
        if session.filter != filter {
            session.index = 0;
            session.filter = filter
        }
        let rows = list.matching(&session.filter);
        if rows.is_empty() {
            ui.set_merge_status(
                if ar {
                    "لا توجد نتائج"
                } else {
                    "No matching rows"
                }
                .into(),
            );
            return Ok(());
        }
        match action {
            "next" => session.index = (session.index + 1) % rows.len(),
            "prev" => session.index = (session.index + rows.len() - 1) % rows.len(),
            "toggle" => {
                let i = rows[session.index];
                if !session.excluded.remove(&i) {
                    session.excluded.insert(i);
                }
            }
            _ => {}
        }

        let row = rows[session.index];
        let included: Vec<_> = rows
            .iter()
            .copied()
            .filter(|i| !session.excluded.contains(i))
            .collect();
        let selected = !session.excluded.contains(&row);
        ui.set_merge_included(selected);
        let position = format!(
            "{} / {} · {} · {}",
            session.index + 1,
            rows.len(),
            included.len(),
            if ar { "محدد" } else { "included" }
        );
        ui.set_merge_status(position.into());
        let arabic = ui.get_merge_arabic();
        let list = self.merge.list.as_ref().ok_or("invalid recipient list")?;
        let recipient = list
            .headers
            .iter()
            .map(|h| list.value(row, h, false))
            .collect::<Result<Vec<_>>>()?
            .join(" · ");
        ui.set_merge_preview(recipient.clone().into());
        if action == "load" {
            return Ok(());
        }
        if self.edit.document().has_macros() || self.edit.document().is_signed() {
            return Err("invalid merge template");
        }
        let template = write_docx(self.edit.document())?;
        if matches!(action, "docx" | "odt" | "pdf" | "each") {
            if included.is_empty() {
                return Err("invalid merge template");
            }
            let name = ui.get_merge_output();
            if name.trim().is_empty() {
                return Err("missing output name");
            }
            let base = Path::new(name.trim());
            let write = |path: &Path, bytes: &[u8]| {
                if self.is_in_managed_install_dir(path) {
                    return Err(INSTALL_DIR_SAVE_ERROR);
                }
                write_new_file(bytes, path)
            };
            if action == "each" {
                let stem = base
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .ok_or("missing output name")?;
                let paths: Vec<_> = included
                    .iter()
                    .map(|i| base.with_file_name(format!("{stem}-{:04}.docx", i + 1)))
                    .collect();
                if paths.iter().any(|p| p.exists()) {
                    return Err("output exists");
                }
                for (i, p) in included.iter().zip(paths) {
                    write(&p, &letters(&template, list, &[*i], arabic)?)?
                }
            } else {
                let path = base.with_extension(action);
                if action == "odt" {
                    write(&path, &letters_odt(&template, list, &included, arabic)?)?;
                    ui.set_merge_status(if ar { "تم الحفظ" } else { "Saved" }.into());
                    return Ok(());
                }
                let bytes = letters(&template, list, &included, arabic)?;
                if action == "pdf" {
                    let job = crate::print::to_pdf(nosos_core::parse(&bytes)?, "")
                        .map_err(|_| PDF_FAILED)?;
                    if job.partial {
                        return Err("partial merge");
                    }
                    write(&path, &job.pdf)?;
                } else {
                    write(&path, &bytes)?
                }
            }
            ui.set_merge_status(if ar { "تم الحفظ" } else { "Saved" }.into());
            return Ok(());
        }
        let fields = discover(&template)?;
        if !fields.is_empty() {
            ui.set_merge_fields(fields_told(&fields, list, ar).into());
        }
        let merged = EditSession::open(&letters(&template, list, &[row], arabic)?)?;
        let text = merged.full_text();
        let aside = letter_text(merged.document());
        let aside = if aside.is_empty() {
            aside
        } else {
            let title = if ar {
                "الترويسة والتذييل"
            } else {
                "Header and footer"
            };
            format!("\n\n— {title} —\n{aside}")
        };
        ui.set_merge_preview(format!("{recipient}\n\n{text}{aside}").into());
        tracing::info!(
            fields = fields.len(),
            in_headers = fields
                .iter()
                .filter(|(_, all)| all.iter().any(|place| *place != Place::Body))
                .count(),
            "previewed a merged letter"
        );
        if action == "email" {
            if !selected {
                return Err("invalid merge template");
            }
            let link = draft(
                list.email(row).ok_or(LINK_REFUSED)?,
                &ui.get_merge_subject(),
                &text,
            )?;
            self.ask_link(ui, link)?;
        }
        Ok(())
    }
}

#[test]
fn one_recipient_and_encoded_content() {
    assert_eq!(
        draft("a+b@example.org", "A & B", "س\n+?").unwrap(),
        "mailto:a+b@example.org?subject=A%20%26%20B&body=%D8%B3%0D%0A%2B%3F"
    );
    for bad in ["a@b?bcc=x", "a@b,c@d", "a%0a@b", "@b"] {
        assert!(draft(bad, "", "").is_err())
    }
    assert!(draft("a@b", "x\r\nbcc:y", "").is_err());
}

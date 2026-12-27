// SPDX-License-Identifier: MPL-2.0
use super::*;

impl EditorController {
    pub(super) fn form_control(&mut self, ui: &EditorWindow, cmd: &str) -> Result<()> {
        if self.in_margin() {
            return Err(RESTRICTED);
        }
        let index = ui.get_control_index().max(0) as usize;
        match cmd {
            "controls" | "control-select" => {
                let fields = self.edit.controls()?;
                let index = if cmd == "controls" { 0 } else { index };
                let ar = ui.get_ui_rtl();
                ui.set_control_names(model(
                    fields
                        .iter()
                        .enumerate()
                        .map(|(i, f)| {
                            let kind = match (f.kind, ar) {
                                ("check", true) => "مربع اختيار",
                                ("check", false) => "Checkbox",
                                ("date", true) => "تاريخ",
                                ("date", false) => "Date",
                                (_, true) => "قائمة",
                                _ => "List",
                            };
                            format!("{}. {kind}  {}", i + 1, f.title).into()
                        })
                        .collect(),
                ));
                ui.set_control_index(index as i32);
                ui.set_control_kind("".into());
                ui.set_control_hint("".into());
                if let Some(f) = fields.get(index) {
                    ui.set_control_kind(f.kind.into());
                    ui.set_control_hint(f.hint.clone().into());
                    ui.set_control_checked(f.value == "1");
                    ui.set_control_options(model(
                        f.options.iter().map(|s| s.as_str().into()).collect(),
                    ));
                    ui.set_control_choice(f.value.parse().unwrap_or(0));
                    ui.set_control_hijri(false);
                    let mut date = f.value.split('-').map(|v| v.parse::<i32>().ok());
                    ui.set_control_year(date.next().flatten().unwrap_or(2026));
                    ui.set_control_month(date.next().flatten().unwrap_or(1));
                    ui.set_control_day(date.next().flatten().unwrap_or(1));
                }
                ui.set_dialog("controls".into());
                return Ok(());
            }
            "control-save" => {
                if self.restricted && self.security.mode != "forms" {
                    return Err(RESTRICTED);
                }
                let value = match ui.get_control_kind().as_str() {
                    "check" => u8::from(ui.get_control_checked()).to_string(),
                    "list" => ui.get_control_choice().to_string(),
                    "date" => nosos_core::controls::date_value(
                        ui.get_control_year(),
                        ui.get_control_month(),
                        ui.get_control_day(),
                        ui.get_control_hijri(),
                    )?,
                    _ => return Err("invalid form control"),
                };
                self.edit.fill_control(index, &value)?;
                self.security.field_edit = true;
                self.cursor = Cursor::default();
            }
            "control-insert" => {
                if self.restricted {
                    return Err(RESTRICTED);
                }
                let kind = match ui.get_new_kind() {
                    0 => "check",
                    1 => "list",
                    _ => "date",
                };
                self.edit.insert_control(
                    kind,
                    &ui.get_new_title(),
                    &ui.get_new_hint(),
                    &ui.get_new_options(),
                )?;
                self.cursor = Cursor::at(DocPos::new(self.edit.block_count() - 1, 0));
                ui.set_new_title("".into());
                ui.set_new_hint("".into());
                ui.set_new_options("".into());
            }
            _ => return Err("invalid form control"),
        }
        tracing::debug!(
            inserted = cmd == "control-insert",
            "Word form transaction prepared"
        );
        ui.set_dialog("".into());
        Ok(())
    }
}

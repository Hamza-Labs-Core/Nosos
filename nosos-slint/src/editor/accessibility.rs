// SPDX-License-Identifier: MPL-2.0
use super::*;
use nosos_core::edit::{Finding, Problem};

fn label(item: &Finding, ar: bool) -> SharedString {
    let action = match (item.problem, ar) {
        (Problem::Description, false) => "Add a picture description".into(),
        (Problem::Description, true) => "إضافة وصف للصورة".into(),
        (Problem::Header, false) => "Mark first row as table header".into(),
        (Problem::Header, true) => "تعيين الصف الأول رأسًا للجدول".into(),
        (Problem::Heading(h), false) => format!("Skipped level — use Heading {h}"),
        (Problem::Heading(h), true) => format!("مستوى مفقود — استخدام عنوان {h}"),
        (Problem::Direction, false) => "Set Arabic paragraph right to left".into(),
        (Problem::Direction, true) => "ضبط اتجاه الفقرة العربية من اليمين إلى اليسار".into(),
        (Problem::Language, false) => "Set text language to Arabic".into(),
        (Problem::Language, true) => "تعيين لغة النص إلى العربية".into(),
        (Problem::Contrast(c), false) => format!(
            "Weak contrast — use {} text",
            if c[0] == 0 { "black" } else { "white" }
        ),
        (Problem::Contrast(c), true) => format!(
            "تباين ضعيف — استخدام نص {}",
            if c[0] == 0 { "أسود" } else { "أبيض" }
        ),
    };
    let n = item.at.0 + 1;
    let place = match (item.at.1, ar) {
        (Some((r, c, _)), false) => format!("Table {n}, row {}, cell {}", r + 1, c + 1),
        (Some((r, c, _)), true) => format!("جدول {n}، صف {}، خلية {}", r + 1, c + 1),
        (None, false) => format!("Paragraph {n}"),
        (None, true) => format!("فقرة {n}"),
    };
    format!("{place} · {action}").into()
}

impl EditorController {
    pub(super) fn show_accessibility(&self, ui: &EditorWindow, first: bool) {
        let issues = self.edit.accessibility();
        let index = if first {
            0
        } else {
            ui.get_access_index()
                .max(0)
                .min(issues.len().saturating_sub(1) as i32)
        };
        tracing::debug!(findings = issues.len(), "Checked accessibility");
        let labels: Vec<_> = issues
            .iter()
            .map(|item| label(item, ui.get_ui_rtl()))
            .collect();
        ui.set_access_pictures(ModelRc::new(VecModel::from(
            issues
                .iter()
                .map(|f| f.problem == Problem::Description)
                .collect::<Vec<_>>(),
        )));
        ui.set_access_items(ModelRc::new(VecModel::from(labels)));
        ui.set_access_index(index);
        ui.set_access_description("".into());
        ui.set_dialog("accessibility".into());
    }

    pub(super) fn access_action(&mut self, ui: &EditorWindow, fix: bool) -> Result<()> {
        let issues = self.edit.accessibility();
        let item = issues
            .get(ui.get_access_index() as usize)
            .ok_or("invalid selection")?;
        if fix {
            self.edit
                .fix_accessibility(item, ui.get_access_description().as_str())?;
        } else {
            let pos = |offset| DocPos::new(item.at.0, offset);
            self.cursor = Cursor {
                range: DocRange::new(pos(item.start), pos(item.end)),
                cell: item.at.1,
                ..Default::default()
            };
            self.viewed = None;
            self.typing = None;
            self.edit.break_typing_coalesce();
            ui.set_dialog("".into());
        }
        Ok(())
    }
}

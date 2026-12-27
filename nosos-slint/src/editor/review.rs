// SPDX-License-Identifier: MPL-2.0
use super::*;
use nosos_core::review::{Entry, Kind, Review, View};

#[derive(Default)]
pub(super) struct Preview {
    pages: Vec<Page>,
    labels: Vec<SharedString>,
    locations: Vec<Option<(usize, f32, f32)>>,
    page: usize,
    index: usize,
}

fn label(entry: &Entry, ar: bool) -> SharedString {
    let info = &entry.info;
    let pair = match info.kind {
        Kind::Insertion => ("Inserted", "إدراج"),
        Kind::Deletion => ("Deleted", "حذف"),
        Kind::From => ("Moved from", "نقل من"),
        Kind::To => ("Moved to", "نقل إلى"),
        Kind::Formatting => ("Formatting", "تغيير التنسيق"),
    };
    let author = if info.author.is_empty() {
        if ar {
            "مؤلف غير معروف"
        } else {
            "Unknown author"
        }
    } else {
        info.author.as_ref()
    };
    let date = if info.date.is_empty() {
        if ar {
            "الوقت غير معروف"
        } else {
            "Time unknown"
        }
    } else {
        info.date.as_ref()
    };
    format!(
        "{} · \u{2068}{author}\u{2069} · \u{2068}{date}\u{2069} · \u{2068}{}\u{2069}",
        if ar { pair.1 } else { pair.0 },
        entry.sample
    )
    .into()
}

fn targets(link: &str) -> impl Iterator<Item = usize> + '_ {
    link.strip_prefix("review:")
        .into_iter()
        .flat_map(|s| s.split(':'))
        .filter_map(|s| s.parse().ok())
}

impl Preview {
    pub(super) fn show(&mut self, ui: &EditorWindow, doc: &Document, arg: &str) -> Result<()> {
        let ar = ui.get_ui_rtl();
        if let Some(coords) = arg.strip_prefix("hover ") {
            let mut values = coords
                .split_whitespace()
                .filter_map(|s| s.parse::<f32>().ok());
            let label = self
                .pages
                .get(self.page)
                .and_then(|p| p.link(values.next()? * p.width, values.next()? * p.height))
                .into_iter()
                .flat_map(targets)
                .filter_map(|i| self.labels.get(i))
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(" · ");
            ui.set_review_hover(label.into());
            return Ok(());
        }
        let mut jump = true;
        match arg {
            "" | "0" | "1" | "2" | "3" => {
                let view = match arg {
                    "1" => View::Simple,
                    "2" => View::Final,
                    "3" => View::Original,
                    _ => View::All,
                };
                let review = Review::new(doc, view);
                let pages = nosos_core::layout(&review.document)?;
                let mut locations = vec![None; review.entries.len()];
                for (n, page) in pages.iter().enumerate() {
                    for item in &page.items {
                        if let Item::Link(rect, link) = item {
                            for i in targets(link) {
                                if let Some(place) = locations.get_mut(i) {
                                    place.get_or_insert((
                                        n,
                                        rect.x / page.width,
                                        (rect.y + rect.h) / page.height,
                                    ));
                                }
                            }
                        }
                    }
                }
                tracing::debug!(?view, changes = locations.len(), "Review opened");
                self.pages = pages;
                self.locations = locations;
                self.labels = review.entries.iter().map(|e| label(e, ar)).collect();
                if arg.is_empty() {
                    self.index = 0;
                    self.page = 0;
                    ui.set_review_mode(0);
                }
                ui.set_review_items(model(self.labels.clone()));
            }
            "prev" => self.index = self.index.saturating_sub(1),
            "next" => self.index += 1,
            "pick" => self.index = ui.get_review_index().max(0) as usize,
            "back" => {
                self.page = self.page.saturating_sub(1);
                jump = false;
            }
            "forward" => {
                self.page += 1;
                jump = false;
            }
            _ => return Ok(()),
        }
        self.index = self.index.min(self.labels.len().saturating_sub(1));
        if jump {
            if let Some(Some((n, _, _))) = self.locations.get(self.index) {
                self.page = *n;
            }
        }
        self.page = self.page.min(self.pages.len().saturating_sub(1));
        let page = self.pages.get(self.page).ok_or("page index")?;
        let (image, partial) = render(page, 1.25, ui.window().scale_factor(), 0)?;
        let location = self
            .locations
            .get(self.index)
            .copied()
            .flatten()
            .filter(|(n, _, _)| *n == self.page);
        ui.set_review_x(location.map_or(-1., |(_, x, _)| x));
        ui.set_review_y(location.map_or(-1., |(_, _, y)| y));
        ui.set_review_image(image);
        ui.set_review_ratio(page.width / page.height.max(1.));
        ui.set_review_text(page.text.as_str().into());
        ui.set_review_hover(SharedString::default());
        ui.set_review_index(self.index as i32);
        ui.set_review_page(self.page as i32);
        ui.set_review_pages(self.pages.len() as i32);
        ui.set_review_partial(partial || page.truncated);
        ui.set_dialog("review".into());
        Ok(())
    }
}

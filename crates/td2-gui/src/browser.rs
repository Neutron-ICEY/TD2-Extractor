use crate::{
    backend::{Backend, Category, Job, PAGE_SIZE, Query},
    interactive,
    theme::{ACCENT, BASE, INK, LINE, PANEL, SOFT, TINT, number, size, subtle},
};
use eframe::egui::{
    self, Align, Button, Color32, CursorIcon, FontId, Key, Layout, Modifiers, Rect, RichText,
    Sense, Stroke, StrokeKind, TextEdit, Ui, pos2, vec2,
};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};
use td2_core::{Availability, Item};

const CATEGORIES: [(Category, &str); 7] = [
    (Category::All, "All"),
    (Category::Image, "Images"),
    (Category::Material, "Materials"),
    (Category::Audio, "Audio"),
    (Category::Model, "Models"),
    (Category::Animation, "Animations"),
    (Category::Bv2, "BV2"),
];

const AVAILABILITY: [(Option<Availability>, &str); 10] = [
    (None, "All states"),
    (Some(Availability::Available), "Available"),
    (Some(Availability::Installed), "Installed"),
    (Some(Availability::Missing), "Missing"),
    (Some(Availability::Unsupported), "Unsupported"),
    (
        Some(Availability::InstalledUnsupported),
        "Installed, unsupported",
    ),
    (
        Some(Availability::MissingUnsupported),
        "Missing, unsupported",
    ),
    (Some(Availability::Marked), "Marked"),
    (Some(Availability::InstalledMarked), "Installed, marked"),
    (Some(Availability::MissingMarked), "Missing, marked"),
];

#[derive(Default)]
pub struct Browser {
    query: Query,
    deadline: Option<Instant>,
    selected: BTreeSet<usize>,
    focus: Option<usize>,
    anchor: Option<usize>,
    rewind: bool,
}

impl Browser {
    pub fn count(&self) -> usize {
        self.selected.len()
    }

    pub fn current(&self) -> Option<usize> {
        self.focus
    }

    pub fn can_export(&self) -> bool {
        self.deadline.is_none() && !self.selected.is_empty()
    }

    pub fn selected_ids(&self, rows: &[Item]) -> Vec<String> {
        if self.deadline.is_some() {
            return Vec::new();
        }
        self.selected
            .iter()
            .filter_map(|&i| rows.get(i))
            .map(|item| item.id.clone())
            .collect()
    }

    fn choose(&mut self, index: usize, toggle: bool, range: bool) {
        if range && let Some(anchor) = self.anchor {
            if !toggle {
                self.selected.clear();
            }
            self.selected.extend(index.min(anchor)..=index.max(anchor));
        } else {
            self.anchor = Some(index);
            if !toggle {
                self.selected.clear();
            }
            if !self.selected.insert(index) {
                self.selected.remove(&index);
            }
        }
        self.focus = self
            .selected
            .contains(&index)
            .then_some(index)
            .or_else(|| self.focus.filter(|i| self.selected.contains(i)))
            .or_else(|| self.selected.last().copied());
    }

    fn select_page(&mut self, count: usize) {
        if self.count() == count {
            self.clear();
        } else {
            self.selected = (0..count).collect();
            self.focus = self.focus.or(Some(0));
            self.anchor = self.focus;
        }
    }

    fn clear(&mut self) {
        self.selected.clear();
        self.focus = None;
        self.anchor = None;
    }

    fn search(&mut self, backend: &mut Backend, page: usize) {
        self.clear();
        self.deadline = None;
        self.rewind = true;
        backend.search(self.query.clone(), page);
    }

    fn filters(&mut self, ui: &mut Ui, backend: &mut Backend) {
        let mut submit = false;
        let mut edited = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 352.).max(128.);
            let keywords = ui.add_sized(
                [width, 29.],
                TextEdit::singleline(&mut self.query.keywords)
                    .hint_text("Search paths    Ctrl+F")
                    .char_limit(1024),
            );
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
                keywords.request_focus();
            }
            let extensions = ui
                .add_sized(
                    [83., 29.],
                    TextEdit::singleline(&mut self.query.extensions)
                        .hint_text("Extension")
                        .char_limit(256),
                )
                .on_hover_text("Separate extensions with commas, e.g. dds,tga.");
            edited = keywords.changed() || extensions.changed();
            submit = (keywords.lost_focus() || extensions.lost_focus())
                && ui.input(|i| i.key_pressed(Key::Enter));
            let current = AVAILABILITY
                .iter()
                .find(|(value, _)| *value == self.query.availability);
            egui::ComboBox::from_id_salt("availability")
                .width(175.)
                .selected_text(current.map_or("All states", |(_, text)| *text))
                .show_ui(ui, |ui| {
                    for (value, label) in AVAILABILITY {
                        submit |= ui
                            .selectable_value(&mut self.query.availability, value, label)
                            .changed();
                    }
                });
            submit |= ui.add_sized([66., 29.], Button::new("Search")).clicked();
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            if ui.available_width() < 560. {
                ui.spacing_mut().button_padding.x = 6.;
            }
            for (category, text) in CATEGORIES {
                let active = self.query.category == category;
                let label = RichText::new(text).color(if active { ACCENT } else { SOFT });
                let response = ui.add(Button::selectable(active, label));
                if response.clicked() {
                    self.query.category = category;
                    submit = true;
                }
                if category == Category::Bv2 {
                    response.on_hover_text(
                        "Lists candidates by extension. Preview checks the file contents.",
                    );
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Reset").clicked() {
                    self.query = Query::default();
                    submit = true;
                }
            });
        });
        if edited {
            self.deadline = Some(Instant::now() + Duration::from_millis(320));
        }
        if submit || self.deadline.is_some_and(|at| at <= Instant::now()) {
            self.search(backend, 0);
        } else if let Some(at) = self.deadline {
            ui.ctx()
                .request_repaint_after(at.saturating_duration_since(Instant::now()));
        }
    }

    pub fn show(&mut self, ui: &mut Ui, backend: &mut Backend) {
        let ready = interactive(backend) && backend.info.is_some();
        ui.add_enabled_ui(ready, |ui| self.filters(ui, backend));
        if backend.rows.is_empty() {
            ui.add_space((ui.available_height() * 0.35).max(0.));
            ui.vertical_centered(|ui| {
                if matches!(backend.job, Some(Job::Setup | Job::Rebuild | Job::Search)) {
                    ui.spinner();
                    ui.label(subtle(if backend.job == Some(Job::Search) {
                        "Searching…"
                    } else {
                        "Preparing catalog…"
                    }));
                } else if backend.info.is_none() {
                    ui.label("Select the game folder or open a TOC file.");
                    if ui.button("Retry").clicked() {
                        backend.retry();
                    }
                } else {
                    ui.label(subtle(if backend.error.is_some() {
                        "Check your filters and search again."
                    } else {
                        "No matching assets"
                    }));
                }
            });
            return;
        }

        let before = self.focus;
        let mut clicked = false;
        ui.add_enabled_ui(ready && self.deadline.is_none(), |ui| {
            let count = backend.rows.len();
            let header = table_row(ui, None, self.count() == count, self.count() > 0);
            if header.on_hover_text("Select or clear this page.").clicked() {
                self.select_page(count);
            }
            let height = (ui.available_height() - 36.).max(45.);
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt("assets")
                .max_height(height)
                .auto_shrink([false, false]);
            if std::mem::take(&mut self.rewind) {
                scroll = scroll.vertical_scroll_offset(0.);
            }
            ui.spacing_mut().item_spacing.y = 0.;
            scroll.show_rows(ui, 45., count, |ui, range| {
                for i in range {
                    let item = &backend.rows[i];
                    let response = table_row(
                        ui,
                        Some(item),
                        self.selected.contains(&i),
                        self.focus == Some(i),
                    );
                    if response.clicked() {
                        let box_clicked = response
                            .interact_pointer_pos()
                            .is_some_and(|p| p.x < response.rect.left() + 33.);
                        let mods = ui.input(|i| i.modifiers);
                        self.choose(i, mods.command || box_clicked, mods.shift);
                        clicked = true;
                    }
                    response.on_hover_text(format!(
                        "{}\n{}    {} bytes",
                        item.path,
                        item.id,
                        number(item.decoded_size)
                    ));
                }
            });
            ui.add_space(6.);
            self.pages(ui, backend);
        });
        if let Some(i) = self.focus
            && (before != self.focus || clicked)
            && let Some(item) = backend.rows.get(i)
        {
            backend.select(item.id.clone());
        }
    }

    fn pages(&mut self, ui: &mut Ui, backend: &mut Backend) {
        let pages = backend.total.div_ceil(PAGE_SIZE).max(1);
        let mut current = backend.page + 1;
        ui.horizontal(|ui| {
            ui.label(subtle(format!("Results  {}", number(backend.total as u64))));
            if ui.available_width() > 345. {
                let start = backend.page * PAGE_SIZE + 1;
                let end = backend.page * PAGE_SIZE + backend.rows.len();
                ui.label(subtle(format!("{start}–{end}")));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_enabled(current < pages, Button::new("Next"))
                    .clicked()
                {
                    current += 1;
                }
                ui.label(subtle(format!("/ {pages}")));
                ui.add(
                    egui::DragValue::new(&mut current)
                        .range(1..=pages)
                        .update_while_editing(false)
                        .speed(0.15),
                )
                .on_hover_text("Click to enter a page number or drag to change pages.");
                if ui
                    .add_enabled(current > 1, Button::new("Previous"))
                    .clicked()
                {
                    current -= 1;
                }
            });
        });
        if current != backend.page + 1 {
            self.search(backend, current - 1);
        }
    }
}

pub fn status(item: &Item) -> &'static str {
    match (item.installed, item.unsupported) {
        (true, false) => "Available",
        (false, false) => "Missing",
        (true, true) => "Unsupported",
        (false, true) => "Missing / unsupported",
    }
}

fn table_row(ui: &mut Ui, item: Option<&Item>, selected: bool, focused: bool) -> egui::Response {
    let height = if item.is_some() { 45. } else { 29. };
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
    let painter = ui.painter_at(rect);
    let fill = if item.is_none() {
        PANEL
    } else if selected {
        TINT
    } else if response.hovered() {
        LINE
    } else {
        BASE
    };
    painter.rect_filled(rect, 1., fill);
    if focused && item.is_some() {
        painter.vline(rect.left() + 1., rect.y_range(), Stroke::new(2_f32, ACCENT));
    }
    let center = rect.left_center() + vec2(16., 0.);
    let mark = Rect::from_center_size(center, vec2(14., 14.));
    painter.rect_stroke(
        mark,
        2.,
        Stroke::new(1_f32, if selected { ACCENT } else { SOFT }),
        StrokeKind::Inside,
    );
    if selected {
        painter.rect_filled(mark, 2., ACCENT);
        let stroke = Stroke::new(1.8_f32, BASE);
        let middle = center + vec2(-1., 3.);
        painter.line_segment([center + vec2(-4., 0.), middle], stroke);
        painter.line_segment([middle, center + vec2(4., -3.)], stroke);
    } else if item.is_none() && focused {
        painter.hline(
            mark.x_range().shrink(3.),
            center.y,
            Stroke::new(2_f32, ACCENT),
        );
    }
    let end = rect.right() - 10.;
    let state = end - 95.;
    let bytes = state - 84.;
    let kind = bytes - 80.;
    let path = rect.left() + 34.;
    let cell = |x: f32, right: f32, y: f32, text: &str, pt: f32, color: Color32| {
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.to_owned(),
            FontId::proportional(pt),
            color,
        );
        job.wrap.max_width = (right - x - 6.).max(1.);
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = ui.fonts_mut(|f| f.layout_job(job));
        painter.galley(
            pos2(x, rect.center().y + y - galley.size().y * 0.5),
            galley,
            color,
        );
    };
    if let Some(row) = item {
        let (parent, name) = row.path.rsplit_once(['/', '\\']).unwrap_or(("", &row.path));
        let subtitle = if parent.is_empty() { &row.id } else { parent };
        cell(path, kind, -9., name, 14., INK);
        cell(path, kind, 9., subtitle, 12., SOFT);
        cell(
            kind,
            bytes,
            0.,
            if row.extension.is_empty() {
                "Unknown"
            } else {
                &row.extension
            },
            13.,
            SOFT,
        );
        cell(bytes, state, 0., &size(row.decoded_size), 13., SOFT);
        if !row.installed && row.unsupported {
            cell(state, end, -9., "Missing", 13., SOFT);
            cell(state, end, 9., "Unsupported", 13., SOFT);
        } else {
            cell(
                state,
                end,
                0.,
                status(row),
                13.,
                if row.available { INK } else { SOFT },
            );
        }
        painter.hline(
            rect.x_range(),
            rect.bottom() - 0.5,
            Stroke::new(0.6_f32, LINE),
        );
    } else {
        for (start, end, label) in [
            (path, kind, "Name / Path"),
            (kind, bytes, "Extension"),
            (bytes, state, "Size"),
            (state, end, "Status"),
        ] {
            cell(start, end, 0., label, 13., SOFT);
        }
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_toggle_range_and_page_selection_keep_an_explicit_focus() {
        let mut browser = Browser::default();
        browser.choose(4, false, false);
        browser.choose(6, true, false);
        browser.choose(6, true, false);
        assert_eq!(browser.current(), Some(4));
        browser.choose(2, false, true);
        assert_eq!(browser.selected, (2..=6).collect());
        browser.choose(0, true, false);
        browser.choose(1, true, true);
        assert_eq!(browser.selected, (0..=6).collect());
        browser.choose(7, false, false);
        assert_eq!(browser.count(), 1);
        browser.select_page(PAGE_SIZE);
        assert_eq!(browser.current(), Some(7));
        assert_eq!(browser.count(), PAGE_SIZE);
        browser.select_page(PAGE_SIZE);
        assert_eq!(browser.count(), 0);
        assert!(browser.current().is_none());
        assert!(browser.anchor.is_none());
    }

    #[test]
    fn search_resets_the_selection_before_any_result_arrives() {
        let mut browser = Browser::default();
        browser.choose(1, false, false);
        browser.deadline = Some(Instant::now());
        browser.search(&mut Backend::default(), 5);
        assert_eq!(browser.count(), 0);
        assert!(browser.current().is_none());
        assert!(browser.deadline.is_none());
        assert!(browser.rewind);
    }
}

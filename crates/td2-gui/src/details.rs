use crate::{
    backend::{Backend, Detail, Job, Preview},
    browser::status,
    theme::{ACCENT, FIELD, INK, LINE, PANEL, heading, number, size, subtle},
};
use eframe::egui::{
    self, Align, Color32, ColorImage, CursorIcon, Label, Layout, Rect, RichText, ScrollArea, Sense,
    TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use td2_core::{Item, Rgba, TextureInfo};

#[derive(Default)]
pub struct Details {
    current: Option<String>,
    image: Option<ImageView>,
    rewind_text: bool,
}

impl Details {
    pub fn show(&mut self, ui: &mut Ui, backend: &Backend, index: Option<usize>) -> bool {
        let Some(item) = index.and_then(|i| backend.rows.get(i)) else {
            *self = Self::default();
            ui.label(heading("Preview"));
            ui.add_space((ui.available_height() * 0.33).max(0.));
            ui.vertical_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(58., 52.), Sense::hover());
                for i in (0..3).rev() {
                    let card =
                        Rect::from_min_size(rect.min + vec2(5., 5.) * i as f32, vec2(46., 36.));
                    ui.painter().rect_filled(card, 4., PANEL);
                    ui.painter().rect_stroke(
                        card,
                        4.,
                        egui::Stroke::new(1_f32, LINE),
                        egui::StrokeKind::Inside,
                    );
                }
                ui.label("Select an asset to see its details");
                ui.label(subtle("Ctrl+click to add    Shift+click for a range"));
            });
            return false;
        };
        let mut original = false;
        let changed = self.current.as_deref() != Some(&item.id);
        if changed {
            self.current = Some(item.id.clone());
            self.image = None;
            self.rewind_text = true;
        }
        ui.horizontal(|ui| {
            ui.label(heading("Preview"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Copy Path").clicked() {
                    ui.ctx().copy_text(item.path.clone());
                }
                if ui.button("Copy ID").clicked() {
                    ui.ctx().copy_text(item.id.clone());
                }
            });
        });
        let height = (ui.available_height() * 0.5).clamp(104., 560.);
        let detail = backend
            .detail
            .as_deref()
            .filter(|d| d.inspect.item.id == item.id);
        match detail.map(|d| &d.preview) {
            Some(Preview::Image { rgba, .. })
                if rgba.width.max(rgba.height) as usize > ui.input(|i| i.max_texture_side) =>
            {
                ui.label(subtle(
                    "This preview exceeds the GPU texture limit. Try exporting the file.",
                ));
            }
            Some(Preview::Image { texture, rgba }) => {
                if self.image.as_ref().is_some_and(|view| {
                    view.texture.size() != [rgba.width as usize, rgba.height as usize]
                }) {
                    self.image = None;
                }
                let view = self.image.get_or_insert_with(|| ImageView::new(ui, rgba));
                original = view.show(ui, height, texture, backend.job.is_none());
            }
            Some(Preview::Text { heading, text }) => {
                ui.horizontal(|ui| {
                    ui.add(Label::new(subtle(*heading)).truncate());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Copy Text").clicked() {
                            ui.ctx().copy_text(text.clone());
                        }
                    });
                });
                egui::Frame::new()
                    .fill(FIELD)
                    .inner_margin(8.)
                    .corner_radius(3.)
                    .show(ui, |ui| {
                        let mut doc = ScrollArea::vertical()
                            .id_salt("document")
                            .max_height(height)
                            .auto_shrink([false, false]);
                        if std::mem::take(&mut self.rewind_text) {
                            doc = doc.vertical_scroll_offset(0.);
                        }
                        doc.show(ui, |ui| {
                            ui.add(
                                Label::new(RichText::new(text).monospace())
                                    .selectable(true)
                                    .wrap(),
                            );
                        });
                    });
            }
            other => {
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(10.)
                    .corner_radius(3.)
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        if let Some(Preview::Unavailable(reason)) = other {
                            ui.add(Label::new(subtle(reason)).wrap());
                        } else if backend.job == Some(Job::Preview) {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(subtle("Loading preview…"));
                            });
                        } else {
                            ui.label(subtle("Select the asset again to load its preview."));
                        }
                    });
            }
        }
        ui.separator();
        let mut info = ScrollArea::vertical()
            .id_salt("metadata")
            .auto_shrink([false, false]);
        if changed {
            info = info.vertical_scroll_offset(0.);
        }
        info.show(ui, |ui| metadata(ui, item, detail));
        original
    }
}

fn metadata(ui: &mut Ui, item: &Item, detail: Option<&Detail>) {
    ui.horizontal(|ui| {
        ui.label(heading("Details"));
        ui.label(RichText::new(&item.id).monospace().color(ACCENT));
        ui.label(subtle(status(item)));
    });
    ui.add(
        Label::new(RichText::new(&item.path).monospace().color(INK))
            .wrap()
            .selectable(true),
    );
    let prefix = if item.path_complete {
        "Full path"
    } else {
        "Path suffix"
    };
    let gaps = &item.path_gaps;
    if gaps.is_empty() {
        ui.label(subtle(format!("{prefix}   ·   No missing characters")));
    } else {
        ui.label(
            RichText::new(format!("{prefix}   ·   Missing characters  {}", gaps.len()))
                .color(ACCENT),
        );
        ui.label(subtle(format!("Gaps (zero-based)  {gaps:?}")));
    }
    if !item.path_inferred.is_empty() {
        ui.label(subtle(format!(
            "Inferred positions (zero-based)  {:?}",
            item.path_inferred
        )));
    }
    ui.label(subtle(format!(
        "Size  {}     Stored  {}",
        size(item.decoded_size),
        size(item.stored_size)
    )))
    .on_hover_text(format!(
        "Decoded  {} bytes     Stored  {} bytes",
        number(item.decoded_size),
        number(item.stored_size)
    ));
    ui.label(subtle(format!(
        "Marked pages  {}     Unsupported  {}",
        item.marked_pages, item.unsupported_pages
    )));
    if let Some(detail) = detail {
        ui.label(subtle(format!(
            "Packages  {}     Chunks  {}",
            detail.inspect.packages.len(),
            detail.inspect.chunks.len()
        )));
        for pkg in &detail.inspect.packages {
            let state = if pkg.present {
                "Installed"
            } else {
                "Missing or wrong size"
            };
            ui.label(subtle(format!("{}  {}  {state}", pkg.id, pkg.name)));
        }
    }
}

struct ImageView {
    texture: TextureHandle,
    board: TextureHandle,
    zoom: f32,
    pan: Vec2,
}

impl ImageView {
    fn new(ui: &Ui, rgba: &Rgba) -> Self {
        let image = ColorImage::from_rgba_unmultiplied(
            [rgba.width as usize, rgba.height as usize],
            &rgba.pixels,
        );
        let (a, b) = (Color32::from_gray(50), Color32::from_gray(62));
        let board = ColorImage::new([2, 2], vec![a, b, b, a]);
        Self {
            texture: ui
                .ctx()
                .load_texture("preview", image, TextureOptions::LINEAR),
            board: ui
                .ctx()
                .load_texture("transparency", board, TextureOptions::NEAREST_REPEAT),
            zoom: 1.,
            pan: Vec2::ZERO,
        }
    }

    fn show(&mut self, ui: &mut Ui, height: f32, info: &TextureInfo, ready: bool) -> bool {
        let mut original = false;
        let container = match format!("{:?}", info.container).as_str() {
            "PrefixedDds" => "DDS (prefixed)".to_owned(),
            "Stf2" => "STF v2".to_owned(),
            name => name.to_ascii_uppercase(),
        };
        let description = format!(
            "{} × {}   ·   {container}   ·   {}",
            info.width,
            info.height,
            info.format.to_ascii_uppercase()
        );
        ui.add(Label::new(subtle(&description)).truncate())
            .on_hover_text(format!(
                "{description}\nLayers  {}    Mip levels  {}    Depth  {}\nPreview  {} × {}",
                info.layers,
                info.mip_levels,
                info.depth,
                self.texture.size()[0],
                self.texture.size()[1]
            ));
        let (stage, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click_and_drag());
        let old = self.zoom;
        let mut reset = response.double_clicked();
        if response.hovered() {
            let delta = ui.input(|i| i.smooth_scroll_delta.y);
            self.zoom *= (delta * 0.004).exp();
        }
        self.pan += response.drag_delta();
        response.on_hover_cursor(CursorIcon::Grab);
        ui.horizontal(|ui| {
            if ui.button("−").clicked() {
                self.zoom /= 1.25;
            }
            ui.label(subtle(format!("{:.0}%", self.zoom * 100.)))
                .on_hover_text("Zoom relative to the fitted image");
            if ui.button("+").clicked() {
                self.zoom *= 1.25;
            }
            reset |= ui.button("Fit").clicked();
            let [width, height] = self.texture.size();
            if width < info.width as usize || height < info.height as usize {
                original = ui
                    .add_enabled(ready, egui::Button::new("Full Size"))
                    .on_hover_text(
                        "Load mip 0 up to the GPU texture limit and 64 MiB of RGBA8 data.",
                    )
                    .clicked();
            } else if ui.available_width() > 80. {
                ui.label(subtle("Wheel to zoom"));
            }
        });
        self.zoom = self.zoom.clamp(0.25, 32.);
        self.pan *= self.zoom / old;
        if reset {
            self.zoom = 1.;
            self.pan = Vec2::ZERO;
        }
        let image = self.texture.size_vec2();
        let fitted = (stage.width() / image.x).min(stage.height() / image.y);
        let extent = image * fitted * self.zoom;
        let max_pan = ((extent - stage.size()) * 0.5).max(Vec2::ZERO);
        self.pan = self.pan.clamp(-max_pan, max_pan);
        let painter = ui.painter_at(stage);
        let board_uv = Rect::from_min_size(pos2(0., 0.), stage.size() / 24.);
        painter.image(self.board.id(), stage, board_uv, Color32::WHITE);
        let destination = Rect::from_center_size(stage.center() + self.pan, extent);
        painter.image(
            self.texture.id(),
            destination,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        original
    }
}

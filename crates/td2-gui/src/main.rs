#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod backend;
mod browser;
mod details;
mod export;
mod theme;

#[cfg(test)]
mod tests;

use backend::{Backend, Job};
use eframe::egui::{
    self, Align, Color32, Context, Frame, Label, Layout, Margin, RichText, Ui, ViewportCommand,
    vec2,
};
use std::{ffi::OsString, path::PathBuf, time::Duration};
use td2_core::{CatalogCoverage, IndexAction, Source};
use theme::{ACCENT, BASE, INK, ISSUE, PANEL, number, subtle};

const NAME: &str = "TD2 Extractor";
const USAGE: &str = "td2-gui.exe [--game-dir <dir> | --toc <file>] [--index-dir <cache>]";

// Only the display text changes. Windows may require the original verbatim path for I/O.
fn display_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}");
    }
    if let Some(rest) = text.strip_prefix(r"\\?\")
        && matches!(rest.as_bytes(), [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic())
    {
        return rest.to_owned();
    }
    text.into_owned()
}

fn arguments(args: impl IntoIterator<Item = OsString>) -> Result<Source, &'static str> {
    let mut args = args.into_iter();
    let mut source = Source::default();
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .filter(|v| !v.is_empty() && !v.to_string_lossy().starts_with("--"))
            .ok_or(USAGE)?;
        let field = match flag.to_str() {
            Some("--game-dir") if source.toc.is_none() => &mut source.game_dir,
            Some("--toc") if source.game_dir.is_none() => &mut source.toc,
            Some("--index-dir") => &mut source.index_dir,
            _ => return Err(USAGE),
        };
        if field.replace(PathBuf::from(value)).is_some() {
            return Err(USAGE);
        }
    }
    Ok(source)
}

fn main() -> std::process::ExitCode {
    let result = arguments(std::env::args_os().skip(1))
        .map_err(String::from)
        .and_then(|source| {
            let options = eframe::NativeOptions {
                viewport: egui::ViewportBuilder::default()
                    .with_title(format!("{NAME}  ·  Asset Browser"))
                    .with_inner_size([1240., 760.])
                    .with_min_inner_size([880., 535.])
                    .with_icon(icon()),
                centered: true,
                persist_window: false,
                ..Default::default()
            };
            eframe::run_native(
                NAME,
                options,
                Box::new(move |cc| {
                    theme::install(&cc.egui_ctx)?;
                    Ok(Box::new(App {
                        backend: Backend::new(source),
                        browser: Default::default(),
                        details: Default::default(),
                        export: Default::default(),
                        closing: false,
                    }))
                }),
            )
            .map_err(|e| e.to_string())
        });
    if let Err(message) = result {
        #[cfg(windows)]
        rfd::MessageDialog::new()
            .set_title(NAME)
            .set_level(rfd::MessageLevel::Error)
            .set_description(message)
            .show();
        #[cfg(not(windows))]
        eprintln!("{message}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

fn icon() -> egui::IconData {
    let mut rgba = Vec::with_capacity(32 * 32 * 4);
    for y in 0..32 {
        for x in 0..32 {
            let outside = !(6..26).contains(&y) || !(6..26).contains(&x);
            let slot = (11..14).contains(&y) || (19..22).contains(&y);
            let color = if outside || slot { BASE } else { ACCENT };
            rgba.extend_from_slice(&color.to_array());
        }
    }
    egui::IconData {
        rgba,
        width: 32,
        height: 32,
    }
}

enum Picker {
    Game,
    Toc,
    Key,
    Output,
}

#[cfg(windows)]
fn pick(kind: Picker, frame: Option<&eframe::Frame>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new();
    if let Some(frame) = frame {
        dialog = dialog.set_parent(frame);
    }
    match kind {
        Picker::Game => dialog.set_title("Select Game Folder").pick_folder(),
        Picker::Toc => dialog
            .set_title("Open TOC")
            .add_filter("TOC", &["sdftoc"])
            .add_filter("All Files", &["*"])
            .pick_file(),
        Picker::Key => dialog
            .set_title("Load Keyfile for This Session")
            .add_filter("JSON", &["json"])
            .add_filter("All Files", &["*"])
            .pick_file(),
        Picker::Output => dialog.set_title("Select Output Folder").pick_folder(),
    }
}

#[cfg(not(windows))]
fn pick(_: Picker, _: Option<&eframe::Frame>) -> Option<PathBuf> {
    None
}

#[cfg(windows)]
fn confirm_rebuild(frame: Option<&eframe::Frame>) -> bool {
    let mut dialog = rfd::MessageDialog::new()
        .set_title("Rebuild Index")
        .set_description("Replace the cached index for this catalog?")
        .set_buttons(rfd::MessageButtons::OkCancel)
        .set_level(rfd::MessageLevel::Warning);
    if let Some(frame) = frame {
        dialog = dialog.set_parent(frame);
    }
    dialog.show() == rfd::MessageDialogResult::Ok
}

#[cfg(not(windows))]
fn confirm_rebuild(_: Option<&eframe::Frame>) -> bool {
    false
}

struct App {
    backend: Backend,
    browser: browser::Browser,
    details: details::Details,
    export: export::ExportPanel,
    closing: bool,
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.backend.poll();
        if ctx.input(|i| i.viewport().close_requested()) && self.backend.job.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.backend.cancel();
            self.closing = true;
        }
        if self.closing && self.backend.job.is_none() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        self.render(ctx, Some(frame));
        if self.backend.job.is_some() {
            ctx.request_repaint_after(Duration::from_millis(32));
        }
    }
}

fn panel(fill: Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .inner_margin(Margin::symmetric(14, 9))
}

fn interactive(backend: &Backend) -> bool {
    !backend.cancelling && matches!(backend.job, None | Some(Job::Preview | Job::Search))
}

impl App {
    fn render(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        egui::TopBottomPanel::top("source")
            .frame(panel(PANEL))
            .show(ctx, |ui| {
                self.toolbar(ui, frame);
                self.summary(ui);
            });
        egui::TopBottomPanel::bottom("output")
            .frame(panel(PANEL))
            .show(ctx, |ui| {
                self.export
                    .show(ui, &mut self.backend, &self.browser, frame);
            });
        let width = ctx.available_rect().width();
        egui::SidePanel::right("details")
            .default_width((width * 0.36).round())
            .width_range(306.0..=(width - 520.0).max(306.0))
            .resizable(true)
            .frame(panel(BASE))
            .show(ctx, |ui| {
                if self.details.show(ui, &self.backend, self.browser.current())
                    && let Some(i) = self.browser.current()
                    && let Some(item) = self.backend.rows.get(i)
                {
                    self.backend
                        .original(item.id.clone(), ui.input(|i| i.max_texture_side));
                }
            });
        egui::CentralPanel::default()
            .frame(panel(BASE))
            .show(ctx, |ui| {
                self.browser.show(ui, &mut self.backend);
            });
    }

    fn toolbar(&mut self, ui: &mut Ui, frame: Option<&eframe::Frame>) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(19., 19.), egui::Sense::hover());
            for row in 0..3 {
                let bar =
                    egui::Rect::from_min_size(rect.min + vec2(0., 7.5 * row as f32), vec2(19., 4.));
                ui.painter().rect_filled(bar, 1., ACCENT);
            }
            ui.label(RichText::new(NAME).strong().size(19.).color(INK));
            ui.label(subtle(concat!("v", env!("CARGO_PKG_VERSION"))));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(interactive(&self.backend), |ui| {
                    if self.backend.key_loaded {
                        if ui.button("Unload Keyfile").clicked() {
                            self.backend.unload_key();
                        }
                        ui.label(RichText::new("Session active").color(ACCENT).size(13.));
                    } else if ui
                        .button("Load Keyfile")
                        .on_hover_text("Load an authorized local keyfile for this session only.")
                        .clicked()
                        && let Some(path) = pick(Picker::Key, frame)
                    {
                        self.backend.load_key(path);
                    }
                    ui.separator();
                    if ui
                        .button("Rebuild Index")
                        .on_hover_text("Replace the cached index for this catalog.")
                        .clicked()
                        && confirm_rebuild(frame)
                    {
                        self.backend.rebuild();
                    }
                    if ui.button("Open TOC").clicked()
                        && let Some(path) = pick(Picker::Toc, frame)
                    {
                        self.backend.open(Source {
                            toc: Some(path),
                            ..Default::default()
                        });
                    }
                    if ui.button("Game Folder").clicked()
                        && let Some(dir) = pick(Picker::Game, frame)
                    {
                        self.backend.open(Source {
                            game_dir: Some(dir),
                            ..Default::default()
                        });
                    }
                });
            });
        });
        if matches!(self.backend.job, Some(Job::Setup | Job::Rebuild)) {
            self.browser = Default::default();
            self.details = Default::default();
            self.export.reset_source();
        }
    }

    fn summary(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let Some(info) = &self.backend.info else {
                ui.label(subtle(if self.backend.job.is_some() {
                    "Preparing index…    Coverage unknown"
                } else {
                    "No catalog open    Coverage unknown"
                }));
                return;
            };
            let data = &info.report;
            let source = &data.source;
            let label =
                if source.discovery == "toc" && source.toc.parent() == Some(&source.game_dir) {
                    "TOC folder"
                } else {
                    "Game folder"
                };
            let directory = format!("{label}  {}", display_path(&source.game_dir));
            let index = display_path(&source.index_path);
            let action = match info.index_action {
                IndexAction::Built => "Index built",
                IndexAction::Rebuilt => "Index rebuilt",
                IndexAction::Reused => "Index reused",
            };
            ui.label(subtle(action))
                .on_hover_text(format!("Index  {index}"));
            let (level, color, hint) = match data.capabilities.catalog_coverage {
                CatalogCoverage::Complete => (
                    "complete",
                    INK,
                    "All catalog entries were indexed. Package contents are checked when read.",
                ),
                CatalogCoverage::Limited => {
                    ("limited", ACCENT, "Only recovered entries are listed.")
                }
                CatalogCoverage::Unknown => ("unknown", ISSUE, "Catalog coverage is unknown."),
            };
            ui.label(
                RichText::new(format!("Coverage {level}"))
                    .color(color)
                    .size(13.),
            )
            .on_hover_text(hint);
            if let Some(totals) = &data.capabilities.total {
                ui.separator();
                ui.label(subtle(format!(
                    "Available {} / {}",
                    number(totals.available_entries),
                    number(totals.entries)
                )))
                .on_hover_text("All required packages are installed. Decoding can still fail.");
                ui.label(subtle(format!(
                    "Missing {}",
                    number(totals.missing_entries)
                )))
                .on_hover_text(format!(
                    "Affected entries across {} missing or mismatched packages.",
                    data.archive.missing_packages
                ));
                ui.label(subtle(format!(
                    "Unsupported {}",
                    number(totals.unsupported_entries)
                )));
            }
            ui.separator();
            ui.add(Label::new(subtle(&directory)).truncate())
                .on_hover_text(format!(
                    "{directory}\nTOC  {}\nIndex  {index}",
                    display_path(&source.toc)
                ));
        });
    }
}

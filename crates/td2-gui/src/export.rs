use crate::{
    Picker,
    backend::{Backend, Job, Report},
    browser::Browser,
    interactive, pick,
    theme::{ACCENT, ISSUE, front, heading, number, size, subtle},
};
use eframe::egui::{
    self, Align, Button, ComboBox, Label, Layout, ProgressBar, RichText, TextEdit, Ui,
};
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
use td2_core::{
    Export, ExportFormat, ExportSettings, OutputFormat, SceneFormat, SceneOptions, Selection,
    SoundFormat,
};

const FORMATS: [(ExportFormat, &str); 14] = [
    (ExportFormat::Raw, "Raw"),
    (ExportFormat::Image(OutputFormat::Png), "PNG"),
    (ExportFormat::Image(OutputFormat::Dds), "DDS"),
    (ExportFormat::Image(OutputFormat::Tiff), "TIFF"),
    (ExportFormat::Image(OutputFormat::Tga), "TGA"),
    (ExportFormat::Decompile, "BV2 Text"),
    (ExportFormat::Bv2Json, "BV2 JSON"),
    (ExportFormat::Material(OutputFormat::Png), "Material Bundle"),
    (ExportFormat::Sound(SoundFormat::Wav), "WAV"),
    (ExportFormat::Sound(SoundFormat::Flac), "FLAC"),
    (ExportFormat::Model(SceneFormat::Glb), "Model GLB"),
    (ExportFormat::Model(SceneFormat::Gltf), "Model glTF"),
    (ExportFormat::Animation(SceneFormat::Glb), "Animation GLB"),
    (ExportFormat::Animation(SceneFormat::Gltf), "Animation glTF"),
];

#[derive(Default)]
pub struct ExportPanel {
    directory: String,
    preset: usize,
    texture: usize,
    keep_raw: bool,
    lod: u32,
    textures: bool,
    animation: String,
    skeleton: String,
    graph: String,
    failures: bool,
}

const MAPS: [(OutputFormat, &str); 4] = [
    (OutputFormat::Png, "PNG"),
    (OutputFormat::Dds, "DDS"),
    (OutputFormat::Tiff, "TIFF"),
    (OutputFormat::Tga, "TGA"),
];

fn value(input: &str) -> Option<String> {
    let s = input.trim();
    (!s.is_empty()).then(|| s.to_string())
}

impl ExportPanel {
    pub fn reset_source(&mut self) {
        let directory = std::mem::take(&mut self.directory);
        *self = Self {
            directory,
            ..Self::default()
        };
    }

    fn directory(&self) -> Option<&Path> {
        let input = self.directory.trim();
        let path = Path::new(
            input
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(input),
        );
        #[cfg(windows)]
        if !matches!(path.components().next(), Some(std::path::Component::Prefix(p))
            if matches!(p.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)))
        {
            return None;
        }
        path.is_absolute().then_some(path)
    }

    fn request(&self, targets: Vec<String>) -> Option<(Export, ExportSettings)> {
        if targets.is_empty() {
            return None;
        }
        let format = match FORMATS[self.preset].0 {
            ExportFormat::Material(_) => ExportFormat::Material(MAPS[self.texture].0),
            format => format,
        };
        let mut scene = SceneOptions::default();
        if matches!(format, ExportFormat::Model(_)) {
            scene.with_animation = value(&self.animation);
        }
        if matches!(format, ExportFormat::Animation(_)) {
            scene.skeleton = value(&self.skeleton);
        }
        if matches!(format, ExportFormat::Model(_)) || scene.skeleton.is_some() {
            scene.lod = Some(self.lod);
            scene.textures = self.textures;
            scene.graph = value(&self.graph);
        }
        let options = Export {
            selection: Selection::Targets(targets),
            out: self.directory()?.to_path_buf(),
            format,
            surface: Default::default(),
        };
        let settings = ExportSettings {
            scene,
            keep_raw: self.keep_raw && format != ExportFormat::Raw,
            ..Default::default()
        };
        Some((options, settings))
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        backend: &mut Backend,
        browser: &Browser,
        frame: Option<&eframe::Frame>,
    ) {
        ui.add_enabled_ui(interactive(backend), |ui| {
            ui.horizontal(|ui| {
                ui.label(heading("Export"));
                ui.label(subtle(format!("{} selected", browser.count())));
                ui.separator();
                ComboBox::from_id_salt("format")
                    .width(146.)
                    .height(440.)
                    .show_index(ui, &mut self.preset, FORMATS.len(), |i| FORMATS[i].1);
                if matches!(FORMATS[self.preset].0, ExportFormat::Material(_)) {
                    ui.label(subtle("Maps"));
                    ComboBox::from_id_salt("map").width(76.).show_index(
                        ui,
                        &mut self.texture,
                        MAPS.len(),
                        |i| MAPS[i].1,
                    );
                }
                if FORMATS[self.preset].0 != ExportFormat::Raw {
                    ui.checkbox(&mut self.keep_raw, "Keep Raw");
                }
                let width = (ui.available_width() - 221.).max(95.);
                if ui
                    .add_sized(
                        [width, 29.],
                        TextEdit::singleline(&mut self.directory)
                            .char_limit(32767)
                            .hint_text("Output folder"),
                    )
                    .on_hover_text(
                        "Enter an absolute local path. Export creates the folder if needed.",
                    )
                    .changed()
                {
                    backend.report = None;
                    self.failures = false;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_start = browser.can_export()
                        && self.directory().is_some()
                        && backend.info.is_some()
                        && matches!(backend.job, None | Some(Job::Preview));
                    if front(ui, "Export Selected", can_start).clicked()
                        && let Some((options, settings)) =
                            self.request(browser.selected_ids(&backend.rows))
                    {
                        self.failures = false;
                        backend.export(options, settings);
                    }
                    if ui.button("Browse").clicked()
                        && let Some(dir) = pick(Picker::Output, frame)
                    {
                        self.directory = dir.display().to_string();
                        backend.report = None;
                        self.failures = false;
                    }
                });
            });
            self.scene_controls(ui);
        });
        self.status(ui, backend);
        if self.failures
            && let Some(report) = &backend.report
        {
            egui::Window::new("Export Failures")
                .open(&mut self.failures)
                .collapsible(false)
                .default_width(490.)
                .vscroll(true)
                .show(ui.ctx(), |ui| {
                    ui.label(subtle(format!(
                        "Failed  {}     Showing the first {}",
                        report.failed,
                        report.failures.len()
                    )));
                    for failure in &report.failures {
                        ui.separator();
                        ui.label(failure);
                    }
                });
        }
    }

    fn scene_controls(&mut self, ui: &mut Ui) {
        let model = match FORMATS[self.preset].0 {
            ExportFormat::Model(_) => true,
            ExportFormat::Animation(_) => false,
            _ => return,
        };
        ui.horizontal(|ui| {
            let width = ((ui.available_width() - 460.) * 0.5).clamp(120., 370.);
            let (label, text) = if model {
                ("Animation", &mut self.animation)
            } else {
                ("Skeleton", &mut self.skeleton)
            };
            ui.label(subtle(label));
            ui.add_sized(
                [width, 27.],
                TextEdit::singleline(text)
                    .hint_text("Optional ID or path")
                    .char_limit(4096),
            );
            if model || !self.skeleton.trim().is_empty() {
                ui.label(subtle("Graph"));
                ui.add_sized(
                    [width, 27.],
                    TextEdit::singleline(&mut self.graph)
                        .hint_text("Auto or enter ID or path")
                        .char_limit(4096),
                );
                ui.label(subtle("LOD"));
                ui.add(egui::DragValue::new(&mut self.lod).range(0..=255));
                ui.checkbox(&mut self.textures, "Embed Textures")
                    .on_hover_text(
                        "Embed unambiguous Color textures. Other slots retain their references.",
                    );
            }
        });
    }

    fn status(&mut self, ui: &mut Ui, backend: &mut Backend) {
        ui.horizontal(|ui| {
            if let Some(job) = backend.job {
                ui.spinner();
                ui.label(subtle(if backend.cancelling {
                    "Canceling…"
                } else {
                    stage(job)
                }));
                if let Some(progress) = &backend.progress {
                    if let Some(total) = progress.total.filter(|&n| n != 0) {
                        ui.add(
                            ProgressBar::new(progress.done as f32 / total as f32)
                                .desired_width(132.)
                                .show_percentage()
                                .fill(ACCENT),
                        );
                        ui.label(subtle(format!(
                            "{} / {}",
                            number(progress.done),
                            number(total)
                        )))
                        .on_hover_text(progress.stage);
                    } else if progress.done > 0 {
                        ui.label(subtle(number(progress.done)));
                    }
                }
                if job == Job::Export
                    && let Some(report) = &backend.report
                {
                    counts(ui, report);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(!backend.cancelling, Button::new("Cancel"))
                        .clicked()
                    {
                        backend.cancel();
                    }
                });
                return;
            }
            if let Some(error) = &backend.error {
                ui.add(Label::new(RichText::new(error).color(ISSUE)).truncate())
                    .on_hover_text(error);
                return;
            }
            if let Some(report) = &backend.report {
                ui.label(subtle(if report.cancelled {
                    "Canceled"
                } else {
                    "Export complete"
                }));
                counts(ui, report);
                if !report.failures.is_empty() && ui.button("View Failures").clicked() {
                    self.failures = true;
                }
                ui.separator();
            }
            if let Some(dir) = self.directory() {
                if backend.report.is_none() {
                    ui.label(subtle("Ready"));
                } else if ui.button("Open Folder").clicked() && !open_folder(dir) {
                    backend.error = Some(
                        "Could not open the output folder. Check that it still exists.".into(),
                    );
                }
            } else if self.directory.trim().is_empty() {
                ui.label(subtle("Choose an output folder to export files."));
            } else {
                ui.label(RichText::new("Enter an absolute path on a local drive.").color(ISSUE));
            }
        });
    }
}

fn counts(ui: &mut Ui, report: &Report) {
    ui.label(subtle(format!(
        "Written {}    Failed {}    {}",
        report.written,
        report.failed,
        size(report.bytes)
    )))
    .on_hover_text("Raw files and converted outputs count separately.");
}

fn stage(job: Job) -> &'static str {
    match job {
        Job::Setup => "Preparing index",
        Job::Rebuild => "Rebuilding index",
        Job::Search => "Searching",
        Job::Preview => "Loading preview",
        Job::Export => "Exporting",
    }
}

#[cfg(windows)]
fn open_folder(path: &Path) -> bool {
    if !path.is_absolute() || !path.is_dir() {
        return false;
    }
    let Some(root) = std::env::var_os("WINDIR") else {
        return false;
    };
    std::process::Command::new(PathBuf::from(root).join("explorer.exe"))
        .arg(path)
        .spawn()
        .is_ok()
}

#[cfg(not(windows))]
fn open_folder(_: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(panel: &ExportPanel) -> (Export, ExportSettings) {
        panel.request(vec!["@0000002a".into()]).unwrap()
    }

    fn choose(panel: &mut ExportPanel, format: ExportFormat) {
        panel.preset = FORMATS
            .iter()
            .position(|&(value, _)| value == format)
            .unwrap();
    }

    #[test]
    fn targets_and_absolute_output_are_required_even_when_pasted() {
        let mut panel = ExportPanel::default();
        let target = vec!["@0000002a".into()];
        assert!(panel.request(target.clone()).is_none());
        panel.directory = "relative".into();
        assert!(panel.request(target).is_none());
        let out = std::env::temp_dir().join("test folder");
        panel.directory = format!("\"{}\"", out.display());
        assert!(panel.request(Vec::new()).is_none());
        let (request, _) = options(&panel);
        assert_eq!(request.out, out);
        assert!(matches!(request.selection, Selection::Targets(ids) if ids == ["@0000002a"]));
    }

    #[test]
    fn changing_formats_never_carries_hidden_options_into_a_new_request() {
        let mut panel = ExportPanel {
            directory: std::env::temp_dir().display().to_string(),
            textures: true,
            lod: 2,
            graph: "@0000002b".into(),
            animation: "  @0000002c ".into(),
            keep_raw: true,
            ..Default::default()
        };
        choose(&mut panel, ExportFormat::Model(SceneFormat::Glb));
        let (_, model) = options(&panel);
        assert!(model.scene.textures && model.keep_raw);
        assert_eq!(model.scene.lod, Some(2));
        assert_eq!(model.scene.with_animation.as_deref(), Some("@0000002c"));
        assert!(model.scene.skeleton.is_none());

        choose(&mut panel, ExportFormat::Animation(SceneFormat::Gltf));
        let (_, clip) = options(&panel);
        assert!(clip.scene.with_animation.is_none() && clip.scene.graph.is_none());
        assert!(!clip.scene.textures);
        panel.skeleton = "@0000002a".into();
        let (_, paired) = options(&panel);
        assert_eq!(paired.scene.skeleton.as_deref(), Some("@0000002a"));
        assert!(paired.scene.textures && paired.scene.graph.is_some());

        choose(&mut panel, ExportFormat::Material(OutputFormat::Png));
        panel.texture = 1;
        assert_eq!(
            options(&panel).0.format,
            ExportFormat::Material(OutputFormat::Dds)
        );
        choose(&mut panel, ExportFormat::Raw);
        let (_, raw) = options(&panel);
        assert!(!raw.keep_raw && raw.scene.skeleton.is_none() && raw.scene.graph.is_none());
        panel.reset_source();
        assert!(panel.graph.is_empty() && panel.skeleton.is_empty() && panel.animation.is_empty());
        assert!(panel.directory().is_some());
    }
}

//! One source item, one portable scene. Neither graph strings nor companion
//! names are used as output paths. All references resolve within the catalog.

mod graph;

use super::{
    Dependency, ExportFormat, ExportItem, ExportSettings, Failure, paths, resolver::Index,
};
use crate::{
    Catalog, Entry, Error, Item, Result, SceneFormat, SceneReport, Task,
    catalog::{GAPS, Row},
    scene::{self, Scene},
};
use std::{
    collections::{HashMap, HashSet},
    io::{BufWriter, Write},
    path::Path,
};

pub(super) struct Batch<'a> {
    catalog: &'a Catalog,
    root: &'a Path,
    settings: &'a ExportSettings,
    graphs: Option<HashMap<&'a str, Vec<Row>>>,
    resolver: Option<Index<'a>>,
    explicit: HashMap<String, Entry>,
}

impl<'a> Batch<'a> {
    pub fn new(catalog: &'a Catalog, root: &'a Path, settings: &'a ExportSettings) -> Self {
        Self {
            catalog,
            root,
            settings,
            graphs: None,
            resolver: None,
            explicit: HashMap::new(),
        }
    }

    fn target(&mut self, dep: &mut Dependency, task: &Task<'_>) -> Result<Entry> {
        let entry = match self.explicit.get(&dep.path) {
            Some(entry) => entry.clone(),
            None => {
                let entry = self.catalog.lookup(&dep.path, task)?;
                self.explicit.insert(dep.path.clone(), entry.clone());
                entry
            }
        };
        dep.target = Some(Item::from_entry(
            &entry,
            self.catalog.archive.has_parameters(),
        ));
        dep.candidate_count = 1;
        Ok(entry)
    }

    pub fn export(
        &mut self,
        entry: &Entry,
        format: SceneFormat,
        task: &Task<'_>,
        item: &mut ExportItem,
    ) -> Result<()> {
        let relative = paths::destination(entry, item.format)?;
        let is_model = matches!(item.format, ExportFormat::Model(_));
        let options = &self.settings.scene;
        let report = item.scene.insert(Box::new(SceneReport {
            toc_sha256: self.catalog.stats().archive.toc_sha256.clone(),
            ..SceneReport::default()
        }));
        let mut model = None;
        let mut animation = None;
        let mut model_entry = entry.clone();
        if is_model {
            model = Some(self.catalog.decode_model(
                entry,
                &mut item.verified_marked_pages,
                task,
            )?);
            report.model = model.as_ref().map(Into::into);
        } else {
            animation = Some(self.catalog.decode_animation(
                entry,
                &mut item.verified_marked_pages,
                task,
            )?);
            report.animation = animation.as_ref().map(Into::into);
        }
        let mut mapping = Vec::new();
        if let Some(path) = options
            .with_animation
            .as_ref()
            .or(options.skeleton.as_ref())
        {
            let dep = report.companion.insert(Dependency {
                path: path.clone(),
                ..Dependency::default()
            });
            let load = (|| -> Result<()> {
                let target = self.target(dep, task)?;
                if is_model {
                    animation = Some(self.catalog.decode_animation(
                        &target,
                        &mut dep.verified_marked_pages,
                        task,
                    )?);
                    report.animation = animation.as_ref().map(Into::into);
                } else {
                    model = Some(self.catalog.decode_model(
                        &target,
                        &mut dep.verified_marked_pages,
                        task,
                    )?);
                    model_entry = target;
                    report.model = model.as_ref().map(Into::into);
                }
                if let (Some(clip), Some(model)) = (&animation, &model) {
                    mapping = clip.bind(model.bones.iter().map(|b| (b.name.as_str(), b.parent)))?;
                }
                Ok(())
            })();
            if let Err(e) = load {
                dep.error = Some(Failure {
                    code: e.code(),
                    message: e.to_string(),
                });
                return Err(e);
            }
        }
        let mut scene = Scene {
            model: model.as_ref(),
            animation: animation.as_ref(),
            mapping,
            meshes: Vec::new(),
            images: Vec::new(),
        };
        if let Some(model) = &model {
            let lod = options.lod.unwrap_or(0);
            report.lod = Some(lod);
            scene.meshes = model.meshes.iter().filter(|m| m.lod == lod).collect();
            if scene.meshes.is_empty() && (!model.meshes.is_empty() || options.lod.is_some()) {
                return Err(Error::Scene("requested LOD is absent"));
            }
            let present = scene
                .meshes
                .iter()
                .map(|m| m.name.as_str())
                .collect::<HashSet<_>>();
            let mut missing = HashSet::new();
            for m in &model.meshes {
                if !present.contains(m.name.as_str()) && missing.insert(m.name.as_str()) {
                    report.missing_at_lod.push(m.name.clone());
                }
            }
            if let Err(e) = self.link_materials(&model_entry, &mut scene, report, task) {
                if matches!(e, Error::Cancelled) {
                    return Err(e);
                }
                let issue = Failure::from(e);
                if let Some(dep) = report.model_reference.as_mut().or(report.graph.as_mut()) {
                    dep.error = Some(issue.clone());
                }
                report.issues.push(issue);
            }
        }
        let (output, redirected, bytes) =
            self.catalog
                .save(self.root, &relative, entry.locator, task, |file| {
                    let mut out = BufWriter::new(file);
                    scene::write(scene, report, format, &mut out, task)?;
                    out.flush()?;
                    Ok(())
                })?;
        item.output = Some(output);
        item.redirected = redirected;
        item.bytes = bytes;
        if !report.issues.is_empty()
            && (options.graph.is_some()
                || options.textures
                || !self.settings.reference_tocs.is_empty())
        {
            item.error = Some(Failure {
                code: "scene_incomplete",
                message: "Scene saved with unresolved material dependencies. See scene.issues."
                    .into(),
            });
        }
        Ok(())
    }

    // A stem only narrows the search. A graph still needs a checked reference
    // to this model locator and an exact mesh name before it can contribute.
    fn find_graph(
        &mut self,
        model: &Entry,
        report: &mut SceneReport,
        task: &Task<'_>,
    ) -> Result<Option<Entry>> {
        if let Some(name) = &self.settings.scene.graph {
            let dep = report.graph.insert(Dependency {
                path: name.clone(),
                ..Default::default()
            });
            let target = self.target(dep, task)?;
            report.graph_candidates = 1;
            return Ok(Some(target));
        }
        if !model.path_gaps.is_empty() {
            return Ok(None);
        }
        if self.graphs.is_none() {
            let mut by_name: HashMap<&str, Vec<Row>> = HashMap::new();
            let total = self.catalog.rows.len() as u64;
            for (i, &row) in self.catalog.rows.iter().enumerate() {
                if i % 32768 == 0 {
                    task.emit("graph_index", i as u64, Some(total), "entries")?;
                }
                let record = self.catalog.record(row)?;
                if record.flags & GAPS == 0
                    && let Some(path) = record.key.strip_suffix(".mgraphobject")
                {
                    by_name
                        .entry(path.rsplit('/').next().unwrap_or(path))
                        .or_default()
                        .push(row);
                }
            }
            task.emit("graph_index", total, Some(total), "entries")?;
            self.graphs = Some(by_name);
        }
        let Some(stem) = Path::new(&model.path).file_stem().and_then(|s| s.to_str()) else {
            return Ok(None);
        };
        let Some(rows) = self
            .graphs
            .as_ref()
            .and_then(|g| g.get(stem.to_lowercase().as_str()))
        else {
            return Ok(None);
        };
        report.graph_candidates = rows.len();
        let [row] = rows.as_slice() else {
            return Err(Error::Scene(
                "multiple same-stem graph candidates, specify --graph",
            ));
        };
        let target = self.catalog.entry(*row)?;
        report.graph = Some(Dependency {
            path: target.path.clone(),
            target: Some(Item::from_entry(
                &target,
                self.catalog.archive.has_parameters(),
            )),
            candidate_count: 1,
            ..Default::default()
        });
        Ok(Some(target))
    }

    fn references(&mut self, task: &Task<'_>) -> Result<&mut Index<'a>> {
        if self.resolver.is_none() {
            self.resolver = Some(Index::build(self.catalog, self.settings, task)?);
        }
        let index = self
            .resolver
            .as_mut()
            .expect("dependency index initialized");
        if !self.settings.reference_tocs.is_empty() && index.evidence_error.is_some() {
            return Err(Error::Material(
                "cannot validate requested reference catalogs",
            ));
        }
        Ok(index)
    }
}

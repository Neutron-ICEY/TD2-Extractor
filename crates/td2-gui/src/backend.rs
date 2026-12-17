//! Frontend state. Only the worker thread owns the session and the catalog.
mod preview;
mod worker;

#[cfg(test)]
mod tests;

use std::{path::PathBuf, sync::Arc};
use td2_core::{
    Availability, Export, ExportSettings, Inspection, Item, Progress, Rgba, SetupReport, Source,
    TextureInfo,
};
use worker::{Action, Change, Response, Worker};

pub const PAGE_SIZE: usize = 200;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    #[default]
    All,
    Image,
    Material,
    Audio,
    Model,
    Animation,
    Bv2,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Query {
    pub category: Category,
    pub keywords: String,
    pub extensions: String,
    pub availability: Option<Availability>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Setup,
    Rebuild,
    Search,
    Preview,
    Export,
}

#[derive(Debug)]
pub enum Preview {
    Image { texture: TextureInfo, rgba: Rgba },
    Text { heading: &'static str, text: String },
    Unavailable(String),
}

#[derive(Debug)]
pub struct Detail {
    pub inspect: Inspection,
    pub preview: Preview,
}

#[derive(Debug, Default, Clone)]
pub struct Report {
    pub written: u64,
    pub failed: u64,
    pub bytes: u64,
    pub cancelled: bool,
    pub failures: Vec<String>,
}

#[derive(Default)]
pub struct Backend {
    pub info: Option<SetupReport>,
    pub key_loaded: bool,
    pub rows: Vec<Item>,
    pub total: usize,
    pub page: usize,
    pub detail: Option<Arc<Detail>>,
    pub job: Option<Job>,
    pub progress: Option<Progress>,
    pub report: Option<Report>,
    pub error: Option<String>,
    pub cancelling: bool,
    source: Source,
    worker: Worker,
}

impl Backend {
    pub fn new(source: Source) -> Self {
        let mut backend = Self::default();
        backend.open(source);
        backend
    }

    pub fn open(&mut self, mut source: Source) {
        if self.can_replace() {
            if source.index_dir.is_none() {
                source.index_dir.clone_from(&self.source.index_dir);
            }
            self.source = source;
            self.prepare(Change::Keep, false);
        }
    }

    pub fn retry(&mut self) {
        self.prepare(Change::Keep, false);
    }

    pub fn rebuild(&mut self) {
        self.prepare(Change::Keep, true);
    }

    pub fn load_key(&mut self, path: PathBuf) {
        self.prepare(Change::Load(path), false);
    }

    pub fn unload_key(&mut self) {
        self.prepare(Change::Unload, false);
    }

    fn prepare(&mut self, change: Change, rebuild: bool) {
        if !self.can_replace() {
            return;
        }
        self.info = None;
        self.report = None;
        self.clear_results(0);
        self.submit(
            if rebuild { Job::Rebuild } else { Job::Setup },
            Action::Open(self.source.clone(), change, rebuild),
        );
    }

    pub fn search(&mut self, query: Query, page: usize) {
        if self.info.is_some() && self.can_replace() {
            self.clear_results(page);
            self.submit(Job::Search, Action::Search(query, page));
        }
    }

    fn clear_results(&mut self, page: usize) {
        self.page = page;
        self.rows.clear();
        self.total = 0;
        self.detail = None;
    }

    pub fn select(&mut self, id: String) {
        if self.info.is_some() && matches!(self.job, None | Some(Job::Preview)) && !self.cancelling
        {
            self.detail = None;
            self.submit(Job::Preview, Action::Select(id));
        }
    }

    /// Explicitly load mip 0 without retaining another full-size entry in the cache.
    pub fn original(&mut self, id: String, max_side: usize) {
        let Some(detail) = &self.detail else { return };
        if self.job.is_some() || detail.inspect.item.id != id {
            return;
        }
        let Preview::Image { texture, .. } = &detail.preview else {
            return;
        };
        let (w, h) = (texture.width, texture.height);
        if w.max(h) as usize > max_side || u64::from(w) * u64::from(h) > 16 * 1024 * 1024 {
            self.error = Some(format!(
                "Full size ({w} × {h}) exceeds the preview limit of {max_side} px per side or 64 MiB RGBA8. Try exporting the image."
            ));
            return;
        }
        self.submit(Job::Preview, Action::Original(id, texture.clone()));
    }

    pub fn export(&mut self, options: Export, settings: ExportSettings) {
        if self.info.is_some() && matches!(self.job, None | Some(Job::Preview)) && !self.cancelling
        {
            self.report = Some(Report::default());
            self.submit(Job::Export, Action::Export(Box::new((options, settings))));
        }
    }

    fn can_replace(&self) -> bool {
        matches!(self.job, None | Some(Job::Search | Job::Preview)) && !self.cancelling
    }

    fn submit(&mut self, job: Job, action: Action) {
        self.error = None;
        self.progress = None;
        self.job = Some(job);
        self.worker.submit(action);
    }

    pub fn cancel(&mut self) {
        if self.job.is_some() {
            self.cancelling = true;
            self.worker.cancel();
        }
    }

    pub fn poll(&mut self) {
        if self.job.is_none() {
            return;
        }
        let Some(reply) = self.worker.poll(&mut self.progress, &mut self.report) else {
            return;
        };
        self.key_loaded = reply.loaded;
        self.job = None;
        self.progress = None;
        self.cancelling = false;
        match reply.result {
            Ok(Response::Ready(info)) => {
                self.info = Some(*info);
                self.search(Query::default(), 0);
            }
            Ok(Response::Rows(page)) => {
                self.rows = page.items;
                self.total = page.total;
            }
            Ok(Response::Detail(detail)) => self.detail = Some(detail),
            Ok(Response::Exported) => {}
            Err(message) => self.error = Some(message),
        }
    }
}

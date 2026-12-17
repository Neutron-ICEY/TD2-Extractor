use super::{Category, Detail, PAGE_SIZE, Query, Report, preview::Cache};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
};
use td2_core::{
    Cancellation, Catalog, Error, Export, ExportItem, ExportSettings, Filter, IndexAction, Item,
    Page, Progress, Result, SearchResult, Session, SetupReport, Source, Surface, Task, TextureInfo,
};

impl Category {
    pub fn of(item: &Item) -> Self {
        Self::classify(item.category, &item.extension)
    }

    // These are browsing hints. The decoders still check the actual bytes.
    fn classify(group: &str, ext: &str) -> Self {
        match (group, ext) {
            ("image", _) | (_, "stf") => Self::Image,
            ("audio", _) => Self::Audio,
            ("model", _) | (_, "mmb") => Self::Model,
            (_, "anim") => Self::Animation,
            (_, "mmaterial") => Self::Material,
            (
                _,
                "bv2" | "bvm" | "juice" | "mitem" | "mtalent" | "mtalentrules" | "mreward"
                | "mloottable" | "mgraphobject",
            ) => Self::Bv2,
            _ => Self::All,
        }
    }
}

impl Query {
    fn run(self, catalog: &Catalog, page: usize, task: &Task<'_>) -> Result<SearchResult> {
        let filter = Filter {
            keywords: self.keywords.split_whitespace().map(String::from).collect(),
            extensions: self
                .extensions
                .split(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '，' | ';' | '；'))
                .filter(|part| !part.is_empty())
                .map(String::from)
                .collect(),
            availability: self.availability,
            ..Filter::default()
        };
        let page = Page {
            offset: page.saturating_mul(PAGE_SIZE),
            limit: PAGE_SIZE,
        };
        if self.category == Category::All {
            catalog.search(&filter, page, task)
        } else {
            catalog.search_by(&filter, page, task, |group, ext| {
                Category::classify(group, ext) == self.category
            })
        }
    }
}

pub(super) enum Change {
    Keep,
    Load(PathBuf),
    Unload,
}

pub(super) enum Action {
    Open(Source, Change, bool),
    Search(Query, usize),
    Select(String),
    Original(String, TextureInfo),
    Export(Box<(Export, ExportSettings)>),
}

pub(super) enum Response {
    Ready(Box<SetupReport>),
    Rows(SearchResult),
    Detail(Arc<Detail>),
    Exported,
}

pub(super) struct Reply {
    pub loaded: bool,
    pub result: std::result::Result<Response, String>,
}

#[derive(Default)]
struct Snapshot {
    progress: Option<Progress>,
    report: Option<Report>,
}

struct Request {
    action: Action,
    cancel: Cancellation,
    live: Arc<Mutex<Snapshot>>,
}

impl Request {
    fn new(action: Action) -> Self {
        let report = matches!(action, Action::Export(_)).then(Report::default);
        Self {
            action,
            cancel: Cancellation::default(),
            live: Arc::new(Mutex::new(Snapshot {
                progress: None,
                report,
            })),
        }
    }
}

// One active task and one replaceable request. No queue of decoded previews,
// progress messages, or intermediate searches can accumulate if rendering stalls.
pub(super) struct Worker {
    send: Option<SyncSender<Request>>,
    receive: Receiver<Reply>,
    thread: Option<JoinHandle<()>>,
    active: Option<(Cancellation, Arc<Mutex<Snapshot>>)>,
    next: Option<Request>,
}

impl Default for Worker {
    fn default() -> Self {
        let (send, requests) = mpsc::sync_channel::<Request>(1);
        let (replies, receive) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("td2-catalog".into())
            .spawn(move || {
                let mut state = State::default();
                for request in requests {
                    if replies.send(state.run(request)).is_err() {
                        break;
                    }
                }
            })
            .ok();
        Self {
            send: Some(send),
            receive,
            thread,
            active: None,
            next: None,
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel();
        self.send.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Worker {
    pub fn submit(&mut self, action: Action) {
        let request = Request::new(action);
        if let Some((cancel, _)) = &self.active {
            cancel.cancel();
            self.next = Some(request);
        } else {
            self.start(request);
        }
    }

    fn start(&mut self, request: Request) {
        self.active = Some((request.cancel.clone(), request.live.clone()));
        // A failed send also disconnects the reply channel, handled by poll.
        let _ = self.send.as_ref().expect("worker exists").send(request);
    }

    pub fn cancel(&self) {
        if let Some((cancel, _)) = &self.active {
            cancel.cancel();
        }
        if let Some(next) = &self.next {
            next.cancel.cancel();
        }
    }

    pub fn poll(
        &mut self,
        progress: &mut Option<Progress>,
        report: &mut Option<Report>,
    ) -> Option<Reply> {
        let reply = match self.receive.try_recv() {
            Ok(reply) => Some(reply),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Reply {
                loaded: false,
                result: Err("The background worker stopped. Restart TD2 Extractor.".into()),
            }),
        };
        if self.next.is_some() {
            reply?;
            let next = self.next.take().expect("pending request");
            self.start(next);
            return None;
        }
        let (cancel, live) = self.active.as_ref()?;
        let state = live.lock().unwrap_or_else(|e| e.into_inner());
        progress.clone_from(&state.progress);
        if state.report.is_some() {
            report.clone_from(&state.report);
        }
        let mut reply = reply?;
        if cancel.is_cancelled() && state.report.is_none() {
            reply.result = Err(message(Error::Cancelled.code()));
        }
        drop(state);
        self.active = None;
        Some(reply)
    }
}

#[derive(Default)]
struct State {
    session: Session,
    catalog: Option<Catalog>,
    cache: Cache,
}

impl State {
    fn run(&mut self, request: Request) -> Reply {
        let Request {
            action,
            cancel,
            live,
        } = request;
        let task = Task {
            cancel,
            progress: &|progress| live.lock().unwrap().progress = Some(progress),
        };
        let result = self.handle(action, &task, &live);
        Reply {
            loaded: self.session.keyfile_loaded(),
            result: result.map_err(|err| message(err.code())),
        }
    }

    fn handle(
        &mut self,
        action: Action,
        task: &Task<'_>,
        live: &Mutex<Snapshot>,
    ) -> Result<Response> {
        if let Action::Open(source, change, rebuild) = action {
            self.catalog = None;
            self.cache = Cache::default();
            if !matches!(change, Change::Keep) {
                self.session = Session::default();
            }
            task.cancel.check()?;
            if let Change::Load(path) = change {
                self.session = Session::from_key_file(&path)?;
            }
            if rebuild {
                let installation = self.session.discover(&source)?;
                self.session.build_index(&installation, task)?;
            }
            let mut info = self.session.setup(&source, task)?;
            if rebuild {
                info.index_action = IndexAction::Rebuilt;
            }
            self.catalog = Some(self.session.open(&info.report.source, task)?);
            return Ok(Response::Ready(Box::new(info)));
        }
        let catalog = self.catalog.as_ref().ok_or(Error::MissingIndex)?;
        match action {
            Action::Open(..) => unreachable!(),
            Action::Search(query, page) => query.run(catalog, page, task).map(Response::Rows),
            Action::Select(id) => self.cache.select(catalog, &id, task).map(Response::Detail),
            Action::Original(id, texture) => {
                let inspect = catalog.inspect(&id, task)?;
                let rgba = catalog.preview(&id, Surface::default(), task)?;
                if (rgba.width, rgba.height) != (texture.width, texture.height) {
                    return Err(Error::StaleIndex);
                }
                let preview = super::Preview::Image { texture, rgba };
                Ok(Response::Detail(Arc::new(Detail { inspect, preview })))
            }
            Action::Export(options) => {
                let result = catalog.extract_with_settings(&options.0, &options.1, task, |item| {
                    if let Some(report) = &mut live.lock().unwrap().report {
                        report.record(item);
                    }
                });
                if matches!(result, Err(Error::Cancelled)) {
                    if let Some(report) = &mut live.lock().unwrap().report {
                        report.cancelled = true;
                    }
                } else {
                    result?;
                }
                Ok(Response::Exported)
            }
        }
    }
}

impl Report {
    fn record(&mut self, item: &ExportItem) {
        self.bytes += item.bytes;
        if let Some(error) = &item.error {
            self.failed += 1;
            if self.failures.len() < 12 {
                let id = item.id.as_deref().unwrap_or("—");
                self.failures.push(format!("{id}  {}", message(error.code)));
            }
        } else {
            self.written += 1;
        }
    }
}

// Never forward a path, arbitrary argument, or decoder error text into the UI.
pub(super) fn message(code: &str) -> String {
    let label = match code {
        "cancelled" => "Canceled",
        "source_unavailable" => "Game not found. Select the game folder or open a TOC file.",
        "keyfile_io" => "Could not read the keyfile. Select a local file.",
        "keyfile_invalid" => "Invalid keyfile format. Check the selected file.",
        "parameter_mismatch" => "The keyfile does not match this archive.",
        "index_missing" => "Index not found. Try again.",
        "index_stale" => {
            "The catalog or packages have changed. Reopen the catalog to refresh the index."
        }
        "index_invalid" => "Invalid index. Rebuild only if the cached index can be replaced.",
        "invalid_archive" => "Invalid archive data.",
        "missing_package" => "A required package is missing or has the wrong size.",
        "unsupported_encoding" => "This session does not support the entry's encoding.",
        "unsupported_version" => "Unsupported archive version.",
        "unsupported_audio_codec" => "Unsupported audio codec.",
        "material_incomplete" => "Some material dependencies could not be exported.",
        "scene_incomplete" => "Some scene dependencies are missing.",
        "animation_mismatch" => "The animation does not match the skeleton.",
        "not_found" => "Asset not found.",
        "ambiguous_target" => "Multiple assets match. Specify an ID.",
        "unsafe_path" => "Unsafe output path. Choose a separate folder.",
        "invalid_argument" => "Check the input values.",
        "io" => "I/O error. Check paths, permissions and free disk space.",
        s if s.starts_with("bv2_") => "The document is invalid or exceeds the size limit.",
        s if s.starts_with("image_") || s.starts_with("texture_") => {
            "The texture could not be decoded or exceeds the size limit."
        }
        s if s.starts_with("audio_") => "The audio could not be decoded or exceeds the size limit.",
        s if s.starts_with("model_") => "The model could not be read or exceeds the size limit.",
        s if s.starts_with("animation_") => {
            "The animation could not be read or exceeds the size limit."
        }
        _ => "Operation failed.",
    };
    format!("{label} ({code})")
}

#[test]
fn active_export_cancels_after_one_file_and_keeps_its_receipt() {
    use std::{fs, time::Duration};
    use td2_core::{ExportFormat, Selection};

    let dir = tempfile::tempdir().unwrap();
    let toc = td2_archive::synthesis::write_fixture(
        &dir.path().join("game"),
        &[("one.txt", b"one"), ("two.txt", b"two")],
    )
    .unwrap();
    let source = Source {
        toc: Some(toc),
        index_dir: Some(dir.path().join("index")),
        ..Default::default()
    };
    let options = Export {
        selection: Selection::All,
        out: dir.path().join("out"),
        format: ExportFormat::Raw,
        surface: Surface::default(),
    };
    // Hold the worker at a real progress callback so scheduling speed cannot
    // turn cancellation into a race with the final write.
    let (notify, receipt) = mpsc::sync_channel(0);
    let (resume, gate) = mpsc::sync_channel(0);
    let timeout = Duration::from_secs(20);
    let worker = thread::spawn(move || {
        let mut state = State::default();
        let live = Mutex::new(Snapshot {
            progress: None,
            report: Some(Report::default()),
        });
        state
            .handle(
                Action::Open(source, Change::Keep, false),
                &Task::default(),
                &live,
            )
            .unwrap();
        let cancel = Cancellation::default();
        let task = Task {
            cancel: cancel.clone(),
            progress: &|p| {
                if p.stage == "extract" && p.done == 1 {
                    notify.send(cancel.clone()).unwrap();
                    gate.recv_timeout(timeout).unwrap();
                }
            },
        };
        let action = Action::Export(Box::new((options, ExportSettings::default())));
        state.handle(action, &task, &live).unwrap();
        live.into_inner().unwrap().report.unwrap()
    });
    receipt.recv_timeout(timeout).unwrap().cancel();
    resume.send(()).unwrap();
    let report = worker.join().unwrap();
    assert!(report.cancelled);
    assert_eq!((report.written, report.failed, report.bytes), (1, 0, 3));
    assert_eq!(fs::read(dir.path().join("out/one.txt")).unwrap(), b"one");
    assert_eq!(fs::read_dir(dir.path().join("out")).unwrap().count(), 1);
}

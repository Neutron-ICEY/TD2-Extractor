use crate::{Catalog, Error, Group, Result, ScanReport, Stats, Summary, Task};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{env, fs, path::PathBuf};

const MAIN_TOC: &str = "hunter/sdf/pc/data/sdf.sdftoc";
const STEAM_APP: u32 = 2_221_490;

#[derive(Clone, Debug, Default)]
pub struct Source {
    pub game_dir: Option<PathBuf>,
    pub toc: Option<PathBuf>,
    pub index_dir: Option<PathBuf>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Installation {
    pub game_dir: PathBuf,
    pub toc: PathBuf,
    pub index_path: PathBuf,
    pub discovery: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct Doctor {
    pub version: &'static str,
    pub os: &'static str,
    pub arch: &'static str,
    pub source: Installation,
    pub archive: Summary,
    pub keyfile_loaded: bool,
    pub toc_parameters_verified: bool,
    /// Diagnosis reads the TOC, never data pages.
    pub verified_marked_pages: u64,
    pub index_status: &'static str,
    pub index_detail: Option<String>,
    pub cache_parent_writable_hint: bool,
    pub capabilities: Capabilities,
}

/// Scope of the indexed directory. A complete tree says nothing about package decoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogCoverage {
    Unknown,
    Limited,
    Complete,
}

#[derive(Clone, Debug, Serialize)]
pub struct Capabilities {
    pub catalog_coverage: CatalogCoverage,
    pub scan: Option<ScanReport>,
    pub total: Option<Group>,
    pub package_data_checked: bool,
}

impl Capabilities {
    fn from_stats(stats: Option<&Stats>) -> Self {
        let catalog_coverage = match stats {
            None => CatalogCoverage::Unknown,
            Some(s) if s.scan.complete && !s.scan.recovered => CatalogCoverage::Complete,
            Some(_) => CatalogCoverage::Limited,
        };
        Self {
            catalog_coverage,
            scan: stats.map(|s| s.scan.clone()),
            total: stats.map(|s| s.total.clone()),
            package_data_checked: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IndexAction {
    Built,
    Reused,
    Rebuilt,
}

#[derive(Clone, Debug, Serialize)]
pub struct SetupReport {
    pub index_action: IndexAction,
    pub previous_index_status: &'static str,
    #[serde(flatten)]
    pub report: Doctor,
}

#[cfg(windows)]
fn ubisoft_paths() -> Vec<PathBuf> {
    use winreg::{
        RegKey,
        enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY},
    };
    let registry = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut paths = Vec::new();
    for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
        if let Ok(key) = registry
            .open_subkey_with_flags(r"SOFTWARE\Ubisoft\Launcher\Installs\4932", KEY_READ | view)
            && let Ok(path) = key.get_value::<String, _>("InstallDir")
        {
            paths.push(PathBuf::from(path));
        }
    }
    paths
}

fn autodetect() -> Result<(PathBuf, &'static str)> {
    #[cfg(windows)]
    for path in ubisoft_paths() {
        if path.join(MAIN_TOC).is_file() {
            return Ok((path, "ubisoft_registry"));
        }
    }
    if let Ok(steam) = steamlocate::SteamDir::locate()
        && let Ok(Some((app, library))) = steam.find_app(STEAM_APP)
    {
        let path = library.resolve_app_dir(&app);
        if path.join(MAIN_TOC).is_file() {
            return Ok((path, "steam"));
        }
    }
    Err(Error::Source(
        "No installation detected. Set TD2_GAME_DIR or pass --game-dir or --toc.".into(),
    ))
}

pub fn discover(options: &Source) -> Result<Installation> {
    let (toc, method) = match (&options.game_dir, &options.toc) {
        (Some(_), Some(_)) => {
            return Err(Error::Invalid(
                "--game-dir and --toc are mutually exclusive".into(),
            ));
        }
        (Some(root), None) => (root.join(MAIN_TOC), "game_dir"),
        (None, Some(path)) => (path.to_owned(), "toc"),
        (None, None) => {
            let (root, method) = match env::var_os("TD2_GAME_DIR").filter(|s| !s.is_empty()) {
                Some(path) => (PathBuf::from(path), "environment"),
                None => autodetect()?,
            };
            (root.join(MAIN_TOC), method)
        }
    };
    if !toc.is_file() {
        return Err(Error::Source(format!(
            "TOC not found at {}. Check --game-dir or --toc.",
            toc.display()
        )));
    }
    let toc = fs::canonicalize(toc)?;
    // Streaming TOCs are below the same installation but use other filenames.
    let game_dir = toc
        .ancestors()
        .skip(1)
        .find(|dir| {
            dir.file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case("hunter"))
        })
        .and_then(|dir| dir.parent())
        .or_else(|| toc.parent())
        .ok_or_else(|| Error::Source("TOC has no containing directory".into()))?
        .to_path_buf();
    let index_dir = match &options.index_dir {
        Some(dir) => dir.clone(),
        None => {
            let key = Sha256::digest(toc.as_os_str().as_encoded_bytes());
            let base = cache_dir().ok_or_else(|| {
                Error::Invalid("No cache directory available. Pass --index-dir.".into())
            })?;
            base.join("td2-extract").join(&format!("{:x}", key)[..16])
        }
    };
    let index_path = std::path::absolute(index_dir)?.join("catalog.td2idx");
    Ok(Installation {
        game_dir,
        toc,
        index_path,
        discovery: method,
    })
}

/// Inspect archive metadata and cache health without creating files or directories.
pub fn diagnose(source: &Source, task: &Task<'_>) -> Result<Doctor> {
    crate::Session::default().diagnose(source, task)
}

pub(crate) fn diagnose_in(
    session: &crate::Session,
    source: &Source,
    task: &Task<'_>,
) -> Result<Doctor> {
    task.emit("discover", 0, None, "steps")?;
    let installation = session.discover(source)?;
    let archive = session.archive(&installation.toc)?;
    crate::catalog::verify_parameters(&archive, task)?;
    let summary = archive.summary().clone();
    let index = Catalog::load(&installation, archive, task);
    let (index_status, index_detail, stats) = match &index {
        Ok(catalog) => ("ready", None, Some(catalog.stats())),
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        Err(error) => (error.code(), Some(error.to_string()), None),
    };
    Ok(report(
        installation,
        summary,
        session.keyfile_loaded(),
        index_status,
        index_detail,
        stats,
    ))
}

/// Prepare the default local catalog and describe its metadata coverage.
pub fn setup(source: &Source, task: &Task<'_>) -> Result<SetupReport> {
    crate::Session::default().setup(source, task)
}

pub(crate) fn setup_in(
    session: &crate::Session,
    source: &Source,
    task: &Task<'_>,
) -> Result<SetupReport> {
    task.emit("discover", 0, None, "steps")?;
    let installation = session.discover(source)?;
    let (index_action, stats) = crate::catalog::prepare_index(session, &installation, task)?;
    let previous_index_status = match index_action {
        IndexAction::Built => "index_missing",
        IndexAction::Reused => "ready",
        IndexAction::Rebuilt => "index_stale",
    };
    Ok(SetupReport {
        index_action,
        previous_index_status,
        report: report(
            installation,
            stats.archive.clone(),
            session.keyfile_loaded(),
            "ready",
            None,
            Some(&stats),
        ),
    })
}

fn report(
    installation: Installation,
    summary: Summary,
    keyfile_loaded: bool,
    index_status: &'static str,
    index_detail: Option<String>,
    stats: Option<&Stats>,
) -> Doctor {
    let cache_parent_writable_hint = installation
        .index_path
        .ancestors()
        .skip(1)
        .find_map(|p| fs::metadata(p).ok())
        .is_some_and(|m| m.is_dir() && !m.permissions().readonly());
    Doctor {
        version: env!("CARGO_PKG_VERSION"),
        os: env::consts::OS,
        arch: env::consts::ARCH,
        source: installation,
        keyfile_loaded,
        toc_parameters_verified: keyfile_loaded && summary.encoded,
        verified_marked_pages: 0,
        archive: summary,
        index_status,
        index_detail,
        cache_parent_writable_hint,
        capabilities: Capabilities::from_stats(stats),
    }
}

fn cache_dir() -> Option<PathBuf> {
    let var = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|p| p.join("Library/Caches"))
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|p| p.join(".cache")))
    }
}

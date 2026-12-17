use super::ExportFormat;
use crate::{Entry, Error, OutputFormat, Result};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

fn unsafe_path(path: &Path) -> Error {
    Error::UnsafePath(path.to_string_lossy().into_owned())
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Includes junctions, which are not necessarily reported as symlinks.
        const REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

fn check_dir(path: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() || is_link(&metadata) {
        return Err(unsafe_path(path));
    }
    Ok(())
}

fn create_checked(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => check_dir(path),
        Err(error) => Err(error.into()),
    }
}

fn in_game(directory: &Path, game: &Path) -> bool {
    if cfg!(windows) {
        directory.ancestors().any(|p| {
            p.to_string_lossy()
                .eq_ignore_ascii_case(&game.to_string_lossy())
        })
    } else {
        directory.starts_with(game)
    }
}

#[cfg(windows)]
fn check_local_prefix(path: &Path) -> Result<()> {
    if let Some(Component::Prefix(p)) = path.components().next()
        && !matches!(
            p.kind(),
            std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
        )
    {
        return Err(unsafe_path(path));
    }
    Ok(())
}

/// Automatic setup must not follow a link or junction, even above an existing cache.
pub(crate) fn check_cache_target(index: &Path, game: &Path) -> Result<()> {
    #[cfg(windows)]
    check_local_prefix(index)?;
    let mut existing = None;
    for path in index.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        let expected = if path == index {
            meta.is_file()
        } else {
            meta.is_dir()
        };
        if is_link(&meta) || !expected {
            return Err(unsafe_path(path));
        }
        existing = Some(path);
    }
    if let Some(path) = existing
        && in_game(&fs::canonicalize(path)?, game)
    {
        return Err(unsafe_path(index));
    }
    Ok(())
}

/// Resolve the user-chosen root before creating any missing ancestors. Never
/// let a catalog, temporary file or export land inside the installation.
pub(crate) fn prepare_directory(target: &Path, game: &Path) -> Result<PathBuf> {
    #[cfg(windows)]
    check_local_prefix(target)?;
    let absolute = std::path::absolute(target)?;
    #[cfg(windows)]
    check_local_prefix(&absolute)?;
    let mut parent = absolute.as_path();
    let mut tail = Vec::new();
    loop {
        match fs::symlink_metadata(parent) {
            Ok(meta) => {
                if !meta.is_dir() || is_link(&meta) {
                    return Err(unsafe_path(parent));
                }
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                tail.push(parent.file_name().ok_or_else(|| unsafe_path(parent))?);
                parent = parent.parent().ok_or_else(|| unsafe_path(parent))?;
            }
            Err(e) => return Err(e.into()),
        }
    }
    let mut current = fs::canonicalize(parent)?;
    #[cfg(windows)]
    check_local_prefix(&current)?;
    if in_game(&current, game) {
        return Err(unsafe_path(target));
    }
    for dir in tail.into_iter().rev() {
        current.push(dir);
        if in_game(&current, game) {
            return Err(unsafe_path(target));
        }
        create_checked(&current)?;
    }
    Ok(current)
}

pub(super) fn output_parent(root: &Path, relative: &Path, game: &Path) -> Result<PathBuf> {
    let mut current = root.to_owned();
    for component in relative
        .parent()
        .ok_or_else(|| unsafe_path(relative))?
        .components()
    {
        let Component::Normal(name) = component else {
            return Err(unsafe_path(relative));
        };
        current.push(name);
        if in_game(&current, game) {
            return Err(unsafe_path(relative));
        }
        if current.exists() {
            check_dir(&current)?;
        } else {
            create_checked(&current)?;
        }
    }
    Ok(current)
}

fn reserved(component: &str) -> bool {
    let bare = component
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        bare.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    bare.strip_prefix("COM")
        .or_else(|| bare.strip_prefix("LPT"))
        .is_some_and(|s| {
            matches!(
                s,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

pub(super) fn checked_relative(name: &str) -> Result<PathBuf> {
    let mut path = PathBuf::new();
    for component in name.split(['/', '\\']) {
        if component.is_empty()
            || component == "."
            || component == ".."
            || component.ends_with(['.', ' '])
            || reserved(component)
            || component.contains([':', '*', '?', '"', '<', '>', '|'])
            || component.chars().any(char::is_control)
        {
            return Err(Error::UnsafePath(name.to_owned()));
        }
        path.push(component);
    }
    Ok(path)
}

pub(super) fn image_extension(f: OutputFormat) -> &'static str {
    match f {
        OutputFormat::Dds => "dds",
        OutputFormat::Png => "png",
        OutputFormat::Tiff => "tiff",
        OutputFormat::Tga => "tga",
    }
}

pub(super) fn destination(entry: &Entry, format: ExportFormat) -> Result<PathBuf> {
    let mut path = if entry.path_gaps.is_empty() {
        checked_relative(&entry.path)?
    } else {
        PathBuf::from(format!("@{:08x}.bin", entry.locator))
    };
    if !entry.path_complete || !entry.path_gaps.is_empty() {
        path = PathBuf::from("_partial")
            .join(format!("{:08x}", entry.subtree))
            .join(path);
    }
    match format {
        ExportFormat::Raw => {}
        ExportFormat::Image(f) | ExportFormat::Stack(f) => {
            path.set_extension(image_extension(f));
        }
        ExportFormat::Model(f) | ExportFormat::Animation(f) => {
            path.set_extension(match f {
                crate::SceneFormat::Glb => "glb",
                crate::SceneFormat::Gltf => "gltf",
            });
        }
        ExportFormat::Sound(f) => {
            path.set_extension(match f {
                crate::SoundFormat::Wav => "wav",
                crate::SoundFormat::Flac => "flac",
            });
        }
        ExportFormat::Decompile | ExportFormat::Bv2Json => {
            let mut name = path.into_os_string();
            name.push(if format == ExportFormat::Decompile {
                ".txt"
            } else {
                ".json"
            });
            path = PathBuf::from(name);
        }
        ExportFormat::Material(_) => {
            let stem = path
                .file_stem()
                .ok_or_else(|| unsafe_path(&path))?
                .to_string_lossy();
            path = path.with_file_name(format!("{stem}~{:08x}", entry.locator));
        }
    }
    Ok(path)
}

/// A completed temporary file is published without replacing any destination.
/// A race with another exporter simply selects the next disambiguated name.
pub(super) fn publish(
    mut file: tempfile::NamedTempFile,
    path: &Path,
    locator: u32,
) -> Result<(PathBuf, bool)> {
    let mut candidate = path.to_owned();
    for attempt in 0..10000 {
        match file.persist_noclobber(&candidate) {
            Ok(_) => return Ok((candidate, attempt != 0)),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                file = e.file;
            }
            Err(e) => return Err(e.error.into()),
        }
        let stem = path
            .file_stem()
            .ok_or_else(|| unsafe_path(path))?
            .to_string_lossy();
        let ext = path
            .extension()
            .map(|s| format!(".{}", s.to_string_lossy()))
            .unwrap_or_default();
        let extra = if attempt == 0 {
            String::new()
        } else {
            format!("-{attempt}")
        };
        candidate = path.with_file_name(format!("{stem}~{locator:08x}{extra}{ext}"));
    }
    Err(Error::Invalid("Too many output name collisions".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_names_are_rejected_on_every_platform() {
        for bad in [
            "",
            "/",
            "../x",
            "a/../b",
            "a/./b",
            "a//b",
            "/abs",
            r"\\host\file",
            r"C:\abs",
            r"D:relative",
            "a:b",
            "con",
            "LPT9.txt",
            "Com¹.log",
            "a/aux.dat",
            "a/b.",
            "a/b ",
            "a\nb",
            "a?b",
            "a\0b",
        ] {
            assert!(checked_relative(bad).is_err(), "accepted {bad:?}");
        }
        assert_eq!(
            checked_relative(r"folder\file.txt").unwrap(),
            Path::new("folder/file.txt")
        );
    }

    #[cfg(windows)]
    #[test]
    fn export_and_cache_reject_network_and_device_prefixes_before_directory_io() {
        let game = tempfile::tempdir().unwrap();
        for name in [
            r"\\invalid.example\share\out",
            r"\\?\UNC\invalid.example\share\out",
            r"\\.\pipe\out",
            "//invalid.example/share/out",
        ] {
            let target = Path::new(name);
            assert!(matches!(
                check_local_prefix(target),
                Err(Error::UnsafePath(_))
            ));
            assert!(matches!(
                prepare_directory(target, game.path()),
                Err(Error::UnsafePath(_))
            ));
            assert!(matches!(
                check_cache_target(target, game.path()),
                Err(Error::UnsafePath(_))
            ));
        }
        assert!(check_local_prefix(Path::new("relative")).is_ok());
        assert!(check_local_prefix(game.path()).is_ok());
        assert!(check_local_prefix(&game.path().canonicalize().unwrap()).is_ok());
    }

    #[test]
    fn cannot_create_cache_in_game() {
        let game = tempfile::tempdir().unwrap();
        let root = game.path().canonicalize().unwrap();
        assert!(prepare_directory(&root.join("cache"), &root).is_err());
        assert!(!root.join("cache").exists());
    }

    #[cfg(unix)]
    #[test]
    fn output_subdirectory_cannot_be_a_symlink() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), root.path().join("link")).unwrap();
        assert!(output_parent(root.path(), Path::new("link/escape.bin"), other.path()).is_err());
    }
}

#[cfg(test)]
mod recovered_name_tests {
    use super::*;
    #[test]
    fn unverified_ancestors_and_missing_symbols_have_separate_safe_outputs() {
        let mut item = Entry {
            locator: 0x1234,
            path: "known/suffix.txt".into(),
            path_complete: false,
            path_gaps: Vec::new(),
            path_inferred: Vec::new(),
            descriptor_partial: false,
            descriptor_inferred: false,
            subtree: 42,
            header_index: None,
            header_format: None,
            header_size: 0,
            chunks: Vec::new(),
            stored_size: 0,
            decoded_size: 0,
            available: true,
        };
        assert_eq!(
            destination(&item, ExportFormat::Raw).unwrap(),
            Path::new("_partial/0000002a/known/suffix.txt")
        );
        item.path = "unc?rtain/name.dds".into();
        item.path_gaps.push(3);
        assert_eq!(
            destination(&item, ExportFormat::Raw).unwrap(),
            Path::new("_partial/0000002a/@00001234.bin")
        );
        assert_eq!(
            destination(&item, ExportFormat::Image(OutputFormat::Png)).unwrap(),
            Path::new("_partial/0000002a/@00001234.png")
        );
    }
}

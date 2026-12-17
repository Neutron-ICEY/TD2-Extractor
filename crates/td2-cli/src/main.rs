#![forbid(unsafe_code)]
mod args;
mod evidence;
mod human;

use args::{Action, Cli};
use clap::{Parser, error::ErrorKind};
use serde::Serialize;
use serde_json::json;
use std::{
    cell::Cell,
    io::{self, Write},
    process::ExitCode,
    time::{Duration, Instant},
};
use td2_core::{
    Cancellation, Doctor, Error, ExportReport, IndexReport, Inspection, Page, Progress, ReadResult,
    Result, SearchResult, SetupReport, Stats, Task,
};

#[derive(Serialize)]
#[serde(untagged)]
enum Output {
    Doctor(Box<Doctor>),
    Setup(Box<SetupReport>),
    Index(IndexReport),
    Stats(Box<Stats>),
    StatsSummary(#[serde(serialize_with = "stats_summary")] Box<Stats>),
    Search(SearchResult),
    Evidence(Box<evidence::Report>),
    Inspect(Box<Inspection>),
    Read(ReadResult),
    Extract(ExportReport),
}

// The cache and ordinary JSON retain the complete package inventory.
fn stats_summary<S: serde::Serializer>(
    s: &Stats,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    use serde::ser::SerializeStruct;
    let mut summary = serializer.serialize_struct("Stats", 10)?;
    summary.serialize_field("keyfile_loaded", &s.keyfile_loaded)?;
    summary.serialize_field("toc_parameters_verified", &s.toc_parameters_verified)?;
    summary.serialize_field("filtered", &s.filtered)?;
    summary.serialize_field("archive", &s.archive)?;
    summary.serialize_field("scan", &s.scan)?;
    summary.serialize_field("total", &s.total)?;
    summary.serialize_field("by_extension", &s.by_extension)?;
    summary.serialize_field("by_category", &s.by_category)?;
    summary.serialize_field(
        "referenced_missing_packages",
        &s.referenced_missing_packages,
    )?;
    summary.serialize_field(
        "unreferenced_missing_packages",
        &s.unreferenced_missing_packages,
    )?;
    summary.end()
}

fn run(args: Cli, task: &Task<'_>) -> Result<Output> {
    let session = args.session()?;
    if matches!(args.action, Action::Setup) {
        return Ok(Output::Setup(Box::new(
            session.setup(&args.source(), task)?,
        )));
    }
    if matches!(args.action, Action::Doctor) {
        return Ok(Output::Doctor(Box::new(
            session.diagnose(&args.source(), task)?,
        )));
    }
    let source = session.discover(&args.source())?;
    if matches!(args.action, Action::Index) {
        return Ok(Output::Index(session.build_index(&source, task)?));
    }
    let catalog = session.open(&source, task)?;
    Ok(match args.action {
        Action::Stats { filters, summary } => {
            let stats = Box::new(catalog.filtered_stats(&filters.filter(), task)?);
            if summary {
                Output::StatsSummary(stats)
            } else {
                Output::Stats(stats)
            }
        }
        Action::PathEvidence(args) => {
            Output::Evidence(Box::new(evidence::run(&catalog, args, task)?))
        }
        Action::Search {
            words,
            filters,
            offset,
            limit,
        } => {
            let mut filter = filters.filter();
            filter.keywords.extend(words);
            Output::Search(catalog.search(&filter, Page { offset, limit }, task)?)
        }
        Action::Inspect {
            target,
            sound,
            model,
            animation,
        } => Output::Inspect(Box::new(if model {
            catalog.inspect_model(&target, task)?
        } else if animation {
            catalog.inspect_animation(&target, task)?
        } else if sound {
            catalog.inspect_sound(&target, task)?
        } else {
            catalog.inspect(&target, task)?
        })),
        Action::Read {
            target,
            offset,
            length,
            format,
        } => Output::Read(catalog.read(&target, offset, length, format.into(), task)?),
        Action::Extract(options) => {
            let (options, settings) = options.options()?;
            Output::Extract(catalog.extract_with_settings(&options, &settings, task, |_| {})?)
        }
        Action::Setup | Action::Doctor | Action::Index => unreachable!(),
    })
}

fn status(error: &Error) -> u8 {
    match error {
        Error::Invalid(_) | Error::UnsafePath(_) | Error::KeyFileInvalid(_) => 2,
        Error::Source(_) | Error::MissingIndex | Error::StaleIndex | Error::CorruptIndex(_) => 3,
        Error::Archive(_)
        | Error::Image(_)
        | Error::Bv2(_)
        | Error::Audio(_)
        | Error::Model(_)
        | Error::Animation(_)
        | Error::Scene(_)
        | Error::Material(_)
        | Error::NotFound(_)
        | Error::Ambiguous(_)
        | Error::AmbiguousBinding(_) => 4,
        Error::Cancelled => 130,
        Error::Io(_) | Error::KeyFileIo => 1,
    }
}

fn report(
    command: &str,
    result: impl Serialize,
    problem: Option<(&str, String)>,
) -> io::Result<()> {
    // A large material batch may contain thousands of slot records. Serialize
    // directly, avoiding a second copy of the entire result as a JSON tree.
    #[derive(Serialize)]
    struct Envelope<'a, T> {
        schema: u8,
        command: &'a str,
        ok: bool,
        result: T,
        error: Option<serde_json::Value>,
    }
    let envelope = Envelope {
        schema: 1,
        command,
        ok: problem.is_none(),
        result,
        error: problem.map(|(code, message)| json!({"code":code,"message":message})),
    };
    let mut out = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut out, &envelope)?;
    writeln!(out)?;
    out.flush()
}

// clap may include arbitrary argument values and paths in diagnostic context.
fn argument_error(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::UnknownArgument => "Unknown option or extra argument. See --help.",
        ErrorKind::InvalidSubcommand => "Unknown command. See --help.",
        ErrorKind::ArgumentConflict => "Conflicting or repeated options. See --help.",
        ErrorKind::MissingRequiredArgument | ErrorKind::MissingSubcommand => {
            "A required command or argument is missing. See --help."
        }
        _ => "Missing or invalid argument value. See --help.",
    }
}

fn execute() -> io::Result<u8> {
    let argv: Vec<_> = std::env::args_os().collect();
    let options = argv.iter().skip(1).take_while(|s| *s != "--");
    let wants_json = options.clone().any(|s| s == "--json");
    // clap can otherwise let a global flag after the command override one before it.
    let keyfiles = options
        .filter(|arg| *arg == "--keyfile" || arg.as_encoded_bytes().starts_with(b"--keyfile="))
        .count();
    let parsed = if keyfiles > 1 {
        Err(clap::Error::raw(
            ErrorKind::ArgumentConflict,
            "Repeated --keyfile",
        ))
    } else {
        Cli::try_parse_from(argv)
    };
    let cli = match parsed {
        Ok(args) => args,
        Err(e) => {
            let help = matches!(
                e.kind(),
                ErrorKind::DisplayHelp
                    | ErrorKind::DisplayVersion
                    | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            );
            if wants_json {
                if help {
                    let command = if e.kind() == ErrorKind::DisplayVersion {
                        "version"
                    } else {
                        "help"
                    };
                    report(command, json!({"text":e.to_string()}), None)?;
                } else {
                    report(
                        "arguments",
                        (),
                        Some(("invalid_argument", argument_error(e.kind()).into())),
                    )?;
                }
            } else if help {
                write!(io::stdout().lock(), "{e}")?;
            } else {
                writeln!(
                    io::stderr().lock(),
                    "Error [invalid_argument] {}",
                    argument_error(e.kind())
                )?;
            }
            return Ok(if help { 0 } else { 2 });
        }
    };
    let json = cli.json;
    let quiet = cli.quiet;
    let command = cli.action.name();
    let cancel = Cancellation::default();
    let signal = cancel.clone();
    let previous: Cell<Option<(&'static str, Instant)>> = Cell::new(None);
    let progress = |p: Progress| {
        if quiet {
            return;
        }
        if let Some((stage, at)) = previous.get()
            && stage == p.stage
            && p.total != Some(p.done)
            && at.elapsed() < Duration::from_millis(125)
        {
            return;
        }
        previous.set(Some((p.stage, Instant::now())));
        let mut err = io::stderr().lock();
        if json {
            let _ = writeln!(
                err,
                "{}",
                json!({"event":"progress","stage":p.stage,"done":p.done,"total":p.total,"unit":p.unit})
            );
        } else {
            let total = p.total.map(|n| format!(" / {n}")).unwrap_or_default();
            let _ = writeln!(err, "[{}] {}{total} {}", p.stage, p.done, p.unit);
        }
    };
    let result = ctrlc::set_handler(move || signal.cancel())
        .map_err(|e| Error::Io(io::Error::other(e)))
        .and_then(|()| {
            run(
                cli,
                &Task {
                    cancel,
                    progress: &progress,
                },
            )
        });
    match result {
        Ok(data) => {
            let partial = matches!(&data, Output::Extract(r) if r.failed != 0);
            if json {
                let error = partial.then(|| {
                    (
                        "partial_failure",
                        "Some entries could not be exported. See result.items.".into(),
                    )
                });
                report(command, data, error)?;
            } else {
                human::render(&data, &mut io::stdout().lock())?;
            }
            Ok(if partial { 5 } else { 0 })
        }
        Err(error) => {
            if json {
                report(command, (), Some((error.code(), error.to_string())))?;
            } else {
                writeln!(io::stderr().lock(), "Error [{}] {error}", error.code())?;
            }
            Ok(status(&error))
        }
    }
}

fn main() -> ExitCode {
    match execute() {
        Ok(code) => ExitCode::from(code),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    #[test]
    fn cli_is_consistent() {
        Cli::command().debug_assert();
    }
}

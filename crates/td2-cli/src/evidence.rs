use crate::{
    args::Filters,
    human::{clean, status},
};
use clap::{Args, ValueEnum};
use std::{
    io::{self, Write},
    path::PathBuf,
};
use td2_core::{
    Catalog, Page, Result, Task,
    evidence::{DirectoryHints, EvidenceLevel, EvidenceQuery, EvidenceReport},
};

#[derive(Debug, Args)]
pub struct EvidenceArgs {
    /// Complete reference TOC, repeatable. By default use the installed streaming TOCs.
    #[arg(long = "reference-toc", value_name = "PATH")]
    pub(crate) references: Vec<PathBuf>,
    /// Also sample unmarked files for catalog-wide directory hints, independent of filters and paging.
    #[arg(long)]
    directory_hints: bool,
    /// Require this prefix on the proposed path. Other filters use original fields.
    #[arg(long)]
    candidate_prefix: Option<String>,
    /// Select direct matches, verified matches with name gaps, or subtree inference.
    #[arg(long, value_enum)]
    evidence: Option<Level>,
    #[command(flatten)]
    filters: Filters,
    /// Require these words in the indexed suffix.
    #[arg(value_name = "WORD")]
    words: Vec<String>,
    #[arg(long, default_value_t = 0)]
    offset: usize,
    /// Number of candidates to return (0 to count only, maximum 10000).
    #[arg(long, default_value_t = 50)]
    limit: usize,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Level {
    Direct,
    Masked,
    Subtree,
}

#[derive(serde::Serialize)]
pub struct Report {
    #[serde(flatten)]
    candidates: EvidenceReport,
    #[serde(skip_serializing_if = "Option::is_none")]
    directory_hints: Option<DirectoryHints>,
}

pub fn run(catalog: &Catalog, args: EvidenceArgs, task: &Task<'_>) -> Result<Report> {
    let mut filter = args.filters.filter();
    filter.keywords.extend(args.words);
    let query = EvidenceQuery {
        filter,
        candidate_prefix: args.candidate_prefix,
        evidence: args.evidence.map(|level| match level {
            Level::Direct => EvidenceLevel::Direct,
            Level::Masked => EvidenceLevel::Masked,
            Level::Subtree => EvidenceLevel::Subtree,
        }),
        page: Page {
            offset: args.offset,
            limit: args.limit,
        },
    };
    let overlay = catalog.path_evidence(&args.references, task)?;
    let candidates = overlay.search(&query, task)?;
    let directory_hints = args
        .directory_hints
        .then(|| overlay.directory_hints(task))
        .transpose()?;
    Ok(Report {
        candidates,
        directory_hints,
    })
}

pub fn render(report: &Report, out: &mut impl Write) -> io::Result<()> {
    let r = &report.candidates;
    writeln!(
        out,
        "Path candidates only. Use the original ID for reading or export."
    )?;
    writeln!(
        out,
        "{} complete reference TOCs. See --json for source hashes and anchors.",
        r.references.len()
    )?;
    writeln!(
        out,
        "{} matches with gaps verified, {} ambiguous, {} conflicts, {} skipped",
        r.masked.verified,
        r.masked.ambiguous_references,
        r.masked.size_mismatches + r.masked.content_conflicts + r.masked.order_conflicts,
        r.masked.budget_skipped + r.masked.unavailable
    )?;
    if r.masked.comparison_limit {
        writeln!(
            out,
            "Gap comparison limit reached. All masked candidates withheld."
        )?;
    }
    for t in &r.subtrees {
        writeln!(
            out,
            "{:08x}  {:?}  {} ambiguous  {} size mismatches",
            t.subtree, t.status, t.ambiguous, t.size_mismatches
        )?;
        for p in &t.prefixes {
            writeln!(
                out,
                "          {:?}  {} metadata pairs  {} byte matches",
                clean(&p.prefix),
                p.anchors,
                p.content_matches
            )?;
        }
    }
    if let Some(h) = &report.directory_hints {
        writeln!(
            out,
            "Directory hints across all entries, independent of filters and paging. {} matched, {} files read, {} decoded bytes.",
            h.matched_entries, h.files_read, h.decoded_bytes
        )?;
        if h.budget_exceeded || h.order_conflicts != 0 || h.ambiguous_targets != 0 {
            writeln!(
                out,
                "All directory hints withheld. Budget exceeded {}, order conflicts {}, ambiguous targets {}.",
                h.budget_exceeded, h.order_conflicts, h.ambiguous_targets
            )?;
        }
        for g in &h.groups {
            let gaps = g
                .remaining_gaps
                .iter()
                .map(|(gaps, rows)| format!("{gaps} in {rows} entries"))
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                out,
                "{} byte {}  {:?}  matches {:?}  {} entries, {} with case differences, remaining gaps {gaps}",
                g.source_id,
                g.source_offset,
                clean(&g.source_directory),
                clean(&g.target_mask),
                g.entries,
                g.case_differences,
            )?;
        }
    }
    for c in &r.items {
        let checked = c
            .reference
            .as_ref()
            .map_or_else(|| "-".to_owned(), |r| format!("{:?}", r.content));
        writeln!(
            out,
            "{}  {:<13}  {:?}  {}  {}",
            c.item.id,
            status(&c.item),
            c.evidence,
            checked,
            clean(c.candidate_path.as_deref().unwrap_or("[content differs]"))
        )?;
    }
    writeln!(
        out,
        "{} matches   {} shown   offset {}",
        r.total,
        r.items.len(),
        r.offset
    )
}

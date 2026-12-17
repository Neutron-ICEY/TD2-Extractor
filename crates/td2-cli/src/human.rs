use crate::Output;
use std::io::{self, Write};
use td2_core::{CatalogCoverage, Doctor, Group, IndexAction, Item, ScanReport};

pub(crate) fn status(item: &Item) -> &'static str {
    match (item.installed, item.unsupported) {
        (false, true) => "missing+unsupported",
        (false, false) => "missing",
        (true, true) => "unsupported",
        (true, false) if item.marked_pages > 0 => "available+marked",
        (true, false) => "available",
    }
}

pub(crate) fn clean(s: &str) -> String {
    s.replace(|c: char| c.is_control(), "�")
}

fn parameters(out: &mut impl Write, loaded: bool, verified: bool) -> io::Result<()> {
    let state = if !loaded {
        "not supplied"
    } else if verified {
        "loaded, verified against the TOC"
    } else {
        "loaded, plain TOC does not use parameters"
    };
    writeln!(out, "Parameters    {state}")
}

fn total(out: &mut impl Write, group: &Group, scan: &ScanReport) -> io::Result<()> {
    writeln!(
        out,
        "{} entries   {} decoded bytes   {} missing   {} unsupported",
        group.entries, group.decoded_bytes, group.missing_entries, group.unsupported_entries
    )?;
    writeln!(
        out,
        "{} installed   {} available   {} installed+unsupported   {} missing+unsupported   {} unsupported pages",
        group.installed_entries,
        group.available_entries,
        group.installed_unsupported_entries,
        group.missing_unsupported_entries,
        group.unsupported_pages
    )?;
    if group.marked_pages != 0 {
        writeln!(
            out,
            "Marked compressed pages   {}   affected entries   {}",
            group.marked_pages, group.marked_entries
        )?;
    }
    if group.partial_descriptors != 0
        || group.inferred_descriptors != 0
        || group.paths_with_inference != 0
    {
        writeln!(
            out,
            "{} partial descriptors   {} inferred descriptors   {} names with inferred symbols",
            group.partial_descriptors, group.inferred_descriptors, group.paths_with_inference
        )?;
    }
    if !scan.complete {
        writeln!(
            out,
            "Partial catalog. {} suffixes, {} names with gaps in this selection.",
            group.incomplete_paths, group.paths_with_gaps
        )?;
        writeln!(
            out,
            "Full scan skipped {} prefix bytes and {} subtrees ({} bytes), rejected {} records.",
            scan.skipped_bytes,
            scan.skipped_subtrees,
            scan.skipped_subtree_bytes,
            scan.rejected_entries
        )?;
    }
    Ok(())
}

fn item(out: &mut impl Write, item: &Item) -> io::Result<()> {
    writeln!(out, "{}  {}  {}", item.id, status(item), clean(&item.path))?;
    if !item.path_gaps.is_empty() {
        writeln!(
            out,
            "Path contains unknown symbols. Use the ID to select it."
        )?;
    }
    if !item.path_inferred.is_empty() {
        writeln!(
            out,
            "{} path symbols proven by structure. See path_inferred in JSON.",
            item.path_inferred.len()
        )?;
    }
    if item.descriptor_partial {
        writeln!(out, "Some unused descriptor bits are unknown.")?;
    }
    if item.descriptor_inferred {
        writeln!(
            out,
            "A decoding field was uniquely determined by structure."
        )?;
    }
    if !item.path_complete {
        writeln!(out, "Known suffix only (subtree {:08x}).", item.subtree)?;
    }
    Ok(())
}

fn recovery(item: &Item) -> String {
    let mut labels = Vec::new();
    if !item.path_inferred.is_empty() {
        labels.push("name");
    }
    if item.descriptor_inferred {
        labels.push("field");
    }
    if item.descriptor_partial {
        labels.push("partial");
    }
    if labels.is_empty() {
        "-".into()
    } else {
        labels.join("+")
    }
}

fn diagnosis(out: &mut impl Write, d: &Doctor, command: &str) -> io::Result<()> {
    writeln!(out, "td2-extract {}   {} {}", d.version, d.os, d.arch)?;
    writeln!(out, "Discovery     {}", d.source.discovery)?;
    writeln!(out, "TOC           {}", d.source.toc.display())?;
    writeln!(
        out,
        "Archive       WEST v{}   {} bytes   encoded hint: {}",
        d.archive.version, d.archive.toc_size, d.archive.encoded
    )?;
    writeln!(
        out,
        "Packages      {} installed   {} absent ({} locale)",
        d.archive.installed_packages, d.archive.missing_packages, d.archive.missing_locale_packages
    )?;
    parameters(out, d.keyfile_loaded, d.toc_parameters_verified)?;
    writeln!(out, "Cache         {}", d.source.index_path.display())?;
    writeln!(out, "Index         {}", d.index_status)?;
    if let Some(detail) = &d.index_detail {
        writeln!(out, "{detail}")?;
    }
    let coverage = match d.capabilities.catalog_coverage {
        CatalogCoverage::Complete => "complete root traversal",
        CatalogCoverage::Limited => "limited coverage",
        CatalogCoverage::Unknown => "unknown until an index is ready",
    };
    writeln!(out, "Directory     {coverage}")?;
    if let (Some(scan), Some(group)) = (&d.capabilities.scan, &d.capabilities.total) {
        if scan.recovered {
            writeln!(
                out,
                "Recovery      suffixes only, total outside the index unknown"
            )?;
        }
        writeln!(
            out,
            "Entries       {} indexed   {} lacking packages   {} eligible for read attempts",
            group.entries, group.missing_entries, group.available_entries
        )?;
        writeln!(
            out,
            "Marked        {} installed entries   {} blocked in this mode   {} marked pages in the index",
            group.installed_marked_entries, group.installed_unsupported_entries, group.marked_pages
        )?;
    }
    writeln!(
        out,
        "Package data  not checked by {command}. Decode checks run during reads."
    )
}

fn model(out: &mut impl Write, info: &td2_core::ModelInfo) -> io::Result<()> {
    writeln!(
        out,
        "MMB v{}    {} bones   {} mesh levels",
        info.version, info.bones, info.meshes
    )?;
    for lod in &info.lods {
        writeln!(
            out,
            "  LOD {}   {} meshes   {} skinned   {} vertices   {} triangles",
            lod.level, lod.meshes, lod.skinned, lod.vertices, lod.triangles
        )?;
        if lod.missing_normals != 0 {
            writeln!(
                out,
                "    {} meshes without usable normals",
                lod.missing_normals
            )?;
        }
    }
    Ok(())
}

fn animation(out: &mut impl Write, info: &td2_core::AnimationInfo) -> io::Result<()> {
    writeln!(
        out,
        "Animation v{}   {}   {} tracks   {} frames   {} Hz   {:.3} s",
        info.version,
        clean(&info.name),
        info.tracks,
        info.frame_count,
        info.frame_rate,
        info.duration
    )?;
    if info.parts > 0 || info.ik_effectors > 0 || info.ik_curves > 0 || info.markers > 0 {
        writeln!(
            out,
            "  {} independent parts ({} tracks)   metadata only for {} IK effectors, {} IK curves and {} markers",
            info.parts, info.part_tracks, info.ik_effectors, info.ik_curves, info.markers
        )?;
    }
    Ok(())
}

fn sound(out: &mut impl Write, info: &td2_core::AudioInfo) -> io::Result<()> {
    write!(
        out,
        "Audio         {:?}  {}",
        info.container,
        clean(&info.codec)
    )?;
    if let Some(n) = info.channels {
        write!(out, "  {n} channels")?;
    }
    if let Some(n) = info.sample_rate {
        write!(out, "  {n} Hz")?;
    }
    if let Some(n) = info.bits_per_sample {
        write!(out, "  {n} bits")?;
    }
    if let Some(n) = info.duration_ms {
        write!(out, "  {n} ms")?;
    }
    if let Some(n) = info.media_count {
        write!(out, "  {n} embedded media")?;
    }
    if !info.can_decode {
        write!(out, "  raw export only")?;
    }
    writeln!(out)
}

fn material(out: &mut impl Write, report: &td2_core::MaterialReport) -> io::Result<()> {
    writeln!(
        out,
        "Material      {}  {} slots  {} textures written  {} failures",
        clean(&report.path),
        report.slots.len(),
        report.written,
        report.failed
    )?;
    if report.empty {
        writeln!(out, "  No texture references")?;
    } else if report.local_empty {
        writeln!(out, "  No local texture references")?;
    }
    if let Some(error) = &report.evidence_error {
        writeln!(
            out,
            "  Path evidence [{}] {}",
            error.code,
            clean(&error.message)
        )?;
    }
    for p in &report.parents {
        write!(out, "  Parent  {} ", clean(&p.dependency.path))?;
        if let Some(error) = &p.dependency.error {
            write!(out, "[{}] {}", error.code, clean(&error.message))?;
        }
        writeln!(out)?;
    }
    for slot in &report.slots {
        write!(
            out,
            "  {}  {}  {}  ",
            slot.declared_by,
            clean(&slot.slot),
            clean(&slot.dependency.path)
        )?;
        if slot.dependency.mask_evidence.is_some() {
            write!(out, "[material_mask: unverified name] ")?;
        }
        if let Some(error) = &slot.dependency.error {
            writeln!(out, "[{}] {}", error.code, clean(&error.message))?;
        } else if let Some(path) = &slot.output {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            writeln!(
                out,
                "{} {}",
                if slot.reused { "reused" } else { "saved" },
                clean(&name)
            )?;
        } else {
            writeln!(out, "empty slot")?;
        }
    }
    Ok(())
}

pub fn render(data: &Output, out: &mut impl Write) -> io::Result<()> {
    match data {
        Output::Doctor(d) => diagnosis(out, d, "doctor")?,
        Output::Setup(s) => {
            diagnosis(out, &s.report, "setup")?;
            let action = match s.index_action {
                IndexAction::Built => "built",
                IndexAction::Reused => "reused",
                IndexAction::Rebuilt => "rebuilt",
            };
            writeln!(
                out,
                "Setup         {action} (previously {})",
                s.previous_index_status
            )?;
            writeln!(
                out,
                "Next          Use stats --summary or search with the same source options."
            )?;
        }
        Output::Index(r) => {
            if r.keyfile_loaded {
                parameters(out, r.keyfile_loaded, r.toc_parameters_verified)?;
            }
            total(out, &r.total, &r.scan)?;
            writeln!(out, "{} bytes written to {}", r.bytes, r.path.display())?;
        }
        Output::Stats(s) | Output::StatsSummary(s) => {
            if s.filtered {
                writeln!(
                    out,
                    "Selected {} of {} indexed entries. The scan and package inventory cover the full TOC.",
                    s.total.entries, s.scan.entries
                )?;
            }
            if s.keyfile_loaded {
                parameters(out, s.keyfile_loaded, s.toc_parameters_verified)?;
            }
            total(out, &s.total, &s.scan)?;
            writeln!(
                out,
                "{} missing packages ({} locale), {} referenced by this selection, {} outside it",
                s.archive.missing_packages,
                s.archive.missing_locale_packages,
                s.referenced_missing_packages,
                s.unreferenced_missing_packages
            )?;
            for (label, groups) in [("Category", &s.by_category), ("Extension", &s.by_extension)] {
                writeln!(
                    out,
                    "\n{label:<20} {:>10} {:>10} {:>12} {:>12} {:>12} {:>16}",
                    "Entries",
                    "Missing",
                    "Unsupported",
                    "Installed+U",
                    "Marked pages",
                    "Decoded bytes"
                )?;
                let mut sorted: Vec<_> = groups.iter().collect();
                sorted.sort_by_key(|(_, g)| std::cmp::Reverse(g.entries));
                for (name, g) in sorted.iter().take(20) {
                    let name = if name.is_empty() {
                        "(none)".into()
                    } else {
                        clean(name)
                    };
                    writeln!(
                        out,
                        "{name:<20} {:>10} {:>10} {:>12} {:>12} {:>12} {:>16}",
                        g.entries,
                        g.missing_entries,
                        g.unsupported_entries,
                        g.installed_unsupported_entries,
                        g.marked_pages,
                        g.decoded_bytes
                    )?;
                }
                if sorted.len() > 20 {
                    writeln!(out, "+ {} more groups in --json", sorted.len() - 20)?;
                }
            }
            if s.referenced_missing_packages > 0 && matches!(data, Output::Stats(_)) {
                writeln!(out, "\nMissing package                     Entries")?;
                for p in s
                    .packages
                    .iter()
                    .filter(|p| !p.package.present && p.entries > 0)
                    .take(12)
                {
                    writeln!(out, "{:<32} {:>10}", clean(&p.package.name), p.entries)?;
                }
                if s.referenced_missing_packages > 12 {
                    writeln!(out, "Full package table in --json")?;
                }
            }
        }
        Output::Evidence(r) => crate::evidence::render(r, out)?,
        Output::Search(s) => {
            writeln!(
                out,
                "{:<9} {:>12} {:<19} {:<8} {:<18} Path",
                "ID", "Bytes", "State", "Scope", "Recovery"
            )?;
            for e in &s.items {
                let scope = if !e.path_gaps.is_empty() {
                    "gaps"
                } else if e.path_complete {
                    "full"
                } else {
                    "suffix"
                };
                writeln!(
                    out,
                    "{} {:>12} {:<19} {:<8} {:<18} {}",
                    e.id,
                    e.decoded_size,
                    status(e),
                    scope,
                    recovery(e),
                    clean(&e.path)
                )?;
            }
            writeln!(
                out,
                "{} matches   {} shown   offset {}",
                s.total,
                s.items.len(),
                s.offset
            )?;
        }
        Output::Inspect(i) => {
            item(out, &i.item)?;
            if let Some(info) = &i.model {
                model(out, info)?;
            }
            if let Some(info) = &i.animation {
                animation(out, info)?;
            }
            if let Some(info) = &i.audio {
                sound(out, info)?;
            }
            writeln!(
                out,
                "{} stored bytes   {} logical bytes   header {} bytes ({})",
                i.item.stored_size,
                i.item.decoded_size,
                i.header_size,
                i.header_format.as_deref().unwrap_or("none")
            )?;
            writeln!(
                out,
                "Chunk  Pkg    Offset        Stored       Decoded      Pages  Flags"
            )?;
            for (index, c) in i.chunks.iter().enumerate() {
                writeln!(
                    out,
                    "{index:<6} {:<6} {:<13} {:<12} {:<12} {:<6} {}{}",
                    c.package_id,
                    c.offset,
                    c.stored_size,
                    c.decoded_size,
                    c.page_count(),
                    if c.compressed {
                        "compressed "
                    } else {
                        "plain "
                    },
                    if c.encrypted { "marked" } else { "" }
                )?;
            }
            for c in &i.marked_chunks {
                writeln!(
                    out,
                    "{} in package {}, chunk {}, first page {} ({} marked compressed pages).",
                    if i.item.unsupported {
                        "Unsupported"
                    } else if i.verified_marked_pages.is_some() {
                        "Verified during inspection"
                    } else {
                        "Verification pending"
                    },
                    c.package_id,
                    c.chunk_index,
                    c.page_indices[0],
                    c.page_indices.len()
                )?;
            }
            for p in &i.packages {
                writeln!(
                    out,
                    "{}  {}  {}",
                    p.id,
                    if p.present { "installed" } else { "missing" },
                    clean(&p.name)
                )?;
            }
        }
        Output::Read(r) => {
            item(out, &r.item)?;
            if r.item.marked_pages > 0 {
                writeln!(
                    out,
                    "Marked pages verified during read   {}",
                    r.verified_marked_pages
                )?;
            }
            writeln!(
                out,
                "{:?}   offset {}   {} bytes",
                r.format, r.offset, r.length
            )?;
            writeln!(
                out,
                "{}",
                r.data
                    .replace(|c: char| c.is_control() && !matches!(c, '\n' | '\t'), "�")
            )?;
        }
        Output::Extract(r) => {
            for i in r.items.iter().take(20) {
                if let Some(info) = &i.audio {
                    sound(out, info)?;
                }
                if let Some(scene) = &i.scene {
                    if let Some(info) = &scene.model {
                        model(out, info)?;
                    }
                    if let Some(info) = &scene.animation {
                        animation(out, info)?;
                    }
                    writeln!(
                        out,
                        "Scene   {} meshes   {} joints   {} skins   {} channels   {} materials   {} images",
                        scene.meshes,
                        scene.joints,
                        scene.skins,
                        scene.channels,
                        scene.materials.len(),
                        scene.images
                    )?;
                    for warning in &scene.issues {
                        writeln!(out, "  [{}] {}", warning.code, clean(&warning.message))?;
                    }
                }
                if let Some(report) = &i.material {
                    material(out, report)?;
                }
                if let Some(e) = &i.error {
                    writeln!(
                        out,
                        "Failed [{}] {}  {}",
                        e.code,
                        clean(&i.path),
                        clean(&e.message)
                    )?;
                }
                if let Some(path) = &i.output {
                    if i.verified_marked_pages > 0 {
                        writeln!(
                            out,
                            "Marked pages verified during export   {}",
                            i.verified_marked_pages
                        )?;
                    }
                    writeln!(
                        out,
                        "{}  {}  {}",
                        i.id.as_deref().unwrap_or(""),
                        if i.redirected { "renamed" } else { "saved" },
                        path.display()
                    )?;
                }
            }
            if r.items.len() > 20 || r.omitted > 0 {
                writeln!(
                    out,
                    "Showing the first 20 outcomes. Use --json for details."
                )?;
            }
            writeln!(
                out,
                "{} written   {} bytes   {} renamed   {} duplicates   {} failed",
                r.written, r.bytes, r.redirected, r.duplicates, r.failed
            )?;
            if r.incomplete_paths > 0 {
                writeln!(
                    out,
                    "{} incomplete paths routed to _partial/",
                    r.incomplete_paths
                )?;
            }
        }
    }
    Ok(())
}

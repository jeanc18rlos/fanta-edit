use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::{Result, bail};
use clap::{Parser, ValueEnum};
use fanta_codegen::{GOLDENS_DIR, MANIFEST_FILE, Target};
use fanta_site::code::Changes;
use fanta_site::{FontSource, SiteOptions};

/// Findings printed after a run. An imported design can have hundreds; the
/// manifest holds them all.
const LISTED_FINDINGS: usize = 20;

/// Generate a React and React Native design system from a Fanta project: a
/// Tailwind theme from its variables, components by atomic level, screens,
/// Storybook stories, and the engine's golden render of every story.
#[derive(Parser)]
#[command(name = "fanta-codegen")]
struct Arguments {
    /// The Fanta project directory to generate from.
    project: PathBuf,
    /// Directory to write the code into: outside the project, or under its
    /// exports/ folder. A rerun keeps the files edited since the last one.
    output: PathBuf,
    /// The packages to generate: React for the web, React Native with Expo, or both.
    #[arg(long, value_enum, default_value_t = TargetArgument::All)]
    target: TargetArgument,
    /// Directory of font files that may be published with the code (repeatable),
    /// searched after the fonts/ folder of the project.
    #[arg(long = "font-dir")]
    font_directories: Vec<PathBuf>,
    /// Render FAMILY with REPLACEMENT's faces, as FAMILY=REPLACEMENT (repeatable).
    #[arg(long = "substitute")]
    substitutions: Vec<String>,
    /// Never download fonts; families with no local face use a bundled substitute.
    #[arg(long)]
    offline: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum TargetArgument {
    Web,
    Native,
    All,
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    if arguments.offline {
        fanta_text::disable_font_downloads();
    }
    let mut substitutions = BTreeMap::new();
    for substitution in &arguments.substitutions {
        let Some((family, replacement)) = fanta_site::parse_substitution(substitution) else {
            bail!("--substitute expects FAMILY=REPLACEMENT, got {substitution:?}");
        };
        substitutions.insert(family, replacement);
    }
    let targets = match arguments.target {
        TargetArgument::Web => BTreeSet::from([Target::Web]),
        TargetArgument::Native => BTreeSet::from([Target::Native]),
        TargetArgument::All => BTreeSet::from([Target::Web, Target::Native]),
    };
    let options = SiteOptions {
        title: None,
        font_directories: arguments.font_directories,
        substitutions,
        download_fonts: !arguments.offline,
    };
    let report = fanta_site::code::export_project_code(
        &arguments.project,
        &arguments.output,
        &targets,
        &options,
    )?;

    println!("Generated code in {}", arguments.output.display());
    print_changes("components", &report.components);
    print_changes("screens", &report.screens);
    for path in &report.kept {
        println!("  kept  {path} (edited since the last generation)");
    }
    for face in &report.fonts {
        let style = if face.italic { " italic" } else { "" };
        println!(
            "  font  {} {}{}: {}",
            face.family, face.weight, style, face.source
        );
    }
    println!(
        "Findings: {}, listed in {MANIFEST_FILE}.",
        report.findings.len()
    );
    for finding in report.findings.iter().take(LISTED_FINDINGS) {
        let node = finding.node.as_deref().unwrap_or("the design");
        println!("  {} {node}: {}", finding.code, finding.message);
    }
    println!(
        "Goldens: {} in {}.",
        report.goldens,
        arguments.output.join(GOLDENS_DIR).display()
    );
    for face in &report.fonts {
        if let FontSource::Substituted { family } = &face.source {
            eprintln!(
                "warning: {} {} renders with {family}; add its licensed files with --font-dir to keep the original typeface",
                face.family, face.weight
            );
        }
    }
    for warning in &report.warnings {
        eprintln!("warning: {warning}");
    }
    Ok(())
}

fn print_changes(kind: &str, changes: &Changes) {
    println!(
        "  {kind}: {} added, {} changed, {} removed",
        changes.added.len(),
        changes.changed.len(),
        changes.removed.len()
    );
    for (verb, names) in [
        ("added", &changes.added),
        ("changed", &changes.changed),
        ("removed", &changes.removed),
    ] {
        for name in names {
            println!("    {verb:<8}{name}");
        }
    }
}

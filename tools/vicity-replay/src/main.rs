//! `vicity-replay`: runs a frame captured with `VICITY_FRAME_CAPTURE` again,
//! outside the game (`vicity_gpu::replay`).
//!
//! A capture holds the game's data: it is read from the install's
//! `logs\frame-captures` (or wherever it was moved to), never from a Git
//! checkout, and the replay's picture goes beside it.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use clap::Parser;
use vicity_gpu::replay::{play, wire};

/// Runs a captured frame again and reports its time on the card.
#[derive(Parser, Debug)]
#[command(name = "vicity-replay", version)]
struct Args {
    /// A capture (`capture-<n>`), or the folder of captures: the newest
    /// complete one in it is run.
    folder: PathBuf,
    /// Only read and check the capture, and say what it holds (no card).
    #[arg(long)]
    check: bool,
    /// Write the commands of lists FROM..TO (their places in the frame)
    /// instead of running them.
    #[arg(long, value_name = "FROM..TO")]
    list: Option<String>,
    /// Runs of the frame.
    #[arg(long, default_value_t = 5)]
    loops: u32,
    /// Do not put back between runs what a run changed.
    #[arg(long)]
    no_restore: bool,
    /// Time every command, by kind and by pipeline.
    #[arg(long)]
    detailed: bool,
    /// Pipelines listed with `--detailed`.
    #[arg(long, default_value_t = 20)]
    top: usize,
    /// Where the replay's picture goes (default: `replay.jxcap.png` in the
    /// capture).
    #[arg(long)]
    image: Option<PathBuf>,
    /// A full wait after every draw, dispatch and copy.
    #[arg(long)]
    wait_all: bool,
    /// The D3D12 debug layer, if it is installed.
    #[arg(long)]
    debug_layer: bool,
    /// The system's breadcrumbs, logged if the card is lost.
    #[arg(long)]
    breadcrumbs: bool,
}

fn main() -> Result<()> {
    // The switches by their names from before the rename to ViCity (`JAXE_<NAME>`) too.
    vicity_core::switches::apply();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    let args = Args::parse();
    for path in std::iter::once(&args.folder).chain(&args.image) {
        if let Some(repo) = in_repository(path) {
            bail!(
                "{} is in a Git checkout ({}): captures hold the game's data and stay out of \
                 repositories; use the install's logs/frame-captures",
                path.display(),
                repo.display()
            );
        }
    }
    let folder = play::find(&args.folder)?;
    if args.check {
        let frame = wire::Frame::open(&folder)?;
        println!(
            "{}: a frame capture of layout {}, made on {}",
            folder.display(),
            wire::VERSION,
            frame.adapter
        );
        println!(
            "  {} submissions, {} lists, {} resources, {} pipelines, {} shaders, {} pictures",
            frame.submits.len(),
            frame.lists.len(),
            frame.resources.len(),
            frame.pipelines.len(),
            frame.codes.len(),
            frame.presents.len()
        );
        for n in &frame.notes {
            println!("  recorder: {n}");
        }
        return Ok(());
    }
    if let Some(range) = &args.list {
        let lists = parse_range(range)?;
        return play::listing(&folder, lists, &mut |line| println!("{line}"));
    }
    let options = play::Options {
        loops: args.loops.max(1),
        restore: !args.no_restore,
        detailed: args.detailed,
        top: args.top,
        image: args.image,
        wait_all: args.wait_all,
        debug: args.debug_layer,
        breadcrumbs: args.breadcrumbs,
    };
    let report = play::replay(&folder, &options)?;
    print!("{}", report.text(&folder.display().to_string()));
    Ok(())
}

/// `FROM..TO`, `N` (one list), `FROM..` (to the end).
fn parse_range(text: &str) -> Result<(u32, u32)> {
    let number = |t: &str| {
        t.trim()
            .parse::<u32>()
            .map_err(|_| anyhow::anyhow!("not a list number: {t:?}"))
    };
    Ok(match text.split_once("..") {
        Some((a, "")) => (number(a)?, u32::MAX),
        Some((a, b)) => (number(a)?, number(b)?),
        None => {
            let n = number(text)?;
            (n, n)
        }
    })
}

/// The Git checkout `path` lies in, if it does.
fn in_repository(path: &Path) -> Option<PathBuf> {
    let path = std::path::absolute(path).ok()?;
    path.ancestors()
        .find(|a| a.join(".git").exists())
        .map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("3").unwrap(), (3, 3));
        assert_eq!(parse_range("2..5").unwrap(), (2, 5));
        assert_eq!(parse_range("7..").unwrap(), (7, u32::MAX));
        assert!(parse_range("a..b").is_err());
    }

    #[test]
    fn captures_in_a_checkout_are_refused() {
        // This crate lies in the repository.
        assert!(in_repository(Path::new(env!("CARGO_MANIFEST_DIR"))).is_some());
        assert!(in_repository(&std::env::temp_dir()).is_none());
    }
}

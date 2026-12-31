use chop_solver::preflop::deep::{solve_deep, DeepSpot};
use chop_solver::preflop::{solve_preflop, PreflopSpot};
use chop_solver::shove::{solve_shove, ShoveSpot};
use chop_solver::solve::{estimate, solve};
use chop_solver::spot::Spot;
use chop_solver::three::{solve::solve_three, ThreeSpot};
use serde::de::DeserializeOwned;
use std::process::ExitCode;

const USAGE: &str = "usage: chop-solver solve SPOT.json [--threads N]\n       chop-solver estimate SPOT.json\n       chop-solver preflop SPOT.json [--threads N]\n       chop-solver preflop-deep SPOT.json [--threads N]\n       chop-solver three SPOT.json [--threads N]\n       chop-solver shove SPOT.json";

fn read<T: DeserializeOwned>(path: &str) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

/// Runs `work` on a pool of `--threads` threads, or `default` without the flag.
fn pooled<T: Send>(
    args: &[String],
    default: usize,
    work: impl FnOnce() -> Result<T, String> + Send,
) -> Result<T, String> {
    let threads = match args.iter().position(|a| a == "--threads") {
        Some(i) => args
            .get(i + 1)
            .and_then(|n| n.parse().ok())
            .ok_or("--threads needs a number")?,
        None => default,
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .build()
        .map_err(|e| e.to_string())?;
    pool.install(work)
}

fn json<T: serde::Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|e| e.to_string())
}

fn run(args: &[String]) -> Result<String, String> {
    let (cmd, path) = match args {
        [cmd, path, ..] => (cmd.as_str(), path),
        _ => return Err(USAGE.into()),
    };
    match cmd {
        "solve" => {
            let spot: Spot = read(path)?;
            json(&pooled(args, spot.threads, || solve(&spot))?)
        }
        "estimate" => {
            let spot: Spot = read(path)?;
            json(&pooled(args, spot.threads, || estimate(&spot))?)
        }
        "preflop" => {
            let spot: PreflopSpot = read(path)?;
            json(&pooled(args, spot.threads, || solve_preflop(&spot))?)
        }
        "preflop-deep" => {
            let spot: DeepSpot = read(path)?;
            json(&pooled(args, spot.threads, || solve_deep(&spot))?)
        }
        "three" => {
            let spot: ThreeSpot = read(path)?;
            json(&pooled(args, spot.threads, || solve_three(&spot))?)
        }
        "shove" => json(&solve_shove(&read::<ShoveSpot>(path)?)?),
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(json) => {
            println!("{json}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

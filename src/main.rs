use chop_solver::solve::{estimate, solve};
use chop_solver::spot::Spot;
use std::process::ExitCode;

const USAGE: &str = "usage: chop-solver solve SPOT.json [--threads N]\n       chop-solver estimate SPOT.json";

fn run(args: &[String]) -> Result<String, String> {
    let (cmd, path) = match args {
        [cmd, path, ..] => (cmd.as_str(), path),
        _ => return Err(USAGE.into()),
    };
    if cmd != "solve" && cmd != "estimate" {
        return Err(USAGE.into());
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut spot: Spot = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
    if let Some(i) = args.iter().position(|a| a == "--threads") {
        spot.threads = args
            .get(i + 1)
            .and_then(|n| n.parse().ok())
            .ok_or("--threads needs a number")?;
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(spot.threads.max(1))
        .build()
        .map_err(|e| e.to_string())?;
    if cmd == "estimate" {
        let estimate = pool.install(|| estimate(&spot))?;
        return serde_json::to_string(&estimate).map_err(|e| e.to_string());
    }
    let solution = pool.install(|| solve(&spot))?;
    serde_json::to_string(&solution).map_err(|e| e.to_string())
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

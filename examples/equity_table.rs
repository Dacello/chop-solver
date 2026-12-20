//! Rebuilds the preflop equity table:
//! `cargo run --release --example equity_table data/preflop_equity.bin`

use std::process::ExitCode;

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: equity_table OUT.bin");
        return ExitCode::FAILURE;
    };
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build();
    let bytes = match pool {
        Ok(pool) => pool.install(chop_solver::equity::build_table),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = std::fs::write(&path, &bytes) {
        eprintln!("{path}: {e}");
        return ExitCode::FAILURE;
    }
    println!("{path}: {} classes", bytes.len() / 4);
    ExitCode::SUCCESS
}

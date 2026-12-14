use sakr_core::redact_secrets;
use sakr_storage::SakrConfig;
use sakr_storage::StoragePaths;
use std::env;

use sakr_cli::{parse_args, run_cli};

fn main() {
    let args = match parse_args(env::args()) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("{}", redact_secrets(&err));
            std::process::exit(2);
        }
    };
    let cfg = SakrConfig::default();
    let paths = StoragePaths::resolve(|k| env::var(k).ok());

    match run_cli(&args, &cfg, &paths) {
        Ok(out) => {
            if !out.is_empty() {
                println!("{out}");
            }
        }
        Err(err) => {
            eprintln!("{}", redact_secrets(&err));
            std::process::exit(1);
        }
    }
}

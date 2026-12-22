use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    match (args.next(), args.next()) {
        (Some(flag), None) if flag == "--version" => {
            println!("omuvo-worker {}", env!("CARGO_PKG_VERSION"));
        }
        (Some(flag), None) if flag == "--help" => {
            println!("Usage: omuvo-worker [--version | --help]");
        }
        (None, None) => {
            println!("omuvo-worker: service=unavailable execution_capabilities=[]");
        }
        _ => {
            eprintln!("Usage: omuvo-worker [--version | --help]");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

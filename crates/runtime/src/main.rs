use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    match (args.next(), args.next()) {
        (Some(flag), None) if flag == "--version" => {
            println!("omuvo-runtime {}", env!("CARGO_PKG_VERSION"));
        }
        (Some(flag), None) if flag == "--help" => {
            println!("Usage: omuvo-runtime [--version | --help]");
        }
        (None, None) => {
            let methods = omuvo_codex_adapter::IMPLEMENTED_METHODS
                .iter()
                .map(|method| method.name())
                .collect::<Vec<_>>()
                .join(",");
            println!(
                "omuvo-runtime: service=unavailable draft_protocol={} adapter={} methods=[{}]",
                omuvo_protocol::VERSION,
                omuvo_codex_adapter::AGENT_KIND,
                methods,
            );
        }
        _ => {
            eprintln!("Usage: omuvo-runtime [--version | --help]");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}

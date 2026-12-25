use std::{
    env,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use omuvo_runtime::{AgentExecutables, Runtime, server};

const USAGE: &str = "Usage: omuvo-runtime [--version | --help]
       omuvo-runtime [--workspace PATH] [--state-dir PATH] [--codex PATH] [--claude PATH]
                     [--pi PATH] [--web-root PATH] [--ready-json]";

struct Options {
    workspace: PathBuf,
    state_directory: PathBuf,
    codex: Option<PathBuf>,
    claude: Option<PathBuf>,
    pi: Option<PathBuf>,
    web_root: PathBuf,
    ready_json: bool,
}

impl Options {
    fn parse(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<Self, &'static str> {
        let mut workspace = env::var_os("OMUVO_RUNTIME_WORKSPACE").map(PathBuf::from);
        let mut state_directory = env::var_os("OMUVO_RUNTIME_STATE_DIR").map(PathBuf::from);
        let mut codex = env::var_os("OMUVO_CODEX_EXECUTABLE").map(PathBuf::from);
        let mut claude = env::var_os("OMUVO_CLAUDE_EXECUTABLE").map(PathBuf::from);
        let mut pi = env::var_os("OMUVO_PI_EXECUTABLE").map(PathBuf::from);
        let mut web_root = env::var_os("OMUVO_WEB_ROOT").map(PathBuf::from);
        let mut ready_json = false;
        while let Some(flag) = args.next() {
            let target = match flag.to_str() {
                Some("--workspace") => &mut workspace,
                Some("--state-dir") => &mut state_directory,
                Some("--codex") => &mut codex,
                Some("--claude") => &mut claude,
                Some("--pi") => &mut pi,
                Some("--web-root") => &mut web_root,
                Some("--ready-json") => {
                    ready_json = true;
                    continue;
                }
                _ => return Err("Unknown Runtime argument."),
            };
            *target = Some(PathBuf::from(
                args.next().ok_or("A Runtime option is missing its path.")?,
            ));
        }
        Ok(Self {
            workspace: match workspace {
                Some(path) => path,
                None => {
                    env::current_dir().map_err(|_| "Cannot determine the default workspace.")?
                }
            },
            state_directory: match state_directory {
                Some(path) => path,
                None => env::home_dir()
                    .ok_or("Cannot determine the Runtime state directory.")?
                    .join(".omuvo/runtime-v1"),
            },
            codex,
            claude,
            pi,
            web_root: match web_root {
                Some(path) => path,
                None => default_web_root()?,
            },
            ready_json,
        })
    }
}

fn default_web_root() -> Result<PathBuf, &'static str> {
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for candidate in [dir.join("web"), dir.join("../share/omuvo/web")] {
            if candidate.join("index.html").is_file() {
                return Ok(candidate);
            }
        }
    }
    #[cfg(debug_assertions)]
    {
        Ok(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/web/dist"))
    }
    #[cfg(not(debug_assertions))]
    {
        Err("Cannot locate built Web assets. Pass --web-root or set OMUVO_WEB_ROOT.")
    }
}

fn prepare_state_directory(path: &Path) -> io::Result<PathBuf> {
    if path
        .components()
        .any(|part| part == std::path::Component::ParentDir)
    {
        return Err(io::Error::other(
            "state path must not contain parent traversal",
        ));
    }
    let mut directory = std::fs::DirBuilder::new();
    directory.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        directory.mode(0o700);
    }
    let location = path
        .ancestors()
        .filter(|ancestor| !ancestor.as_os_str().is_empty())
        .find_map(|ancestor| ancestor.canonicalize().ok())
        .unwrap_or(env::current_dir()?.canonicalize()?);
    if location
        .ancestors()
        .any(|ancestor| ancestor.join(".git").exists())
    {
        return Err(io::Error::other(
            "state directory must be outside a repository",
        ));
    }
    directory.create(path)?;
    let path = path.canonicalize()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if path.metadata()?.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::other("state directory must be private"));
        }
    }
    Ok(path)
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn run(options: Options) -> Result<(), &'static str> {
    let state_directory = prepare_state_directory(&options.state_directory)
        .map_err(|_| "Cannot access a private Runtime state directory outside a repository.")?;
    let workspace = options
        .workspace
        .canonicalize()
        .map_err(|_| "Cannot access the workspace.")?;
    let executables = AgentExecutables {
        codex: options.codex.as_deref(),
        claude: options.claude.as_deref(),
        pi: options.pi.as_deref(),
    };
    let runtime = if executables.codex.is_none()
        && executables.claude.is_none()
        && executables.pi.is_none()
    {
        Runtime::discover_agents(&workspace, &state_directory).await
    } else {
        Runtime::open_configured_agents(executables, &workspace, &state_directory).await
    }
    .map_err(|_| "Cannot initialize the Runtime or find an available Agent adapter.")?;
    let server = server::prepare(runtime, &options.web_root)
        .await
        .map_err(|_| "Cannot start the loopback Runtime. Check the built web assets.")?;
    {
        let mut output = io::stdout().lock();
        let result = if options.ready_json {
            writeln!(output, "{}", server.ready.metadata())
        } else {
            writeln!(output, "{}", server.ready.access_url())
        };
        result
            .and_then(|()| output.flush())
            .map_err(|_| "Cannot write the Runtime access link.")?;
    }
    server
        .serve(stop_signal())
        .await
        .map_err(|_| "The loopback Runtime stopped.")
}

fn main() -> ExitCode {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [flag] if flag == "--version" => {
            println!("omuvo-runtime {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        [flag] if flag == "--help" => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let options = match Options::parse(args.into_iter()) {
        Ok(options) => options,
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let Ok(executor) = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    else {
        eprintln!("Cannot start the Runtime executor.");
        return ExitCode::FAILURE;
    };
    if let Err(error) = executor.block_on(run(options)) {
        eprintln!("{error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

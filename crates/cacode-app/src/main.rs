#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use anyhow::Result;
use clap::{Parser, Subcommand};

use cacode_core::commands;

mod config;
mod tui;

#[derive(Parser)]
#[command(name = "cacode", version, about = "Full‑lifecycle sovereign Rust CLI & chat‑agent")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Commands>,
    /// Headless: run one task and print the result (use "-" to read the prompt from stdin)
    #[arg(short = 'p', long = "print", value_name = "PROMPT")]
    print: Option<String>,
    /// Headless output: text | json | stream-json
    #[arg(long, default_value = "text")]
    output_format: String,
    /// Headless input: text | stream-json (read prompts as NDJSON from stdin when prompt is "-")
    #[arg(long, default_value = "text")]
    input_format: String,
    /// ask | auto-edit | yolo | read-only | plan
    #[arg(long, env = "CACODE_PERMISSION_MODE")]
    permission_mode: Option<String>,
    /// Max ReAct steps for this run
    #[arg(long)]
    max_steps: Option<usize>,
    /// Continue the most recent session of this directory
    #[arg(short = 'c', long = "continue")]
    continue_last: bool,
    /// Resume a saved session by id (see `cacode sessions`)
    #[arg(short = 'r', long)]
    resume: Option<String>,
    /// Override the model of the detected provider
    #[arg(long)]
    model: Option<String>,
    /// Trust the current directory (enables project hooks and .mcp.json)
    #[arg(long)]
    trust_workspace: bool,
}

#[derive(Subcommand)]
enum WorktreeAction {
    Create { name: String },
    List,
    Remove { name_or_path: String, #[arg(long)] force: bool },
}

#[derive(Subcommand)]
enum SessionAction {
    /// Fork a session under a new id
    Fork { id: String },
    /// Remove old sessions, keeping the newest N
    Prune { #[arg(default_value = "10")] keep: usize },
    /// Search sessions by text
    Search { query: String },
}

#[derive(Subcommand)]
enum CronAction {
    /// Schedule a prompt: `cacode cron add "0 2 * * *" "triage the repo"`
    Add {
        schedule: String,
        prompt: String,
        #[arg(long)] cwd: Option<String>,
        #[arg(long, default_value = "auto-edit")] permission_mode: String,
    },
    /// List scheduled jobs
    List,
    /// Remove a job by id
    Remove { id: String },
    /// Run the scheduler in the foreground (ticks every 30s)
    Run {
        #[arg(long)] once: bool,
    },
}

#[derive(Subcommand)]
enum PluginAction {
    /// List discovered plugin tools
    List,
    /// Print the global plugin directory
    Dir,
}

#[derive(Subcommand)]
enum Commands {
    /// Show the about page (project description, author, license)
    About,
    /// Check your setup: providers, keys, vault, sandbox, git, MCP (exit 1 on failure)
    Doctor,
    /// Interactive first-run setup: pick a provider and store the key encrypted
    Setup,
    /// Run the interactive chat agent (REPL mode, non-TUI)
    Chat,
    /// Token‑usage proxy (starts the local proxy server)
    Monitor {
        #[arg(long, env = "REAL_ENDPOINT")]
        endpoint: String,
        /// Extra upstream endpoints tried on connect error / 429 / 5xx (repeatable or comma-separated)
        #[arg(long = "fallback", env = "FALLBACK_ENDPOINTS", value_delimiter = ',')]
        fallback: Vec<String>,
        #[arg(short, long, env = "COST_TABLE")]
        costs: Option<String>,
        #[arg(long, env = "MONITOR_PORT", default_value = "8000")]
        port: Option<u16>,
        #[arg(long, env = "MAX_RPM", default_value = "120")]
        max_rpm: Option<usize>,
    },
    /// List saved sessions (this directory, or --all)
    Sessions {
        #[arg(long)]
        all: bool,
        #[command(subcommand)]
        action: Option<SessionAction>,
    },
    /// Manage git worktrees for isolated runs
    Worktree {
        #[command(subcommand)]
        action: WorktreeAction,
    },
    /// Show collected token‑usage statistics
    Report {
        #[arg(short, long, default_value = "table")]
        format: String,
    },
    /// Schedule and run local agent jobs
    Cron {
        #[command(subcommand)]
        action: CronAction,
    },
    /// Update the cacode binary from the latest GitHub release
    Update {
        /// Only report whether a newer release exists
        #[arg(long)]
        check: bool,
        /// Reinstall even when the version matches
        #[arg(long)]
        force: bool,
    },
    /// Agent Client Protocol server (Zed and other ACP editors)
    Acp,
    /// Inspect native process plugins
    Plugins {
        #[command(subcommand)]
        action: PluginAction,
    },
    /// Expose CACode's tools over MCP stdio (for other agents/editors)
    Serve {
        #[arg(long)]
        mcp: bool,
        #[arg(long, default_value = "auto-edit")]
        permission_mode: String,
    },
}

fn main() -> Result<()> {
    tracing_subscriber::fmt().with_writer(std::io::stderr).init();
    let cli = Cli::parse();

    // Config is loaded and exported to the environment BEFORE the async
    // runtime starts any thread: `std::env::set_var` is only sound while the
    // process is single-threaded. Agents receive credentials explicitly.
    let config = cacode_core::config::CaCodeConfig::load().unwrap_or_default();
    config.apply_to_env();

    if cli.trust_workspace {
        cacode_core::trust::trust(&std::env::current_dir()?)?;
    }
    let mode = match cli.permission_mode.as_deref() {
        Some(m) => Some(cacode_core::permission::PermissionMode::parse(m).ok_or_else(|| anyhow::anyhow!("unknown --permission-mode '{}'", m))?),
        None => None,
    };

    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    rt.block_on(async move {
        if let Some(prompt) = cli.print {
            use cacode_core::commands::headless::{run, HeadlessOptions, OutputFormat};
            let code = run(HeadlessOptions {
                prompt,
                format: OutputFormat::parse(&cli.output_format)?,
                input_format: cli.input_format.clone(),
                permission_mode: mode,
                max_steps: cli.max_steps,
                continue_last: cli.continue_last,
                resume: cli.resume,
                model: cli.model,
            })
            .await?;
            std::process::exit(code);
        }
        match cli.cmd {
            None => {
                {
                    use std::io::IsTerminal;
                    if cacode_core::commands::setup::needs_setup(&config) && std::io::stdin().is_terminal() {
                        commands::setup::run()?;
                        let fresh = cacode_core::config::CaCodeConfig::load().unwrap_or_default();
                        fresh.apply_to_env();
                    }
                }
                let store = cacode_core::sessions::SessionStore::open_default();
                let resume = match (&cli.resume, cli.continue_last) {
                    (Some(id), _) => Some(store.load(id)?),
                    (None, true) => store.latest_for(&std::env::current_dir()?.canonicalize()?),
                    _ => None,
                };
                tui::run_tui(tui::TuiOptions { resume, permission_mode: mode, model: cli.model }).await?
            }
            Some(Commands::Sessions { all, action }) => {
                let store = cacode_core::sessions::SessionStore::open_default();
                match action {
                    Some(SessionAction::Fork { id }) => {
                        let new_id = store.fork(&id)?;
                        println!("forked {} -> {}", id, new_id);
                    }
                    Some(SessionAction::Prune { keep }) => {
                        let ws = if all { None } else { std::env::current_dir().ok() };
                        let n = store.prune(keep, ws.as_deref())?;
                        println!("pruned {} session(s)", n);
                    }
                    Some(SessionAction::Search { query }) => {
                        let ws = if all { None } else { std::env::current_dir().ok() };
                        for s in store.search(&query, ws.as_deref()) {
                            println!("{}  {}  ({} msgs)  {}", s.updated, s.id, s.messages, s.title);
                        }
                    }
                    None => cacode_core::commands::headless::list_sessions(all)?,
                }
            }
            Some(Commands::Doctor) => std::process::exit(commands::doctor::run()?),
            Some(Commands::Setup) => commands::setup::run()?,
            Some(Commands::About) => commands::about::run()?,
            Some(Commands::Chat) => commands::chat::run().await?,
            Some(Commands::Monitor { endpoint, fallback, costs, port, max_rpm }) => {
                commands::monitor::run_with_fallbacks(endpoint, fallback, costs, port, max_rpm).await?;
            }
            Some(Commands::Report { format }) => commands::report::run(format)?,
            Some(Commands::Worktree { action }) => match action {
                WorktreeAction::Create { name } => {
                    let p = commands::worktree::create(&name)?;
                    println!("{}", p.display());
                }
                WorktreeAction::List => {
                    for (n, p) in commands::worktree::list()? {
                        println!("{}  {}", n, p.display());
                    }
                }
                WorktreeAction::Remove { name_or_path, force } => commands::worktree::remove(&name_or_path, force)?,
            },
            Some(Commands::Cron { action }) => {
                let store = cacode_core::cron::CronStore::open_default();
                match action {
                    CronAction::Add { schedule, prompt, cwd, permission_mode } => {
                        let cwd = cwd.unwrap_or_else(|| std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_default());
                        let job = store.add(&schedule, &prompt, &cwd, &permission_mode)?;
                        println!("{}  {}  next {}", job.id, job.schedule, job.next_run);
                    }
                    CronAction::List => {
                        for j in store.list() {
                            println!("{}\t{}\t{}\t{}\t{}", j.id, j.next_run, j.schedule, j.last_status.as_deref().unwrap_or("-"), j.prompt);
                        }
                    }
                    CronAction::Remove { id } => {
                        if store.remove(&id)? { println!("removed {}", id); } else { println!("no such job: {}", id); }
                    }
                    CronAction::Run { once } => cacode_core::cron::run_loop(store, once).await?,
                }
            }
            Some(Commands::Update { check, force }) => cacode_core::update::run(check, force).await?,
            Some(Commands::Acp) => commands::acp::run().await?,
            Some(Commands::Plugins { action }) => {
                let root = std::env::current_dir()?.canonicalize()?;
                let trusted = cacode_core::trust::is_trusted(&root);
                let mgr = cacode_core::plugins::PluginManager::load(&root, trusted);
                match action {
                    PluginAction::List => {
                        for s in mgr.specs() {
                            println!("{}\t{}", s.name, s.description);
                        }
                    }
                    PluginAction::Dir => {
                        let dir = dirs::home_dir().unwrap_or_default().join(".cacode").join("plugins");
                        println!("{}", dir.display());
                    }
                }
            }
            Some(Commands::Serve { mcp, permission_mode }) => {
                if !mcp {
                    anyhow::bail!("only --mcp is supported");
                }
                let pm = cacode_core::permission::PermissionMode::parse(&permission_mode)
                    .ok_or_else(|| anyhow::anyhow!("unknown permission mode '{}'", permission_mode))?;
                let root = std::env::current_dir()?.canonicalize()?;
                commands::mcp_server::run(root, pm).await?;
            }
        }
        Ok(())
    })
}

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use sim_la7::control::{run_serve_cli, ServeConfig};
use sim_la7::fixtures::Fixtures;
use sim_la7::shims::{execute_shim, install_shims, ShimLedger};
use tracing_subscriber::EnvFilter;

const DEFAULT_SHIMS_BIN_DIR: &str = "/tmp/sim-la7-bin";
const DEFAULT_SHIMS_STATE_FILE: &str = "/tmp/sim-la7-shims.json";

#[derive(Debug, Parser)]
#[command(
    name = "sim-la7",
    about = "Virtual LA7-5G simulator (serve Control/Chaos stack and Android command shims)"
)]
struct Cli {
    #[arg(
        long,
        global = true,
        help = "Optional directory overriding bundled fixtures"
    )]
    fixtures_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run all simulator services plus the Control & Chaos HTTP API
    Serve(Box<ServeConfig>),
    /// Install stateful Android command shims or diff mutations against baseline
    AndroidShims(AndroidShimsArgs),
    #[command(hide = true)]
    Shim {
        tool: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

#[derive(Debug, Args)]
struct AndroidShimsArgs {
    #[command(subcommand)]
    action: ShimsSubcommand,
}

#[derive(Debug, Subcommand)]
enum ShimsSubcommand {
    /// Generate executable shims in --bin-dir and seed baseline state
    Init {
        #[arg(long, default_value = DEFAULT_SHIMS_BIN_DIR, env = "SIM_LA7_BIN_DIR")]
        bin_dir: PathBuf,
        #[arg(long, default_value = DEFAULT_SHIMS_STATE_FILE, env = "SIM_LA7_STATE_FILE")]
        state_file: PathBuf,
        #[arg(long)]
        reset: bool,
    },
    /// Compare current shim ledger (and optional sysfs enable_sc) against baseline
    Diff {
        #[arg(long, default_value = DEFAULT_SHIMS_STATE_FILE, env = "SIM_LA7_STATE_FILE")]
        state_file: PathBuf,
        #[arg(long)]
        sysfs_root: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    if let Command::Shim { tool, args } = cli.command {
        if tool == "boringtun" {
            // Long-running userspace WireGuard daemon shim: stay alive until SIGTERM/SIGINT.
            #[cfg(unix)]
            {
                let mut sigterm =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
                tokio::select! {
                    _ = sigterm.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            }
            #[cfg(not(unix))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            std::process::exit(0);
        }
        let state_file = std::env::var_os("SIM_LA7_STATE_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SHIMS_STATE_FILE));
        let out = execute_shim(&tool, &args, &state_file)?;
        if !out.stdout.is_empty() {
            print!("{}", out.stdout);
        }
        if !out.stderr.is_empty() {
            eprint!("{}", out.stderr);
        }
        std::process::exit(out.exit_code);
    }

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let fixtures = Fixtures::load_optional_dir(cli.fixtures_dir.as_deref())?;

    match cli.command {
        Command::Serve(cfg) => run_serve_cli(*cfg, fixtures).await?,
        Command::AndroidShims(args) => match args.action {
            ShimsSubcommand::Init {
                bin_dir,
                state_file,
                reset,
            } => {
                let exe = std::env::current_exe()?;
                install_shims(&bin_dir, &state_file, &exe, &fixtures, reset)?;
                println!(
                    "android-shims installed at {} (state: {})",
                    bin_dir.display(),
                    state_file.display()
                );
            }
            ShimsSubcommand::Diff {
                state_file,
                sysfs_root,
            } => {
                let ledger = ShimLedger::load(&state_file)?;
                let diff = ledger.diff_baseline(sysfs_root.as_deref());
                println!("{}", serde_json::to_string_pretty(&diff)?);
                if !diff.is_clean() {
                    std::process::exit(1);
                }
            }
        },
        Command::Shim { .. } => unreachable!(),
    }

    Ok(())
}

pub mod client;
pub mod commands;
pub mod config;
pub mod error;
pub mod mcp;
pub mod openapi;
pub mod output;
pub mod redact;
pub mod sse;

use clap::Parser;

use crate::commands::Cli;
use crate::error::{CliError, CliResult, EXIT_OK};
use crate::output::OutputConfig;

fn parse_cli<I, T>(args: I) -> Result<(Cli, OutputConfig), u8>
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    match Cli::try_parse_from(args) {
        Ok(cli) => {
            let out = OutputConfig::from_global(&cli.global);
            Ok((cli, out))
        }
        Err(e) => {
            let code = e.exit_code() as u8;
            let _ = e.print();
            Err(if code == 0 {
                EXIT_OK
            } else {
                error::EXIT_USAGE
            })
        }
    }
}

fn finish(res: CliResult<()>, out: &OutputConfig) -> u8 {
    match res {
        Ok(()) => EXIT_OK,
        Err(err) => {
            out.print_error(&err);
            err.exit_code()
        }
    }
}

/// Entrypoint for the `linklan` binary: parses CLI and runs offline commands
/// synchronously without constructing a Tokio runtime or TLS/HTTP client.
pub fn run_cli_sync<I, T>(args: I) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let (cli, out) = match parse_cli(args) {
        Ok(parsed) => parsed,
        Err(code) => return code,
    };
    let cli = match commands::try_dispatch_offline(cli, &out) {
        Ok(None) => return EXIT_OK,
        Err(err) => return finish(Err(err), &out),
        Ok(Some(remaining)) => remaining,
    };
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            return finish(
                Err(CliError::Server(format!(
                    "failed to start async runtime: {e}"
                ))),
                &out,
            );
        }
    };
    finish(rt.block_on(commands::dispatch(cli, &out)), &out)
}

pub async fn run_cli_from_args<I, T>(args: I) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    let (cli, out) = match parse_cli(args) {
        Ok(parsed) => parsed,
        Err(code) => return code,
    };
    finish(commands::dispatch(cli, &out).await, &out)
}

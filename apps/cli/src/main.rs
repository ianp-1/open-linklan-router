use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::from(linklan_cli::run_cli_sync(std::env::args_os()))
}

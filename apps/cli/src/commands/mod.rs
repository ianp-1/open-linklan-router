pub mod api;
pub mod auth;
pub mod clients_wifi;
pub mod controls;
pub mod core;
pub mod esim;
pub mod modem;
pub mod power_plugins;
pub mod sms;
pub mod system;
pub mod vpn_net;
pub mod wan;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::client::Client;
use crate::config;
use crate::error::CliResult;
use crate::mcp::{self, McpArgs};
use crate::output::OutputConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OnOff {
    On,
    Off,
}

macro_rules! cli_enum {
    (
        $(#[$meta:meta])*
        pub enum $cli:ident => $target:path {
            $(
                $(#[$vmeta:meta])*
                $variant:ident $(=> $tvariant:ident)?
            ),+ $(,)?
        }
    ) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
        $(#[$meta])*
        pub enum $cli {
            $(
                $(#[$vmeta])*
                $variant,
            )+
        }

        impl From<$cli> for $target {
            fn from(value: $cli) -> Self {
                match value {
                    $(
                        $cli::$variant => cli_enum!(@target $target, $variant $(, $tvariant)?),
                    )+
                }
            }
        }
    };
    (@target $target:path, $variant:ident) => { <$target>::$variant };
    (@target $target:path, $variant:ident, $tvariant:ident) => { <$target>::$tvariant };
}

pub(crate) use cli_enum;

#[derive(Debug, Parser)]
#[command(
    name = "linklan",
    version,
    about = "Host-side CLI and curated MCP server for open-linklan LA7-5G routers"
)]
pub struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Args, Clone)]
pub struct GlobalArgs {
    /// Named profile from config.toml (overrides LINKLAN_PROFILE)
    #[arg(short = 'p', long, global = true, env = "LINKLAN_PROFILE")]
    pub profile: Option<String>,

    /// Explicit router base URL (overrides profile and LINKLAN_URL)
    #[arg(long, global = true, env = "LINKLAN_URL")]
    pub url: Option<String>,

    /// Emit machine-readable JSON output
    #[arg(long, global = true)]
    pub json: bool,

    /// Emit stable headerless TSV / key=value plain output
    #[arg(long, global = true, conflicts_with = "json")]
    pub plain: bool,

    /// Project specific dot-separated fields (e.g. --fields rsrp,sinr,active_wan)
    #[arg(long, global = true)]
    pub fields: Option<String>,

    /// Quiet mode (emit ID / OTP / exit-code only)
    #[arg(short = 'q', long, global = true)]
    pub quiet: bool,

    /// Unmask PII (EID, ICCID, SoftAP passphrase, SMS address/body)
    #[arg(long, global = true)]
    pub reveal: bool,

    /// Show resolved target, HTTP verb/path, redacted payload, and risk without sending
    #[arg(long, global = true)]
    pub dry_run: bool,

    /// Confirm destructive / connection-severing operations without interactive prompt
    #[arg(short = 'y', long, global = true)]
    pub yes: bool,

    /// Verbose HTTP diagnostics to stderr (all secrets and auth headers redacted)
    #[arg(short = 'v', long, global = true)]
    pub verbose: bool,

    /// Disable ANSI color output
    #[arg(long, global = true)]
    pub no_color: bool,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Show concise router status card (--full for bootstrap, --history for telemetry ring)
    Status(core::StatusArgs),
    /// Stream /api/events SSE frames with Last-Event-ID reconnect and 15s watchdog
    Watch(core::WatchArgs),
    /// Show latest SMS OTP code or wait for a newly arriving OTP
    Otp(core::OtpArgs),
    /// SMS threads, sending, deletion, and forwarding sinks
    #[command(subcommand)]
    Sms(sms::SmsCommand),
    /// Modem SIM slot, bands, NR mode, airplane mode, cell lock, APNs, USSD, AT
    #[command(subcommand)]
    Modem(modem::ModemCommand),
    /// SGP.22 eUICC profile listing, switching, download, delete, and notifications
    #[command(subcommand)]
    Esim(esim::EsimCommand),
    /// Connected Wi-Fi and USB RNDIS clients
    #[command(subcommand)]
    Clients(clients_wifi::ClientsCommand),
    /// Wi-Fi SoftAP configuration and terminal QR code
    #[command(subcommand)]
    Wifi(clients_wifi::WifiCommand),
    /// Multi-WAN failover policy, Wi-Fi STA repeater, Ethernet role/IP, captive portal
    #[command(subcommand)]
    Wan(wan::WanCommand),
    /// VPN backends (Tailscale, WireGuard) and per-client policy routes
    #[command(subcommand)]
    Vpn(vpn_net::VpnCommand),
    /// DoH DNS proxy and interface traffic / quota counters
    #[command(subcommand)]
    Net(vpn_net::NetCommand),
    /// Smart Charging and 8-zone thermals
    #[command(subcommand)]
    Power(power_plugins::PowerCommand),
    /// Sidecar plugin lifecycle, logs, config, install, and uninstall
    #[command(subcommand)]
    Plugins(power_plugins::PluginsCommand),
    /// A/B OTA update status, check, apply, and rollback
    #[command(subcommand)]
    Ota(system::OtaCommand),
    /// Agent health, network diagnostics, and redacted diagnostic bundle
    #[command(subcommand)]
    Diag(system::DiagCommand),
    /// System reboot, reversible debloat, on-device LCD, and nightly scheduler
    #[command(subcommand)]
    System(system::SystemCommand),
    /// LA7-5G hardware button remapping presets, bindings, and gesture simulation
    Controls(controls::ControlsArgs),
    /// Authentication, pairing, first-boot setup, and bearer token management
    #[command(subcommand)]
    Auth(auth::AuthCommand),
    /// Top-level alias for `linklan auth login`
    Login(auth::LoginArgs),
    /// Top-level alias for `linklan auth pair`
    Pair(auth::PairArgs),
    /// Target profiles and local/Tailscale router discovery
    #[command(subcommand)]
    Profile(auth::ProfileCommand),
    /// Authenticated raw API escape hatch (gh api style) with offline OpenAPI index
    Api(api::ApiArgs),
    /// Generate shell completion scripts (bash, zsh, fish, powershell)
    Completion(system::CompletionArgs),
    /// Run thin stdio JSON-RPC 2.0 MCP server (10 read-only tools; --allow-writes for 4 safe writes)
    Mcp(McpArgs),
}

/// Execute purely offline commands synchronously without booting Tokio or reqwest/rustls.
pub fn try_dispatch_offline(cli: Cli, out: &OutputConfig) -> CliResult<Option<Cli>> {
    match cli.command {
        Commands::Completion(args) => system::run_completion(args).map(|()| None),
        Commands::Api(args) if args.list || args.describe => {
            api::run_api_offline(out, &args).map(|()| None)
        }
        Commands::Profile(cmd) if !matches!(cmd, auth::ProfileCommand::Discover) => {
            auth::run_profile_offline(out, cmd).map(|()| None)
        }
        _ => Ok(Some(cli)),
    }
}

pub async fn dispatch(cli: Cli, out: &OutputConfig) -> CliResult<()> {
    let Some(cli) = try_dispatch_offline(cli, out)? else {
        return Ok(());
    };
    match cli.command {
        Commands::Profile(cmd) => auth::run_profile(out, cmd).await,
        Commands::Mcp(args) => {
            let prof = args.profile.as_deref().or(cli.global.profile.as_deref());
            let target = config::resolve_target(cli.global.url.as_deref(), prof, false).await?;
            let client = Client::from_target(target, cli.global.verbose)?;
            mcp::run_mcp_stdio(client, args.allow_writes).await
        }
        other => {
            let target = config::resolve_target(
                cli.global.url.as_deref(),
                cli.global.profile.as_deref(),
                false,
            )
            .await?;
            let client = Client::from_target(target.clone(), cli.global.verbose)?;
            match other {
                Commands::Status(args) => core::run_status(&client, out, args).await,
                Commands::Watch(args) => core::run_watch(&client, out, args).await,
                Commands::Otp(args) => core::run_otp(&client, out, args).await,
                Commands::Sms(cmd) => sms::run_sms(&client, out, cmd).await,
                Commands::Modem(cmd) => modem::run_modem(&client, out, cmd).await,
                Commands::Esim(cmd) => esim::run_esim(&client, out, cmd).await,
                Commands::Clients(cmd) => clients_wifi::run_clients(&client, out, cmd).await,
                Commands::Wifi(cmd) => clients_wifi::run_wifi(&client, out, cmd).await,
                Commands::Wan(cmd) => wan::run_wan(&client, out, cmd).await,
                Commands::Vpn(cmd) => vpn_net::run_vpn(&client, out, cmd).await,
                Commands::Net(cmd) => vpn_net::run_net(&client, out, cmd).await,
                Commands::Power(cmd) => power_plugins::run_power(&client, out, cmd).await,
                Commands::Plugins(cmd) => power_plugins::run_plugins(&client, out, cmd).await,
                Commands::Ota(cmd) => system::run_ota(&client, out, cmd).await,
                Commands::Diag(cmd) => system::run_diag(&client, out, cmd).await,
                Commands::System(cmd) => system::run_system(&client, out, cmd).await,
                Commands::Controls(args) => controls::run_controls(&client, out, args).await,
                Commands::Auth(cmd) => auth::run_auth(&target, &client, out, cmd).await,
                Commands::Login(args) => auth::run_login(&target, &client, out, args).await,
                Commands::Pair(args) => auth::run_pair(&target, out, args).await,
                Commands::Api(args) => api::run_api(&client, out, args).await,
                Commands::Completion(_) | Commands::Profile(_) | Commands::Mcp(_) => unreachable!(),
            }
        }
    }
}

use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Read, Write};

use clap::{Args, Subcommand};
use linklan_types::{CreateAuthTokenRequest, TokenScope};
use serde_json::json;

use super::cli_enum;
use crate::client::Client;
use crate::config::{self, ProfileConfig, ResolvedTarget, TransportKind};
use crate::error::{CliError, CliResult};
use crate::output::{render_kv_card, render_qr_utf8, render_table, OutputConfig};
use crate::redact;

#[derive(Debug, Subcommand)]
pub enum AuthCommand {
    /// Authenticate with admin password, mint a Bearer token, and revoke transient session cookie
    Login(LoginArgs),
    /// Save an existing llk_... token or openlinklan://pair?token=... URI
    Pair(PairArgs),
    /// First-boot admin password setup + automatic CLI Bearer token minting
    Setup(LoginArgs),
    /// Manage issued Bearer tokens
    Tokens {
        #[command(subcommand)]
        command: Option<TokensCommand>,
    },
    /// Show current auth and target status
    Status,
    /// Remove stored CLI token for active profile
    Logout,
}

cli_enum! {
    pub enum CliTokenScope => TokenScope {
        #[value(name = "admin")]
        Admin,
        #[value(name = "read_only")]
        ReadOnly,
    }
}

#[derive(Debug, Args)]
pub struct LoginArgs {
    /// Read admin password from stdin (recommended for scripts/CI)
    #[arg(long)]
    pub password_stdin: bool,
    /// Token label to register on the router
    #[arg(long)]
    pub label: Option<String>,
    /// Optional token expiry in days
    #[arg(long)]
    pub expires_days: Option<u64>,
    /// Optional token scope (admin | read_only)
    #[arg(long)]
    pub scope: Option<CliTokenScope>,
}

#[derive(Debug, Args)]
pub struct PairArgs {
    /// Read token or openlinklan://pair?token=... URI from stdin
    #[arg(long)]
    pub token_stdin: bool,
    /// Skip live GET /api/health verification
    #[arg(long)]
    pub no_verify: bool,
}

#[derive(Debug, Subcommand)]
pub enum TokensCommand {
    /// List issued bearer tokens
    List,
    /// Mint a new bearer token
    Create {
        /// Label for the new token
        #[arg(long, default_value = "cli-token")]
        label: String,
        /// Optional expiration in days
        #[arg(long)]
        expires_days: Option<u64>,
        /// Optional scope (admin | read_only)
        #[arg(long)]
        scope: Option<CliTokenScope>,
        /// Render pairing QR code in terminal
        #[arg(long)]
        qr: bool,
    },
    /// Revoke an issued bearer token by ID (DELETE /api/auth/tokens/{id})
    #[command(alias = "delete")]
    Revoke {
        /// Token ID to revoke
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ProfileCommand {
    /// List configured profiles
    List,
    /// Set active default profile
    Use { name: String },
    /// Add or update a named profile
    Add {
        name: String,
        /// Explicit base URL (optional; overrides transport presets)
        #[arg(long)]
        url: Option<String>,
        /// Ordered transports (comma-separated: usb,wifi,tailscale,sim)
        #[arg(long, value_delimiter = ',')]
        transports: Vec<String>,
        /// Tailscale host or IP (e.g. 100.64.0.10:9090 or la7-5g.ts.example)
        #[arg(long)]
        tailscale_host: Option<String>,
        /// Mark profile read-only (blocks all mutating commands)
        #[arg(long)]
        read_only: bool,
    },
    /// Remove a named profile and its cached credentials
    Rm { name: String },
    /// Probe USB, Wi-Fi SoftAP, Tailscale, and local sim-la7 endpoints
    Discover,
}

pub async fn run_auth(
    target: &ResolvedTarget,
    client: &Client,
    out: &OutputConfig,
    command: AuthCommand,
) -> CliResult<()> {
    match command {
        AuthCommand::Login(login) => run_login(target, client, out, login).await,
        AuthCommand::Pair(pair) => run_pair(target, out, pair).await,
        AuthCommand::Setup(setup) => run_setup(target, client, out, setup).await,
        AuthCommand::Tokens { command } => run_tokens(client, out, command).await,
        AuthCommand::Status => run_auth_status(target, client, out).await,
        AuthCommand::Logout => run_logout(target, out),
    }
}

pub async fn run_login(
    target: &ResolvedTarget,
    client: &Client,
    out: &OutputConfig,
    args: LoginArgs,
) -> CliResult<()> {
    let scope = args.scope.map(TokenScope::from);
    let label = args.label.unwrap_or_else(default_cli_label);
    let req = CreateAuthTokenRequest {
        label: label.clone(),
        expires_in_days: args.expires_days,
        scope,
    };
    if client.dry_run_if(
        out,
        "POST",
        "/api/auth/login -> POST /api/auth/tokens -> POST /api/auth/logout",
        serde_json::to_value(&req).ok(),
        Some("Mints a bearer token and stores it in 0600 credentials.json"),
    )? {
        return Ok(());
    }

    let password = read_secret_input(args.password_stdin, "Admin password: ")?;
    let created = client
        .login_and_mint_token(&password, &label, args.expires_days, scope)
        .await?;
    let cred_path = config::save_token(
        &target.profile_name,
        &created.token,
        Some(created.id.clone()),
        Some(created.label.clone()),
    )?;
    let prefix = redact::mask_token_prefix(&created.token);
    eprintln!(
        "Saved bearer token {prefix} to {} (mode 0600)",
        cred_path.display()
    );

    if out.quiet {
        println!("{}", created.id);
        return Ok(());
    }
    let summary = json!({
        "profile": target.profile_name, "id": created.id, "label": created.label,
        "token_prefix": prefix, "scope": created.scope, "expires_at": created.expires_at,
        "credentials_path": cred_path.display().to_string(),
    });
    out.emit_data(&summary, |_| {
        render_kv_card(
            "Logged In",
            &[
                ("Profile", target.profile_name.clone()),
                ("Target", client.base_url().to_string()),
                ("Token ID", created.id.clone()),
                ("Token", prefix.clone()),
                ("Label", created.label.clone()),
                ("Scope", created.scope.as_str().into()),
                (
                    "Expires",
                    created.expires_at.clone().unwrap_or_else(|| "never".into()),
                ),
            ],
            out.no_color,
        )
    })
}

pub async fn run_pair(
    target: &ResolvedTarget,
    out: &OutputConfig,
    args: PairArgs,
) -> CliResult<()> {
    let raw = read_secret_input(
        args.token_stdin,
        "Pairing URI (openlinklan://pair?token=...) or llk_ token: ",
    )?;
    let token = parse_pair_input(&raw)?;

    if !args.no_verify {
        let mut verify_target = target.clone();
        verify_target.token = Some(token.clone());
        Client::from_target(verify_target, false)?
            .check_health()
            .await?;
    }

    let path = config::save_token(&target.profile_name, &token, None, Some("paired".into()))?;
    let prefix = redact::mask_token_prefix(&token);
    if out.quiet {
        println!("{prefix}");
        return Ok(());
    }
    let summary = json!({
        "profile": target.profile_name, "verified": !args.no_verify,
        "token_prefix": prefix, "credentials_path": path.display().to_string(),
    });
    out.emit_data(&summary, |_| {
        format!(
            "Paired profile '{}' with token {prefix} (saved to {})",
            target.profile_name,
            path.display()
        )
    })
}

pub async fn run_setup(
    target: &ResolvedTarget,
    client: &Client,
    out: &OutputConfig,
    args: LoginArgs,
) -> CliResult<()> {
    let scope = args.scope.map(TokenScope::from);
    let label = args.label.unwrap_or_else(default_cli_label);
    let password = read_secret_input(args.password_stdin, "New admin password (min 8 chars): ")?;
    if password.len() < 8 {
        return Err(CliError::Usage(
            "password must be at least 8 characters".into(),
        ));
    }

    let (setup_resp, created) = client
        .setup_and_mint_token(&password, &label, args.expires_days, scope)
        .await?;
    let cred_path = config::save_token(
        &target.profile_name,
        &created.token,
        Some(created.id.clone()),
        Some(created.label.clone()),
    )?;
    let prefix = redact::mask_token_prefix(&created.token);
    let doc = json!({
        "setup_complete": setup_resp.setup_complete, "user": setup_resp.user,
        "profile": target.profile_name, "token_id": created.id, "scope": created.scope,
        "token_prefix": prefix, "credentials_path": cred_path.display().to_string(),
    });
    out.emit_data(&doc, |_| {
        format!(
            "First-boot setup complete for user '{}'; minted {} token {prefix} for profile '{}'",
            setup_resp.user,
            created.scope.as_str(),
            target.profile_name
        )
    })
}

async fn run_tokens(
    client: &Client,
    out: &OutputConfig,
    command: Option<TokensCommand>,
) -> CliResult<()> {
    match command.unwrap_or(TokensCommand::List) {
        TokensCommand::List => {
            let list = client.list_auth_tokens().await?;
            out.emit_data(&list, |l| {
                let rows: Vec<Vec<String>> = l
                    .tokens
                    .iter()
                    .map(|t| {
                        vec![
                            t.id.clone(),
                            t.label.clone(),
                            t.token_prefix.clone(),
                            t.scope.as_str().into(),
                            t.expires_at.clone().unwrap_or_else(|| "never".into()),
                            t.last_used_at.clone().unwrap_or_else(|| "-".into()),
                        ]
                    })
                    .collect();
                render_table(
                    &["ID", "LABEL", "PREFIX", "SCOPE", "EXPIRES", "LAST USED"],
                    &rows,
                    out.no_color,
                )
            })
        }
        TokensCommand::Create {
            label,
            expires_days,
            scope,
            qr,
        } => {
            let scope = scope.map(TokenScope::from);
            let req = CreateAuthTokenRequest {
                label: label.clone(),
                expires_in_days: expires_days,
                scope,
            };
            if client.dry_run_if(
                out,
                "POST",
                "/api/auth/tokens",
                serde_json::to_value(&req).ok(),
                Some("Mints a new bearer credential"),
            )? {
                return Ok(());
            }
            let created = client
                .create_auth_token(&label, expires_days, scope)
                .await?;
            if out.quiet {
                println!("{}", created.token);
                return Ok(());
            }
            if out.is_structured() {
                let mut val =
                    serde_json::to_value(&created).map_err(|e| CliError::Server(e.to_string()))?;
                if !out.reveal {
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert(
                            "token".into(),
                            json!(redact::mask_token_prefix(&created.token)),
                        );
                        obj.insert("qr_payload".into(), json!("[masked; pass --reveal]"));
                    }
                }
                return out.emit_value(&val);
            }
            let shown_tok = if out.reveal {
                created.token.clone()
            } else {
                format!(
                    "{} (pass --reveal or -q to print full token)",
                    redact::mask_token_prefix(&created.token)
                )
            };
            let mut text = render_kv_card(
                "Created Token",
                &[
                    ("ID", created.id.clone()),
                    ("Label", created.label.clone()),
                    ("Token", shown_tok),
                    ("Scope", created.scope.as_str().into()),
                    (
                        "Expires",
                        created.expires_at.clone().unwrap_or_else(|| "never".into()),
                    ),
                ],
                out.no_color,
            );
            if qr {
                text.push('\n');
                text.push_str(&render_qr_utf8(&created.qr_payload)?);
            }
            println!("{text}");
            Ok(())
        }
        TokensCommand::Revoke { id } => {
            if client.dry_run_if(
                out,
                "DELETE",
                &format!("/api/auth/tokens/{id}"),
                None,
                Some("Revokes bearer token immediately"),
            )? {
                return Ok(());
            }
            client.guard_destructive(
                out,
                format!("revoke auth token {id}"),
                "Any client using this token will lose access immediately",
            )?;
            let revoked = client.delete_auth_token(&id).await?;
            out.emit_data(&revoked, |r| format!("Revoked token {}", r.id))
        }
    }
}

async fn run_auth_status(
    target: &ResolvedTarget,
    client: &Client,
    out: &OutputConfig,
) -> CliResult<()> {
    let health_ok = client.check_health().await.is_ok();
    let doc = json!({
        "profile": target.profile_name, "url": client.base_url(),
        "transport": client.transport().as_str(), "read_only": target.read_only,
        "authenticated": health_ok, "token_source": target.token_source,
        "token_prefix": client.token_prefix(),
    });
    out.emit_data(&doc, |_| {
        render_kv_card(
            "Auth Status",
            &[
                ("Profile", target.profile_name.clone()),
                (
                    "Target",
                    format!("{} ({})", client.base_url(), client.transport().as_str()),
                ),
                (
                    "Token",
                    client.token_prefix().unwrap_or_else(|| "none".into()),
                ),
                ("Source", format!("{:?}", target.token_source)),
                ("Read-Only", target.read_only.to_string()),
                (
                    "Health Auth",
                    if health_ok {
                        "valid"
                    } else {
                        "unauthenticated / unreachable"
                    }
                    .into(),
                ),
            ],
            out.no_color,
        )
    })
}

fn run_logout(target: &ResolvedTarget, out: &OutputConfig) -> CliResult<()> {
    let removed = config::remove_token(&target.profile_name)?;
    out.emit_data(
        &json!({ "profile": target.profile_name, "removed": removed }),
        |_| {
            if removed {
                format!("Removed stored token for profile '{}'", target.profile_name)
            } else {
                format!(
                    "No stored token found for profile '{}'",
                    target.profile_name
                )
            }
        },
    )
}

pub fn run_profile_offline(out: &OutputConfig, command: ProfileCommand) -> CliResult<()> {
    match command {
        ProfileCommand::List => {
            let cfg = config::load_config()?;
            let active = config::effective_profile_name(None, &cfg);
            let mut all: BTreeMap<String, ProfileConfig> = cfg.profiles.clone();
            all.entry("default".into()).or_default();
            all.entry("sim".into())
                .or_insert_with(ProfileConfig::sim_default);
            let creds = config::load_credentials()?;

            let doc = serde_json::Value::Array(
                all.iter()
                    .map(|(name, p)| {
                        json!({
                            "name": name, "active": name == &active, "url": p.url,
                            "transports": p.transports.iter().map(|t| t.as_str()).collect::<Vec<_>>(),
                            "read_only": p.read_only, "has_token": creds.tokens.contains_key(name),
                        })
                    })
                    .collect(),
            );
            out.emit_data(&doc, |_| {
                let rows: Vec<Vec<String>> = all
                    .iter()
                    .map(|(name, p)| {
                        let mark = if name == &active { "*" } else { " " };
                        let tr = p.url.clone().unwrap_or_else(|| {
                            p.transports
                                .iter()
                                .map(|t| t.as_str())
                                .collect::<Vec<_>>()
                                .join(",")
                        });
                        vec![
                            format!("{mark} {name}"),
                            tr,
                            if p.read_only { "ro" } else { "rw" }.into(),
                            if creds.tokens.contains_key(name) {
                                "yes"
                            } else {
                                "no"
                            }
                            .into(),
                        ]
                    })
                    .collect();
                render_table(
                    &["PROFILE", "TRANSPORTS / URL", "MODE", "TOKEN"],
                    &rows,
                    out.no_color,
                )
            })
        }
        ProfileCommand::Use { name } => {
            let mut cfg = config::load_config()?;
            if name != "default" && name != "sim" && !cfg.profiles.contains_key(&name) {
                return Err(CliError::Usage(format!(
                    "unknown profile '{name}'; add it first with `linklan profile add {name}`"
                )));
            }
            cfg.active_profile = Some(name.clone());
            config::save_config(&cfg)?;
            config::clear_cached_transport(&name);
            out.emit_data(&json!({ "active_profile": name }), |_| {
                format!("Active profile set to '{name}'")
            })
        }
        ProfileCommand::Add {
            name,
            url,
            transports,
            tailscale_host,
            read_only,
        } => {
            let mut cfg = config::load_config()?;
            let parsed_transports = if transports.is_empty() {
                config::default_transports()
            } else {
                transports
                    .iter()
                    .map(|t| {
                        TransportKind::parse(t).ok_or_else(|| {
                            CliError::Usage(format!(
                                "unknown transport '{t}' (expected usb, wifi, tailscale, sim)"
                            ))
                        })
                    })
                    .collect::<CliResult<Vec<_>>>()?
            };
            let prof = ProfileConfig {
                transports: parsed_transports,
                url: url.map(|u| config::normalize_base_url(&u)),
                urls: BTreeMap::new(),
                tailscale_host,
                read_only,
            };
            cfg.profiles.insert(name.clone(), prof.clone());
            config::save_config(&cfg)?;
            config::clear_cached_transport(&name);
            out.emit_data(&json!({ "added": name, "profile": prof }), |_| {
                format!("Saved profile '{name}'")
            })
        }
        ProfileCommand::Rm { name } => {
            let mut cfg = config::load_config()?;
            let removed = cfg.profiles.remove(&name).is_some();
            if cfg.active_profile.as_deref() == Some(name.as_str()) {
                cfg.active_profile = None;
            }
            config::save_config(&cfg)?;
            let _ = config::remove_token(&name);
            config::clear_cached_transport(&name);
            out.emit_data(&json!({ "removed": removed, "name": name }), |_| {
                if removed {
                    format!("Removed profile '{name}'")
                } else {
                    format!("Profile '{name}' was not in config.toml")
                }
            })
        }
        ProfileCommand::Discover => unreachable!("discover requires async runtime"),
    }
}

pub async fn run_profile(out: &OutputConfig, command: ProfileCommand) -> CliResult<()> {
    if !matches!(command, ProfileCommand::Discover) {
        return run_profile_offline(out, command);
    }
    let found = config::discover_targets().await;
    out.emit_data(&found, |list| {
        let rows: Vec<Vec<String>> = list
            .iter()
            .map(|d| {
                vec![
                    d.transport.as_str().into(),
                    d.url.clone(),
                    if d.reachable { "up" } else { "down" }.into(),
                    d.status_code.map_or_else(|| "-".into(), |c| c.to_string()),
                    if d.is_linklan { "linklan" } else { "-" }.into(),
                    d.rtt_ms.map_or_else(|| "-".into(), |m| format!("{m}ms")),
                    d.note.clone().unwrap_or_default(),
                ]
            })
            .collect();
        render_table(
            &["TRANSPORT", "URL", "STATE", "HTTP", "AGENT", "RTT", "NOTE"],
            &rows,
            out.no_color,
        )
    })
}

pub fn parse_pair_input(raw: &str) -> CliResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CliError::Usage("empty pairing token".into()));
    }
    if trimmed.starts_with("openlinklan://") {
        let parsed = url::Url::parse(trimmed)
            .map_err(|e| CliError::Usage(format!("invalid pairing URI: {e}")))?;
        return parsed
            .query_pairs()
            .find(|(k, v)| k == "token" && !v.trim().is_empty())
            .map(|(_, v)| v.trim().to_string())
            .ok_or_else(|| {
                CliError::Usage("pairing URI missing ?token=... query parameter".into())
            });
    }
    Ok(trimmed.to_string())
}

fn read_secret_input(from_stdin: bool, prompt: &str) -> CliResult<String> {
    let mut buf = String::new();
    if from_stdin {
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| CliError::Usage(format!("failed to read secret from stdin: {e}")))?;
        let trimmed = buf.trim().to_string();
        if trimmed.is_empty() {
            return Err(CliError::Usage("stdin secret was empty".into()));
        }
        return Ok(trimmed);
    }
    if !io::stdin().is_terminal() {
        return Err(CliError::Auth(
            "non-interactive terminal: pass --password-stdin / --token-stdin or set LINKLAN_TOKEN"
                .into(),
        ));
    }
    eprint!("{prompt}");
    io::stderr().flush().ok();
    io::stdin()
        .read_line(&mut buf)
        .map_err(|e| CliError::Usage(format!("failed reading prompt input: {e}")))?;
    let trimmed = buf.trim().to_string();
    if trimmed.is_empty() {
        return Err(CliError::Usage("input cannot be empty".into()));
    }
    Ok(trimmed)
}

fn default_cli_label() -> String {
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "host".into());
    format!("cli-{host}")
}

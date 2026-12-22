use std::time::Duration;

use clap::Args;
use linklan_types::{
    BootstrapSnapshot, CaptivePortalAssistRequest, CellLockState, ClientsResponse, DohStatus,
    DohUpdateRequest, EuiccInfo, HealthStatus, LcdSettings, LcdSettingsUpdateRequest,
    ModemBandsState, NetDiagnosticsResponse, PluginDetail, PluginsListResponse,
    PowerChargingStatus, PowerChargingUpdateRequest, PowerThermalsStatus, RouterStatus,
    SimSlotStatus, SmsThreadsResponse, TailscaleStatus, VpnListResponse, WanMode,
    WanPolicyUpdateRequest, WanSource, WanStatus,
};
use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

use crate::client::Client;
use crate::commands::{esim, power_plugins, sms, vpn_net};
use crate::error::{CliError, CliResult};
use crate::redact;
use crate::sse;

const PROTOCOL_2025: &str = "2025-03-26";
const PROTOCOL_2024: &str = "2024-11-05";

#[derive(Debug, Args)]
pub struct McpArgs {
    /// Override profile for MCP server
    #[arg(long)]
    pub profile: Option<String>,
    /// Enable the 4 curated reversible write tools (off by default: read-only)
    #[arg(long)]
    pub allow_writes: bool,
}

pub struct McpServer {
    client: Client,
    allow_writes: bool,
}

impl McpServer {
    pub fn new(client: Client, allow_writes: bool) -> Self {
        Self {
            allow_writes: allow_writes && !client.is_read_only(),
            client,
        }
    }

    pub fn writes_enabled(&self) -> bool {
        self.allow_writes
    }

    pub fn tool_definitions(&self) -> Vec<Value> {
        let empty = || json!({ "type": "object", "properties": {}, "additionalProperties": false });
        let obj = |props: Value| json!({ "type": "object", "properties": props, "additionalProperties": false });
        let mut tools = vec![
            tool_def(
                "router_status",
                "Read current LA7-5G router status snapshot (or full bootstrap snapshot)",
                obj(json!({ "full": { "type": "boolean", "description": "Fetch full /api/bootstrap snapshot instead of /api/status" } })),
            ),
            tool_def("modem_info", "Read SIM slot, supported/enabled LTE/NR bands, and cell lock state", empty()),
            tool_def("esim_list", "List Slot 1 eUICC status and installed eSIM profiles with masked EID/ICCID", empty()),
            tool_def(
                "sms_list",
                "List recent SMS threads (masked addresses and bodies; optional otp_only filter)",
                obj(json!({
                    "otp_only": { "type": "boolean", "description": "Return only threads/messages with extracted OTP codes" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                })),
            ),
            tool_def(
                "sms_wait_otp",
                "Subscribe briefly to /api/events for an incoming OTP SMS and immediately close SSE",
                obj(json!({ "timeout_s": { "type": "integer", "minimum": 1, "maximum": 120, "default": 30 } })),
            ),
            tool_def("clients_list", "List connected Wi-Fi and USB RNDIS clients", empty()),
            tool_def("wan_status", "Read Multi-WAN active uplink, policy, Wi-Fi STA, Ethernet, and captive portal state", empty()),
            tool_def("vpn_status", "Read registered VPN backends, client routes, and Tailscale status", empty()),
            tool_def("power_thermals", "Read battery/Smart Charging state and 8-zone thermal telemetry", empty()),
            tool_def("diagnostics_snapshot", "Read runtime health, net-plane/DNS diagnostics, and installed plugin summaries", empty()),
        ];

        if self.allow_writes {
            tools.extend([
                tool_def(
                    "power_set_charging",
                    "Update Smart Charging toggle, battery cap (50..100 step 5), or ibat limit",
                    obj(json!({
                        "enable_sc": { "type": "boolean" },
                        "sc_tuisoc": { "type": "integer", "minimum": 50, "maximum": 100, "multipleOf": 5 },
                        "sc_ibat_limit": { "type": "integer", "minimum": 500, "maximum": 5000 }
                    })),
                ),
                tool_def(
                    "wan_set_policy",
                    "Update Multi-WAN mode/priority or toggle captive portal assist",
                    obj(json!({
                        "mode": { "type": "string", "enum": ["auto_failover", "cellular_only", "wifi_only", "ethernet_only"] },
                        "priority": { "type": "array", "items": { "type": "string", "enum": ["ethernet", "wifi", "cellular"] } },
                        "auto_join_saved_wifi": { "type": "boolean" },
                        "captive_portal_enabled": { "type": "boolean" },
                        "captive_portal_ttl_s": { "type": "integer", "minimum": 30, "maximum": 1800 }
                    })),
                ),
                tool_def(
                    "plugin_control",
                    "Start, stop, or restart an installed sidecar plugin (install/uninstall excluded)",
                    json!({
                        "type": "object",
                        "required": ["id", "action"],
                        "properties": {
                            "id": { "type": "string" },
                            "action": { "type": "string", "enum": ["start", "stop", "restart"] }
                        },
                        "additionalProperties": false
                    }),
                ),
                tool_def(
                    "dns_or_lcd_update",
                    "Update DoH DNS proxy settings and/or on-device LCD settings",
                    obj(json!({
                        "doh": {
                            "type": "object",
                            "properties": {
                                "enabled": { "type": "boolean" },
                                "provider": { "type": "string", "enum": ["cloudflare", "quad9", "nextdns", "custom"] },
                                "custom_url": { "type": "string" },
                                "nextdns_profile_id": { "type": "string" }
                            },
                            "required": ["enabled", "provider"]
                        },
                        "lcd": {
                            "type": "object",
                            "properties": {
                                "otp_overlay_enabled": { "type": "boolean" },
                                "stealth": { "type": "boolean" },
                                "brightness": { "type": "integer", "minimum": 0, "maximum": 255 },
                                "screen_timeout_s": { "type": "integer", "minimum": 5 }
                            }
                        }
                    })),
                ),
            ]);
        }
        tools
    }

    pub async fn handle_message(&self, msg: &Value) -> Option<Value> {
        let method = msg.get("method").and_then(Value::as_str)?;
        let id = msg.get("id").cloned()?;
        if method.starts_with("notifications/") {
            return None;
        }
        let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));

        Some(match method {
            "initialize" => {
                let negotiated = match params.get("protocolVersion").and_then(Value::as_str) {
                    Some(PROTOCOL_2024) => PROTOCOL_2024,
                    _ => PROTOCOL_2025,
                };
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "protocolVersion": negotiated,
                        "capabilities": { "tools": { "listChanged": false } },
                        "serverInfo": { "name": "linklan-mcp", "version": env!("CARGO_PKG_VERSION") }
                    }
                })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0", "id": id,
                "result": { "tools": self.tool_definitions() }
            }),
            "tools/call" => {
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Some(rpc_error(id, -32602, "missing tool name"));
                };
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let (text, structured, is_error) = match self.call_tool(name, &args).await {
                    Ok(payload) => (
                        serde_json::to_string_pretty(&payload).unwrap_or_default(),
                        payload,
                        false,
                    ),
                    Err(err) => {
                        let ej = err.to_error_json();
                        (
                            serde_json::to_string(&ej).unwrap_or_else(|_| err.to_string()),
                            ej,
                            true,
                        )
                    }
                };
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": text }],
                        "structuredContent": structured,
                        "isError": is_error
                    }
                })
            }
            _ => rpc_error(id, -32601, &format!("method not found: {method}")),
        })
    }

    async fn call_tool(&self, name: &str, args: &Value) -> CliResult<Value> {
        match name {
            "router_status" => {
                if args.get("full").and_then(Value::as_bool).unwrap_or(false) {
                    to_val(self.client.get_json::<BootstrapSnapshot>("/api/bootstrap").await?)
                } else {
                    to_val(self.client.get_json::<RouterStatus>("/api/status").await?)
                }
            }
            "modem_info" => {
                let (slot, bands, lock): (SimSlotStatus, ModemBandsState, CellLockState) = tokio::try_join!(
                    self.client.get_json("/api/modem/sim-slot"),
                    self.client.get_json("/api/modem/bands"),
                    self.client.get_json("/api/modem/cell-lock"),
                )?;
                Ok(json!({ "sim_slot": slot, "bands": bands, "cell_lock": lock }))
            }
            "esim_list" => {
                let mut info: EuiccInfo = self.client.get_json("/api/esim/euicc").await?;
                esim::mask_euicc_info(&mut info);
                to_val(info)
            }
            "sms_list" => {
                let mut threads: SmsThreadsResponse = self.client.get_json("/api/sms").await?;
                if args.get("otp_only").and_then(Value::as_bool).unwrap_or(false) {
                    threads.threads.retain(|t| t.latest_otp_code.is_some());
                }
                let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(20).clamp(1, 50) as usize;
                threads.threads.truncate(limit);
                sms::mask_sms_threads(&mut threads);
                to_val(threads)
            }
            "sms_wait_otp" => {
                let timeout_s = args.get("timeout_s").and_then(Value::as_u64).unwrap_or(30).clamp(1, 120);
                let (code, addr, ts) = sse::wait_for_otp(&self.client, Duration::from_secs(timeout_s), false)
                    .await?
                    .ok_or_else(|| CliError::Unreachable(format!("timed out after {timeout_s}s waiting for OTP")))?;
                Ok(json!({ "otp_code": code, "from": redact::mask_phone(&addr), "timestamp": ts }))
            }
            "clients_list" => to_val(self.client.get_json::<ClientsResponse>("/api/clients").await?),
            "wan_status" => to_val(self.client.get_json::<WanStatus>("/api/wan").await?),
            "vpn_status" => {
                let (vpn, ts): (VpnListResponse, TailscaleStatus) = tokio::try_join!(
                    self.client.get_json("/api/vpn"),
                    self.client.get_json("/api/services/tailscale"),
                )?;
                Ok(json!({ "vpn": vpn, "tailscale": ts }))
            }
            "power_thermals" => {
                let (charging, thermals): (PowerChargingStatus, PowerThermalsStatus) = tokio::try_join!(
                    self.client.get_json("/api/power/charging"),
                    self.client.get_json("/api/power/thermals"),
                )?;
                Ok(json!({ "charging": charging, "thermals": thermals }))
            }
            "diagnostics_snapshot" => {
                let (health, net, plugins): (HealthStatus, NetDiagnosticsResponse, PluginsListResponse) = tokio::try_join!(
                    self.client.get_json("/api/health"),
                    self.client.get_json("/api/diagnostics/net"),
                    self.client.get_json("/api/plugins"),
                )?;
                Ok(json!({ "health": health, "net": net, "plugins": plugins }))
            }
            "power_set_charging" => {
                self.require_writes(name)?;
                let cap = args.get("sc_tuisoc").and_then(Value::as_u64).map(|v| v as u8);
                power_plugins::validate_charge_cap(cap)?;
                let req = PowerChargingUpdateRequest {
                    enable_sc: args.get("enable_sc").and_then(Value::as_bool),
                    sc_tuisoc: cap,
                    sc_ibat_limit: args.get("sc_ibat_limit").and_then(Value::as_u64).map(|v| v as u32),
                    desk_preset: None,
                };
                to_val(self.client.put_json::<_, PowerChargingStatus>("/api/power/charging", &req).await?)
            }
            "wan_set_policy" => {
                self.require_writes(name)?;
                let mut last: Option<WanStatus> = None;
                if let Some(mode_str) = args.get("mode").and_then(Value::as_str) {
                    let mode: WanMode = serde_json::from_value(Value::String(mode_str.into()))
                        .map_err(|_| CliError::Usage(format!("invalid mode '{mode_str}'")))?;
                    let cur: WanStatus = self.client.get_json("/api/wan").await?;
                    let priority = match args.get("priority").and_then(Value::as_array) {
                        Some(arr) => arr
                            .iter()
                            .map(|v| {
                                serde_json::from_value::<WanSource>(v.clone())
                                    .map_err(|_| CliError::Usage("invalid priority item".into()))
                            })
                            .collect::<CliResult<Vec<_>>>()?,
                        None => cur.priority,
                    };
                    let req = WanPolicyUpdateRequest {
                        mode,
                        priority,
                        auto_join_saved_wifi: args.get("auto_join_saved_wifi").and_then(Value::as_bool),
                        probe: None,
                    };
                    last = Some(self.client.put_json("/api/wan/policy", &req).await?);
                }
                if let Some(cp_en) = args.get("captive_portal_enabled").and_then(Value::as_bool) {
                    let req = CaptivePortalAssistRequest {
                        enabled: cp_en,
                        ttl_s: args.get("captive_portal_ttl_s").and_then(Value::as_u64).map(|v| v as u32),
                    };
                    last = Some(self.client.post_json("/api/wan/captive-portal/assist", Some(&req)).await?);
                }
                to_val(last.ok_or_else(|| CliError::Usage("specify mode or captive_portal_enabled".into()))?)
            }
            "plugin_control" => {
                self.require_writes(name)?;
                let id = args.get("id").and_then(Value::as_str).ok_or_else(|| CliError::Usage("missing plugin id".into()))?;
                if id.contains('/') || id.contains("..") {
                    return Err(CliError::Usage("invalid plugin id".into()));
                }
                let action = args.get("action").and_then(Value::as_str).ok_or_else(|| CliError::Usage("missing action".into()))?;
                if !matches!(action, "start" | "stop" | "restart") {
                    return Err(CliError::Usage("action must be start, stop, or restart".into()));
                }
                to_val(self.client.post_json::<(), PluginDetail>(&format!("/api/plugins/{id}/{action}"), None).await?)
            }
            "dns_or_lcd_update" => {
                self.require_writes(name)?;
                let mut result = serde_json::Map::new();
                if let Some(doh_val) = args.get("doh") {
                    let enabled = doh_val.get("enabled").and_then(Value::as_bool)
                        .ok_or_else(|| CliError::Usage("doh.enabled required".into()))?;
                    let prov_str = doh_val.get("provider").and_then(Value::as_str)
                        .ok_or_else(|| CliError::Usage("doh.provider required".into()))?;
                    let req = DohUpdateRequest {
                        enabled,
                        provider: vpn_net::parse_doh_provider(prov_str)?,
                        custom_url: doh_val.get("custom_url").and_then(Value::as_str).map(str::to_string),
                        nextdns_profile_id: doh_val.get("nextdns_profile_id").and_then(Value::as_str).map(str::to_string),
                    };
                    result.insert("doh".into(), to_val(self.client.put_json::<_, DohStatus>("/api/services/doh", &req).await?)?);
                }
                if let Some(lcd_val) = args.get("lcd") {
                    let req = LcdSettingsUpdateRequest {
                        otp_overlay_enabled: lcd_val.get("otp_overlay_enabled").and_then(Value::as_bool),
                        stealth: lcd_val.get("stealth").and_then(Value::as_bool),
                        brightness: lcd_val.get("brightness").and_then(Value::as_u64).map(|v| v as u8),
                        screen_timeout_s: lcd_val.get("screen_timeout_s").and_then(Value::as_u64).map(|v| v as u16),
                    };
                    result.insert("lcd".into(), to_val(self.client.put_json::<_, LcdSettings>("/api/lcd/settings", &req).await?)?);
                }
                if result.is_empty() {
                    return Err(CliError::Usage("specify doh and/or lcd object".into()));
                }
                Ok(Value::Object(result))
            }
            other => Err(CliError::GuardRefused(format!(
                "tool '{other}' is not exposed by linklan mcp (destructive/dangerous operations are hard-excluded)"
            ))),
        }
    }

    fn require_writes(&self, tool: &str) -> CliResult<()> {
        if !self.allow_writes {
            return Err(CliError::GuardRefused(format!(
                "tool '{tool}' requires `linklan mcp --allow-writes` on a writable profile"
            )));
        }
        Ok(())
    }
}

pub async fn run_mcp_stdio(client: Client, allow_writes: bool) -> CliResult<()> {
    run_mcp_io(
        client,
        allow_writes,
        tokio::io::stdin(),
        tokio::io::stdout(),
    )
    .await
}

pub async fn run_mcp_io<R, W>(
    client: Client,
    allow_writes: bool,
    stdin: R,
    mut stdout: W,
) -> CliResult<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let server = McpServer::new(client, allow_writes);
    eprintln!(
        "linklan-mcp ready (target={}, writes={})",
        server.client.base_url(),
        server.writes_enabled()
    );
    let mut reader = BufReader::new(stdin).lines();
    while let Some(line) = reader
        .next_line()
        .await
        .map_err(|e| CliError::Server(format!("mcp stdin read error: {e}")))?
    {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(trimmed) {
            Ok(parsed) => server.handle_message(&parsed).await,
            Err(e) => Some(rpc_error(Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(resp) = resp {
            write_json_line(&mut stdout, &resp).await?;
        }
    }
    Ok(())
}

async fn write_json_line<W: AsyncWrite + Unpin>(stdout: &mut W, val: &Value) -> CliResult<()> {
    let mut line = serde_json::to_string(val)
        .map_err(|e| CliError::Server(format!("mcp encode error: {e}")))?;
    line.push('\n');
    stdout
        .write_all(line.as_bytes())
        .await
        .map_err(|e| CliError::Server(format!("mcp stdout write error: {e}")))?;
    stdout
        .flush()
        .await
        .map_err(|e| CliError::Server(format!("mcp stdout flush error: {e}")))
}

fn to_val<T: Serialize>(v: T) -> CliResult<Value> {
    serde_json::to_value(v).map_err(|e| CliError::Server(e.to_string()))
}

fn tool_def(name: &str, description: &str, input_schema: Value) -> Value {
    json!({ "name": name, "description": description, "inputSchema": input_schema })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

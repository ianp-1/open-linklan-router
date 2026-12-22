use clap::Subcommand;
use linklan_types::{
    ActionAcceptedResponse, AirplaneModeResponse, ApnListResponse, AtCommandRequest,
    AtCommandResponse, CellLockRat, CellLockRequest, CellLockState, MobileDataRequest,
    ModemBandsState, NrMode, NrModeRequest, NrModeResponse, PlmnScanResponse, SetModemBandsRequest,
    SetSimSlotRequest, SimSlotStatus, ToggleRequest, UpdateApnRequest, UssdRequest, UssdResponse,
};
use reqwest::Method;
use serde_json::json;

use super::{cli_enum, OnOff};
use crate::client::Client;
use crate::error::{CliError, CliResult};
use crate::output::{render_kv_card, render_table, OutputConfig};

cli_enum! {
    pub enum CliNrMode => NrMode {
        Sa => SaOnly,
        Nsa => NsaOnly,
        Auto => SaNsa,
        Lte => LteOnly,
    }
}

cli_enum! {
    pub enum CliRat => CellLockRat {
        Lte,
        Nr,
    }
}

#[derive(Debug, Subcommand)]
pub enum ModemCommand {
    /// Show SIM slot, active bands, and cell lock summary
    Info,
    /// Get or switch active SIM slot (0 physical, 1 eUICC)
    SimSlot { slot: Option<u8> },
    /// Read or update LTE/NR band masks
    Bands {
        #[command(subcommand)]
        command: Option<BandsCommand>,
    },
    /// Set 5G NR mode (sa | nsa | auto | lte)
    NrMode { mode: CliNrMode },
    /// Toggle cellular airplane mode (AT+CFUN=4|1)
    Airplane { state: OnOff },
    /// Update mobile data and roaming toggles
    Data {
        #[arg(long)]
        enabled: Option<bool>,
        #[arg(long)]
        roaming: Option<bool>,
    },
    /// Manage AT+EMMCHLCK cell lock
    CellLock {
        #[command(subcommand)]
        command: Option<CellLockCommand>,
    },
    /// List or update APNs
    Apn {
        #[command(subcommand)]
        command: Option<ApnCommand>,
    },
    /// Run operator PLMN scan (AT+COPS=?)
    Scan,
    /// Send USSD shortcode (AT+CUSD)
    Ussd { code: String },
    /// Safe modem radio reset (AT+CFUN=0 -> 1)
    Reset,
    /// Execute raw AT command over rild-atci (NVRAM/IMEI denylist enforced)
    At { command: String },
}

#[derive(Debug, Subcommand)]
pub enum BandsCommand {
    Show,
    Set {
        #[arg(long, value_delimiter = ',')]
        lte: Vec<u32>,
        #[arg(long, value_delimiter = ',')]
        nr: Vec<u32>,
    },
}

#[derive(Debug, Subcommand)]
pub enum CellLockCommand {
    Show,
    Set {
        #[arg(long)]
        rat: CliRat,
        #[arg(long)]
        arfcn: u32,
        #[arg(long)]
        pci: u32,
        #[arg(long, default_value_t = 1)]
        lock_mode: u8,
    },
    Clear,
}

#[derive(Debug, Subcommand)]
pub enum ApnCommand {
    List,
    Set {
        #[arg(long)]
        id: Option<i64>,
        #[arg(long)]
        name: String,
        #[arg(long)]
        apn: String,
        #[arg(long, default_value = "IPV4V6")]
        protocol: String,
        #[arg(long, default_value = "IPV4V6")]
        roaming_protocol: String,
        #[arg(long = "type", default_value = "default,supl")]
        apn_type: String,
        #[arg(long)]
        mtu: Option<u32>,
    },
}

pub async fn run_modem(
    client: &Client,
    out: &OutputConfig,
    command: ModemCommand,
) -> CliResult<()> {
    match command {
        ModemCommand::Info => {
            let (slot, bands, lock): (SimSlotStatus, ModemBandsState, CellLockState) = tokio::try_join!(
                client.get_json("/api/modem/sim-slot"),
                client.get_json("/api/modem/bands"),
                client.get_json("/api/modem/cell-lock"),
            )?;
            let doc = json!({ "sim_slot": slot, "bands": bands, "cell_lock": lock });
            out.emit_data(&doc, |_| {
                let active_lte = bands.lte_bands.iter().filter(|b| b.enabled).count();
                let active_nr = bands.nr_bands.iter().filter(|b| b.enabled).count();
                render_kv_card(
                    "Modem Info",
                    &[
                        (
                            "Active SIM Slot",
                            format!("{} ({})", slot.slot, slot.active_slot_label),
                        ),
                        (
                            "Physical / eUICC",
                            format!(
                                "phys={} euicc={}",
                                slot.physical_sim_present, slot.euicc_present
                            ),
                        ),
                        (
                            "Enabled Bands",
                            format!(
                                "LTE {active_lte}/{} | NR {active_nr}/{}",
                                bands.lte_bands.len(),
                                bands.nr_bands.len()
                            ),
                        ),
                        (
                            "Cell Lock",
                            if lock.locked {
                                format!(
                                    "locked ({:?} arfcn={:?} pci={:?})",
                                    lock.rat, lock.arfcn, lock.pci
                                )
                            } else {
                                "unlocked".into()
                            },
                        ),
                    ],
                    out.no_color,
                )
            })
        }
        ModemCommand::SimSlot { slot: None } => {
            client
                .get_and_emit::<SimSlotStatus>(out, "/api/modem/sim-slot", |r| {
                    format!("SIM slot {} ({})", r.slot, r.active_slot_label)
                })
                .await
        }
        ModemCommand::SimSlot { slot: Some(s) } => {
            if s > 1 {
                return Err(CliError::Usage("SIM slot must be 0 or 1".into()));
            }
            let req = SetSimSlotRequest { slot: s };
            client
                .mutate_and_emit(
                    out,
                    Method::PUT,
                    "/api/modem/sim-slot",
                    Some(&req),
                    None,
                    Some("Switches active SIM slot and drops cellular WAN"),
                    Some((
                        format!("switch active SIM slot to {s}"),
                        "Temporarily severs cellular WAN (and Tailscale over cell)",
                    )),
                    |r: &SimSlotStatus| {
                        format!("SIM slot switched to {} ({})", r.slot, r.active_slot_label)
                    },
                )
                .await
        }
        ModemCommand::Bands { command } => match command.unwrap_or(BandsCommand::Show) {
            BandsCommand::Show => {
                client
                    .get_and_emit::<ModemBandsState>(out, "/api/modem/bands", |b| {
                        let enabled_labels = |list: &[linklan_types::BandEntry]| {
                            list.iter()
                                .filter(|x| x.enabled)
                                .map(|x| x.label.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        };
                        render_kv_card(
                            "Modem Bands",
                            &[
                                ("LTE Enabled", enabled_labels(&b.lte_bands)),
                                ("NR Enabled", enabled_labels(&b.nr_bands)),
                                ("LTE Mask", b.lte_mask.clone()),
                                ("NR Mask", b.nr_mask.clone()),
                            ],
                            out.no_color,
                        )
                    })
                    .await
            }
            BandsCommand::Set { lte, nr } => {
                let req = SetModemBandsRequest {
                    lte_bands: lte,
                    nr_bands: nr,
                };
                client
                    .mutate_and_emit(
                        out,
                        Method::PUT,
                        "/api/modem/bands",
                        Some(&req),
                        None,
                        Some("Changes RF bands and may sever cellular WAN"),
                        Some((
                            "update modem LTE/NR bands".into(),
                            "Modem will re-attach and may sever cellular WAN",
                        )),
                        |b: &ModemBandsState| {
                            format!(
                                "Updated bands (LTE mask={}, NR mask={})",
                                b.lte_mask, b.nr_mask
                            )
                        },
                    )
                    .await
            }
        },
        ModemCommand::NrMode { mode } => {
            let req = NrModeRequest {
                nr_mode: mode.into(),
            };
            client
                .mutate_and_emit(
                    out,
                    Method::PUT,
                    "/api/modem/nr-mode",
                    Some(&req),
                    None,
                    Some("Changes 5G NR mode"),
                    None,
                    |r: &NrModeResponse| {
                        format!("NR mode set to {:?} (E5GOPT={})", r.nr_mode, r.e5gopt_value)
                    },
                )
                .await
        }
        ModemCommand::Airplane { state } => {
            let enabled = matches!(state, OnOff::On);
            let req = ToggleRequest { enabled };
            client
                .mutate_and_emit(
                    out,
                    Method::PUT,
                    "/api/modem/airplane",
                    Some(&req),
                    None,
                    Some("Disables/enables cellular RF via AT+CFUN"),
                    Some((
                        format!("set airplane mode {}", if enabled { "ON" } else { "OFF" }),
                        "Severs cellular WAN and Tailscale connectivity when enabled",
                    )),
                    |r: &AirplaneModeResponse| {
                        format!("Airplane mode={} (CFUN={})", r.enabled, r.cfun_value)
                    },
                )
                .await
        }
        ModemCommand::Data { enabled, roaming } => {
            let cur: linklan_types::RouterStatus = client.get_json("/api/status").await?;
            let req = MobileDataRequest {
                mobile_data_enabled: enabled.unwrap_or(cur.mobile_data_enabled),
                data_roaming_enabled: roaming.unwrap_or(cur.data_roaming_enabled),
            };
            client
                .mutate_and_emit(
                    out,
                    Method::PUT,
                    "/api/modem/data",
                    Some(&req),
                    None,
                    Some("Modifies mobile data / roaming toggles"),
                    None,
                    |r: &MobileDataRequest| {
                        format!(
                            "mobile_data={} data_roaming={}",
                            r.mobile_data_enabled, r.data_roaming_enabled
                        )
                    },
                )
                .await
        }
        ModemCommand::CellLock { command } => match command.unwrap_or(CellLockCommand::Show) {
            CellLockCommand::Show => {
                client
                    .get_and_emit::<CellLockState>(out, "/api/modem/cell-lock", |c| {
                        format!(
                            "locked={} rat={:?} arfcn={:?} pci={:?}",
                            c.locked, c.rat, c.arfcn, c.pci
                        )
                    })
                    .await
            }
            CellLockCommand::Set {
                rat,
                arfcn,
                pci,
                lock_mode,
            } => {
                let rat: CellLockRat = rat.into();
                let req = CellLockRequest {
                    rat,
                    arfcn,
                    pci: Some(pci),
                    lock_mode,
                    gsm1900: false,
                };
                client
                    .mutate_and_emit(
                        out,
                        Method::PUT,
                        "/api/modem/cell-lock",
                        Some(&req),
                        None,
                        Some("Locks modem onto a single cell; wrong ARFCN/PCI drops cellular"),
                        Some((
                            format!("lock cell {rat:?} arfcn={arfcn} pci={pci}"),
                            "Can drop cellular connectivity if the cell is unreachable",
                        )),
                        |c: &CellLockState| format!("Cell lock applied: locked={}", c.locked),
                    )
                    .await
            }
            CellLockCommand::Clear => {
                let res: CellLockState = client.delete_json("/api/modem/cell-lock", None).await?;
                out.emit_data(&res, |c| format!("Cell lock cleared (locked={})", c.locked))
            }
        },
        ModemCommand::Apn { command } => match command.unwrap_or(ApnCommand::List) {
            ApnCommand::List => {
                client
                    .get_and_emit::<ApnListResponse>(out, "/api/modem/apns", |a| {
                        let rows: Vec<Vec<String>> = a
                            .apns
                            .iter()
                            .map(|p| {
                                vec![
                                    p.id.to_string(),
                                    p.name.clone(),
                                    p.apn.clone(),
                                    p.protocol.clone(),
                                    p.apn_type.clone(),
                                    if p.active { "active" } else { "" }.into(),
                                ]
                            })
                            .collect();
                        render_table(
                            &["ID", "NAME", "APN", "PROTO", "TYPE", "STATE"],
                            &rows,
                            out.no_color,
                        )
                    })
                    .await
            }
            ApnCommand::Set {
                id,
                name,
                apn,
                protocol,
                roaming_protocol,
                apn_type,
                mtu,
            } => {
                let req = UpdateApnRequest {
                    id,
                    name,
                    apn,
                    protocol,
                    roaming_protocol,
                    apn_type,
                    mtu,
                    user: None,
                    password: None,
                    auth_type: None,
                    proxy: None,
                    port: None,
                    mcc: None,
                    mnc: None,
                };
                let res: ApnListResponse = client.put_json("/api/modem/apns", &req).await?;
                out.emit_data(&res, |a| {
                    format!("Updated APNs ({} profiles)", a.apns.len())
                })
            }
        },
        ModemCommand::Scan => {
            let res: PlmnScanResponse = client
                .post_json("/api/modem/plmn-scan", None::<&()>)
                .await?;
            out.emit_data(&res, |s| {
                let rows: Vec<Vec<String>> = s
                    .networks
                    .iter()
                    .map(|n| {
                        vec![
                            n.mcc_mnc.clone(),
                            n.operator_long.clone(),
                            n.rat.clone(),
                            n.status.clone(),
                        ]
                    })
                    .collect();
                render_table(
                    &["MCC-MNC", "OPERATOR", "RAT", "STATUS"],
                    &rows,
                    out.no_color,
                )
            })
        }
        ModemCommand::Ussd { code } => {
            let req = UssdRequest { code };
            client
                .mutate_and_emit(
                    out,
                    Method::POST,
                    "/api/modem/ussd",
                    Some(&req),
                    None,
                    Some("Executes carrier USSD shortcode"),
                    None,
                    |r: &UssdResponse| format!("USSD ({}): {}", r.status, r.response),
                )
                .await
        }
        ModemCommand::Reset => {
            client
                .mutate_and_emit(
                    out,
                    Method::POST,
                    "/api/modem/reset",
                    None::<&()>,
                    None,
                    Some("Resets cellular modem radio (AT+CFUN=0 -> 1)"),
                    Some((
                        "reset cellular modem radio".into(),
                        "Severs cellular WAN and Tailscale temporarily",
                    )),
                    |r: &ActionAcceptedResponse| r.message.clone(),
                )
                .await
        }
        ModemCommand::At { command } => {
            let req = AtCommandRequest {
                command: command.clone(),
            };
            client
                .mutate_and_emit(
                    out,
                    Method::POST,
                    "/api/modem/at",
                    Some(&req),
                    None,
                    Some("Executes raw AT command on MediaTek rild-atci"),
                    Some((
                        format!("execute raw AT command '{command}'"),
                        "Direct modem AT command; can drop RF or alter modem runtime state",
                    )),
                    |r: &AtCommandResponse| {
                        format!("ok={} ({}ms)\n{}", r.ok, r.duration_ms, r.response)
                    },
                )
                .await
        }
    }
}

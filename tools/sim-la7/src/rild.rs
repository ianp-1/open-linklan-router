use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Notify;

use crate::euicc::VirtualEuicc;
use crate::fixtures::Fixtures;
use crate::rild_signal::{
    disconnected_at_reply, extract_at_csv, extract_at_value, format_cme_error,
    format_custom_c5greg, format_custom_ecsq, format_custom_egreg, format_generic_error,
    lookup_command, validate_quoted_hex_mask, SignalState,
};
use crate::{Result, SimError};

pub const MAX_AT_FRAME_LEN: usize = 8192;
const MAX_DENYLIST_HITS: usize = 256;

#[derive(Debug, Clone, Default)]
pub struct FaultConfig {
    pub partial_chunk_size: Option<usize>,
    pub response_delay_ms: u64,
    pub interleave_urc: Option<String>,
    pub drop_after_n_commands: Option<usize>,
    pub corrupt_desync_bytes: Option<Vec<u8>>,
}

#[derive(Debug)]
pub struct RildState {
    pub sim_slot: u8,
    pub default_data_sub_id: i32,
    pub cfun: u8,
    pub e5gopt: u8,
    pub erat: u8,
    pub cops_plmn: String,
    pub cops_act: u8,
    pub cops_override: Option<String>,
    pub supported_epbseh: [String; 4],
    pub epbseh: [String; 5],
    pub emmchlck: String,
    pub ecasw: u8,
    pub endc_deactivated: bool,
    pub ecainfo: String,
    pub elce: String,
    pub eurc_enabled: bool,
    pub numeric_response: bool,
    pub esim_power: u8,
    pub esim_map: u8,
    pub denylist_hits: Vec<String>,
    pub faults: FaultConfig,
    pub signal: SignalState,
    pub euicc: VirtualEuicc,
    pub fixtures: Fixtures,
    pub shim_state_file: Option<PathBuf>,
}

impl RildState {
    pub fn new(fixtures: Fixtures, euicc: VirtualEuicc) -> Self {
        let cmds = &fixtures.rild.slot_1_active_sanitized.commands;
        let cfun = extract_at_value(cmds, "AT+CFUN?", "+CFUN:")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(1);
        let e5gopt = extract_at_value(cmds, "AT+E5GOPT?", "+E5GOPT:")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(7);
        let erat = extract_at_value(cmds, "AT+ERAT?", "+ERAT:")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(22);
        let supported_epbseh = extract_at_csv::<4>(cmds, "AT+EPBSEH=?", "+EPBSEH:").unwrap_or([
            "\"00000002\"".to_string(),
            "\"00000091\"".to_string(),
            "\"880800D5000007A0\"".to_string(),
            "\"080800D5000001A000003000\"".to_string(),
        ]);
        let epbseh = extract_at_csv::<5>(cmds, "AT+EPBSEH?", "+EPBSEH:").unwrap_or([
            "\"00000002\"".to_string(),
            "\"00000091\"".to_string(),
            "\"880800D5000007A0\"".to_string(),
            "\"080800D5000001A000003000\"".to_string(),
            "\"080000D50000008000003000\"".to_string(),
        ]);
        let emmchlck =
            extract_at_value(cmds, "AT+EMMCHLCK?", "+EMMCHLCK:").unwrap_or_else(|| "0".to_string());
        let ecasw = extract_at_value(cmds, "AT+ECASW?", "+ECASW:")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(1);
        let ecainfo = extract_at_value(cmds, "AT+ECAINFO?", "+ECAINFO:")
            .unwrap_or_else(|| "0,100,200,0,0,0".to_string());
        let elce = extract_at_value(cmds, "AT+ELCE?", "+ELCE:").unwrap_or_else(|| "0".to_string());
        Self {
            sim_slot: fixtures.rild.framing.active_slot_index,
            default_data_sub_id: -1,
            cfun,
            e5gopt,
            erat,
            cops_plmn: "00101".to_string(),
            cops_act: 13,
            cops_override: None,
            supported_epbseh,
            epbseh,
            emmchlck,
            ecasw,
            endc_deactivated: false,
            ecainfo,
            elce,
            eurc_enabled: false,
            numeric_response: false,
            esim_power: 1,
            esim_map: 1,
            denylist_hits: Vec::new(),
            faults: FaultConfig::default(),
            signal: SignalState {
                connected: cfun == 1,
                ..SignalState::default()
            },
            euicc,
            fixtures,
            shim_state_file: None,
        }
    }

    pub fn fault_mode_label(&self) -> &'static str {
        if self.faults.response_delay_ms > 0 {
            "timeout"
        } else if self.faults.drop_after_n_commands.is_some() {
            "drop"
        } else if self.faults.corrupt_desync_bytes.is_some() {
            "desync"
        } else if self
            .euicc
            .state
            .lock()
            .map(|g| g.config.cat_busy_count > 0)
            .unwrap_or(false)
        {
            "cat_busy"
        } else {
            "none"
        }
    }

    pub fn attach_shim_state(&mut self, state_file: PathBuf) {
        self.shim_state_file = Some(state_file);
        self.sync_slot_from_shims();
    }

    pub fn sync_slot_from_shims(&mut self) {
        if let Some(state_file) = self.shim_state_file.as_deref() {
            if let Some(slot) = read_slot_from_shims(state_file) {
                self.sim_slot = slot;
            }
            if let Some(sub_id) = read_default_data_sub_id_from_shims(state_file) {
                self.default_data_sub_id = sub_id;
            }
        }
    }

    pub fn set_sim_slot(&mut self, slot: u8) -> Result<()> {
        if slot > 3 {
            return Err(SimError::InvalidArg(format!(
                "sim slot must be 0..=3, got {slot}"
            )));
        }
        self.sim_slot = slot;
        Ok(())
    }
}

fn read_slot_from_shims(state_file: &Path) -> Option<u8> {
    let sidecar = crate::shims::sim_slot_sidecar_path(state_file);
    if let Ok(mut file) = std::fs::File::open(&sidecar) {
        let mut buf = [0u8; 8];
        if let Ok(n) = file.read(&mut buf) {
            if let Ok(raw) = std::str::from_utf8(&buf[..n]) {
                return raw.trim().parse::<u8>().ok().filter(|&s| s <= 3);
            }
        }
        return None;
    }
    let _guard = crate::shims::acquire_lock(state_file).ok()?;
    let ledger = crate::shims::ShimLedger::load(state_file).ok()?;
    ledger
        .current
        .props
        .get("persist.vendor.service.atci.sim")
        .and_then(|v| v.parse::<u8>().ok())
        .filter(|&s| s <= 3)
}

fn read_default_data_sub_id_from_shims(state_file: &Path) -> Option<i32> {
    let sidecar = crate::shims::ledger::default_data_sub_id_sidecar_path(state_file);
    if let Ok(mut file) = std::fs::File::open(&sidecar) {
        let mut buf = [0u8; 16];
        if let Ok(n) = file.read(&mut buf) {
            if let Ok(raw) = std::str::from_utf8(&buf[..n]) {
                return raw.trim().parse::<i32>().ok();
            }
        }
        return None;
    }
    let _guard = crate::shims::acquire_lock(state_file).ok()?;
    let ledger = crate::shims::ShimLedger::load(state_file).ok()?;
    Some(ledger.current.default_data_sub_id)
}

pub struct FakeRild {
    socket_path: PathBuf,
    listener: UnixListener,
    pub state: Arc<Mutex<RildState>>,
    shutdown: Arc<Notify>,
}

impl FakeRild {
    pub fn bind(socket_path: impl AsRef<Path>, state: Arc<Mutex<RildState>>) -> Result<Self> {
        let path = socket_path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        let listener = UnixListener::bind(&path)?;
        Ok(Self {
            socket_path: path,
            listener,
            state,
            shutdown: Arc::new(Notify::new()),
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn shutdown_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.shutdown)
    }

    pub async fn run(self) -> Result<()> {
        loop {
            tokio::select! {
                _ = self.shutdown.notified() => break,
                accepted = self.listener.accept() => {
                    let (stream, _) = accepted?;
                    let state = Arc::clone(&self.state);
                    tokio::spawn(async move {
                        let _ = handle_client(stream, state).await;
                    });
                }
            }
        }
        let _ = std::fs::remove_file(&self.socket_path);
        Ok(())
    }
}

async fn handle_client(mut stream: UnixStream, state: Arc<Mutex<RildState>>) -> Result<()> {
    let mut handled: usize = 0;
    loop {
        let mut len_buf = [0u8; 4];
        match stream.read_exact(&mut len_buf).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e.into()),
        }
        let len = u32::from_be_bytes(len_buf) as usize;
        if !(1..=MAX_AT_FRAME_LEN).contains(&len) {
            return Err(SimError::Protocol(format!(
                "invalid rild-atci frame length {len} (must be 1..={MAX_AT_FRAME_LEN})"
            )));
        }

        let mut payload = vec![0u8; len];
        stream.read_exact(&mut payload).await?;
        let raw_cmd = String::from_utf8_lossy(&payload);
        let cmd = raw_cmd.trim_end_matches(['\r', '\n']).trim();
        let (resp, faults) = {
            let mut guard = state
                .lock()
                .map_err(|e| SimError::Internal(format!("rild state lock poisoned: {e}")))?;
            guard.sync_slot_from_shims();
            let faults = guard.faults.clone();
            let resp = dispatch_at(&mut guard, cmd);
            (resp, faults)
        };

        handled += 1;
        if let Some(limit) = faults.drop_after_n_commands {
            if handled > limit {
                return Ok(());
            }
        }

        if faults.response_delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(faults.response_delay_ms)).await;
        }

        if let Some(desync) = &faults.corrupt_desync_bytes {
            stream.write_all(desync).await?;
            stream.flush().await?;
            return Ok(());
        }

        let mut wire = String::new();
        if let Some(urc) = &faults.interleave_urc {
            let trimmed = urc.trim_matches(['\r', '\n']);
            wire.push_str("\r\n");
            wire.push_str(trimmed);
            wire.push_str("\r\n");
        }
        wire.push_str(&resp);

        write_possibly_chunked(&mut stream, wire.as_bytes(), faults.partial_chunk_size).await?;

        if let Some(limit) = faults.drop_after_n_commands {
            if handled >= limit {
                return Ok(());
            }
        }
    }
}

async fn write_possibly_chunked(
    stream: &mut UnixStream,
    bytes: &[u8],
    chunk_size: Option<usize>,
) -> Result<()> {
    match chunk_size.filter(|&c| c > 0 && c < bytes.len()) {
        Some(size) => {
            for chunk in bytes.chunks(size) {
                stream.write_all(chunk).await?;
                stream.flush().await?;
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        }
        None => {
            stream.write_all(bytes).await?;
            stream.flush().await?;
        }
    }
    Ok(())
}

pub fn dispatch_at(state: &mut RildState, cmd: &str) -> String {
    let upper = cmd.to_ascii_uppercase();

    if is_denylisted(&upper) {
        if state.denylist_hits.len() >= MAX_DENYLIST_HITS {
            let drop_count = state.denylist_hits.len() + 1 - MAX_DENYLIST_HITS;
            state.denylist_hits.drain(..drop_count);
        }
        state.denylist_hits.push(cmd.to_string());
        return format_cme_error(4);
    }

    if let Some(reply) = dispatch_atci_framework_cmd(state, &upper) {
        return reply;
    }

    if state.sim_slot == 0 {
        return dispatch_slot_0(state, cmd, &upper);
    }

    if upper == "AT+CFUN?" {
        return format!("\r\n+CFUN: {}\r\n\r\nOK\r\n", state.cfun);
    }
    if let Some(arg) = upper.strip_prefix("AT+CFUN=") {
        if let Ok(mode) = arg.trim().parse::<u8>() {
            if matches!(mode, 0 | 1 | 4) {
                state.cfun = mode;
                state.signal.connected = mode == 1;
                return "\r\nOK\r\n".to_string();
            }
        }
        return "\r\n+CME ERROR: 50\r\n".to_string();
    }

    if upper == "AT+E5GOPT?" {
        return format!("\r\n+E5GOPT: {}\r\n\r\nOK\r\n", state.e5gopt);
    }
    if let Some(arg) = upper.strip_prefix("AT+E5GOPT=") {
        if let Some(val) = parse_strict_int::<u8>(arg.trim()).filter(|&v| v <= 7) {
            state.e5gopt = val;
            return "\r\nOK\r\n".to_string();
        }
        return "\r\n+CME ERROR: 50\r\n".to_string();
    }

    if upper == "AT+ERAT?" {
        return format!("\r\n+ERAT: {}\r\n\r\nOK\r\n", state.erat);
    }
    if let Some(arg) = upper.strip_prefix("AT+ERAT=") {
        if let Some(val) = parse_strict_int::<u8>(arg.trim()).filter(|&v| v <= 22) {
            state.erat = val;
            return "\r\nOK\r\n".to_string();
        }
        return "\r\n+CME ERROR: 100\r\n".to_string();
    }

    if upper == "AT+EPBSEH?" {
        return format!("\r\n+EPBSEH: {}\r\n\r\nOK\r\n", state.epbseh.join(","));
    }
    if upper == "AT+EPBSEH=?" {
        return format!(
            "\r\n+EPBSEH: {}\r\n\r\nOK\r\n",
            state.supported_epbseh.join(",")
        );
    }
    if let Some(args_raw) = cmd.get(10..).filter(|_| upper.starts_with("AT+EPBSEH=")) {
        let parts: Vec<&str> = args_raw.split(',').map(str::trim).collect();
        if parts.len() != 4 {
            return format_cme_error(50);
        }
        let mut validated = Vec::with_capacity(4);
        for p in &parts {
            let Some(hex_arg) = validate_quoted_hex_mask(p) else {
                return format_cme_error(50);
            };
            validated.push(hex_arg.to_string());
        }
        for (i, v) in validated.into_iter().enumerate() {
            state.epbseh[i] = v;
        }
        return "\r\nOK\r\n".to_string();
    }

    if upper == "AT+EMMCHLCK?" {
        return format!("\r\n+EMMCHLCK: {}\r\n\r\nOK\r\n", state.emmchlck);
    }
    if let Some(arg) = upper.strip_prefix("AT+EMMCHLCK=") {
        if let Some(normalized) = validate_emmchlck(arg) {
            state.emmchlck = normalized;
            return "\r\nOK\r\n".to_string();
        }
        return "\r\n+CME ERROR: 100\r\n".to_string();
    }

    if upper == "AT+ECAINFO?" {
        if !state.signal.connected || state.cfun != 1 {
            return "\r\n+ECAINFO: 0,0,0,0,0,0\r\n\r\nOK\r\n".to_string();
        }
        return format!("\r\n+ECAINFO: {}\r\n\r\nOK\r\n", state.ecainfo);
    }
    if upper == "AT+ECASW?" {
        return format!("\r\n+ECASW: {}\r\n\r\nOK\r\n", state.ecasw);
    }
    if let Some(arg) = upper.strip_prefix("AT+ECASW=") {
        if let Ok(v) = arg.trim().parse::<u8>() {
            if v <= 1 {
                state.ecasw = v;
                return "\r\nOK\r\n".to_string();
            }
        }
        return "\r\n+CME ERROR: 50\r\n".to_string();
    }
    if upper == "AT+ELCE?" {
        return format!("\r\n+ELCE: {}\r\n\r\nOK\r\n", state.elce);
    }
    if upper.starts_with("AT+EGMC=") && upper.contains("ENDC_DEACTIVATION") {
        let parts: Vec<&str> = cmd[8..].split(',').map(str::trim).collect();
        if parts.first() == Some(&"0") {
            let v = u8::from(state.endc_deactivated);
            return format!("\r\n+EGMC: \"endc_deactivation\",{v},0\r\n\r\nOK\r\n");
        }
        if parts.first() == Some(&"1") {
            if let Some(val) = parts.get(2).and_then(|s| s.parse::<u8>().ok()) {
                if val <= 1 {
                    state.endc_deactivated = val != 0;
                    return "\r\nOK\r\n".to_string();
                }
            }
            return "\r\n+CME ERROR: 50\r\n".to_string();
        }
    }

    if upper == "AT+COPS?" {
        if let Some(resp) = &state.cops_override {
            return resp.clone();
        }
    }
    if upper == "AT+COPS=?" {
        if let Some(resp) =
            lookup_command(&state.fixtures.rild.slot_1_active_sanitized.commands, cmd)
        {
            return resp.to_string();
        }
        return "\r\n+COPS: (2,\"TestNet\",\"TEST\",\"00101\",13),(1,\"AltNet\",\"ALT\",\"00102\",7),,(0-4),(0-2)\r\n\r\nOK\r\n".to_string();
    }
    if let Some(arg) = cmd.get(8..).filter(|_| upper.starts_with("AT+COPS=")) {
        return dispatch_cops_set(state, arg);
    }
    if upper.starts_with("AT+CUSD=") {
        if let Some(resp) =
            lookup_command(&state.fixtures.rild.slot_1_active_sanitized.commands, cmd)
        {
            return resp.to_string();
        }
        return "\r\n+CUSD: 0,\"Balance: 10.00\",15\r\n\r\nOK\r\n".to_string();
    }

    if let Some(reply) = dispatch_esim_mgmt(state, &upper) {
        return reply;
    }
    if let Some(aid) = cmd.get(8..).filter(|_| upper.starts_with("AT+CCHO=")) {
        return state.euicc.open_channel(aid);
    }
    if let Some(ch_str) = upper.strip_prefix("AT+CCHC=") {
        return match ch_str.trim().parse::<u8>() {
            Ok(ch) => state.euicc.close_channel(ch),
            Err(_) => "\r\n+CME ERROR: 100\r\n".to_string(),
        };
    }
    if let Some(rest) = cmd.get(8..).filter(|_| upper.starts_with("AT+CGLA=")) {
        return dispatch_cgla(&state.euicc, rest);
    }

    if !state.signal.connected || state.cfun != 1 {
        if let Some(reply) = disconnected_at_reply(&upper) {
            return reply.to_string();
        }
    } else if upper == "AT+CREG?" {
        return "\r\n+CREG: 0,1\r\n\r\nOK\r\n".to_string();
    } else if upper == "AT+ECSQ" && state.signal.customized {
        return format_custom_ecsq(&state.signal);
    } else if upper == "AT+EGREG?" && state.signal.customized {
        return format_custom_egreg(&state.signal);
    } else if upper == "AT+C5GREG?" && state.signal.customized {
        return format_custom_c5greg(&state.signal);
    }

    if let Some(resp) = lookup_command(&state.fixtures.rild.slot_1_active_sanitized.commands, cmd) {
        return resp.to_string();
    }
    match upper.as_str() {
        "AT+CGMI" => "\r\nMediaTek Inc.\r\n\r\nOK\r\n".to_string(),
        "AT+CGMM" => "\r\nLA7-5G\r\n\r\nOK\r\n".to_string(),
        "AT+CGMR" => "\r\n1.0.0-sim\r\n\r\nOK\r\n".to_string(),
        _ => "\r\n+CME ERROR: 100\r\n".to_string(),
    }
}

fn dispatch_atci_framework_cmd(state: &mut RildState, upper: &str) -> Option<String> {
    if let Some(arg) = upper.strip_prefix("AT%EURC=") {
        return Some(match arg.trim() {
            "0" => {
                state.eurc_enabled = false;
                "\r\nOK\r\n".to_string()
            }
            "1" => {
                state.eurc_enabled = true;
                "\r\nOK\r\n".to_string()
            }
            _ => format_generic_error().to_string(),
        });
    }
    if upper == "ATV0" {
        state.numeric_response = true;
        return Some("\r\nOK\r\n".to_string());
    }
    if upper == "ATV1" {
        state.numeric_response = false;
        return Some("\r\nOK\r\n".to_string());
    }
    None
}

fn dispatch_esim_mgmt(state: &mut RildState, upper: &str) -> Option<String> {
    if upper == "AT+ESIMPOWER?" {
        return Some(format!(
            "\r\n+ESIMPOWER: {}\r\n\r\nOK\r\n",
            state.esim_power
        ));
    }
    if let Some(arg) = upper.strip_prefix("AT+ESIMPOWER=") {
        return Some(
            match parse_strict_int::<u8>(arg.trim()).filter(|&v| v <= 1) {
                Some(v) => {
                    state.esim_power = v;
                    "\r\nOK\r\n".to_string()
                }
                None => format_cme_error(50),
            },
        );
    }
    if upper == "AT+ESIMMAP" || upper == "AT+ESIMMAP?" {
        return Some(format!("\r\n+ESIMMAP: {}\r\n\r\nOK\r\n", state.esim_map));
    }
    if let Some(arg) = upper.strip_prefix("AT+ESIMMAP=") {
        return Some(
            match parse_strict_int::<u8>(arg.trim()).filter(|&v| v <= 3) {
                Some(v) => {
                    state.esim_map = v;
                    "\r\nOK\r\n".to_string()
                }
                None => format_cme_error(50),
            },
        );
    }
    if let Some(arg) = upper.strip_prefix("AT+ESIMAPP=") {
        let mut parts = arg.split(',').map(str::trim);
        let (app, mode) = (
            parts.next().and_then(parse_strict_int::<u8>),
            parts.next().and_then(parse_strict_int::<u8>),
        );
        return Some(match (app, mode, parts.next()) {
            (Some(a), Some(0), None) if matches!(a, 1 | 2) => {
                format!("\r\n+ESIMAPP: {a},1\r\n\r\nOK\r\n")
            }
            _ => format_cme_error(50),
        });
    }
    if upper == "AT+ESIMS" || upper == "AT+ESIMS=1" {
        return Some("\r\n+ESIMS: 1,2\r\n\r\nOK\r\n".to_string());
    }
    (upper == "AT+ECGLA=?").then(|| "\r\n+ECGLA: 0\r\n\r\nOK\r\n".to_string())
}

fn dispatch_slot_0(state: &RildState, cmd: &str, upper: &str) -> String {
    if upper.starts_with("AT+CCHO=")
        || upper.starts_with("AT+CGLA=")
        || upper.starts_with("AT+CCHC=")
        || upper.starts_with("AT+ESIMAPP=")
    {
        return format_cme_error(10);
    }
    if upper == "AT+ESIMS" || upper == "AT+ESIMS=1" {
        return "\r\n+ESIMS: 0,0\r\n\r\nOK\r\n".to_string();
    }
    if upper == "AT+ESIMPOWER?" {
        return format!("\r\n+ESIMPOWER: {}\r\n\r\nOK\r\n", state.esim_power);
    }
    if let Some(resp) = state
        .fixtures
        .rild
        .slot_0_empty
        .commands
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(cmd))
        .map(|(_, v)| v)
    {
        return resp.clone();
    }
    format_cme_error(100)
}

fn parse_strict_int<T: std::str::FromStr>(raw: &str) -> Option<T> {
    (!raw.is_empty() && raw.bytes().all(|b| b.is_ascii_digit()))
        .then(|| raw.parse::<T>().ok())
        .flatten()
}

fn validate_emmchlck(arg: &str) -> Option<String> {
    let trimmed = arg.trim();
    if trimmed == "0" {
        return Some("0".to_string());
    }
    let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
    if parts.len() != 6 || parts[0] != "1" {
        return None;
    }
    // LA7-5G MediaTek MT6877 AT+EMMCHLCK RAT codes: 0 = GSM, 2 = UMTS, 7 = LTE, 11 = NR.
    let rat = parse_strict_int::<u8>(parts[1]).filter(|v| matches!(v, 0 | 2 | 7 | 11))?;
    let gsm1900 = parse_strict_int::<u8>(parts[2]).filter(|v| matches!(v, 0 | 1))?;
    let arfcn = parse_strict_int::<u32>(parts[3])?;
    let mode = parse_strict_int::<u8>(parts[5]).filter(|v| matches!(v, 0 | 3))?;
    if mode == 0 && parts[4].is_empty() {
        return Some(format!("1,{rat},{gsm1900},{arfcn},,{mode}"));
    }
    let pci = parse_strict_int::<u32>(parts[4]).filter(|&p| p <= 1007)?;
    Some(format!("1,{rat},{gsm1900},{arfcn},{pci},{mode}"))
}

fn dispatch_cops_set(state: &mut RildState, arg: &str) -> String {
    let trimmed = arg.trim();
    if trimmed == "0" {
        state.cops_override = Some(format!(
            "\r\n+COPS: 0,2,\"{}\",{}\r\n\r\nOK\r\n",
            state.cops_plmn, state.cops_act
        ));
        return "\r\nOK\r\n".to_string();
    }
    let parts: Vec<&str> = trimmed.split(',').map(str::trim).collect();
    if !matches!(parts.len(), 3 | 4) || parts[0] != "1" || parts[1] != "2" {
        return "\r\n+CME ERROR: 100\r\n".to_string();
    }
    let quoted = parts[2];
    let Some(plmn) = quoted.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return "\r\n+CME ERROR: 100\r\n".to_string();
    };
    if !matches!(plmn.len(), 5 | 6) || !plmn.bytes().all(|b| b.is_ascii_digit()) {
        return "\r\n+CME ERROR: 100\r\n".to_string();
    }
    let act = if let Some(act_raw) = parts.get(3) {
        match parse_strict_int::<u8>(act_raw).filter(|&v| v <= 15) {
            Some(v) => v,
            None => return "\r\n+CME ERROR: 100\r\n".to_string(),
        }
    } else {
        state.cops_act
    };
    state.cops_plmn = plmn.to_string();
    state.cops_act = act;
    state.cops_override = Some(format!("\r\n+COPS: 1,2,\"{plmn}\",{act}\r\n\r\nOK\r\n"));
    "\r\nOK\r\n".to_string()
}

fn dispatch_cgla(euicc: &VirtualEuicc, rest: &str) -> String {
    let parts: Vec<&str> = rest.splitn(3, ',').collect();
    if parts.len() != 3 {
        return "\r\n+CME ERROR: 100\r\n".to_string();
    }
    let Ok(ch) = parts[0].trim().parse::<u8>() else {
        return "\r\n+CME ERROR: 100\r\n".to_string();
    };
    let Ok(len) = parts[1].trim().parse::<usize>() else {
        return "\r\n+CME ERROR: 100\r\n".to_string();
    };
    euicc.transmit_apdu(ch, len, parts[2])
}

fn is_denylisted(upper: &str) -> bool {
    upper.starts_with("AT+EGMR=1")
        || upper.starts_with("AT+EMACW")
        || upper.starts_with("AT+EIMEI")
        || upper.starts_with("AT+EUSBMODE=1")
        || upper.starts_with("AT+ERFTX=")
        || upper.starts_with("AT+ETXANT=")
        || (upper.starts_with("AT+EGMC=1")
            && (upper.contains("NRFORCETXRX") || upper.contains("NRFORCEDTX")))
        || upper.contains("WIFIPA=")
}

pub fn encode_rild_frame(at_cmd: &str) -> Result<Vec<u8>> {
    let mut cmd_bytes = at_cmd.as_bytes().to_vec();
    if !cmd_bytes.ends_with(b"\r") {
        cmd_bytes.push(b'\r');
    }
    if cmd_bytes.is_empty() || cmd_bytes.len() > MAX_AT_FRAME_LEN {
        return Err(SimError::InvalidArg(format!(
            "AT command length {} out of bounds (1..={MAX_AT_FRAME_LEN})",
            cmd_bytes.len()
        )));
    }
    let mut frame = Vec::with_capacity(4 + cmd_bytes.len());
    frame.extend_from_slice(&(cmd_bytes.len() as u32).to_be_bytes());
    frame.extend_from_slice(&cmd_bytes);
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::euicc::{EuiccConfig, VirtualEuicc};
    use crate::shims::{execute_shim, install_shims};

    fn test_state() -> RildState {
        let fixtures = Fixtures::bundled().expect("fixtures");
        let euicc = VirtualEuicc::new(EuiccConfig::default());
        let mut s = RildState::new(fixtures, euicc);
        s.set_sim_slot(1).expect("slot 1");
        s
    }

    #[test]
    fn strict_emmchlck_validates_syntax_and_bounds() {
        let mut s = test_state();
        for ok_cmd in [
            "AT+EMMCHLCK=0",
            "AT+EMMCHLCK=1,0,1,512,,0",
            "AT+EMMCHLCK=1,2,0,10612,120,3",
            "AT+EMMCHLCK=1,7,0,1850,42,3",
            "AT+EMMCHLCK=1,11,0,632000,,0",
            "AT+EMMCHLCK=1,11,0,632000,1007,0",
            "AT+EMMCHLCK=1,11,0,620000,500,3",
        ] {
            assert_eq!(dispatch_at(&mut s, ok_cmd), "\r\nOK\r\n", "cmd={ok_cmd}");
        }
        assert_eq!(
            dispatch_at(&mut s, "AT+EMMCHLCK?"),
            "\r\n+EMMCHLCK: 1,11,0,620000,500,3\r\n\r\nOK\r\n"
        );

        for bad_cmd in [
            "AT+EMMCHLCK=",
            "AT+EMMCHLCK=1,",
            "AT+EMMCHLCK=2,7,0,1850,42,3",
            "AT+EMMCHLCK=1,1,0,1850,42,3",
            "AT+EMMCHLCK=1,3,0,1850,42,3",
            "AT+EMMCHLCK=1,4,0,1850,42,3",
            "AT+EMMCHLCK=1,5,0,1850,42,3",
            "AT+EMMCHLCK=1,7,2,1850,42,3",
            "AT+EMMCHLCK=1,7,0,-10,42,3",
            "AT+EMMCHLCK=1,7,0,abc,42,3",
            "AT+EMMCHLCK=1,7,0,1850,,3",
            "AT+EMMCHLCK=1,7,0,1850,1008,3",
            "AT+EMMCHLCK=1,7,0,1850,1008,0",
            "AT+EMMCHLCK=1,7,0,1850,42,1",
            "AT+EMMCHLCK=1,7,0,1850,42",
            "AT+EMMCHLCK=1,7,0,1850,42,3,9",
        ] {
            assert_eq!(
                dispatch_at(&mut s, bad_cmd),
                "\r\n+CME ERROR: 100\r\n",
                "cmd={bad_cmd}"
            );
        }
    }

    #[test]
    fn cops_manual_auto_erat_and_e5gopt_validate_strictly() {
        let mut s = test_state();
        for (cmd, want) in [
            ("AT+COPS?", "\r\n+COPS: 0,2,\"00101\",13\r\n\r\nOK\r\n"),
            ("AT+COPS=1,2,\"310410\"", "\r\nOK\r\n"),
            ("AT+COPS?", "\r\n+COPS: 1,2,\"310410\",13\r\n\r\nOK\r\n"),
            ("AT+COPS=1,2,\"00101\",7", "\r\nOK\r\n"),
            ("AT+COPS?", "\r\n+COPS: 1,2,\"00101\",7\r\n\r\nOK\r\n"),
            ("AT+COPS=0", "\r\nOK\r\n"),
            ("AT+COPS?", "\r\n+COPS: 0,2,\"00101\",7\r\n\r\nOK\r\n"),
            ("AT+ERAT?", "\r\n+ERAT: 22\r\n\r\nOK\r\n"),
            ("AT+ERAT=5", "\r\nOK\r\n"),
            ("AT+ERAT?", "\r\n+ERAT: 5\r\n\r\nOK\r\n"),
            ("AT+E5GOPT=0", "\r\nOK\r\n"),
            ("AT+E5GOPT?", "\r\n+E5GOPT: 0\r\n\r\nOK\r\n"),
            ("AT+E5GOPT=7", "\r\nOK\r\n"),
        ] {
            assert_eq!(dispatch_at(&mut s, cmd), want, "cmd={cmd}");
        }
        for bad in [
            "AT+COPS=1",
            "AT+COPS=1,0,\"310410\"",
            "AT+COPS=1,2,310410",
            "AT+COPS=1,2,\"3104\"",
            "AT+COPS=1,2,\"3104101\"",
            "AT+COPS=1,2,\"31041A\"",
            "AT+COPS=1,2,\"310410\",99",
            "AT+COPS=2",
            "AT+ERAT=",
            "AT+ERAT=-1",
            "AT+ERAT=23",
            "AT+ERAT=5,1",
            "AT+ERAT=x",
        ] {
            assert_eq!(
                dispatch_at(&mut s, bad),
                "\r\n+CME ERROR: 100\r\n",
                "cmd={bad}"
            );
        }
        for bad in ["AT+E5GOPT=", "AT+E5GOPT=8", "AT+E5GOPT=-1", "AT+E5GOPT=abc"] {
            assert_eq!(
                dispatch_at(&mut s, bad),
                "\r\n+CME ERROR: 50\r\n",
                "cmd={bad}"
            );
        }
    }

    #[test]
    fn rild_tracks_default_data_sub_id_separately_from_atci_sim() {
        let dir = tempfile::tempdir().unwrap();
        let (bin_dir, state_file) = (dir.path().join("bin"), dir.path().join("shims.json"));
        let fixtures = Fixtures::bundled().unwrap();
        install_shims(
            &bin_dir,
            &state_file,
            &std::env::current_exe().unwrap(),
            &fixtures,
            true,
        )
        .unwrap();
        let mut rild = RildState::new(fixtures, VirtualEuicc::new(EuiccConfig::default()));
        rild.attach_shim_state(state_file.clone());
        assert_eq!((rild.sim_slot, rild.default_data_sub_id), (0, -1));

        let bcast = |slot: u8| {
            let args: Vec<String> = [
                "broadcast",
                "-a",
                "com.openlinklan.bootstub.ACTION_SET_SIM_SLOT",
                "--es",
                "json",
                &format!(r#"{{"slot":{slot}}}"#),
            ]
            .into_iter()
            .map(str::to_owned)
            .collect();
            execute_shim("am", &args, &state_file).unwrap();
        };
        bcast(1);
        rild.sync_slot_from_shims();
        assert_eq!((rild.sim_slot, rild.default_data_sub_id), (0, 5));

        execute_shim(
            "setprop",
            &["persist.vendor.service.atci.sim".into(), "1".into()],
            &state_file,
        )
        .unwrap();
        bcast(0);
        rild.sync_slot_from_shims();
        assert_eq!((rild.sim_slot, rild.default_data_sub_id), (1, -1));
    }
}

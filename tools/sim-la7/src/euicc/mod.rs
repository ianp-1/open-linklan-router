pub mod ber;
pub mod bpp;
pub mod tlv;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

pub use self::ber::{
    decode_ppr_bitstring, encode_der_uint, encode_ppr_bitstring, encode_profile_metadata_bf25,
    encode_tlv, extract_notification_seqs, find_child_bytes, is_delete_disallowed_ppr,
    parse_notification_payload, parse_tlv, parse_tlv_sequence, strip_ascii_ws, ParsedNotification,
};
pub(crate) use self::bpp::DEFAULT_NOTIF_ADDR;
use self::bpp::{build_other_signed_notification, BppAssembly};
use self::tlv::process_es10x_block;
use crate::{Result, SimError};

pub fn encode_iccid_bcd(iccid: &str) -> Result<[u8; 10]> {
    let s = iccid.trim();
    if !(18..=20).contains(&s.len()) {
        return Err(SimError::Protocol(format!(
            "ICCID length {} out of bounds (expected 18..=20)",
            s.len()
        )));
    }
    let mut nibbles = [0xFu8; 20];
    let mut seen_pad = false;
    let mut digit_count = 0usize;
    for (idx, ch) in s.chars().enumerate() {
        match ch {
            '0'..='9' => {
                if seen_pad {
                    return Err(SimError::Protocol(
                        "digits cannot follow 'F' padding".into(),
                    ));
                }
                nibbles[idx] = (ch as u8) - b'0';
                digit_count += 1;
            }
            'F' | 'f' => {
                seen_pad = true;
                nibbles[idx] = 0xF;
            }
            _ => return Err(SimError::Protocol(format!("invalid ICCID char '{ch}'"))),
        }
    }
    if digit_count < 18 {
        return Err(SimError::Protocol("ICCID must have >= 18 digits".into()));
    }
    let mut out = [0u8; 10];
    for i in 0..10 {
        out[i] = (nibbles[2 * i + 1] << 4) | nibbles[2 * i];
    }
    Ok(out)
}

pub fn decode_iccid_bcd(bytes: &[u8]) -> Result<String> {
    if bytes.len() != 10 {
        return Err(SimError::Protocol(format!(
            "expected 10-byte BCD ICCID, got {} bytes",
            bytes.len()
        )));
    }
    let mut out = String::with_capacity(20);
    let mut seen_pad = false;
    let mut digit_count = 0usize;
    for &b in bytes {
        for nib in [b & 0x0F, (b >> 4) & 0x0F] {
            match nib {
                0..=9 => {
                    if seen_pad {
                        return Err(SimError::Protocol("digits follow 0xF BCD padding".into()));
                    }
                    out.push((b'0' + nib) as char);
                    digit_count += 1;
                }
                0xF => {
                    seen_pad = true;
                    out.push('F');
                }
                _ => return Err(SimError::Protocol(format!("invalid BCD nibble 0x{nib:X}"))),
            }
        }
    }
    if digit_count < 18 {
        return Err(SimError::Protocol(
            "BCD ICCID must have >= 18 digits".into(),
        ));
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ProfileClass {
    Testing = 0x00,
    Provisioning = 0x01,
    #[default]
    Operational = 0x02,
}

impl ProfileClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Testing => "testing",
            Self::Provisioning => "provisioning",
            Self::Operational => "operational",
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        match bytes {
            [0x00] => Ok(Self::Testing),
            [0x01] => Ok(Self::Provisioning),
            [0x02] => Ok(Self::Operational),
            _ => Err(SimError::Protocol("invalid 0x95 profileClass".into())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CchoFormat {
    #[default]
    BareInt,
    Prefixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileState {
    Disabled = 0,
    Enabled = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationOp {
    Install = 0x80,
    Enable = 0x40,
    Disable = 0x20,
    Delete = 0x10,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EuiccProfile {
    pub iccid: String,
    pub state: ProfileState,
    pub service_provider_name: String,
    pub nickname: Option<String>,
    pub profile_class: ProfileClass,
    pub ppr_flags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingNotification {
    pub seq_number: u64,
    pub operation: NotificationOp,
    pub notification_address: String,
    pub iccid: String,
    pub acked_by_smdp: bool,
    #[serde(default)]
    pub signed_payload: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadSession {
    pub euicc_challenge: [u8; 16],
    pub transaction_id: Option<Vec<u8>>,
    pub hash_cc: Option<String>,
    pub iccid: Option<String>,
    pub authenticated: bool,
    pub prepared: bool,
}

#[derive(Debug, Clone)]
pub struct EuiccConfig {
    pub aid: String,
    pub eid_hex: String,
    pub info1_hex: String,
    pub ccho_format: CchoFormat,
    pub cat_busy_count: u32,
    pub wrong_le_once: bool,
    pub trigger_refresh_flag: bool,
    pub require_smdp_ack_before_remove: bool,
}

impl Default for EuiccConfig {
    fn default() -> Self {
        Self {
            aid: "A0000005591010FFFFFFFF8900000100".to_string(),
            eid_hex: "89049032000000000000000000009012".to_string(),
            info1_hex:
                "BF202382020100810101A90C040A00000000000000000000AA0C040A00000000000000000000"
                    .to_string(),
            ccho_format: CchoFormat::BareInt,
            cat_busy_count: 0,
            wrong_le_once: false,
            trigger_refresh_flag: false,
            require_smdp_ack_before_remove: true,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct ChannelBuffer {
    pub chain_buf: Vec<u8>,
    pub pending_response: Vec<u8>,
    pub bpp_assembly: Option<BppAssembly>,
}

#[derive(Debug)]
pub struct EuiccState {
    pub config: EuiccConfig,
    pub(crate) channels: BTreeMap<u8, ChannelBuffer>,
    pub profiles: Vec<EuiccProfile>,
    pub notifications: Vec<PendingNotification>,
    pub next_seq: u64,
    pub session: Option<DownloadSession>,
    pub refresh_flag_pending: bool,
}

impl EuiccState {
    pub fn new(config: EuiccConfig) -> Self {
        Self {
            config,
            channels: BTreeMap::new(),
            profiles: vec![EuiccProfile {
                iccid: "8901000000000000000F".to_string(),
                state: ProfileState::Enabled,
                service_provider_name: "TestCarrier".to_string(),
                nickname: Some("Primary".to_string()),
                profile_class: ProfileClass::Operational,
                ppr_flags: Vec::new(),
            }],
            notifications: Vec::new(),
            next_seq: 1,
            session: None,
            refresh_flag_pending: false,
        }
    }

    pub fn start_session(&mut self, challenge: [u8; 16]) {
        self.session = Some(DownloadSession {
            euicc_challenge: challenge,
            transaction_id: None,
            hash_cc: None,
            iccid: None,
            authenticated: false,
            prepared: false,
        });
    }

    pub fn mark_authenticated(&mut self, transaction_id: Vec<u8>) {
        if let Some(sess) = self.session.as_mut() {
            sess.authenticated = true;
            sess.transaction_id = Some(transaction_id);
        }
    }

    pub fn mark_prepared(&mut self, hash_cc: Option<String>, iccid: Option<String>) {
        if let Some(sess) = self.session.as_mut() {
            sess.prepared = true;
            sess.hash_cc = hash_cc;
            if iccid.is_some() {
                sess.iccid = iccid;
            }
        }
    }

    pub fn push_notification(&mut self, op: NotificationOp, iccid: &str) -> u64 {
        let seq = self.next_seq;
        let payload = build_other_signed_notification(seq, op, DEFAULT_NOTIF_ADDR, iccid);
        self.push_notification_with_payload(op, iccid, payload)
    }

    pub fn push_notification_with_payload(
        &mut self,
        op: NotificationOp,
        iccid: &str,
        signed_payload: Vec<u8>,
    ) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.notifications.push(PendingNotification {
            seq_number: seq,
            operation: op,
            notification_address: DEFAULT_NOTIF_ADDR.to_string(),
            iccid: iccid.to_string(),
            acked_by_smdp: false,
            signed_payload,
        });
        seq
    }

    pub fn mark_notification_acked(&mut self, seq_number: u64) {
        if let Some(n) = self
            .notifications
            .iter_mut()
            .find(|n| n.seq_number == seq_number)
        {
            n.acked_by_smdp = true;
        }
    }
}

#[derive(Debug, Clone)]
pub struct VirtualEuicc {
    pub state: Arc<Mutex<EuiccState>>,
}

impl VirtualEuicc {
    pub fn new(config: EuiccConfig) -> Self {
        Self {
            state: Arc::new(Mutex::new(EuiccState::new(config))),
        }
    }

    pub fn open_channel(&self, aid: &str) -> String {
        let mut guard = self.state.lock().expect("euicc lock poisoned");
        let clean_aid = aid.trim().trim_matches('"');
        if !clean_aid.eq_ignore_ascii_case(&guard.config.aid) {
            return "\r\n+CME ERROR: 22\r\n".to_string();
        }
        let free = (1u8..=4).find(|ch| !guard.channels.contains_key(ch));
        match free {
            Some(ch) => {
                guard.channels.insert(ch, ChannelBuffer::default());
                match guard.config.ccho_format {
                    CchoFormat::BareInt => format!("\r\n{ch}\r\nOK\r\n"),
                    CchoFormat::Prefixed => format!("\r\n+CCHO: {ch}\r\n\r\nOK\r\n"),
                }
            }
            None => "\r\n+CME ERROR: 21\r\n".to_string(),
        }
    }

    pub fn close_channel(&self, ch: u8) -> String {
        let mut guard = self.state.lock().expect("euicc lock poisoned");
        if (1..=4).contains(&ch) && guard.channels.remove(&ch).is_some() {
            "\r\nOK\r\n".to_string()
        } else {
            "\r\n+CME ERROR: 100\r\n".to_string()
        }
    }

    pub fn transmit_apdu(&self, ch: u8, declared_len: usize, apdu_hex: &str) -> String {
        let clean_hex = apdu_hex.trim().trim_matches('"');
        if clean_hex.len() != declared_len {
            return "\r\n+CME ERROR: 100\r\n".to_string();
        }
        let Ok(bytes) = hex::decode(clean_hex) else {
            return "\r\n+CME ERROR: 100\r\n".to_string();
        };
        if bytes.len() < 4 {
            return "\r\n+CME ERROR: 100\r\n".to_string();
        }

        let mut guard = self.state.lock().expect("euicc lock poisoned");
        let (cla, ins, p1, p2) = (bytes[0], bytes[1], bytes[2], bytes[3]);

        // Phase 0 hardware quirk: 80 C0 GET RESPONSE fails with 6982; must use 00 C0.
        if cla == 0x80 && ins == 0xC0 {
            if !guard.channels.contains_key(&ch) {
                return "\r\n+CME ERROR: 100\r\n".to_string();
            }
            return cgla_ok("6982");
        }

        if cla == 0x00 && ins == 0xC0 && p1 == 0x00 && p2 == 0x00 {
            let le_byte = bytes.get(4).copied().unwrap_or(0);
            let EuiccState {
                config, channels, ..
            } = &mut *guard;
            let Some(buf) = channels.get_mut(&ch) else {
                return "\r\n+CME ERROR: 100\r\n".to_string();
            };
            if buf.pending_response.is_empty() {
                return cgla_ok("6985");
            }
            let avail = buf.pending_response.len();
            let requested = if le_byte == 0 { 256 } else { le_byte as usize };
            if config.wrong_le_once || (le_byte != 0 && requested > avail) {
                config.wrong_le_once = false;
                let exact = avail.min(255) as u8;
                return cgla_ok(&format!("6C{exact:02X}"));
            }
            let take = requested.min(avail);
            let mut out: Vec<u8> = buf.pending_response.drain(..take).collect();
            let rem = buf.pending_response.len();
            if rem > 0 {
                out.push(0x61);
                out.push(rem.min(255) as u8);
            } else {
                out.extend_from_slice(&[0x90, 0x00]);
            }
            return cgla_ok(&hex::encode_upper(out));
        }

        if cla == 0x80 && ins == 0xE2 {
            if bytes.len() < 5 || bytes.len() > 261 {
                return if guard.channels.contains_key(&ch) {
                    cgla_ok("6700")
                } else {
                    "\r\n+CME ERROR: 100\r\n".to_string()
                };
            }
            let lc = bytes[4] as usize;
            if bytes.len() != 5 + lc {
                return if guard.channels.contains_key(&ch) {
                    cgla_ok("6700")
                } else {
                    "\r\n+CME ERROR: 100\r\n".to_string()
                };
            }
            let EuiccState {
                config, channels, ..
            } = &mut *guard;
            let Some(buf) = channels.get_mut(&ch) else {
                return "\r\n+CME ERROR: 100\r\n".to_string();
            };
            if config.cat_busy_count > 0 {
                config.cat_busy_count -= 1;
                return cgla_ok("9300");
            }
            let data = &bytes[5..];
            match p1 {
                0x11 => {
                    buf.chain_buf.extend_from_slice(data);
                    return cgla_ok("9000");
                }
                0x91 => {
                    buf.chain_buf.extend_from_slice(data);
                    let full_tlv = std::mem::take(&mut buf.chain_buf);
                    let resp = process_es10x_block(&mut guard, ch, &full_tlv);
                    let resp_len = resp.len();
                    if let Some(buf) = guard.channels.get_mut(&ch) {
                        buf.pending_response = resp;
                    }
                    if resp_len == 0 {
                        return cgla_ok("9000");
                    }
                    let sw2 = resp_len.min(255) as u8;
                    return cgla_ok(&format!("61{sw2:02X}"));
                }
                _ => return cgla_ok("6A86"),
            }
        }

        if !guard.channels.contains_key(&ch) {
            return "\r\n+CME ERROR: 100\r\n".to_string();
        }
        cgla_ok("6D00")
    }
}

fn cgla_ok(hex_payload: &str) -> String {
    format!(
        "\r\n+CGLA: {},\"{}\"\r\n\r\nOK\r\n",
        hex_payload.len(),
        hex_payload
    )
}

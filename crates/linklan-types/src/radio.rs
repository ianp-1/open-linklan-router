use serde::{Deserialize, Serialize};

use super::core::NrMode;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimSlotStatus {
    pub slot: u8,
    pub active_slot_label: String,
    pub physical_sim_present: bool,
    pub euicc_present: bool,
    pub telephony_sub_id: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetSimSlotRequest {
    pub slot: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NrModeRequest {
    pub nr_mode: NrMode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NrModeResponse {
    pub nr_mode: NrMode,
    pub e5gopt_value: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AirplaneModeResponse {
    pub enabled: bool,
    pub cfun_value: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BandEntry {
    pub band: u32,
    pub label: String,
    pub supported: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CellLockRat {
    #[serde(rename = "LTE")]
    Lte,
    #[serde(rename = "NR")]
    Nr,
    #[serde(rename = "GSM")]
    Gsm,
    #[serde(rename = "UMTS")]
    Umts,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellLockState {
    pub locked: bool,
    pub rat: Option<CellLockRat>,
    pub arfcn: Option<u32>,
    pub pci: Option<u32>,
    pub lock_mode: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gsm1900: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CellLockRequest {
    pub rat: CellLockRat,
    pub arfcn: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pci: Option<u32>,
    pub lock_mode: u8,
    #[serde(default)]
    pub gsm1900: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModemBandsState {
    pub gsm_mask: String,
    pub umts_mask: String,
    pub lte_mask: String,
    pub nr_mask: String,
    pub nr_cap_mask: String,
    pub lte_bands: Vec<BandEntry>,
    pub nr_bands: Vec<BandEntry>,
    pub cell_lock: CellLockState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetModemBandsRequest {
    pub lte_bands: Vec<u32>,
    pub nr_bands: Vec<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModemResetDefaultsResponse {
    pub ok: bool,
    pub airplane_mode: bool,
    pub mobile_data_enabled: bool,
    pub nr_mode: NrMode,
    pub cell_lock: CellLockState,
    pub bands: ModemBandsState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlmnSelectMode {
    Auto,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlmnSelectRequest {
    pub mode: PlmnSelectMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcc_mnc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rat: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlmnSelectResponse {
    pub ok: bool,
    pub mode: PlmnSelectMode,
    pub operator: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcc_mnc: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlmnNetwork {
    pub status: String,
    pub operator_long: String,
    pub operator_short: String,
    pub mcc_mnc: String,
    pub rat: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlmnScanResponse {
    pub scanned_at: String,
    pub networks: Vec<PlmnNetwork>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UssdRequest {
    pub code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UssdResponse {
    pub status: i32,
    pub response: String,
    pub dcs: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApnProfile {
    pub id: i64,
    pub name: String,
    pub apn: String,
    pub numeric: String,
    pub mcc: String,
    pub mnc: String,
    pub protocol: String,
    pub roaming_protocol: String,
    #[serde(rename = "type")]
    pub apn_type: String,
    pub mtu: Option<u32>,
    pub carrier_enabled: bool,
    pub active: bool,
    pub ipv6_dotted_raw: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub has_password: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_type: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApnListResponse {
    pub active_sub_id: i32,
    pub apns: Vec<ApnProfile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateApnRequest {
    #[serde(default)]
    pub id: Option<i64>,
    pub name: String,
    pub apn: String,
    pub protocol: String,
    pub roaming_protocol: String,
    #[serde(rename = "type")]
    pub apn_type: String,
    #[serde(default)]
    pub mtu: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_type: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mnc: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileDataRequest {
    pub mobile_data_enabled: bool,
    pub data_roaming_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AtCommandRequest {
    pub command: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AtCommandResponse {
    pub command: String,
    pub response: String,
    pub ok: bool,
    pub cme_error: Option<i32>,
    pub blocked_by_denylist: bool,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EsimProfileState {
    Enabled,
    Disabled,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EsimProfileClass {
    Operational,
    Provisioning,
    Testing,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EsimProfile {
    pub iccid: String,
    pub iccid_masked: String,
    pub slot: u8,
    pub state: EsimProfileState,
    pub service_provider_name: String,
    pub profile_class: EsimProfileClass,
    pub nickname: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct EuiccHardwareInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svn: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pp_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sas_accreditation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_nvm_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_ram_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci_key_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_info1_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_info2_hex: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EuiccInfo {
    pub slot: u8,
    pub eid: String,
    pub eid_masked: String,
    pub active_iccid: Option<String>,
    pub single_flight_locked: bool,
    pub pending_notifications_count: usize,
    pub profiles: Vec<EsimProfile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub euicc_info2: Option<EuiccHardwareInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EsimActionResponse {
    pub ok: bool,
    pub iccid: String,
    pub refresh_required: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetEsimNicknameRequest {
    pub nickname: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EsimDownloadRequest {
    pub activation_code: String,
    #[serde(default)]
    pub confirmation_code: Option<String>,
    #[serde(default)]
    pub ppr_confirmed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EsimDownloadPhase {
    Idle,
    Authenticating,
    Fetching,
    CcRequired,
    PprRequired,
    Installing,
    Complete,
    Cancelled,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EsimDownloadAcceptedResponse {
    pub session_id: String,
    pub phase: EsimDownloadPhase,
    pub iccid_masked: Option<String>,
    pub ppr_required: bool,
    pub confirmation_code_required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EsimDownloadCancelResponse {
    pub cancelled: bool,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EsimNotificationOp {
    Install,
    Enable,
    Disable,
    Delete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EsimNotification {
    pub seq_number: u64,
    pub profile_management_operation: EsimNotificationOp,
    pub notification_address: String,
    pub iccid_masked: String,
    pub event_tag: String,
    pub pending: bool,
    pub attempts: u32,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EsimNotificationsResponse {
    pub slot: u8,
    pub notifications: Vec<EsimNotification>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EsimNotificationFlushResponse {
    pub flushed: usize,
    pub remaining: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Es10bChallengeRequest {
    #[serde(default)]
    pub slot: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Es10bChallengeResponse {
    pub slot: u8,
    pub euicc_challenge: String,
    pub euicc_info1: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Es10bAuthenticateServerRequest {
    pub server_signed1: String,
    pub server_signature1: String,
    pub euicc_ci_pk_id_to_be_used: String,
    pub server_certificate: String,
    #[serde(default)]
    pub matching_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Es10bAuthenticateServerResponse {
    pub authenticate_server_response: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Es10bPrepareDownloadRequest {
    pub smdp_signed2: String,
    pub smdp_signature2: String,
    pub smdp_certificate: String,
    #[serde(default)]
    pub hash_cc: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Es10bPrepareDownloadResponse {
    pub prepare_download_response: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Es10bLoadBppRequest {
    pub bound_profile_package: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Es10bLoadBppResponse {
    pub profile_installation_result: String,
    pub iccid_masked: Option<String>,
    pub refresh_required: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Es10bCancelRequest {
    pub transaction_id: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Es10bCancelResponse {
    pub cancel_session_response: String,
    pub channel_closed: bool,
}

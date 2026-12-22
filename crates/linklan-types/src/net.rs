use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingRequest {
    pub target: String,
    #[serde(default)]
    pub count: Option<u8>,
    #[serde(default)]
    pub timeout_s: Option<u8>,
    #[serde(default)]
    pub interface: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PingResponse {
    pub ok: bool,
    pub target: String,
    pub transmitted: u32,
    pub received: u32,
    pub packet_loss_pct: f64,
    pub avg_rtt_ms: Option<f64>,
    pub output: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TracerouteRequest {
    pub target: String,
    #[serde(default)]
    pub max_hops: Option<u8>,
    #[serde(default)]
    pub timeout_s: Option<u8>,
    #[serde(default)]
    pub interface: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TracerouteHop {
    pub hop: u8,
    pub address: Option<String>,
    pub rtt_ms: Option<f64>,
    pub timed_out: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TracerouteResponse {
    pub ok: bool,
    pub target: String,
    pub hops: Vec<TracerouteHop>,
    pub output: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DnsRecordType {
    A,
    #[serde(rename = "AAAA")]
    Aaaa,
    #[serde(rename = "TXT")]
    Txt,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsLookupRequest {
    pub hostname: String,
    #[serde(default)]
    pub server: Option<String>,
    #[serde(default)]
    pub record_type: Option<DnsRecordType>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsLookupResponse {
    pub ok: bool,
    pub hostname: String,
    pub record_type: String,
    pub server: String,
    pub records: Vec<String>,
    pub duration_ms: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetConfig {
    pub ipv6_tether_enabled: bool,
    #[serde(default)]
    pub custom_dns_servers: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortForwardProto {
    Tcp,
    Udp,
    Both,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PortForwardRule {
    pub id: String,
    pub name: String,
    pub proto: PortForwardProto,
    pub external_port: u16,
    pub internal_ip: String,
    pub internal_port: u16,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserFirewallConfig {
    pub firewall_enabled: bool,
    #[serde(default)]
    pub ip_blocklist: Vec<String>,
    #[serde(default)]
    pub port_forwards: Vec<PortForwardRule>,
    #[serde(default)]
    pub dmz_host: Option<String>,
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::{
        AuthTokenRevokedResponse, ChangePasswordRequest, ChangePasswordResponse, ClientsResponse,
        TrafficQuotaUpdateRequest, TrafficResetRequest, TrafficResetScope, TrafficSummary,
        UpdateClientRequest, UpdateDeviceRequest, UpdateDeviceResponse,
    };

    fn fixture_dir() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts/fixtures")
    }

    #[test]
    fn additive_wave3_fields_default_none_and_omit_when_serialized() {
        let dir = fixture_dir();
        let clients: ClientsResponse =
            serde_json::from_str(&fs::read_to_string(dir.join("clients.json")).unwrap()).unwrap();
        for c in &clients.clients {
            assert!(c.rate_limit_mbps.is_none());
            let v = serde_json::to_value(c).unwrap();
            assert!(v.get("rate_limit_mbps").is_none());
        }

        let traffic: TrafficSummary =
            serde_json::from_str(&fs::read_to_string(dir.join("traffic.json")).unwrap()).unwrap();
        assert!(traffic.cellular_quota.enforce_cap.is_none());
        assert!(traffic.cellular_quota.cap_enforced_active.is_none());
        let quota_json = serde_json::to_value(&traffic.cellular_quota).unwrap();
        assert!(quota_json.get("enforce_cap").is_none());
        assert!(quota_json.get("cap_enforced_active").is_none());
    }

    #[test]
    fn wave3_net_diagnostics_auth_and_traffic_roundtrip() {
        let ping_req = PingRequest {
            target: "1.1.1.1".into(),
            count: Some(4),
            timeout_s: Some(5),
            interface: Some("ccmni1".into()),
        };
        let _: PingRequest =
            serde_json::from_value(serde_json::to_value(&ping_req).unwrap()).unwrap();

        let ping_res = PingResponse {
            ok: true,
            target: "1.1.1.1".into(),
            transmitted: 4,
            received: 4,
            packet_loss_pct: 0.0,
            avg_rtt_ms: Some(18.5),
            output: "ok".into(),
            duration_ms: 420,
        };
        let _: PingResponse =
            serde_json::from_value(serde_json::to_value(&ping_res).unwrap()).unwrap();

        let tr_req = TracerouteRequest {
            target: "1.1.1.1".into(),
            max_hops: Some(15),
            timeout_s: Some(3),
            interface: None,
        };
        let _: TracerouteRequest =
            serde_json::from_value(serde_json::to_value(&tr_req).unwrap()).unwrap();

        let tr_res = TracerouteResponse {
            ok: true,
            target: "1.1.1.1".into(),
            hops: vec![TracerouteHop {
                hop: 1,
                address: Some("10.0.0.1".into()),
                rtt_ms: Some(12.2),
                timed_out: false,
            }],
            output: "1 10.0.0.1 12.2 ms".into(),
            duration_ms: 950,
        };
        let _: TracerouteResponse =
            serde_json::from_value(serde_json::to_value(&tr_res).unwrap()).unwrap();

        assert_eq!(serde_json::to_value(DnsRecordType::A).unwrap(), "A");
        assert_eq!(serde_json::to_value(DnsRecordType::Aaaa).unwrap(), "AAAA");
        assert_eq!(serde_json::to_value(DnsRecordType::Txt).unwrap(), "TXT");
        let dns_req = DnsLookupRequest {
            hostname: "example.com".into(),
            server: Some("1.1.1.1".into()),
            record_type: Some(DnsRecordType::Aaaa),
        };
        let _: DnsLookupRequest =
            serde_json::from_value(serde_json::to_value(&dns_req).unwrap()).unwrap();
        let dns_res = DnsLookupResponse {
            ok: true,
            hostname: "example.com".into(),
            record_type: "AAAA".into(),
            server: "1.1.1.1".into(),
            records: vec!["2001:db8::1".into()],
            duration_ms: 34,
            error: None,
        };
        let _: DnsLookupResponse =
            serde_json::from_value(serde_json::to_value(&dns_res).unwrap()).unwrap();

        let net_cfg = NetConfig {
            ipv6_tether_enabled: true,
            custom_dns_servers: vec!["1.1.1.1".into()],
        };
        let _: NetConfig = serde_json::from_value(serde_json::to_value(&net_cfg).unwrap()).unwrap();

        let fw = UserFirewallConfig {
            firewall_enabled: true,
            ip_blocklist: vec!["198.51.100.10".into()],
            port_forwards: vec![PortForwardRule {
                id: "pf-1".into(),
                name: "SSH".into(),
                proto: PortForwardProto::Both,
                external_port: 2222,
                internal_ip: "192.168.43.10".into(),
                internal_port: 22,
                enabled: true,
            }],
            dmz_host: None,
        };
        let fw_json = serde_json::to_value(&fw).unwrap();
        assert_eq!(fw_json["port_forwards"][0]["proto"], "both");
        let _: UserFirewallConfig = serde_json::from_value(fw_json).unwrap();

        let pw_req = ChangePasswordRequest {
            current_password: "old-secret-password".into(),
            new_password: "new-secret-password".into(),
        };
        let dbg = format!("{pw_req:?}");
        assert!(!dbg.contains("old-secret-password"));
        assert!(!dbg.contains("new-secret-password"));
        assert!(dbg.contains("[REDACTED]"));
        let _: ChangePasswordResponse = serde_json::from_value(
            serde_json::to_value(ChangePasswordResponse { ok: true }).unwrap(),
        )
        .unwrap();

        let revoked: AuthTokenRevokedResponse = serde_json::from_value(
            serde_json::to_value(AuthTokenRevokedResponse {
                id: "tok-1".into(),
                revoked: true,
            })
            .unwrap(),
        )
        .unwrap();
        assert_eq!(revoked.id, "tok-1");
        assert!(revoked.revoked);

        let _: UpdateDeviceRequest = serde_json::from_value(
            serde_json::to_value(UpdateDeviceRequest {
                device_name: "LA7-Travel".into(),
            })
            .unwrap(),
        )
        .unwrap();
        let _: UpdateDeviceResponse = serde_json::from_value(
            serde_json::to_value(UpdateDeviceResponse {
                device_name: "LA7-Travel".into(),
            })
            .unwrap(),
        )
        .unwrap();

        let _: TrafficQuotaUpdateRequest = serde_json::from_value(
            serde_json::to_value(TrafficQuotaUpdateRequest {
                daily_limit_bytes: Some(1_000_000),
                monthly_limit_bytes: None,
                billing_day: Some(15),
                enforce_cap: Some(true),
            })
            .unwrap(),
        )
        .unwrap();
        let reset = TrafficResetRequest {
            scope: TrafficResetScope::Monthly,
        };
        let reset_json = serde_json::to_value(reset).unwrap();
        assert_eq!(reset_json["scope"], "monthly");
        let _: TrafficResetRequest = serde_json::from_value(reset_json).unwrap();

        let upd = UpdateClientRequest {
            rate_limit_mbps: Some(25),
            ..Default::default()
        };
        let _: UpdateClientRequest =
            serde_json::from_value(serde_json::to_value(&upd).unwrap()).unwrap();
    }
}

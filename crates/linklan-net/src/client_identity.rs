#[path = "client_identity_rules.rs"]
mod rules;

use std::collections::VecDeque;
use std::sync::OnceLock;

use linklan_types::ClientCategory;

use crate::oui::{is_randomized_mac, lookup_oui_vendor};
pub use rules::decode_apple_model;
use rules::{match_vendor_category, FINGERPRINT_RULES};

/// Dense case-insensitive Aho-Corasick DFA over all static `FINGERPRINT_RULES` needles.
/// Alphabet covers `'a'..='z'` (1..=26), `'0'..='9'` (27..=36), `'-'` (37), and `0` = other.
const AC_ALPHA: usize = 38;

const AC_CHAR_MAP: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0usize;
    while i < 26 {
        t[(b'a' as usize) + i] = (1 + i) as u8;
        t[(b'A' as usize) + i] = (1 + i) as u8;
        i += 1;
    }
    let mut d = 0usize;
    while d < 10 {
        t[(b'0' as usize) + d] = (27 + d) as u8;
        d += 1;
    }
    t[b'-' as usize] = 37;
    t
};

struct FingerprintMatcher {
    /// Flat DFA transition table: `trans[state * AC_ALPHA + sym] -> next_state`.
    trans: Vec<u16>,
    /// Minimum `FINGERPRINT_RULES` index matched at or via failure-chain of `state` (`u16::MAX` if none).
    min_rule: Vec<u16>,
}

static FINGERPRINT_MATCHER: OnceLock<FingerprintMatcher> = OnceLock::new();

impl FingerprintMatcher {
    fn build() -> Self {
        let mut trans: Vec<u16> = vec![0u16; AC_ALPHA];
        let mut min_rule: Vec<u16> = vec![u16::MAX];
        let mut num_states = 1usize;

        for (rule_idx, rule) in FINGERPRINT_RULES.iter().enumerate() {
            let mut st = 0usize;
            for b in rule.needle.bytes() {
                let sym = usize::from(AC_CHAR_MAP[usize::from(b)]);
                debug_assert!(sym != 0, "fingerprint needle char must be in AC alphabet");
                let next = usize::from(trans[st * AC_ALPHA + sym]);
                if next == 0 {
                    let new_st = num_states;
                    num_states += 1;
                    trans.resize(num_states * AC_ALPHA, 0);
                    min_rule.push(u16::MAX);
                    trans[st * AC_ALPHA + sym] = new_st as u16;
                    st = new_st;
                } else {
                    st = next;
                }
            }
            let r = rule_idx as u16;
            if r < min_rule[st] {
                min_rule[st] = r;
            }
        }

        // BFS to compute failure links and complete the DFA transition table.
        let mut fail = vec![0usize; num_states];
        let mut q = VecDeque::new();
        for &next in &trans[1..AC_ALPHA] {
            let nxt = usize::from(next);
            if nxt != 0 {
                q.push_back(nxt);
            }
        }
        while let Some(u) = q.pop_front() {
            let f = fail[u];
            if min_rule[f] < min_rule[u] {
                min_rule[u] = min_rule[f];
            }
            for sym in 0..AC_ALPHA {
                let v = usize::from(trans[u * AC_ALPHA + sym]);
                if v != 0 {
                    fail[v] = usize::from(trans[f * AC_ALPHA + sym]);
                    q.push_back(v);
                } else {
                    trans[u * AC_ALPHA + sym] = trans[f * AC_ALPHA + sym];
                }
            }
        }

        Self { trans, min_rule }
    }

    #[inline]
    fn match_fields(&self, fields: [Option<&str>; 5]) -> Option<usize> {
        let mut state = 0usize;
        let mut best = u16::MAX;
        for field in fields.into_iter().flatten() {
            for b in field.bytes() {
                let sym = usize::from(AC_CHAR_MAP[usize::from(b)]);
                state = usize::from(self.trans[state * AC_ALPHA + sym]);
                let m = self.min_rule[state];
                if m < best {
                    best = m;
                    if best == 0 {
                        return Some(0);
                    }
                }
            }
            // Space separator between fields (sym 0 transitions to root state 0).
            state = 0;
        }
        (best != u16::MAX).then_some(usize::from(best))
    }
}

#[inline]
fn fingerprint_matcher() -> &'static FingerprintMatcher {
    FINGERPRINT_MATCHER.get_or_init(FingerprintMatcher::build)
}

#[inline]
fn mac_suffix(mac: &str) -> &str {
    if mac.is_ascii() {
        &mac[mac.len().saturating_sub(5)..]
    } else {
        let start = mac
            .char_indices()
            .rev()
            .nth(4)
            .map(|(idx, _)| idx)
            .unwrap_or(0);
        &mac[start..]
    }
}

pub const ALLOWED_ICONS: &[&str] = &[
    "iphone",
    "smartphone",
    "ipad",
    "tablet",
    "macbook",
    "laptop",
    "desktop",
    "apple-watch",
    "watch",
    "apple-tv",
    "tv",
    "console",
    "homepod",
    "speaker",
    "iot",
    "printer",
    "server",
    "router",
    "usb",
    "device",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveredDevice {
    pub friendly_name: Option<String>,
    pub mdns_host: Option<String>,
    pub netbios_name: Option<String>,
    pub model_code: Option<String>,
    pub model_display: Option<String>,
    pub vendor_hint: Option<String>,
    pub services: Vec<String>,
    pub last_probed_s: u64,
}

impl DiscoveredDevice {
    pub fn merge_from(&mut self, other: &DiscoveredDevice) -> bool {
        let mut changed = false;
        macro_rules! merge_opt {
            ($field:ident) => {
                if self.$field.is_none() && other.$field.is_some() {
                    self.$field = other.$field.clone();
                    changed = true;
                } else if let (Some(ref cur), Some(ref next)) = (&self.$field, &other.$field) {
                    if cur != next && !next.is_empty() && cur.is_empty() {
                        self.$field = Some(next.clone());
                        changed = true;
                    }
                }
            };
        }
        merge_opt!(friendly_name);
        merge_opt!(mdns_host);
        merge_opt!(netbios_name);
        merge_opt!(model_code);
        merge_opt!(model_display);
        merge_opt!(vendor_hint);
        for svc in &other.services {
            if !self.services.contains(svc) {
                self.services.push(svc.clone());
                changed = true;
            }
        }
        changed
    }

    pub fn has_identity(&self) -> bool {
        self.friendly_name.is_some()
            || self.mdns_host.is_some()
            || self.netbios_name.is_some()
            || self.model_code.is_some()
            || self.model_display.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct ClientOverrideInput<'a> {
    pub name: Option<&'a str>,
    pub category: Option<ClientCategory>,
    pub icon: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct ClientIdentityInput<'a> {
    pub interface: &'a str,
    pub mac: &'a str,
    pub dhcp_hostname: Option<&'a str>,
    pub discovery: Option<&'a DiscoveredDevice>,
    pub override_cfg: Option<ClientOverrideInput<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedIdentity {
    pub name: String,
    pub hostname: Option<String>,
    pub vendor: Option<String>,
    pub model: Option<String>,
    pub category: ClientCategory,
    pub icon: String,
    pub mac_randomized: bool,
    pub custom_name: bool,
}

#[inline]
fn starts_with_ascii_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

pub fn is_generic_hostname(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() || t == "*" {
        return true;
    }
    if t.len() <= 9 {
        for generic in [
            "null",
            "localhost",
            "iphone",
            "ipad",
            "android",
            "pc",
            "windows",
            "mac",
            "macbook",
            "galaxy",
            "pixel",
            "device",
            "unknown",
            "wlan0",
            "dhcp",
        ] {
            if t.eq_ignore_ascii_case(generic) {
                return true;
            }
        }
    }
    starts_with_ascii_ci(t, "android-")
        || starts_with_ascii_ci(t, "esp-")
        || starts_with_ascii_ci(t, "wifi-")
}

pub fn default_icon_for_category(cat: ClientCategory) -> &'static str {
    match cat {
        ClientCategory::Laptop => "laptop",
        ClientCategory::Phone => "smartphone",
        ClientCategory::Tablet => "tablet",
        ClientCategory::Unknown => "device",
    }
}

pub fn is_allowed_icon(icon: &str) -> bool {
    ALLOWED_ICONS.contains(&icon)
}

pub fn resolve_client_identity(input: ClientIdentityInput<'_>) -> ResolvedIdentity {
    let mac_randomized = is_randomized_mac(input.mac);
    let oui_vendor = if mac_randomized {
        None
    } else {
        lookup_oui_vendor(input.mac)
    };
    let disc = input.discovery;
    let suffix = mac_suffix(input.mac);
    let dhcp = input
        .dhcp_hostname
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "*" && !s.eq_ignore_ascii_case("null"));
    let mdns_friendly = disc
        .and_then(|d| d.friendly_name.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mdns_host = disc
        .and_then(|d| d.mdns_host.as_deref())
        .map(|s| s.trim().trim_end_matches('.'))
        .map(|s| s.strip_suffix(".local").unwrap_or(s))
        .filter(|s| !s.is_empty());
    let netbios = disc
        .and_then(|d| d.netbios_name.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let apple_decoded = disc
        .and_then(|d| d.model_code.as_deref())
        .and_then(decode_apple_model);

    let mut vendor = oui_vendor
        .or_else(|| disc.and_then(|d| d.vendor_hint.as_deref()))
        .map(str::to_string);
    let mut model = disc
        .and_then(|d| d.model_display.as_deref())
        .map(str::to_string);
    let mut category = ClientCategory::Unknown;
    let mut classified = false;
    let mut icon = if input.interface == "rndis0" {
        "usb"
    } else {
        "device"
    };

    if let Some((apple_model, cat, ic)) = apple_decoded {
        vendor = Some("Apple".to_string());
        model = Some(apple_model.to_string());
        category = cat;
        icon = ic;
        classified = true;
    }

    if !classified || vendor.is_none() || model.is_none() {
        let model_disp = disc.and_then(|d| d.model_display.as_deref());
        if mdns_friendly.is_some()
            || dhcp.is_some()
            || mdns_host.is_some()
            || netbios.is_some()
            || model_disp.is_some()
        {
            if let Some(rule_idx) = fingerprint_matcher().match_fields([
                mdns_friendly,
                dhcp,
                mdns_host,
                netbios,
                model_disp,
            ]) {
                let rule = &FINGERPRINT_RULES[rule_idx];
                if vendor.is_none() {
                    vendor = rule.vendor.map(str::to_string);
                }
                if model.is_none() {
                    model = rule.model.map(str::to_string);
                }
                if !classified {
                    category = rule.category;
                    icon = rule.icon;
                    classified = true;
                }
            }
        }
    }

    if !classified {
        if let Some(d) = disc {
            for svc in &d.services {
                match svc.as_str() {
                    "_ipp" | "_printer" => {
                        category = ClientCategory::Unknown;
                        icon = "printer";
                        classified = true;
                        break;
                    }
                    "_googlecast" | "_androidtvremote2" | "_airplay" => {
                        category = ClientCategory::Unknown;
                        icon = "tv";
                        classified = true;
                        break;
                    }
                    "_spotify-connect" | "_raop" => {
                        category = ClientCategory::Unknown;
                        icon = "speaker";
                        classified = true;
                        break;
                    }
                    "_smb" | "_workstation" => {
                        category = ClientCategory::Laptop;
                        icon = "desktop";
                        classified = true;
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    if !classified {
        if let Some(v) = vendor.as_deref() {
            if let Some((cat, ic)) = match_vendor_category(v) {
                category = cat;
                icon = ic;
            }
        }
    }

    let custom_name_opt = input
        .override_cfg
        .as_ref()
        .and_then(|o| o.name)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let custom_name = custom_name_opt.is_some();

    let name = if let Some(n) = custom_name_opt {
        n.to_string()
    } else if let Some(friendly) = mdns_friendly {
        friendly.to_string()
    } else if let Some(h) = dhcp.filter(|h| !is_generic_hostname(h)) {
        h.to_string()
    } else if let Some(host) = mdns_host.filter(|h| !is_generic_hostname(h)) {
        host.to_string()
    } else if let Some(h) = dhcp {
        h.to_string()
    } else if let Some(nb) = netbios {
        nb.to_string()
    } else if let Some(v) = vendor.as_deref() {
        format!("{v} Device ({suffix})")
    } else if input.interface == "rndis0" {
        "USB-RNDIS-Host".to_string()
    } else {
        format!("WiFi-{suffix}")
    };

    if let Some(ov) = input.override_cfg {
        if let Some(cat) = ov.category {
            category = cat;
            if ov.icon.is_none() {
                icon = default_icon_for_category(cat);
            }
        }
        if let Some(ic) = ov.icon.filter(|s| is_allowed_icon(s)) {
            icon = ic;
        }
    }

    let hostname = dhcp.or(mdns_host).or(netbios).map(str::to_string);

    ResolvedIdentity {
        name,
        hostname,
        vendor,
        model,
        category,
        icon: icon.to_string(),
        mac_randomized,
        custom_name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aho_corasick_matcher_matches_naive_scan_for_all_rules_and_combinations() {
        let matcher = fingerprint_matcher();
        for (idx, rule) in FINGERPRINT_RULES.iter().enumerate() {
            let sample = format!("My-{}-Device", rule.needle.to_ascii_uppercase());
            let expected = FINGERPRINT_RULES
                .iter()
                .position(|r| sample.to_ascii_lowercase().contains(r.needle));
            let actual = matcher.match_fields([None, Some(&sample), None, None, None]);
            assert_eq!(actual, expected, "rule {idx} ({})", rule.needle);
        }

        // Verify earliest-rule priority when a later needle appears earlier in text
        let fields = [
            Some("My-Workstation-USB"),
            Some("Galaxy-Tab-S9"),
            Some("iPad-Pro"),
            None,
            None,
        ];
        let haystack = fields
            .iter()
            .map(|o| o.unwrap_or(""))
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        let expected = FINGERPRINT_RULES
            .iter()
            .position(|r| haystack.contains(r.needle));
        assert_eq!(matcher.match_fields(fields), expected);
    }

    #[test]
    fn non_ascii_mac_does_not_panic() {
        let r = resolve_client_identity(ClientIdentityInput {
            interface: "ap0",
            mac: "aa:bb:c:ééé",
            dhcp_hostname: None,
            discovery: None,
            override_cfg: None,
        });
        assert!(r.name.starts_with("WiFi-"));
    }

    #[test]
    fn resolves_iphone_with_randomized_mac_mdns_and_custom_override() {
        let disc = DiscoveredDevice {
            friendly_name: Some("Travel-iPhone".to_string()),
            mdns_host: Some("Travel-iPhone.local".to_string()),
            netbios_name: None,
            model_code: Some("iPhone17,1".to_string()),
            model_display: None,
            vendor_hint: Some("Apple".to_string()),
            services: vec!["_companion-link".to_string()],
            last_probed_s: 10,
        };
        let r = resolve_client_identity(ClientIdentityInput {
            interface: "ap0",
            mac: "b6:00:00:00:00:10",
            dhcp_hostname: Some("iPhone"),
            discovery: Some(&disc),
            override_cfg: None,
        });
        assert_eq!(r.name, "Travel-iPhone");
        assert_eq!(r.hostname.as_deref(), Some("iPhone"));
        assert_eq!(r.vendor.as_deref(), Some("Apple"));
        assert_eq!(r.model.as_deref(), Some("iPhone 16 Pro"));
        assert_eq!(r.category, ClientCategory::Phone);
        assert_eq!(r.icon, "iphone");
        assert!(r.mac_randomized);
        assert!(!r.custom_name);

        let ov = resolve_client_identity(ClientIdentityInput {
            interface: "ap0",
            mac: "b6:00:00:00:00:10",
            dhcp_hostname: Some("iPhone"),
            discovery: Some(&disc),
            override_cfg: Some(ClientOverrideInput {
                name: Some("My Phone"),
                category: Some(ClientCategory::Phone),
                icon: Some("smartphone"),
            }),
        });
        assert_eq!(ov.name, "My Phone");
        assert_eq!(ov.icon, "smartphone");
        assert!(ov.custom_name);
    }

    #[test]
    fn resolves_vendor_oui_netbios_and_preserves_specific_dhcp_names() {
        let sim = resolve_client_identity(ClientIdentityInput {
            interface: "ap0",
            mac: "02:00:00:00:00:10",
            dhcp_hostname: Some("SimClient-10"),
            discovery: None,
            override_cfg: None,
        });
        assert_eq!(sim.name, "SimClient-10");
        assert_eq!(sim.category, ClientCategory::Unknown);
        assert_eq!(sim.icon, "device");

        let nintendo = resolve_client_identity(ClientIdentityInput {
            interface: "ap0",
            mac: "7c:bb:8a:00:00:05",
            dhcp_hostname: None,
            discovery: None,
            override_cfg: None,
        });
        assert_eq!(nintendo.name, "Nintendo Device (00:05)");
        assert_eq!(nintendo.vendor.as_deref(), Some("Nintendo"));
        assert_eq!(nintendo.category, ClientCategory::Unknown);
        assert_eq!(nintendo.icon, "console");

        let apple_tv_disc = DiscoveredDevice {
            model_code: Some("AppleTV14,1".to_string()),
            vendor_hint: Some("Apple".to_string()),
            services: vec!["_airplay".to_string()],
            ..Default::default()
        };
        let apple_tv = resolve_client_identity(ClientIdentityInput {
            interface: "ap0",
            mac: "b6:00:00:00:00:22",
            dhcp_hostname: None,
            discovery: Some(&apple_tv_disc),
            override_cfg: None,
        });
        assert_eq!(apple_tv.vendor.as_deref(), Some("Apple"));
        assert_eq!(apple_tv.model.as_deref(), Some("Apple TV"));
        assert_eq!(apple_tv.category, ClientCategory::Unknown);
        assert_eq!(apple_tv.icon, "apple-tv");

        let usb = resolve_client_identity(ClientIdentityInput {
            interface: "rndis0",
            mac: "02:00:00:00:00:02",
            dhcp_hostname: Some("Field-Workstation-USB"),
            discovery: None,
            override_cfg: None,
        });
        assert_eq!(usb.name, "Field-Workstation-USB");
        assert_eq!(usb.category, ClientCategory::Laptop);
        assert_eq!(usb.icon, "laptop");
    }
}

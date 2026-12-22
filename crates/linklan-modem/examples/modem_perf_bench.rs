use std::hint::black_box;
use std::time::Instant;

use linklan_modem::ber::{
    encode_iccid_bcd, encode_tlv, extract_profiles, segment_bound_profile_package,
};
use linklan_modem::denylist::is_user_at_denylisted;
use linklan_modem::parser::{
    parse_cgcontrdp, parse_cops_scan, parse_ecell_full, parse_ecsq_with_rat, ActiveRat,
};
use linklan_modem::rf_parsers::parse_clmutt_thermal;

const ECSQ_SAMPLE: &str = "\
+ECSQ: 99,99,-85,0,0,-40,-380,4096,72,66\r\n\
+ECSQ: 99,99,-78,0,0,-36,-336,32768,96,41\r\n\
OK\r\n";

const ECELL_SAMPLE: &str = "\
+ECELL: 10,\
7,\"01A2B3C4\",\"00FF\",\"310\",\"260\",142,0,0,-372,-44,0,68,0,0,66786,\
7,\"FFFFFFFF\",\"FFFF\",\"310\",\"260\",143,0,0,-404,-52,0,48,0,0,66786,\
7,\"FFFFFFFF\",\"FFFF\",\"310\",\"260\",211,0,0,-420,-56,0,36,0,0,1000,\
7,\"FFFFFFFF\",\"FFFF\",\"310\",\"260\",212,0,0,-432,-60,0,28,0,0,1000,\
7,\"FFFFFFFF\",\"FFFF\",\"310\",\"260\",305,0,0,-448,-64,0,20,0,0,5110,\
11,\"02B3C4D5\",\"0100\",\"310\",\"260\",501,0,0,-340,-38,0,92,0,0,504990,\
11,\"FFFFFFFF\",\"FFFF\",\"310\",\"260\",502,0,0,-368,-46,0,76,0,0,504990,\
11,\"FFFFFFFF\",\"FFFF\",\"310\",\"260\",503,0,0,-396,-50,0,52,0,0,636666,\
11,\"FFFFFFFF\",\"FFFF\",\"310\",\"260\",504,0,0,-412,-54,0,40,0,0,636666,\
11,\"FFFFFFFF\",\"FFFF\",\"310\",\"260\",505,0,0,-428,-58,0,32,0,0,126000\r\n\
OK\r\n";

const COPS_SCAN_SAMPLE: &str = "\
+COPS: \
(2,\"T-Mobile\",\"T-Mobile\",\"310260\",13),\
(1,\"T-Mobile\",\"T-Mobile\",\"310260\",7),\
(1,\"AT&T\",\"AT&T\",\"310410\",13),\
(1,\"AT&T\",\"AT&T\",\"310410\",7),\
(3,\"Verizon\",\"VZW\",\"311480\",13),\
(3,\"Verizon\",\"VZW\",\"311480\",7),\
(1,\"Dish Wireless\",\"DISH\",\"313340\",11),\
(1,\"US Cellular\",\"USCC\",\"311580\",7),\
(3,\"FirstNet\",\"FirstNet\",\"313100\",7),\
(1,\"RoamNet, Inc.\",\"Roam\",\"310120\",7),\
(1,\"Carrier11\",\"C11\",\"310011\",11),\
(3,\"Carrier12\",\"C12\",\"310012\",2),\
,(0,1,2,3,4),(0,1,2)\r\n\
OK\r\n";

const CGCONTRDP_SAMPLE: &str = "\
+CGCONTRDP: 1,5,\"fast.t-mobile.com\",\"10.172.44.19\",\"10.172.44.1\",\"10.177.0.34\",\"10.177.0.210\"\r\n\
+CGCONTRDP: 2,6,\"fast.t-mobile.com\",\"38.7.251.148.10.20.30.40.0.0.0.0.0.0.0.1\",\"\",\"253.0.151.106.0.0.0.0.0.0.0.0.0.0.0.16\",\"253.0.151.106.0.0.0.0.0.0.0.0.0.0.0.17\"\r\n\
OK\r\n";

const AT_COMMANDS: &[&str] = &[
    "AT+ECSQ",
    "AT+ECELL",
    "AT+EGREG?",
    "AT+C5GREG?",
    "AT+COPS?",
    "AT+EPBSEH?",
    "AT+ECAINFO?",
    "AT+ELCE?",
    "AT+EGMC=0,\"endc_deactivation\"",
    "AT; +ECSQ; +ECELL",
    "at + egmr = 01 , 7 , \"12345\"",
    "AT; +CFUN = 1, 01",
    "AT+CGLA=1,10,\"80E2910000\"",
    "AT+CSQ",
    "AT+CGCONTRDP",
    "AT+E5GOPT?",
];

fn build_profiles_tlv() -> Vec<u8> {
    let mut a0_body = Vec::new();
    for i in 0..8u8 {
        let iccid = format!("898520001000000000{i}F");
        let bcd = encode_iccid_bcd(&iccid).unwrap();
        let mut e3 = encode_tlv(0x5A, &bcd);
        e3.extend_from_slice(&[0x9F, 0x81, 0x10, 0x04, 0xAA, 0xBB, 0xCC, 0xDD]);
        e3.extend_from_slice(&encode_tlv(0x90, format!("Travel {i}").as_bytes()));
        e3.extend_from_slice(&encode_tlv(0x91, format!("Carrier-{i}").as_bytes()));
        e3.extend_from_slice(&encode_tlv(0x92, format!("Profile-{i}").as_bytes()));
        e3.extend_from_slice(&encode_tlv(0x95, &[0x02]));
        e3.extend_from_slice(&encode_tlv(0x9F70, &[u8::from(i == 0)]));
        a0_body.extend_from_slice(&encode_tlv(0xE3, &e3));
    }
    encode_tlv(0xBF2D, &encode_tlv(0xA0, &a0_body))
}

fn build_bpp_tlv() -> Vec<u8> {
    let mut bpp_body = encode_tlv(0xBF23, &encode_tlv(0x80, &[0xAB; 64]));
    bpp_body.extend_from_slice(&encode_tlv(0xA0, &encode_tlv(0x87, &[0x11; 128])));
    let mut a1_body = Vec::new();
    for i in 0..8u8 {
        a1_body.extend_from_slice(&encode_tlv(0x88, &vec![i; 256]));
    }
    bpp_body.extend_from_slice(&encode_tlv(0xA1, &a1_body));
    bpp_body.extend_from_slice(&encode_tlv(0xA2, &encode_tlv(0x87, &[0x22; 128])));
    let mut a3_body = Vec::new();
    for i in 0..32u8 {
        a3_body.extend_from_slice(&encode_tlv(0x86, &vec![i; 1024]));
    }
    bpp_body.extend_from_slice(&encode_tlv(0xA3, &a3_body));
    encode_tlv(0xBF36, &bpp_body)
}

fn run_bench<F: FnMut() -> u64>(name: &str, iters: u64, mut f: F) {
    // Warmup
    let mut warm = 0u64;
    for _ in 0..(iters / 10).max(1) {
        warm = warm.wrapping_add(black_box(f()));
    }
    black_box(warm);

    let start = Instant::now();
    let mut acc = 0u64;
    for _ in 0..iters {
        acc = acc.wrapping_add(black_box(f()));
    }
    let elapsed = start.elapsed();
    let total_ns = elapsed.as_nanos() as u64;
    let ns_per_op = total_ns as f64 / iters as f64;
    println!("BENCH {name} iters={iters} total_ns={total_ns} ns_per_op={ns_per_op:.2} checksum={acc} errors=0");
}

fn main() {
    let profiles_tlv = build_profiles_tlv();
    let bpp_tlv = build_bpp_tlv();

    run_bench("modem_parse_ecsq", 100_000, || {
        let m = parse_ecsq_with_rat(black_box(ECSQ_SAMPLE), Some(ActiveRat::NrNsa));
        (m.rsrp.to_bits() ^ m.ca_summary.len() as u64) + m.nr_rsrp.unwrap_or(0) as u64
    });

    run_bench("modem_parse_ecell_full_10", 50_000, || {
        let r = parse_ecell_full(black_box(ECELL_SAMPLE));
        (r.cells.len() as u64)
            .wrapping_mul(31)
            .wrapping_add(r.summary.pci.unwrap_or(0) as u64)
            .wrapping_add(r.serving_plmn.as_deref().map_or(0, str::len) as u64)
    });

    run_bench("modem_parse_cops_scan_12", 50_000, || {
        let r = parse_cops_scan(black_box(COPS_SCAN_SAMPLE));
        r.iter().map(|n| n.mcc_mnc.len() as u64).sum()
    });

    run_bench("modem_parse_cgcontrdp", 100_000, || {
        let r = parse_cgcontrdp(black_box(CGCONTRDP_SAMPLE));
        r.iter()
            .map(|c| {
                u64::from(c.cid) + u64::from(c.local_ip.is_some()) + u64::from(c.dns1.is_some())
            })
            .sum()
    });

    run_bench("modem_denylist_16cmds", 100_000, || {
        let mut mask = 0u64;
        for (i, cmd) in AT_COMMANDS.iter().enumerate() {
            if is_user_at_denylisted(black_box(cmd)) {
                mask |= 1u64 << i;
            }
        }
        mask
    });

    run_bench("modem_parse_clmutt_thermal", 100_000, || {
        let t = parse_clmutt_thermal(
            black_box(Some("LTE: 2, NR: 3")),
            black_box(Some("0")),
            black_box(Some("off")),
            black_box(Some("LTE: 6 dB, 5G: 9 dB")),
            black_box(Some("1")),
        );
        u64::from(t.cooler_level_lte)
            + u64::from(t.cooler_level_nr) * 7
            + u64::from(t.tx_backoff_lte_db) * 13
            + u64::from(t.tx_backoff_nr_db) * 17
            + u64::from(t.pa_throttled)
    });

    run_bench("modem_ber_extract_profiles_8", 50_000, || {
        let p = extract_profiles(black_box(&profiles_tlv), 1).unwrap();
        p.iter()
            .map(|x| x.iccid.len() as u64 + x.service_provider_name.len() as u64)
            .sum()
    });

    run_bench("modem_ber_segment_bpp_36k", 10_000, || {
        let s = segment_bound_profile_package(black_box(&bpp_tlv)).unwrap();
        s.len() as u64
    });
}

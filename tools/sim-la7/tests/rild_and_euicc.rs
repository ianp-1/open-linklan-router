use std::sync::{Arc, Mutex};
use std::time::Duration;

use sim_la7::euicc::ber::{decode_be_u64, encode_der_uint};
use sim_la7::euicc::tlv::dispatch_es10x;
use sim_la7::euicc::{
    encode_iccid_bcd, encode_ppr_bitstring, encode_tlv, find_child_bytes, parse_tlv, CchoFormat,
    EuiccConfig, ProfileClass, VirtualEuicc,
};
use sim_la7::fixtures::Fixtures;
use sim_la7::rild::{encode_rild_frame, FakeRild, FaultConfig, RildState};
use sim_la7::shims::{execute_shim, install_shims};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

async fn send_at(stream: &mut UnixStream, cmd: &str) -> String {
    let frame = encode_rild_frame(cmd).expect("encode frame");
    stream.write_all(&frame).await.expect("write frame");
    stream.flush().await.expect("flush");
    read_until_terminator(stream).await
}

async fn read_until_terminator(stream: &mut UnixStream) -> String {
    let mut acc = Vec::new();
    let mut buf = [0u8; 256];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf))
            .await
            .expect("read timeout")
            .expect("read error");
        assert!(n > 0, "unexpected EOF while waiting for AT response");
        acc.extend_from_slice(&buf[..n]);
        let s = String::from_utf8_lossy(&acc);
        if s.ends_with("\r\nOK\r\n")
            || s.ends_with("\r\nERROR\r\n")
            || s.contains("\r\n+CME ERROR:") && s.ends_with("\r\n")
        {
            return s.to_string();
        }
    }
}

async fn send_es10x(stream: &mut UnixStream, ch: u8, tlv: &[u8]) -> Vec<u8> {
    let apdu = format!("80E29100{:02X}{}", tlv.len(), hex::encode_upper(tlv));
    let r = send_at(stream, &format!("AT+CGLA={ch},{},\"{apdu}\"", apdu.len())).await;
    if r.contains("\"9000\"") {
        return Vec::new();
    }
    assert!(r.contains("\"61"), "expected 61XX, got {r}");
    let mut out = Vec::new();
    loop {
        let g = send_at(stream, &format!("AT+CGLA={ch},10,\"00C0000000\"")).await;
        let hex_body = &g[g.find('"').unwrap() + 1..g.rfind('"').unwrap()];
        let sw = &hex_body[hex_body.len() - 4..];
        out.extend_from_slice(&hex::decode(&hex_body[..hex_body.len() - 4]).unwrap());
        if sw == "9000" {
            break;
        }
        assert!(sw.starts_with("61"), "unexpected SW in {hex_body}");
    }
    out
}

fn sample_bf38(tx: &[u8]) -> Vec<u8> {
    let mut body = encode_tlv(0x30, &encode_tlv(0x80, tx));
    body.extend_from_slice(&encode_tlv(0x5F37, b"SIG1"));
    body.extend_from_slice(&encode_tlv(0x04, &[0u8; 20]));
    body.extend_from_slice(&encode_tlv(0x30, b"CERT"));
    let mut dev = encode_tlv(0x80, &[0x35, 0x29, 0x06, 0x11]);
    dev.extend_from_slice(&encode_tlv(0xA1, &[]));
    body.extend_from_slice(&encode_tlv(0xA0, &encode_tlv(0xA1, &dev)));
    encode_tlv(0xBF38, &body)
}

fn assert_bf37_err(res: &[u8]) {
    let (tag, body, _) = parse_tlv(res).unwrap();
    assert_eq!(tag, 0xBF37);
    let bf27 = find_child_bytes(body, 0xBF27).unwrap();
    let a2 = find_child_bytes(bf27, 0xA2).unwrap();
    assert!(
        find_child_bytes(a2, 0xA1).is_some(),
        "expected A1 error in {res:X?}"
    );
    assert!(find_child_bytes(body, 0x5F37).is_some());
}

async fn spawn_rild(
    euicc_cfg: EuiccConfig,
    faults: FaultConfig,
    sim_slot: u8,
) -> (
    TempDir,
    std::path::PathBuf,
    Arc<Mutex<RildState>>,
    Arc<tokio::sync::Notify>,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let sock = dir.path().join("rild-atci.sock");
    let fixtures = Fixtures::bundled().expect("fixtures");
    let euicc = VirtualEuicc::new(euicc_cfg);
    let mut state = RildState::new(fixtures, euicc);
    state.set_sim_slot(sim_slot).expect("slot");
    state.faults = faults;
    let shared = Arc::new(Mutex::new(state));
    let rild = FakeRild::bind(&sock, Arc::clone(&shared)).expect("bind rild");
    let shutdown = rild.shutdown_handle();
    tokio::spawn(async move {
        let _ = rild.run().await;
    });
    (dir, sock, shared, shutdown)
}

#[tokio::test]
async fn rild_replays_all_slot1_fixtures_and_keeps_socket_open_on_invalid() {
    let (_dir, sock, shared, shutdown) =
        spawn_rild(EuiccConfig::default(), FaultConfig::default(), 1).await;
    let mut stream = UnixStream::connect(&sock).await.expect("connect");

    let fixtures = Fixtures::bundled().unwrap();
    for (cmd, expected) in &fixtures.rild.slot_1_active_sanitized.commands {
        let got = send_at(&mut stream, cmd).await;
        assert_eq!(&got, expected, "mismatch for {cmd}");
    }

    let cgcontrdp = send_at(&mut stream, "AT+CGCONTRDP").await;
    assert!(cgcontrdp.contains("203.0.113.11.32.1.13.184.0.0.0.0.0.0.0.1"));

    assert_eq!(
        send_at(&mut stream, "AT+INVALID?").await,
        "\r\n+CME ERROR: 100\r\n"
    );
    assert_eq!(send_at(&mut stream, "AT").await, "\r\nOK\r\n");

    assert_eq!(
        send_at(
            &mut stream,
            "AT+EPBSEH=\"00000002\",\"00000091\",\"0000000500000000\",\"000000010000000000000000\""
        )
        .await,
        "\r\nOK\r\n"
    );
    let epbseh_read = send_at(&mut stream, "AT+EPBSEH?").await;
    assert!(epbseh_read.contains("\"0000000500000000\""));
    assert!(epbseh_read.contains("\"080000D50000008000003000\""));
    let epbseh_caps = send_at(&mut stream, "AT+EPBSEH=?").await;
    assert_eq!(
        epbseh_caps,
        "\r\n+EPBSEH: \"00000002\",\"00000091\",\"880800D5000007A0\",\"080800D5000001A000003000\"\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+EPBSEH=\"00000002\"").await,
        "\r\n+CME ERROR: 50\r\n"
    );

    assert_eq!(
        send_at(&mut stream, "AT+EGMR=1,7,\"000000000000000\"").await,
        "\r\n+CME ERROR: 4\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+EUSBMODE=1").await,
        "\r\n+CME ERROR: 4\r\n"
    );
    assert_eq!(shared.lock().unwrap().denylist_hits.len(), 2);

    let mut bad_stream = UnixStream::connect(&sock).await.expect("connect");
    bad_stream.write_all(&0u32.to_be_bytes()).await.unwrap();
    let mut eof_buf = [0u8; 8];
    let n = bad_stream.read(&mut eof_buf).await.unwrap();
    assert_eq!(n, 0);

    shutdown.notify_waiters();
}

#[tokio::test]
async fn rild_slot0_and_fault_injections_work() {
    let (_dir, sock, shared, shutdown) = spawn_rild(
        EuiccConfig::default(),
        FaultConfig {
            partial_chunk_size: Some(3),
            interleave_urc: Some("+ECSQ: 19,55,-302,1,1,-42,-344,4096,23,28".to_string()),
            ..FaultConfig::default()
        },
        0,
    )
    .await;

    let mut stream = UnixStream::connect(&sock).await.expect("connect");
    let resp = send_at(&mut stream, "AT+ICCID").await;
    assert!(resp.starts_with("\r\n+ECSQ:"));
    assert!(resp.ends_with("\r\n+CME ERROR: 10\r\n"));

    {
        let mut g = shared.lock().unwrap();
        g.faults.interleave_urc = None;
        g.faults.partial_chunk_size = None;
        g.faults.response_delay_ms = 200;
    }
    stream
        .write_all(&encode_rild_frame("AT").unwrap())
        .await
        .unwrap();
    let mut tmp = [0u8; 16];
    let timed_out = tokio::time::timeout(Duration::from_millis(50), stream.read(&mut tmp)).await;
    assert!(timed_out.is_err());

    {
        let mut g = shared.lock().unwrap();
        g.faults.response_delay_ms = 0;
        g.faults.drop_after_n_commands = Some(1);
    }
    let mut s2 = UnixStream::connect(&sock).await.expect("connect s2");
    assert_eq!(send_at(&mut s2, "AT").await, "\r\nOK\r\n");
    let mut drop_buf = [0u8; 8];
    let closed = match s2.write_all(&encode_rild_frame("AT").unwrap()).await {
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            ) =>
        {
            true
        }
        Ok(_) => s2.read(&mut drop_buf).await.unwrap_or(0) == 0,
        Err(e) => panic!("unexpected error after stream drop: {e}"),
    };
    assert!(closed, "expected dropped stream after limit");

    shutdown.notify_waiters();
}

#[tokio::test]
async fn euicc_apdu_chaining_quirks_catbusy_and_nickname() {
    let cfg = EuiccConfig {
        ccho_format: CchoFormat::BareInt,
        cat_busy_count: 2,
        wrong_le_once: true,
        trigger_refresh_flag: true,
        ..EuiccConfig::default()
    };
    let (_dir, sock, _shared, shutdown) = spawn_rild(cfg, FaultConfig::default(), 1).await;
    let mut stream = UnixStream::connect(&sock).await.expect("connect");

    assert_eq!(
        send_at(&mut stream, "AT+CCHO=\"A0000005591010FFFFFFFF8900000100\"").await,
        "\r\n1\r\nOK\r\n"
    );

    let info1_cmd = "AT+CGLA=1,16,\"80E2910003BF2000\"";
    assert_eq!(
        send_at(&mut stream, info1_cmd).await,
        "\r\n+CGLA: 4,\"9300\"\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, info1_cmd).await,
        "\r\n+CGLA: 4,\"9300\"\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, info1_cmd).await,
        "\r\n+CGLA: 4,\"6126\"\r\n\r\nOK\r\n"
    );

    assert_eq!(
        send_at(&mut stream, "AT+CGLA=1,10,\"80C0000000\"").await,
        "\r\n+CGLA: 4,\"6982\"\r\n\r\nOK\r\n"
    );

    assert_eq!(
        send_at(&mut stream, "AT+CGLA=1,10,\"00C0000010\"").await,
        "\r\n+CGLA: 4,\"6C26\"\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+CGLA=1,10,\"00C0000026\"").await,
        "\r\n+CGLA: 80,\"BF202382020100810101A90C040A00000000000000000000AA0C040A000000000000000000009000\"\r\n\r\nOK\r\n"
    );

    let iccid_bcd = encode_iccid_bcd("8901000000000000000F").unwrap();
    let mut inner = encode_tlv(0x5A, &iccid_bcd);
    inner.extend_from_slice(&encode_tlv(0x90, b"TravelSIM"));
    let mut full_tlv = encode_tlv(0xBF29, &inner);
    full_tlv.resize(270, 0x00);
    let chunk1 = &full_tlv[..255];
    let chunk2 = &full_tlv[255..];

    let apdu1 = format!("80E21100FF{}", hex::encode_upper(chunk1));
    let apdu2 = format!("80E29101{:02X}{}", chunk2.len(), hex::encode_upper(chunk2));
    assert_eq!(
        send_at(
            &mut stream,
            &format!("AT+CGLA=1,{},\"{apdu1}\"", apdu1.len())
        )
        .await,
        "\r\n+CGLA: 4,\"9000\"\r\n\r\nOK\r\n"
    );
    let resp2 = send_at(
        &mut stream,
        &format!("AT+CGLA=1,{},\"{apdu2}\"", apdu2.len()),
    )
    .await;
    assert!(resp2.contains("\"61"));
    let get_nick = send_at(&mut stream, "AT+CGLA=1,10,\"00C0000000\"").await;
    assert!(get_nick.contains("BF29038001009000"));

    assert_eq!(send_at(&mut stream, "AT+CCHC=1").await, "\r\nOK\r\n");
    assert_eq!(
        send_at(&mut stream, "AT+CCHC=1").await,
        "\r\n+CME ERROR: 100\r\n"
    );

    shutdown.notify_waiters();
}

#[tokio::test]
async fn euicc_prefixed_ccho_format_supported() {
    let cfg = EuiccConfig {
        ccho_format: CchoFormat::Prefixed,
        ..EuiccConfig::default()
    };
    let (_dir, sock, _shared, shutdown) = spawn_rild(cfg, FaultConfig::default(), 1).await;
    let mut stream = UnixStream::connect(&sock).await.expect("connect");
    assert_eq!(
        send_at(&mut stream, "AT+CCHO=\"A0000005591010FFFFFFFF8900000100\"").await,
        "\r\n+CCHO: 1\r\n\r\nOK\r\n"
    );
    shutdown.notify_waiters();
}

#[tokio::test]
async fn euicc_sgp22_bcd_iccid_profile_class_and_strict_bpp_parsing() {
    let (_dir, sock, shared, shutdown) =
        spawn_rild(EuiccConfig::default(), FaultConfig::default(), 1).await;
    let mut stream = UnixStream::connect(&sock).await.unwrap();
    assert_eq!(
        send_at(&mut stream, "AT+CCHO=\"A0000005591010FFFFFFFF8900000100\"").await,
        "\r\n1\r\nOK\r\n"
    );

    let list_tlv = send_es10x(&mut stream, 1, &encode_tlv(0xBF2D, &[])).await;
    let (tag, body, _) = parse_tlv(&list_tlv).unwrap();
    assert_eq!(tag, 0xBF2D);
    let a0 = find_child_bytes(body, 0xA0).unwrap();
    let e3 = find_child_bytes(a0, 0xE3).unwrap();
    assert_eq!(
        find_child_bytes(e3, 0x5A).unwrap(),
        &[0x98, 0x10, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF0]
    );
    assert_eq!(find_child_bytes(e3, 0x95).unwrap(), &[0x02]);

    let ascii_iccid = encode_tlv(0x5A, b"8901000000000000000F");
    for tag in [0xBF29u16, 0xBF31, 0xBF32, 0xBF33] {
        let mut req = ascii_iccid.clone();
        if tag == 0xBF29 {
            req.extend_from_slice(&encode_tlv(0x90, b"BadAscii"));
        }
        let res = send_es10x(&mut stream, 1, &encode_tlv(tag, &req)).await;
        assert_eq!(res, encode_tlv(tag, &[0x80, 0x01, 0x01]), "tag {tag:X}");
    }

    send_es10x(&mut stream, 1, &encode_tlv(0xBF2E, &[])).await;
    let bad_bf38 = send_es10x(
        &mut stream,
        1,
        &encode_tlv(0xBF38, &encode_tlv(0x80, b"TX")),
    )
    .await;
    assert!(find_child_bytes(parse_tlv(&bad_bf38).unwrap().1, 0xA1).is_some());
    // Missing serverCertificate (only 4 items) and missing A1/TAC must fail BF38.
    let mut no_cert = encode_tlv(0x30, &encode_tlv(0x80, b"TX"));
    no_cert.extend_from_slice(&encode_tlv(0x5F37, b"SIG1"));
    no_cert.extend_from_slice(&encode_tlv(0x04, &[0u8; 20]));
    no_cert.extend_from_slice(&encode_tlv(
        0xA0,
        &encode_tlv(0xA1, &encode_tlv(0x80, &[1, 2])),
    ));
    let bad_no_cert = send_es10x(&mut stream, 1, &encode_tlv(0xBF38, &no_cert)).await;
    assert!(find_child_bytes(parse_tlv(&bad_no_cert).unwrap().1, 0xA1).is_some());
    let ok_bf38 = send_es10x(&mut stream, 1, &sample_bf38(b"TX")).await;
    assert!(find_child_bytes(parse_tlv(&ok_bf38).unwrap().1, 0xA0).is_some());
    for bad_bpp in [
        encode_tlv(0xBF36, b"{\"iccid\":\"8901000000000000001F\"}"),
        encode_tlv(0xBF36, &[0xA1, 0x10, 0x5A]),
        encode_tlv(0xBF36, &encode_tlv(0xA1, &encode_tlv(0x91, b"NoIccid"))),
        encode_tlv(0xBF36, &encode_tlv(0xA1, &ascii_iccid)),
    ] {
        let res = send_es10x(&mut stream, 1, &bad_bpp).await;
        assert_bf37_err(&res);
    }
    {
        let st = shared.lock().unwrap().euicc.state.clone();
        let g = st.lock().unwrap();
        assert_eq!(g.profiles.len(), 1);
        assert!(!g.profiles.iter().any(|p| p.iccid == "8901000000000000001F"));
        assert!(g.session.is_some());
        assert!(g.notifications.is_empty());
        assert!(!g.refresh_flag_pending);
    }

    let second_bcd = encode_iccid_bcd("8901000000000000002F").unwrap();
    let mut seq88 = encode_tlv(0x5A, &second_bcd);
    seq88.extend_from_slice(&encode_tlv(0x91, b"SecondCarrier"));
    let load_ok = send_es10x(
        &mut stream,
        1,
        &encode_tlv(0xBF36, &encode_tlv(0xA1, &seq88)),
    )
    .await;
    let load_bf27 = find_child_bytes(parse_tlv(&load_ok).unwrap().1, 0xBF27).unwrap();
    let load_a2 = find_child_bytes(load_bf27, 0xA2).unwrap();
    assert!(find_child_bytes(load_a2, 0xA0).is_some());
    assert_eq!(
        shared.lock().unwrap().euicc.state.lock().unwrap().profiles[1].profile_class,
        ProfileClass::Operational
    );
    assert_eq!(
        ProfileClass::from_bytes(&[0x00]).unwrap().as_str(),
        "testing"
    );
    assert_eq!(
        ProfileClass::from_bytes(&[0x01]).unwrap().as_str(),
        "provisioning"
    );
    assert_eq!(
        ProfileClass::from_bytes(&[0x02]).unwrap().as_str(),
        "operational"
    );
    assert!(decode_be_u64(&[]).is_err());
    assert!(decode_be_u64(&[1u8; 9]).is_err());
    assert_eq!(decode_be_u64(&[0x01, 0x02]).unwrap(), 0x0102);
    assert_eq!(encode_der_uint(128), vec![0x00, 0x80]);

    let bcd_no_f = encode_iccid_bcd("8901000000000000002").unwrap();
    let mut nick_req = encode_tlv(0x5A, &bcd_no_f);
    nick_req.extend_from_slice(&encode_tlv(0x90, b"Secondary"));
    assert_eq!(
        send_es10x(&mut stream, 1, &encode_tlv(0xBF29, &nick_req)).await,
        encode_tlv(0xBF29, &[0x80, 0x01, 0x00])
    );
    let mut en_dis = encode_tlv(0xA0, &encode_tlv(0x5A, &second_bcd));
    en_dis.extend_from_slice(&encode_tlv(0x81, &[0xFF]));
    for op_tag in [0xBF31u16, 0xBF32] {
        assert_eq!(
            send_es10x(&mut stream, 1, &encode_tlv(op_tag, &en_dis)).await,
            encode_tlv(op_tag, &[0x80, 0x01, 0x00])
        );
    }
    // Re-enable before testing delete-enabled check (error 2), then disable & delete (0).
    assert_eq!(
        send_es10x(&mut stream, 1, &encode_tlv(0xBF31, &en_dis)).await,
        encode_tlv(0xBF31, &[0x80, 0x01, 0x00])
    );
    assert_eq!(
        send_es10x(
            &mut stream,
            1,
            &encode_tlv(0xBF33, &encode_tlv(0x5A, &second_bcd))
        )
        .await,
        encode_tlv(0xBF33, &[0x80, 0x01, 0x02])
    );
    assert_eq!(
        send_es10x(&mut stream, 1, &encode_tlv(0xBF32, &en_dis)).await,
        encode_tlv(0xBF32, &[0x80, 0x01, 0x00])
    );
    assert_eq!(
        send_es10x(
            &mut stream,
            1,
            &encode_tlv(0xBF33, &encode_tlv(0x5A, &second_bcd))
        )
        .await,
        encode_tlv(0xBF33, &[0x80, 0x01, 0x00])
    );

    // Early BF37 error on malformed intermediate multi-segment BPP + seq>=128 DER round-trip.
    let mut seg1_body = encode_tlv(0xBF23, &encode_tlv(0x80, b"TX"));
    seg1_body.extend_from_slice(&encode_tlv(0xA0, &encode_tlv(0x87, b"K")));
    seg1_body.extend_from_slice(&encode_tlv(
        0xA1,
        &encode_tlv(0x88, &encode_tlv(0x5A, &second_bcd)),
    ));
    let full_bpp = encode_tlv(0xBF36, &seg1_body);
    let (_, _, tail) = sim_la7::euicc::ber::parse_tlv_header(&full_bpp).unwrap();
    let hdr = &full_bpp[..full_bpp.len() - tail.len()];
    let bf23 = encode_tlv(0xBF23, &encode_tlv(0x80, b"TX"));
    assert!(send_es10x(&mut stream, 1, &[hdr, &bf23].concat())
        .await
        .is_empty());
    assert_bf37_err(&send_es10x(&mut stream, 1, &encode_tlv(0x99, b"BAD")).await);
    assert_eq!(encode_ppr_bitstring(&["ppr2".into()]), Some([0x05, 0x20]));
    {
        let st = shared.lock().unwrap().euicc.state.clone();
        let mut g = st.lock().unwrap();
        g.next_seq = 128;
        for _ in 0..4 {
            let s = g.push_notification(
                sim_la7::euicc::NotificationOp::Delete,
                "8901000000000000000F",
            );
            g.mark_notification_acked(s);
        }
    }
    let big_bf2b = send_es10x(&mut stream, 1, &encode_tlv(0xBF2B, &[])).await;
    assert!(
        big_bf2b.len() > 256,
        "expected multi-chunk 61XX/00C0 response, got {}",
        big_bf2b.len()
    );
    let rm128 = send_es10x(
        &mut stream,
        1,
        &encode_tlv(0xBF30, &encode_tlv(0x80, &encode_der_uint(128))),
    )
    .await;
    assert_eq!(rm128, encode_tlv(0xBF30, &[0x80, 0x01, 0x00]));

    shutdown.notify_waiters();
}

#[tokio::test]
async fn rild_syncs_sim_slot_consistently_with_shims_sidecar() {
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("rild.sock");
    let bin_dir = dir.path().join("bin");
    let state_file = dir.path().join("shims.json");
    let fixtures = Fixtures::bundled().unwrap();

    install_shims(
        &bin_dir,
        &state_file,
        &std::path::PathBuf::from(env!("CARGO_BIN_EXE_sim-la7")),
        &fixtures,
        true,
    )
    .unwrap();

    let euicc = VirtualEuicc::new(EuiccConfig::default());
    let mut rild_state = RildState::new(fixtures, euicc);
    rild_state.attach_shim_state(state_file.clone());
    assert_eq!(rild_state.sim_slot, 0);

    let rild = FakeRild::bind(&sock, Arc::new(Mutex::new(rild_state))).unwrap();
    let shutdown = rild.shutdown_handle();
    tokio::spawn(async move {
        let _ = rild.run().await;
    });

    let mut stream = UnixStream::connect(&sock).await.unwrap();
    assert_eq!(
        send_at(&mut stream, "AT+ICCID").await,
        "\r\n+CME ERROR: 10\r\n"
    );

    execute_shim(
        "setprop",
        &["persist.vendor.service.atci.sim".into(), "1".into()],
        &state_file,
    )
    .unwrap();
    assert_eq!(
        send_at(&mut stream, "AT+ICCID").await,
        "\r\n+ICCID: 8901000000000000000F\r\n\r\nOK\r\n"
    );

    execute_shim(
        "setprop",
        &["persist.vendor.service.atci.sim".into(), "0".into()],
        &state_file,
    )
    .unwrap();
    assert_eq!(
        send_at(&mut stream, "AT+ICCID").await,
        "\r\n+CME ERROR: 10\r\n"
    );

    shutdown.notify_waiters();
}

#[tokio::test]
async fn rild_honors_fixtures_dir_overrides_and_euicc_rejects_bad_hex() {
    let dir = tempfile::tempdir().unwrap();
    let fdir = dir.path().join("fixtures");
    std::fs::create_dir_all(&fdir).unwrap();
    std::fs::write(
        fdir.join("rild-atci.json"),
        serde_json::to_string(&serde_json::json!({
            "framing": { "active_slot_index": 1 },
            "slot_0_empty": { "commands": { "AT": "\r\nOK\r\n" } },
            "slot_1_active_sanitized": {
                "commands": {
                    "AT+CFUN?": "\r\n+CFUN: 4\r\n\r\nOK\r\n",
                    "AT+E5GOPT?": "\r\n+E5GOPT: 3\r\n\r\nOK\r\n",
                    "AT+EMMCHLCK?": "\r\n+EMMCHLCK: 1,7,0,300,42,3\r\n\r\nOK\r\n",
                    "AT+EPBSEH=?": "\r\n+EPBSEH: \"01\",\"02\",\"03\",\"04\"\r\n\r\nOK\r\n",
                    "AT+EPBSEH?": "\r\n+EPBSEH: \"01\",\"02\",\"03\",\"04\",\"05\"\r\n\r\nOK\r\n",
                    "AT+COPS=?": "\r\n+COPS: (2,\"CustomNet\",\"CST\",\"00109\",13)\r\n\r\nOK\r\n",
                    "AT+CUSD=1,\"*100#\",15": "\r\n+CUSD: 0,\"Custom: 99.00\",15\r\n\r\nOK\r\n"
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        fdir.join("sysfs-snapshot.json"),
        include_str!("../fixtures/sysfs-snapshot.json"),
    )
    .unwrap();
    std::fs::write(
        fdir.join("network-snapshot.json"),
        include_str!("../fixtures/network-snapshot.json"),
    )
    .unwrap();
    std::fs::write(
        fdir.join("android-env.json"),
        include_str!("../fixtures/android-env.json"),
    )
    .unwrap();

    let custom = Fixtures::load_from_dir(&fdir).unwrap();
    let sock = dir.path().join("rild.sock");
    let valid_euicc = VirtualEuicc::new(EuiccConfig::default());
    {
        let mut g = valid_euicc.state.lock().unwrap();
        let empty_bf3e = dispatch_es10x(&mut g, &encode_tlv(0xBF3E, &[]));
        assert_eq!(empty_bf3e, encode_tlv(0xBF7F, &[0x80, 0x01, 0x01]));
        let with_5c_5a = dispatch_es10x(&mut g, &encode_tlv(0xBF3E, &encode_tlv(0x5C, &[0x5A])));
        assert_ne!(with_5c_5a, encode_tlv(0xBF7F, &[0x80, 0x01, 0x01]));
        let with_5c_empty = dispatch_es10x(&mut g, &encode_tlv(0xBF3E, &encode_tlv(0x5C, &[])));
        assert_eq!(with_5c_empty, with_5c_5a);
    }

    let euicc = VirtualEuicc::new(EuiccConfig {
        eid_hex: "not-hex".into(),
        info1_hex: "zzzz".into(),
        ..EuiccConfig::default()
    });
    {
        let mut g = euicc.state.lock().unwrap();
        let bad_info1 = dispatch_es10x(&mut g, &encode_tlv(0xBF20, &[]));
        assert_eq!(bad_info1, encode_tlv(0xBF7F, &[0x80, 0x01, 0x01]));
        let bad_eid = dispatch_es10x(&mut g, &encode_tlv(0xBF3E, &encode_tlv(0x5C, &[0x5A])));
        assert_eq!(bad_eid, encode_tlv(0xBF7F, &[0x80, 0x01, 0x01]));
    }

    let rild_state = Arc::new(Mutex::new(RildState::new(custom, euicc)));
    let rild = FakeRild::bind(&sock, rild_state).unwrap();
    let shutdown = rild.shutdown_handle();
    tokio::spawn(async move {
        let _ = rild.run().await;
    });

    let mut stream = UnixStream::connect(&sock).await.unwrap();
    assert_eq!(
        send_at(&mut stream, "AT+CFUN?").await,
        "\r\n+CFUN: 4\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+E5GOPT?").await,
        "\r\n+E5GOPT: 3\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+EMMCHLCK?").await,
        "\r\n+EMMCHLCK: 1,7,0,300,42,3\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+EPBSEH=?").await,
        "\r\n+EPBSEH: \"01\",\"02\",\"03\",\"04\"\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+EPBSEH?").await,
        "\r\n+EPBSEH: \"01\",\"02\",\"03\",\"04\",\"05\"\r\n\r\nOK\r\n"
    );
    assert!(send_at(&mut stream, "AT+COPS=?")
        .await
        .contains("CustomNet"));
    assert!(send_at(&mut stream, "AT+CUSD=1,\"*100#\",15")
        .await
        .contains("Custom: 99.00"));

    shutdown.notify_waiters();
}

#[tokio::test]
async fn rild_supports_rf_diagnostics_ca_and_endc_toggle_commands() {
    let (_dir, sock, _shared, shutdown) =
        spawn_rild(EuiccConfig::default(), FaultConfig::default(), 1).await;
    let mut stream = UnixStream::connect(&sock).await.expect("connect");

    assert_eq!(
        send_at(&mut stream, "AT+ECAINFO?").await,
        "\r\n+ECAINFO: 0,100,200,0,0,0\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+ECASW?").await,
        "\r\n+ECASW: 1\r\n\r\nOK\r\n"
    );
    assert_eq!(send_at(&mut stream, "AT+ECASW=0").await, "\r\nOK\r\n");
    assert_eq!(
        send_at(&mut stream, "AT+ECASW?").await,
        "\r\n+ECASW: 0\r\n\r\nOK\r\n"
    );
    assert_eq!(send_at(&mut stream, "AT+ECASW=1").await, "\r\nOK\r\n");
    assert_eq!(
        send_at(&mut stream, "AT+ELCE?").await,
        "\r\n+ELCE: 0\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+EGMC=0,\"endc_deactivation\"").await,
        "\r\n+EGMC: \"endc_deactivation\",0,0\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+EGMC=1,\"endc_deactivation\",1,0").await,
        "\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+EGMC=0,\"endc_deactivation\"").await,
        "\r\n+EGMC: \"endc_deactivation\",1,0\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+EGMC=1,\"endc_deactivation\",0,0").await,
        "\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+EGMC=1,\"endc_deactivation\",2,0").await,
        "\r\n+CME ERROR: 50\r\n"
    );
    assert!(send_at(&mut stream, "AT+ECELL")
        .await
        .contains("+ECELL: 3,"));

    shutdown.notify_waiters();
}

#[tokio::test]
async fn rild_enforces_clean_room_mtk_atci_esim_and_hex_rules() {
    use sim_la7::rild_signal::{
        decode_e5gopt_mode, format_custom_c5greg, format_custom_ecsq, format_custom_egreg,
        SignalState, E5GOPT_MODE_LTE_ONLY, E5GOPT_MODE_NSA_ONLY, E5GOPT_MODE_SA_NSA,
        E5GOPT_MODE_SA_ONLY, EACT_LTE_CA, EACT_LTE_PRIMARY, EACT_NR_NSA, EACT_NR_SA,
    };

    let (_dir, sock, shared, shutdown) =
        spawn_rild(EuiccConfig::default(), FaultConfig::default(), 1).await;
    let mut stream = UnixStream::connect(&sock).await.expect("connect");

    // AT%EURC special framework command returns raw ERROR (not +CME ERROR) on invalid arg.
    assert_eq!(send_at(&mut stream, "AT%EURC=1").await, "\r\nOK\r\n");
    assert!(shared.lock().unwrap().eurc_enabled);
    assert_eq!(send_at(&mut stream, "AT%EURC=0").await, "\r\nOK\r\n");
    assert!(!shared.lock().unwrap().eurc_enabled);
    assert_eq!(send_at(&mut stream, "AT%EURC=2").await, "\r\nERROR\r\n");
    assert_eq!(send_at(&mut stream, "ATV0").await, "\r\nOK\r\n");
    assert!(shared.lock().unwrap().numeric_response);
    assert_eq!(send_at(&mut stream, "ATV1").await, "\r\nOK\r\n");
    assert!(!shared.lock().unwrap().numeric_response);

    // AT+EPBSEH accepts lowercase %08x hex (OEM BandSelect parity) and rejects non-hex/unquoted.
    assert_eq!(
        send_at(
            &mut stream,
            "AT+EPBSEH=\"00000002\",\"00000091\",\"0000000a00000000\",\"0000000b000000000000000c\""
        )
        .await,
        "\r\nOK\r\n"
    );
    for bad_epbseh in [
        "AT+EPBSEH=00000002,00000091,00000005,00000001",
        "AT+EPBSEH=\"00000002\",\"00000091\",\"ZZZZ\",\"00000001\"",
        "AT+EPBSEH=\"\",\"00000091\",\"00000005\",\"00000001\"",
    ] {
        assert_eq!(
            send_at(&mut stream, bad_epbseh).await,
            "\r\n+CME ERROR: 50\r\n",
            "cmd={bad_epbseh}"
        );
    }

    // eSIM/SIM slot management commands on slot 1 (active).
    assert_eq!(
        send_at(&mut stream, "AT+ICCID?").await,
        "\r\n+ICCID: 8901000000000000000F\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+ESIMS").await,
        "\r\n+ESIMS: 1,2\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+ESIMS=1").await,
        "\r\n+ESIMS: 1,2\r\n\r\nOK\r\n"
    );
    assert_eq!(send_at(&mut stream, "AT+ESIMPOWER=0").await, "\r\nOK\r\n");
    assert_eq!(
        send_at(&mut stream, "AT+ESIMPOWER?").await,
        "\r\n+ESIMPOWER: 0\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+ESIMPOWER=2").await,
        "\r\n+CME ERROR: 50\r\n"
    );
    assert_eq!(send_at(&mut stream, "AT+ESIMPOWER=1").await, "\r\nOK\r\n");
    assert_eq!(
        send_at(&mut stream, "AT+ESIMMAP").await,
        "\r\n+ESIMMAP: 1\r\n\r\nOK\r\n"
    );
    assert_eq!(send_at(&mut stream, "AT+ESIMMAP=2").await, "\r\nOK\r\n");
    assert_eq!(
        send_at(&mut stream, "AT+ESIMMAP?").await,
        "\r\n+ESIMMAP: 2\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+ESIMMAP=4").await,
        "\r\n+CME ERROR: 50\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+ESIMAPP=1,0").await,
        "\r\n+ESIMAPP: 1,1\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+ESIMAPP=9,0").await,
        "\r\n+CME ERROR: 50\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+ECGLA=?").await,
        "\r\n+ECGLA: 0\r\n\r\nOK\r\n"
    );

    // AT+CCHO unknown AID (CME 22), channel exhaustion (CME 21), AT+CCHC=0 forbidden (CME 100),
    // and lowercase hex AT+CGLA parity.
    assert_eq!(
        send_at(&mut stream, "AT+CCHO=\"A000000000000000\"").await,
        "\r\n+CME ERROR: 22\r\n"
    );
    for ch in 1..=4 {
        assert_eq!(
            send_at(&mut stream, "AT+CCHO=\"A0000005591010FFFFFFFF8900000100\"").await,
            format!("\r\n{ch}\r\nOK\r\n")
        );
    }
    assert_eq!(
        send_at(&mut stream, "AT+CCHO=\"A0000005591010FFFFFFFF8900000100\"").await,
        "\r\n+CME ERROR: 21\r\n"
    );
    assert!(send_at(&mut stream, "AT+CGLA=1,16,\"80e2910003bf2000\"")
        .await
        .contains("+CGLA: 4,\"61"));
    assert_eq!(
        send_at(&mut stream, "AT+CGLA=1,16,\"80e2910003bf2000\"").await,
        "\r\n+CGLA: 4,\"6126\"\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+CGLA=1,10,\"80e29100\"").await,
        "\r\n+CME ERROR: 100\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+CCHC=0").await,
        "\r\n+CME ERROR: 100\r\n"
    );
    for ch in 1..=4 {
        assert_eq!(
            send_at(&mut stream, &format!("AT+CCHC={ch}")).await,
            "\r\nOK\r\n"
        );
    }

    // Slot 0 returns SIM not inserted (CME 10) and +ESIMS: 0,0.
    shared.lock().unwrap().set_sim_slot(0).unwrap();
    assert_eq!(
        send_at(&mut stream, "AT+ICCID?").await,
        "\r\n+CME ERROR: 10\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+ESIMS").await,
        "\r\n+ESIMS: 0,0\r\n\r\nOK\r\n"
    );
    assert_eq!(
        send_at(&mut stream, "AT+ESIMAPP=1,0").await,
        "\r\n+CME ERROR: 10\r\n"
    );
    assert_eq!(send_at(&mut stream, "AT%EURC=1").await, "\r\nOK\r\n");

    // OEM AT+E5GOPT bitmask (bit1=SA, bit2=NSA) and eAct signal formatting.
    assert_eq!(
        decode_e5gopt_mode(E5GOPT_MODE_LTE_ONLY),
        Some(("LTE_ONLY", false, false))
    );
    assert_eq!(
        decode_e5gopt_mode(E5GOPT_MODE_SA_ONLY),
        Some(("SA_ONLY", true, false))
    );
    assert_eq!(
        decode_e5gopt_mode(E5GOPT_MODE_NSA_ONLY),
        Some(("NSA_ONLY", false, true))
    );
    assert_eq!(
        decode_e5gopt_mode(E5GOPT_MODE_SA_NSA),
        Some(("SA_NSA", true, true))
    );
    for invalid in [0u8, 2, 4, 6, 8] {
        assert_eq!(decode_e5gopt_mode(invalid), None, "val={invalid}");
    }

    let lte = SignalState {
        rat: "LTE".to_string(),
        ..SignalState::default()
    };
    assert!(format_custom_ecsq(&lte).contains(&format!(",{EACT_LTE_PRIMARY},")));
    assert!(format_custom_egreg(&lte).contains(&format!(",{EACT_LTE_CA},")));
    assert_eq!(format_custom_c5greg(&lte), "\r\n+C5GREG: 0\r\n\r\nOK\r\n");

    let nsa = SignalState {
        rat: "5G NSA".to_string(),
        ..SignalState::default()
    };
    assert!(format_custom_egreg(&nsa).contains(&format!(",{EACT_NR_NSA},")));
    assert_eq!(format_custom_c5greg(&nsa), "\r\n+C5GREG: 0\r\n\r\nOK\r\n");

    let sa = SignalState {
        rat: "5G SA".to_string(),
        ..SignalState::default()
    };
    assert!(format_custom_ecsq(&sa).contains(&format!(",{EACT_NR_SA},")));
    assert!(format_custom_egreg(&sa).contains(&format!(",{EACT_NR_SA},")));
    assert!(format_custom_c5greg(&sa).contains("+C5GREG: 2,1,"));

    // Verify clean-room kted /data/skte and MTK AT contract metadata in fixture JSON.
    let raw_fixture: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/rild-atci.json")).expect("valid json");
    assert_eq!(raw_fixture["kted_contract"]["socket_path"], "/data/skte");
    assert_eq!(raw_fixture["kted_contract"]["mode_octal"], "0664");
    assert_eq!(raw_fixture["kted_contract"]["binder_uid_gate"], 1000);
    assert!(
        raw_fixture["kted_contract"]["ktecmdexec"]["flags"]["-wifipa="]
            .as_str()
            .unwrap()
            .contains("PROHIBITED")
    );
    assert_eq!(
        raw_fixture["mtk_at_contracts"]["e5gopt_bitmask"]["modes"]["3"]["label"],
        "SA_ONLY"
    );
    assert_eq!(
        raw_fixture["mtk_at_contracts"]["e5gopt_bitmask"]["modes"]["5"]["label"],
        "NSA_ONLY"
    );

    shutdown.notify_waiters();
}

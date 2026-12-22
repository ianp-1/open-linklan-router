use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use base64::Engine;
use reqwest::Certificate;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sim_la7::euicc::ber::{parse_tlv_header, strip_ascii_ws};
use sim_la7::euicc::{
    decode_ppr_bitstring, encode_der_uint, encode_iccid_bcd, encode_tlv, find_child_bytes,
    parse_tlv, parse_tlv_sequence, EuiccConfig, NotificationOp, VirtualEuicc,
};
use sim_la7::fixtures::Fixtures;
use sim_la7::rild::{encode_rild_frame, FakeRild, RildState};
use sim_la7::smdp::{ActivationCodeState, MockSmdp, SmdpAppState, SmdpConfig};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

const ADMIN_PROTO: &str = "gsma/rsp/v2.2.2";
const USER_AGENT: &str = "gsma-rsp-lpad";

async fn send_at(stream: &mut UnixStream, cmd: &str) -> String {
    stream
        .write_all(&encode_rild_frame(cmd).unwrap())
        .await
        .unwrap();
    stream.flush().await.unwrap();
    let mut acc = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(3), stream.read(&mut buf))
            .await
            .unwrap()
            .unwrap();
        assert!(n > 0);
        acc.extend_from_slice(&buf[..n]);
        let s = String::from_utf8_lossy(&acc);
        if s.ends_with("\r\nOK\r\n") || s.contains("\r\n+CME ERROR:") && s.ends_with("\r\n") {
            return s.to_string();
        }
    }
}

async fn send_es10x_raw(stream: &mut UnixStream, ch: u8, payload: &[u8]) -> (String, Vec<u8>) {
    let mut off = 0;
    let mut last_resp = String::new();
    while off < payload.len() {
        let end = (off + 255).min(payload.len());
        let chunk = &payload[off..end];
        let p1 = if end < payload.len() { 0x11 } else { 0x91 };
        let apdu = format!(
            "80E2{p1:02X}00{:02X}{}",
            chunk.len(),
            hex::encode_upper(chunk)
        );
        last_resp = send_at(stream, &format!("AT+CGLA={ch},{},\"{apdu}\"", apdu.len())).await;
        if end < payload.len() {
            assert!(
                last_resp.contains("\"9000\""),
                "expected 9000, got {last_resp}"
            );
        }
        off = end;
    }
    if last_resp.contains("\"9000\"") {
        return (last_resp, Vec::new());
    }
    assert!(last_resp.contains("\"61"), "expected 61XX, got {last_resp}");
    let mut body = Vec::new();
    loop {
        let g = send_at(stream, &format!("AT+CGLA={ch},10,\"00C0000000\"")).await;
        let hex_body = &g[g.find('"').unwrap() + 1..g.rfind('"').unwrap()];
        let sw = &hex_body[hex_body.len() - 4..];
        body.extend_from_slice(&hex::decode(&hex_body[..hex_body.len() - 4]).unwrap());
        if sw == "9000" {
            break;
        }
        assert!(sw.starts_with("61"), "unexpected SW in {hex_body}");
    }
    (last_resp, body)
}

async fn send_es10x(stream: &mut UnixStream, ch: u8, tlv: &[u8]) -> Vec<u8> {
    send_es10x_raw(stream, ch, tlv).await.1
}

async fn post_es9(client: &reqwest::Client, url: &str, body: &Value) -> reqwest::Response {
    client
        .post(url)
        .header("X-Admin-Protocol", ADMIN_PROTO)
        .header("User-Agent", USER_AGENT)
        .json(body)
        .send()
        .await
        .unwrap()
}

fn build_bf38_req(init: &Value, matching_id: Option<&str>) -> Vec<u8> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut body = b64
        .decode(strip_ascii_ws(init["serverSigned1"].as_str().unwrap()))
        .unwrap();
    body.extend(
        b64.decode(strip_ascii_ws(init["serverSignature1"].as_str().unwrap()))
            .unwrap(),
    );
    body.extend(
        b64.decode(strip_ascii_ws(
            init["euiccCiPKIdToBeUsed"].as_str().unwrap(),
        ))
        .unwrap(),
    );
    body.extend(
        b64.decode(strip_ascii_ws(init["serverCertificate"].as_str().unwrap()))
            .unwrap(),
    );
    let mut ctx = Vec::new();
    if let Some(mid) = matching_id.filter(|s| !s.is_empty()) {
        ctx.extend_from_slice(&encode_tlv(0x80, mid.as_bytes()));
    }
    let mut dev = encode_tlv(0x80, &[0x35, 0x29, 0x06, 0x11]);
    dev.extend_from_slice(&encode_tlv(0xA1, &[]));
    ctx.extend_from_slice(&encode_tlv(0xA1, &dev));
    body.extend_from_slice(&encode_tlv(0xA0, &ctx));
    encode_tlv(0xBF38, &body)
}

fn build_bf21_req(auth: &Value, hash_cc: Option<(u16, &[u8])>) -> Vec<u8> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut body = b64
        .decode(strip_ascii_ws(auth["smdpSigned2"].as_str().unwrap()))
        .unwrap();
    body.extend(
        b64.decode(strip_ascii_ws(auth["smdpSignature2"].as_str().unwrap()))
            .unwrap(),
    );
    if let Some((tag, h)) = hash_cc {
        body.extend_from_slice(&encode_tlv(tag, h));
    }
    body.extend(
        b64.decode(strip_ascii_ws(auth["smdpCertificate"].as_str().unwrap()))
            .unwrap(),
    );
    encode_tlv(0xBF21, &body)
}

fn build_bf41_req(tx_bytes: &[u8], reason: u8) -> Vec<u8> {
    let mut body = encode_tlv(0x80, tx_bytes);
    body.extend_from_slice(&encode_tlv(0x81, &[reason]));
    encode_tlv(0xBF41, &body)
}

fn hash_cc(cc: &str, tx_bytes: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(Sha256::digest(cc.as_bytes()));
    h.update(tx_bytes);
    h.finalize().into()
}

fn assert_smdp_failed(resp: &Value, subj: &str, reason: &str) {
    let st = &resp["header"]["functionExecutionStatus"];
    assert_eq!(st["status"], "Failed", "resp={resp}");
    assert_eq!(st["statusCodeData"]["subjectCode"], subj, "resp={resp}");
    assert_eq!(st["statusCodeData"]["reasonCode"], reason, "resp={resp}");
}

fn split_bpp_sgp22_segments(bpp: &[u8]) -> Vec<Vec<u8>> {
    let (tag, len, tail) = parse_tlv_header(bpp).unwrap();
    assert_eq!((tag, tail.len()), (0xBF36, len));
    let outer_hdr = &bpp[..bpp.len() - tail.len()];
    let mut cursor = tail;
    let mut segs = Vec::new();
    let mut idx = 0;
    while !cursor.is_empty() {
        let (t, v, rest) = parse_tlv(cursor).unwrap();
        let full = &cursor[..cursor.len() - rest.len()];
        if idx == 0 {
            assert_eq!(t, 0xBF23);
            segs.push([outer_hdr, full].concat());
        } else if t == 0xA1 || t == 0xA3 {
            let (_, _, inner_tail) = parse_tlv_header(full).unwrap();
            let sub_hdr = &full[..full.len() - inner_tail.len()];
            segs.push(sub_hdr.to_vec());
            for (ct, cv) in parse_tlv_sequence(v).unwrap() {
                assert_eq!(ct, if t == 0xA1 { 0x88 } else { 0x86 });
                segs.push(encode_tlv(ct, cv));
            }
        } else {
            segs.push(full.to_vec());
        }
        cursor = rest;
        idx += 1;
    }
    segs
}

async fn spawn_stack(
    euicc_cfg: EuiccConfig,
    smdp_cfg: SmdpConfig,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    Arc<Mutex<sim_la7::euicc::EuiccState>>,
    SmdpAppState,
    String,
    reqwest::Client,
    Arc<tokio::sync::Notify>,
    Arc<tokio::sync::Notify>,
) {
    static INIT_TLS: Once = Once::new();
    INIT_TLS.call_once(|| {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
    let dir = tempfile::tempdir().unwrap();
    let sock = dir.path().join("rild.sock");
    let euicc = VirtualEuicc::new(euicc_cfg);
    let shared_euicc = Arc::clone(&euicc.state);
    let rild_state = Arc::new(Mutex::new(RildState::new(
        Fixtures::bundled().unwrap(),
        euicc,
    )));
    let rild = FakeRild::bind(&sock, rild_state).unwrap();
    let rild_sd = rild.shutdown_handle();
    tokio::spawn(async move {
        let _ = rild.run().await;
    });

    let smdp = MockSmdp::bind(
        "127.0.0.1:0".parse().unwrap(),
        smdp_cfg,
        Arc::clone(&shared_euicc),
    )
    .await
    .unwrap();
    let smdp_state = smdp.state.clone();
    let base_url = smdp.base_url();
    let ca_cert = Certificate::from_der(&smdp.ca_cert_der).unwrap();
    let smdp_sd = smdp.shutdown_handle();
    tokio::spawn(async move {
        let _ = smdp.run().await;
    });
    let client = reqwest::Client::builder()
        .add_root_certificate(ca_cert)
        .build()
        .unwrap();
    (
        dir,
        sock,
        shared_euicc,
        smdp_state,
        base_url,
        client,
        rild_sd,
        smdp_sd,
    )
}

async fn init_and_auth(
    stream: &mut UnixStream,
    client: &reqwest::Client,
    base_url: &str,
    matching_id: Option<&str>,
) -> (String, Vec<u8>, Value, Value) {
    let b64 = base64::engine::general_purpose::STANDARD;
    let chal = send_es10x(stream, 1, &encode_tlv(0xBF2E, &[])).await;
    let chal_bytes = find_child_bytes(parse_tlv(&chal).unwrap().1, 0x80).unwrap();
    let init: Value = post_es9(
        client,
        &format!("{base_url}/gsma/rsp2/es9plus/initiateAuthentication"),
        &json!({ "euiccChallenge": b64.encode(chal_bytes), "euiccInfo1": b64.encode(b"BF20"), "smdpAddress": "smdp.sim-la7.local" }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(
        init["header"]["functionExecutionStatus"]["status"],
        "Executed-Success"
    );
    let tx_id = init["transactionId"].as_str().unwrap().to_string();
    let tx_bytes = hex::decode(&tx_id).unwrap();
    let bf38 = send_es10x(stream, 1, &build_bf38_req(&init, matching_id)).await;
    assert!(find_child_bytes(parse_tlv(&bf38).unwrap().1, 0xA0).is_some());
    let auth: Value = post_es9(
        client,
        &format!("{base_url}/gsma/rsp2/es9plus/authenticateClient"),
        &json!({ "transactionId": tx_id, "authenticateServerResponse": b64.encode(&bf38) }),
    )
    .await
    .json()
    .await
    .unwrap();
    (tx_id, tx_bytes, init, auth)
}

#[tokio::test]
async fn smdp_requires_test_ca_flag() {
    let euicc = VirtualEuicc::new(EuiccConfig::default());
    assert!(MockSmdp::bind(
        "127.0.0.1:0".parse().unwrap(),
        SmdpConfig::default(),
        euicc.state
    )
    .await
    .is_err());
}

#[tokio::test]
async fn full_sgp22_cc_postponed_retry_multiseg_bpp_ppr_and_signed_notifications() {
    let (_dir, sock, shared_euicc, smdp_state, base_url, client, rild_sd, smdp_sd) = spawn_stack(
        EuiccConfig {
            trigger_refresh_flag: true,
            require_smdp_ack_before_remove: true,
            ..EuiccConfig::default()
        },
        SmdpConfig {
            test_ca: true,
            require_confirmation_code: Some("1234-CONF".to_string()),
            ppr_flags: vec!["ppr1".into(), "ppr2".into()],
            iccid: "8901000000000000099F".to_string(),
            service_provider_name: "LinklanTestNet".to_string(),
            profile_name: Some("Travel".to_string()),
            allowed_matching_ids: Some(vec!["CODE-1".into()]),
            ..SmdpConfig::default()
        },
    )
    .await;
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut stream = UnixStream::connect(&sock).await.unwrap();
    assert_eq!(
        send_at(&mut stream, "AT+CCHO=\"A0000005591010FFFFFFFF8900000100\"").await,
        "\r\n1\r\nOK\r\n"
    );

    // Bad X-Admin-Protocol rejected with HTTP 200 Failed; missing header still tolerated.
    let bad_hdr = client
        .post(format!(
            "{base_url}/gsma/rsp2/es9plus/initiateAuthentication"
        ))
        .header("X-Admin-Protocol", "bogus/1.0")
        .json(&json!({ "euiccChallenge": "AA==", "euiccInfo1": "AA==" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_hdr.status().as_u16(), 200);
    assert_smdp_failed(&bad_hdr.json().await.unwrap(), "8.8.1", "3.1");

    // Unknown matchingId rejected with HTTP 200 Failed.
    let (_, _, _, unk_auth) = init_and_auth(&mut stream, &client, &base_url, Some("NO-SUCH")).await;
    assert_smdp_failed(&unk_auth, "8.2.6", "3.8");

    // Session 1: verify SGP.22 wire formats, detect CC-required from smdpSigned2 0x01, cancel postponed.
    let (tx1, tx1_bytes, init1, auth1) =
        init_and_auth(&mut stream, &client, &base_url, Some("CODE-1")).await;
    assert_eq!(
        smdp_state.activation_code_state("CODE-1"),
        Some(ActivationCodeState::Linked)
    );
    assert_eq!(
        parse_tlv(
            &b64.decode(init1["euiccCiPKIdToBeUsed"].as_str().unwrap())
                .unwrap()
        )
        .unwrap()
        .0,
        0x04
    );
    assert_eq!(
        parse_tlv(
            &b64.decode(init1["serverSignature1"].as_str().unwrap())
                .unwrap()
        )
        .unwrap()
        .0,
        0x5F37
    );
    assert_eq!(
        parse_tlv(
            &b64.decode(init1["serverCertificate"].as_str().unwrap())
                .unwrap()
        )
        .unwrap()
        .0,
        0x30
    );
    assert!(auth1.get("confirmationCodeRequired").is_none());
    let meta_raw = b64
        .decode(auth1["profileMetadata"].as_str().unwrap())
        .unwrap();
    let (meta_tag, meta_val, _) = parse_tlv(&meta_raw).unwrap();
    assert_eq!(meta_tag, 0xBF25);
    let expected_bcd = encode_iccid_bcd("8901000000000000099F").unwrap();
    assert_eq!(
        find_child_bytes(meta_val, 0x5A),
        Some(expected_bcd.as_slice())
    );
    assert_eq!(
        decode_ppr_bitstring(find_child_bytes(meta_val, 0x99).unwrap()),
        vec!["ppr1", "ppr2"]
    );
    let s2 = b64.decode(auth1["smdpSigned2"].as_str().unwrap()).unwrap();
    assert_eq!(
        find_child_bytes(parse_tlv(&s2).unwrap().1, 0x01),
        Some(&[0xFF][..])
    );

    // Postponed cancel returns CODE-1 back to Released.
    let cancel1 = send_es10x(&mut stream, 1, &build_bf41_req(&tx1_bytes, 1)).await;
    assert_eq!(parse_tlv(&cancel1).unwrap().0, 0xBF41);
    let c_resp = post_es9(
        &client,
        &format!("{base_url}/gsma/rsp2/es9plus/cancelSession"),
        &json!({ "transactionId": tx1, "cancelSessionResponse": b64.encode(&cancel1) }),
    )
    .await;
    assert_eq!(c_resp.status().as_u16(), 200);
    assert_eq!(
        smdp_state.activation_code_state("CODE-1"),
        Some(ActivationCodeState::Released)
    );

    // Session 2: retry succeeds, exercise BF21/hashCc errors, then multi-segment BPP install.
    let (tx2, tx2_bytes, _, auth2) =
        init_and_auth(&mut stream, &client, &base_url, Some("CODE-1")).await;
    assert_eq!(
        auth2["header"]["functionExecutionStatus"]["status"],
        "Executed-Success"
    );
    let bad_no_cc = send_es10x(&mut stream, 1, &build_bf21_req(&auth2, None)).await;
    assert!(find_child_bytes(parse_tlv(&bad_no_cc).unwrap().1, 0xA1).is_some());
    let bad_tag_81 = send_es10x(
        &mut stream,
        1,
        &build_bf21_req(&auth2, Some((0x81, &hash_cc("1234-CONF", &tx2_bytes)))),
    )
    .await;
    assert!(find_child_bytes(parse_tlv(&bad_tag_81).unwrap().1, 0xA1).is_some());

    let wrong_prep = send_es10x(
        &mut stream,
        1,
        &build_bf21_req(&auth2, Some((0x04, &[0xAA; 32]))),
    )
    .await;
    let bad_top = post_es9(&client, &format!("{base_url}/gsma/rsp2/es9plus/getBoundProfilePackage"), &json!({
        "transactionId": tx2, "prepareDownloadResponse": b64.encode(&wrong_prep), "hashCc": "deadbeef"
    })).await;
    assert!(bad_top.status().is_client_error());
    let wrong_cc = post_es9(
        &client,
        &format!("{base_url}/gsma/rsp2/es9plus/getBoundProfilePackage"),
        &json!({
            "transactionId": tx2, "prepareDownloadResponse": b64.encode(&wrong_prep)
        }),
    )
    .await;
    assert_eq!(wrong_cc.status().as_u16(), 200);
    assert_smdp_failed(&wrong_cc.json().await.unwrap(), "8.2.1", "3.1");

    let valid_hash = hash_cc("1234-CONF", &tx2_bytes);
    let prep_ok = send_es10x(
        &mut stream,
        1,
        &build_bf21_req(&auth2, Some((0x04, &valid_hash))),
    )
    .await;
    let euicc_s2 = find_child_bytes(
        find_child_bytes(parse_tlv(&prep_ok).unwrap().1, 0xA0).unwrap(),
        0x30,
    )
    .unwrap();
    assert_eq!(
        find_child_bytes(euicc_s2, 0x04),
        Some(valid_hash.as_slice())
    );

    let bpp_resp: Value = post_es9(
        &client,
        &format!("{base_url}/gsma/rsp2/es9plus/getBoundProfilePackage"),
        &json!({
            "transactionId": tx2, "prepareDownloadResponse": b64.encode(&prep_ok)
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let bpp = b64
        .decode(bpp_resp["boundProfilePackage"].as_str().unwrap())
        .unwrap();
    let segs = split_bpp_sgp22_segments(&bpp);
    assert_eq!(
        segs.len(),
        9,
        "expected BF36+BF23, A0, A1, 2x88, A2, A3, 2x86"
    );
    for seg in &segs[..segs.len() - 1] {
        let (sw, body) = send_es10x_raw(&mut stream, 1, seg).await;
        assert!(sw.contains("\"9000\"") && body.is_empty(), "sw={sw}");
    }
    let load_res = send_es10x_raw(&mut stream, 1, &segs[segs.len() - 1])
        .await
        .1;
    let bf27 = find_child_bytes(parse_tlv(&load_res).unwrap().1, 0xBF27).unwrap();
    let a0_ok = find_child_bytes(find_child_bytes(bf27, 0xA2).unwrap(), 0xA0).unwrap();
    assert_eq!(find_child_bytes(a0_ok, 0x81), Some(&[0xFF][..]));
    assert!(shared_euicc.lock().unwrap().refresh_flag_pending);

    // BF28 list -> BF2B retrieve signed BF37/30 -> refuse BF30 before ack -> handleNotification -> BF30 remove.
    let list_bf28 = send_es10x(&mut stream, 1, &encode_tlv(0xBF28, &[])).await;
    let bf28_a0 = find_child_bytes(parse_tlv(&list_bf28).unwrap().1, 0xA0).unwrap();
    let items = parse_tlv_sequence(bf28_a0).unwrap();
    assert_eq!(items.len(), 2); // delete from cancelled session 1 + install from session 2
    for (_, bf2f) in items {
        let seq_bytes = find_child_bytes(bf2f, 0x80).unwrap();
        let seq = u64::from_be_bytes({
            let mut b = [0u8; 8];
            b[8 - seq_bytes.len()..].copy_from_slice(seq_bytes);
            b
        });
        let op = find_child_bytes(bf2f, 0x81).unwrap();
        assert_eq!((op.len(), op[0]), (2, 0x00));
        assert_eq!(
            send_es10x(
                &mut stream,
                1,
                &encode_tlv(0xBF30, &encode_tlv(0x80, &encode_der_uint(seq)))
            )
            .await,
            encode_tlv(0xBF30, &[0x80, 0x01, 0x02])
        );
        let ret = send_es10x(
            &mut stream,
            1,
            &encode_tlv(
                0xBF2B,
                &encode_tlv(0xA0, &encode_tlv(0x80, &encode_der_uint(seq))),
            ),
        )
        .await;
        let signed = find_child_bytes(parse_tlv(&ret).unwrap().1, 0xA0).unwrap();
        let (st, _, _) = parse_tlv(signed).unwrap();
        assert_eq!(
            st,
            if op[1] == NotificationOp::Install as u8 {
                0xBF37
            } else {
                0x30
            }
        );
        let hn = post_es9(
            &client,
            &format!("{base_url}/gsma/rsp2/es9plus/handleNotification"),
            &json!({ "pendingNotification": b64.encode(signed) }),
        )
        .await;
        assert_eq!(hn.status().as_u16(), 204);
        assert_eq!(
            send_es10x(
                &mut stream,
                1,
                &encode_tlv(0xBF30, &encode_tlv(0x80, &encode_der_uint(seq)))
            )
            .await,
            encode_tlv(0xBF30, &[0x80, 0x01, 0x00])
        );
    }
    assert!(shared_euicc.lock().unwrap().notifications.is_empty());
    assert_eq!(
        smdp_state.activation_code_state("CODE-1"),
        Some(ActivationCodeState::Installed)
    );

    // Reuse of Installed code rejected; PPR2 profile cannot be deleted (error code 3).
    let (_, _, _, reuse) = init_and_auth(&mut stream, &client, &base_url, Some("CODE-1")).await;
    assert_smdp_failed(&reuse, "8.2.6", "3.8");
    let del_ppr = send_es10x(
        &mut stream,
        1,
        &encode_tlv(0xBF33, &encode_tlv(0x5A, &expected_bcd)),
    )
    .await;
    assert_eq!(del_ppr, encode_tlv(0xBF33, &[0x80, 0x01, 0x03]));

    rild_sd.notify_waiters();
    smdp_sd.notify_waiters();
}

#[tokio::test]
async fn eid_bound_empty_matching_id_and_end_user_rejection_revocation() {
    let (_dir, sock, _shared, smdp_state, base_url, client, rild_sd, smdp_sd) = spawn_stack(
        EuiccConfig::default(),
        SmdpConfig {
            test_ca: true,
            allowed_matching_ids: Some(vec!["".into(), "REVOKE-ME".into(), "TIMEOUT-OK".into()]),
            ..SmdpConfig::default()
        },
    )
    .await;
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut stream = UnixStream::connect(&sock).await.unwrap();
    send_at(&mut stream, "AT+CCHO=\"A0000005591010FFFFFFFF8900000100\"").await;

    // EID-bound download (matchingId omitted in ctxParams1).
    let (tx, _, _, auth) = init_and_auth(&mut stream, &client, &base_url, None).await;
    assert_eq!(
        auth["header"]["functionExecutionStatus"]["status"],
        "Executed-Success"
    );
    // Simulate a second device attempting to claim the already-Linked code without overwriting euicc session.
    let init_dup: Value = post_es9(
        &client,
        &format!("{base_url}/gsma/rsp2/es9plus/initiateAuthentication"),
        &json!({ "euiccChallenge": "AAAAAAAAAAAAAAAAAAAAAA==", "euiccInfo1": "QkYyMA==" }),
    )
    .await
    .json()
    .await
    .unwrap();
    let dup_tx = hex::decode(init_dup["transactionId"].as_str().unwrap()).unwrap();
    let dup_ctx = encode_tlv(0xA0, &encode_tlv(0xA1, &encode_tlv(0x80, &[0x35, 0x29])));
    let mut dup_s1 = encode_tlv(0x80, &dup_tx);
    dup_s1.extend_from_slice(&dup_ctx);
    let mut dup_a0 = encode_tlv(0x30, &dup_s1);
    dup_a0.extend_from_slice(&encode_tlv(0x5F37, b"SIG"));
    let dup_bf38 = encode_tlv(0xBF38, &encode_tlv(0xA0, &dup_a0));
    let linked: Value = post_es9(
        &client,
        &format!("{base_url}/gsma/rsp2/es9plus/authenticateClient"),
        &json!({ "transactionId": init_dup["transactionId"], "authenticateServerResponse": b64.encode(dup_bf38) }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_smdp_failed(&linked, "8.2.6", "3.8");
    let prep = send_es10x(&mut stream, 1, &build_bf21_req(&auth, None)).await;
    let bpp_v: Value = post_es9(
        &client,
        &format!("{base_url}/gsma/rsp2/es9plus/getBoundProfilePackage"),
        &json!({
            "transactionId": tx, "prepareDownloadResponse": b64.encode(&prep)
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let bpp = b64
        .decode(bpp_v["boundProfilePackage"].as_str().unwrap())
        .unwrap();
    let pir = send_es10x(&mut stream, 1, &bpp).await;
    assert_eq!(
        post_es9(
            &client,
            &format!("{base_url}/gsma/rsp2/es9plus/handleNotification"),
            &json!({ "pendingNotification": b64.encode(&pir) })
        )
        .await
        .status()
        .as_u16(),
        204
    );
    assert_eq!(
        smdp_state.activation_code_state(""),
        Some(ActivationCodeState::Installed)
    );

    // endUserRejection (reason=0) permanently revokes REVOKE-ME; timeout (reason=2) releases.
    let (txr, txr_bytes, _, authr) =
        init_and_auth(&mut stream, &client, &base_url, Some("REVOKE-ME")).await;
    assert_eq!(
        authr["header"]["functionExecutionStatus"]["status"],
        "Executed-Success"
    );
    let cancel_bad_reason = send_es10x(&mut stream, 1, &build_bf41_req(&txr_bytes, 4)).await;
    assert!(find_child_bytes(parse_tlv(&cancel_bad_reason).unwrap().1, 0xA1).is_some());
    let cancel0 = send_es10x(&mut stream, 1, &build_bf41_req(&txr_bytes, 0)).await;
    assert_eq!(
        post_es9(
            &client,
            &format!("{base_url}/gsma/rsp2/es9plus/cancelSession"),
            &json!({ "transactionId": txr, "cancelSessionResponse": b64.encode(&cancel0) })
        )
        .await
        .status()
        .as_u16(),
        200
    );
    assert_eq!(
        smdp_state.activation_code_state("REVOKE-ME"),
        Some(ActivationCodeState::Revoked)
    );
    let (_, _, _, revoked) =
        init_and_auth(&mut stream, &client, &base_url, Some("REVOKE-ME")).await;
    assert_smdp_failed(&revoked, "8.2.6", "3.8");

    let (txt, txt_bytes, _, autht) =
        init_and_auth(&mut stream, &client, &base_url, Some("TIMEOUT-OK")).await;
    assert_eq!(
        autht["header"]["functionExecutionStatus"]["status"],
        "Executed-Success"
    );
    let cancel2 = send_es10x(&mut stream, 1, &build_bf41_req(&txt_bytes, 2)).await;
    assert_eq!(
        post_es9(
            &client,
            &format!("{base_url}/gsma/rsp2/es9plus/cancelSession"),
            &json!({ "transactionId": txt, "cancelSessionResponse": b64.encode(&cancel2) })
        )
        .await
        .status()
        .as_u16(),
        200
    );
    assert_eq!(
        smdp_state.activation_code_state("TIMEOUT-OK"),
        Some(ActivationCodeState::Released)
    );

    // Eviction boundary (256 sessions).
    let mut first_tx = String::new();
    let mut last_tx = String::new();
    for idx in 0..270 {
        let resp: Value = client
            .post(format!(
                "{base_url}/gsma/rsp2/es9plus/initiateAuthentication"
            ))
            .json(&json!({ "euiccChallenge": "AA==", "euiccInfo1": "SIM" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = resp["transactionId"].as_str().unwrap().to_string();
        if idx == 0 {
            first_tx = id.clone();
        }
        last_tx = id;
    }
    let evicted: Value = post_es9(
        &client,
        &format!("{base_url}/gsma/rsp2/es9plus/authenticateClient"),
        &json!({ "transactionId": first_tx, "authenticateServerResponse": "AAAA" }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_smdp_failed(&evicted, "8.1", "4.8");
    let kept: Value = post_es9(
        &client,
        &format!("{base_url}/gsma/rsp2/es9plus/authenticateClient"),
        &json!({ "transactionId": last_tx, "authenticateServerResponse": "AAAA" }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(
        kept["header"]["functionExecutionStatus"]["statusCodeData"]["message"],
        "Expected 0xBF38 authenticateServerResponse"
    );

    rild_sd.notify_waiters();
    smdp_sd.notify_waiters();
}

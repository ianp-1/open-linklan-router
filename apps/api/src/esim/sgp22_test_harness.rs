use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UnixListener};

use super::sgp22::encode_min_der_uint;
use super::B64;
use linklan_modem::ber::{encode_iccid_bcd, encode_tlv, parse_tlv_header};

pub(super) const TEST_ICCID: &str = "8901000000000000099F";

#[derive(Default)]
pub(super) struct MockSmdpState {
    pub headers_seen: Vec<(String, String, String, String)>,
    pub cancel_reqs: Vec<Value>,
    pub handled_notifs: Vec<String>,
    pub fail_auth_client_http_200: bool,
    pub fail_handle_notif_http_200: bool,
    pub require_cc: bool,
}

fn sample_bpp() -> Vec<u8> {
    let mut body = encode_tlv(0xBF23, &encode_tlv(0x80, &[0x0A, 0xBC]));
    body.extend_from_slice(&encode_tlv(0xA0, &encode_tlv(0x87, b"KEY1")));
    let mut a1 = encode_tlv(0x88, b"META1");
    a1.extend_from_slice(&encode_tlv(0x88, b"META2"));
    body.extend_from_slice(&encode_tlv(0xA1, &a1));
    body.extend_from_slice(&encode_tlv(0xA2, &encode_tlv(0x87, b"KEY2")));
    let mut a3 = encode_tlv(0x86, b"PE1");
    a3.extend_from_slice(&encode_tlv(0x86, b"PE2"));
    body.extend_from_slice(&encode_tlv(0xA3, &a3));
    encode_tlv(0xBF36, &body)
}

fn sample_bf25_b64() -> String {
    let mut m = encode_tlv(0x5A, &encode_iccid_bcd(TEST_ICCID).unwrap());
    m.extend_from_slice(&encode_tlv(0x91, b"TestCarrier"));
    m.extend_from_slice(&encode_tlv(0x95, &[0x02]));
    B64.encode(encode_tlv(0xBF25, &m))
}

fn sample_pir_result(rec: &RildRec, seq: u64) -> Vec<u8> {
    if let Some((cmd_id, reason)) = rec.pir_error_reason {
        let mut bf2f = encode_tlv(0x80, &encode_min_der_uint(seq));
        bf2f.extend_from_slice(&encode_tlv(0x81, &[0x00, 0x80]));
        bf2f.extend_from_slice(&encode_tlv(0x0C, b"smdp.test"));
        bf2f.extend_from_slice(&encode_tlv(0x5A, &encode_iccid_bcd(TEST_ICCID).unwrap()));
        let mut err_a1 = encode_tlv(0x80, &[cmd_id]);
        err_a1.extend_from_slice(&encode_tlv(0x81, &[reason]));
        let mut bf27 = encode_tlv(0x80, &[0x0A, 0xBC]);
        bf27.extend_from_slice(&encode_tlv(0xBF2F, &bf2f));
        bf27.extend_from_slice(&encode_tlv(0xA2, &encode_tlv(0xA1, &err_a1)));
        let mut body = encode_tlv(0xBF27, &bf27);
        body.extend_from_slice(&encode_tlv(0x5F37, b"PIRSIG"));
        encode_tlv(0xBF37, &body)
    } else {
        sample_pir_ok(seq)
    }
}

fn sample_pir_ok(seq: u64) -> Vec<u8> {
    let mut bf2f = encode_tlv(0x80, &encode_min_der_uint(seq));
    bf2f.extend_from_slice(&encode_tlv(0x81, &[0x00, 0x80]));
    bf2f.extend_from_slice(&encode_tlv(0x0C, b"smdp.test"));
    bf2f.extend_from_slice(&encode_tlv(0x5A, &encode_iccid_bcd(TEST_ICCID).unwrap()));
    let mut bf27 = encode_tlv(0x80, &[0x0A, 0xBC]);
    bf27.extend_from_slice(&encode_tlv(0xBF2F, &bf2f));
    bf27.extend_from_slice(&encode_tlv(
        0xA2,
        &encode_tlv(0xA0, &encode_tlv(0x81, &[0xFF])),
    ));
    let mut body = encode_tlv(0xBF27, &bf27);
    body.extend_from_slice(&encode_tlv(0x5F37, b"PIRSIG"));
    encode_tlv(0xBF37, &body)
}

fn record_headers(st: &mut MockSmdpState, path: &str, h: &HeaderMap) {
    let g = |k: &str| {
        h.get(k)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    st.headers_seen.push((
        path.to_string(),
        g("user-agent"),
        g("x-admin-protocol"),
        g("content-type"),
    ));
}

pub(super) async fn spawn_mock_smdp(
    state: Arc<Mutex<MockSmdpState>>,
) -> (String, tokio::task::JoinHandle<()>) {
    let ok_hdr = || json!({"functionExecutionStatus":{"status":"Executed-Success"}});
    let app = Router::new()
        .route(
            "/gsma/rsp2/es9plus/initiateAuthentication",
            post(
                move |State(st): State<Arc<Mutex<MockSmdpState>>>, h: HeaderMap| {
                    record_headers(&mut st.lock().unwrap(), "initiateAuthentication", &h);
                    let s1 = encode_tlv(0x30, &encode_tlv(0x80, &[0x0A, 0xBC]));
                    let sig1 = encode_tlv(0x5F37, b"SSIG1");
                    let cipk = encode_tlv(0x04, &[0x22u8; 20]);
                    let cert = encode_tlv(0x30, b"SCERT");
                    let resp = json!({
                        "header": ok_hdr(),
                        "transactionId": "ABC",
                        "serverSigned1": B64.encode(s1),
                        "serverSignature1": B64.encode(sig1),
                        "euiccCiPKIdToBeUsed": B64.encode(cipk),
                        "serverCertificate": B64.encode(cert),
                    });
                    async move { Json(resp) }
                },
            ),
        )
        .route(
            "/gsma/rsp2/es9plus/authenticateClient",
            post(
                move |State(st): State<Arc<Mutex<MockSmdpState>>>, h: HeaderMap, body: Bytes| {
                    let (fail, req_cc) = {
                        let mut g = st.lock().unwrap();
                        record_headers(&mut g, "authenticateClient", &h);
                        let _ = serde_json::from_slice::<Value>(&body);
                        (g.fail_auth_client_http_200, g.require_cc)
                    };
                    let resp = if fail {
                        json!({"header":{"functionExecutionStatus":{"status":"Failed","statusCodeData":{
                            "subjectCode":"8.2.6","reasonCode":"3.8","subjectIdentifier":"MID","message":"code used"
                        }}}})
                    } else {
                        let mut s2_inner = encode_tlv(0x80, &[0x0A, 0xBC]);
                        s2_inner.extend_from_slice(&encode_tlv(
                            0x01,
                            &[if req_cc { 0xFF } else { 0x00 }],
                        ));
                        json!({
                            "header": ok_hdr(),
                            "transactionId": "0ABC",
                            "profileMetadata": sample_bf25_b64(),
                            "smdpSigned2": B64.encode(encode_tlv(0x30, &s2_inner)),
                            "smdpSignature2": B64.encode(encode_tlv(0x5F37, b"SSIG2")),
                            "smdpCertificate": B64.encode(encode_tlv(0x30, b"SCERT2")),
                        })
                    };
                    async move { Json(resp) }
                },
            ),
        )
        .route(
            "/gsma/rsp2/es9plus/getBoundProfilePackage",
            post(
                move |State(st): State<Arc<Mutex<MockSmdpState>>>, h: HeaderMap| {
                    record_headers(&mut st.lock().unwrap(), "getBoundProfilePackage", &h);
                    let resp = json!({
                        "header": ok_hdr(),
                        "transactionId": "0ABC",
                        "boundProfilePackage": B64.encode(sample_bpp()),
                    });
                    async move { Json(resp) }
                },
            ),
        )
        .route(
            "/gsma/rsp2/es9plus/cancelSession",
            post(
                move |State(st): State<Arc<Mutex<MockSmdpState>>>,
                      h: HeaderMap,
                      Json(v): Json<Value>| {
                    let mut g = st.lock().unwrap();
                    record_headers(&mut g, "cancelSession", &h);
                    g.cancel_reqs.push(v);
                    async move { Json(json!({"header": ok_hdr()})) }
                },
            ),
        )
        .route(
            "/gsma/rsp2/es9plus/handleNotification",
            post(
                move |State(st): State<Arc<Mutex<MockSmdpState>>>,
                      h: HeaderMap,
                      Json(v): Json<Value>| {
                    let fail = {
                        let mut g = st.lock().unwrap();
                        record_headers(&mut g, "handleNotification", &h);
                        g.handled_notifs.push(
                            v["pendingNotification"]
                                .as_str()
                                .unwrap_or("")
                                .to_string(),
                        );
                        g.fail_handle_notif_http_200
                    };
                    let resp = if fail {
                        json!({"header":{"functionExecutionStatus":{"status":"Failed","statusCodeData":{"message":"nack"}}}})
                    } else {
                        json!({"header": ok_hdr()})
                    };
                    async move { Json(resp) }
                },
            ),
        )
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, handle)
}

#[derive(Default)]
pub(super) struct RildRec {
    pub tlvs: Vec<Vec<u8>>,
    pub abort_after_seg: Option<usize>,
    pub seg_count: usize,
    pub pending_seq: Option<u64>,
    pub delete_result: u8,
    pub use_get_response_sw: Option<u16>,
    pub cat_busy_on_get_response: usize,
    pub pir_error_reason: Option<(u8, u8)>,
    pub pending_get_response: Vec<u8>,
}

pub(super) fn spawn_sgp22_rild(
    sock: &Path,
    rec: Arc<Mutex<RildRec>>,
) -> tokio::task::JoinHandle<()> {
    let listener = UnixListener::bind(sock).unwrap();
    tokio::spawn(async move {
        let Ok((mut stream, _)) = listener.accept().await else {
            return;
        };
        loop {
            let mut len_buf = [0u8; 4];
            if stream.read_exact(&mut len_buf).await.is_err() {
                break;
            }
            let mut buf = vec![0u8; u32::from_be_bytes(len_buf) as usize];
            if stream.read_exact(&mut buf).await.is_err() {
                break;
            }
            let cmd = String::from_utf8_lossy(&buf).trim().to_string();
            let reply = if cmd.starts_with("AT+CCHO=") {
                "\r\n+CCHO: 1\r\n\r\nOK\r\n".to_string()
            } else if cmd.starts_with("AT+CGLA=1,") {
                let hex_part = cmd.split('"').nth(1).unwrap_or("");
                let mut r = rec.lock().unwrap();
                if hex_part.starts_with("00C00000") {
                    if r.cat_busy_on_get_response > 0 {
                        r.cat_busy_on_get_response -= 1;
                        "\r\n+CGLA: 4,\"9300\"\r\n\r\nOK\r\n".to_string()
                    } else {
                        let out = std::mem::take(&mut r.pending_get_response);
                        let sw = r.use_get_response_sw.unwrap_or(0x9000);
                        let h = format!("{}{sw:04X}", hex::encode_upper(out));
                        format!("\r\n+CGLA: {},\"{h}\"\r\n\r\nOK\r\n", h.len())
                    }
                } else {
                    let tlv_hex = hex_part.get(10..).unwrap_or("");
                    let tlv = hex::decode(tlv_hex).unwrap_or_default();
                    let out = handle_apdu(&mut r, &tlv);
                    if !out.is_empty()
                        && (r.use_get_response_sw.is_some() || r.cat_busy_on_get_response > 0)
                    {
                        let le = out.len().min(255);
                        r.pending_get_response = out;
                        format!("\r\n+CGLA: 4,\"61{le:02X}\"\r\n\r\nOK\r\n")
                    } else {
                        let h = format!("{}9000", hex::encode_upper(out));
                        format!("\r\n+CGLA: {},\"{h}\"\r\n\r\nOK\r\n", h.len())
                    }
                }
            } else {
                "\r\nOK\r\n".to_string()
            };
            if stream.write_all(reply.as_bytes()).await.is_err() {
                break;
            }
        }
    })
}

fn handle_apdu(rec: &mut RildRec, tlv: &[u8]) -> Vec<u8> {
    rec.tlvs.push(tlv.to_vec());
    let tag = parse_tlv_header(tlv).map(|(t, _, _)| t).unwrap_or(0);
    match tag {
        0xBF2E => encode_tlv(0xBF2E, &encode_tlv(0x80, &[0x11; 16])),
        0xBF20 => encode_tlv(0xBF20, &[0x82, 0x02, 0x02, 0x02]),
        0xBF38 => encode_tlv(0xBF38, &encode_tlv(0xA0, &encode_tlv(0x30, b"ES1"))),
        0xBF21 => encode_tlv(0xBF21, &encode_tlv(0xA0, &encode_tlv(0x30, b"ES2"))),
        0xBF41 => encode_tlv(0xBF41, &encode_tlv(0x5F37, b"CSIG")),
        0xBF36 => {
            rec.seg_count = 1;
            if rec.abort_after_seg == Some(1) {
                sample_pir_result(rec, 128)
            } else {
                Vec::new()
            }
        }
        0xA0 | 0xA1 | 0xA2 | 0xA3 | 0x88 | 0x86 => {
            rec.seg_count += 1;
            if rec.abort_after_seg == Some(rec.seg_count) || (tag == 0x86 && rec.seg_count >= 9) {
                rec.pending_seq = Some(128);
                sample_pir_result(rec, 128)
            } else {
                Vec::new()
            }
        }
        0xBF28 => {
            if let Some(seq) = rec.pending_seq {
                let mut m = encode_tlv(0x80, &encode_min_der_uint(seq));
                m.extend_from_slice(&encode_tlv(0x81, &[0x00, 0x80]));
                m.extend_from_slice(&encode_tlv(0x0C, b"smdp.test"));
                m.extend_from_slice(&encode_tlv(0x5A, &encode_iccid_bcd(TEST_ICCID).unwrap()));
                encode_tlv(0xBF28, &encode_tlv(0xA0, &encode_tlv(0xBF2F, &m)))
            } else {
                encode_tlv(0xBF28, &encode_tlv(0xA0, &[]))
            }
        }
        0xBF2B => encode_tlv(0xBF2B, &encode_tlv(0xA0, &sample_pir_ok(128))),
        0xBF30 => {
            rec.pending_seq = None;
            encode_tlv(0xBF30, &encode_tlv(0x80, &[0x00]))
        }
        0xBF2D => {
            let mut e3 = encode_tlv(0x5A, &encode_iccid_bcd(TEST_ICCID).unwrap());
            e3.extend_from_slice(&encode_tlv(0x9F70, &[0x00]));
            encode_tlv(0xBF2D, &encode_tlv(0xA0, &encode_tlv(0xE3, &e3)))
        }
        0xBF31 => {
            if rec.use_get_response_sw.is_some() {
                rec.pending_seq = Some(128);
            }
            encode_tlv(0xBF31, &encode_tlv(0x80, &[0x00]))
        }
        0xBF32 => encode_tlv(0xBF32, &encode_tlv(0x80, &[0x00])),
        0xBF33 => encode_tlv(0xBF33, &encode_tlv(0x80, &[rec.delete_result])),
        0xBF3E => encode_tlv(0xBF3E, &encode_tlv(0x5A, &[0x89; 16])),
        _ => Vec::new(),
    }
}

pub(super) fn write_prop_shims(bin_dir: &Path, slot_file: &Path, writes_log: &Path) {
    fs::create_dir_all(bin_dir).unwrap();
    let getprop = bin_dir.join("getprop");
    let setprop = bin_dir.join("setprop");
    fs::write(
        &getprop,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"persist.vendor.service.atci.sim\" ]; then cat '{}';\nelif [ \"$1\" = \"gsm.sim.state\" ]; then echo 'LOADED,LOADED'; fi\n",
            slot_file.display()
        ),
    )
    .unwrap();
    fs::write(
        &setprop,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"persist.vendor.service.atci.sim\" ]; then printf '%s' \"$2\" > '{}'; echo \"$2\" >> '{}'; fi\n",
            slot_file.display(),
            writes_log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&getprop, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&setprop, fs::Permissions::from_mode(0o755)).unwrap();
}

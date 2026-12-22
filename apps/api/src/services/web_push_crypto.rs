use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use ring::agreement::{self, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P256};
use ring::digest::{digest as sha256_digest, SHA256};
use ring::hkdf::{self, KeyType, HKDF_SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

pub const DEFAULT_VAPID_SUBJECT: &str = "mailto:openlinklan@localhost";
pub const MAX_PUSH_PLAINTEXT_BYTES: usize = 3993;
const AES128GCM_RECORD_SIZE: u32 = 4096;
const UNCOMPRESSED_P256_LEN: usize = 65;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VapidKeyMaterial {
    pub pkcs8_b64: String,
    pub public_key_b64: String,
    pub subject: String,
}

struct KeyLen(usize);

impl KeyType for KeyLen {
    fn len(&self) -> usize {
        self.0
    }
}

pub fn generate_vapid_keypair() -> AppResult<VapidKeyMaterial> {
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
        .map_err(|_| AppError::internal("failed to generate VAPID P-256 keypair"))?;
    let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &rng)
        .map_err(|_| AppError::internal("failed to load generated VAPID keypair"))?;
    let pub_bytes = kp.public_key().as_ref();
    if pub_bytes.len() != UNCOMPRESSED_P256_LEN || pub_bytes[0] != 0x04 {
        return Err(AppError::internal(
            "unexpected VAPID P-256 public key shape",
        ));
    }
    Ok(VapidKeyMaterial {
        pkcs8_b64: URL_SAFE_NO_PAD.encode(pkcs8.as_ref()),
        public_key_b64: URL_SAFE_NO_PAD.encode(pub_bytes),
        subject: DEFAULT_VAPID_SUBJECT.to_string(),
    })
}

fn load_vapid_keypair(mat: &VapidKeyMaterial, rng: &SystemRandom) -> AppResult<EcdsaKeyPair> {
    let pkcs8 = decode_b64url(&mat.pkcs8_b64)
        .map_err(|e| AppError::internal(format!("decode vapid pkcs8: {e}")))?;
    EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &pkcs8, rng)
        .map_err(|_| AppError::internal("invalid persisted VAPID PKCS#8 key"))
}

pub fn validate_vapid_keypair(mat: &VapidKeyMaterial) -> AppResult<()> {
    let kp = load_vapid_keypair(mat, &SystemRandom::new())?;
    let expected_pub = URL_SAFE_NO_PAD.encode(kp.public_key().as_ref());
    if expected_pub != mat.public_key_b64 || mat.subject.trim().is_empty() {
        return Err(AppError::internal("VAPID key material mismatch"));
    }
    Ok(())
}

pub fn build_vapid_auth_header(
    mat: &VapidKeyMaterial,
    audience_origin: &str,
    exp_unix_secs: u64,
) -> AppResult<String> {
    let rng = SystemRandom::new();
    let kp = load_vapid_keypair(mat, &rng)?;

    let header_b64 = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims_json = serde_json::to_vec(&serde_json::json!({
        "aud": audience_origin,
        "exp": exp_unix_secs,
        "sub": mat.subject,
    }))
    .map_err(|e| AppError::internal(format!("encode vapid claims: {e}")))?;
    let claims_b64 = URL_SAFE_NO_PAD.encode(&claims_json);
    let signing_input = format!("{header_b64}.{claims_b64}");

    let sig = kp
        .sign(&rng, signing_input.as_bytes())
        .map_err(|_| AppError::internal("sign VAPID JWT"))?;
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig.as_ref());
    Ok(format!(
        "vapid t={signing_input}.{sig_b64}, k={}",
        mat.public_key_b64
    ))
}

pub fn decode_b64url(raw: &str) -> Result<Vec<u8>, base64::DecodeError> {
    URL_SAFE_NO_PAD.decode(raw.trim().trim_end_matches('='))
}

pub fn decode_p256dh(raw: &str) -> AppResult<[u8; 65]> {
    let bytes =
        decode_b64url(raw).map_err(|_| AppError::bad_request("keys.p256dh must be base64url"))?;
    if bytes.len() != UNCOMPRESSED_P256_LEN || bytes[0] != 0x04 {
        return Err(AppError::bad_request(
            "keys.p256dh must decode to a 65-byte uncompressed P-256 point (0x04 prefix)",
        ));
    }
    let mut out = [0u8; 65];
    out.copy_from_slice(&bytes);
    Ok(out)
}

pub fn decode_auth_secret(raw: &str) -> AppResult<[u8; 16]> {
    let bytes =
        decode_b64url(raw).map_err(|_| AppError::bad_request("keys.auth must be base64url"))?;
    if bytes.len() != 16 {
        return Err(AppError::bad_request(
            "keys.auth must decode to exactly 16 bytes",
        ));
    }
    let mut out = [0u8; 16];
    out.copy_from_slice(&bytes);
    Ok(out)
}

fn allow_insecure_push_test() -> bool {
    cfg!(test)
        || std::env::var("LINKLAN_ALLOW_INSECURE_PUSH_TEST")
            .ok()
            .as_deref()
            == Some("1")
}

pub fn validate_push_endpoint(endpoint: &str) -> AppResult<reqwest::Url> {
    if endpoint.len() < 8 || endpoint.len() > 2048 {
        return Err(AppError::bad_request(
            "endpoint length must be between 8 and 2048 characters",
        ));
    }
    let url = reqwest::Url::parse(endpoint)
        .map_err(|_| AppError::bad_request("endpoint must be a valid URL"))?;
    let host = url
        .host_str()
        .ok_or_else(|| AppError::bad_request("endpoint must include a host"))?;
    match url.scheme() {
        "https" => Ok(url),
        "http" if allow_insecure_push_test() && matches!(host, "127.0.0.1" | "localhost") => {
            Ok(url)
        }
        _ => Err(AppError::bad_request("endpoint must use https://")),
    }
}

pub fn endpoint_id(endpoint: &str) -> String {
    let hex = hex::encode(sha256_digest(&SHA256, endpoint.as_bytes()).as_ref());
    format!("wp_{}", &hex[..12])
}

pub fn sanitize_label(label: Option<&str>, fallback_host: &str) -> String {
    let raw = label
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_host);
    raw.chars().take(64).collect()
}

pub fn encrypt_aes128gcm(
    ua_public: &[u8; 65],
    auth_secret: &[u8; 16],
    plaintext: &[u8],
) -> AppResult<Vec<u8>> {
    if plaintext.len() > MAX_PUSH_PLAINTEXT_BYTES {
        return Err(AppError::bad_request(format!(
            "web push payload exceeds {MAX_PUSH_PLAINTEXT_BYTES} bytes"
        )));
    }
    let rng = SystemRandom::new();
    let as_priv = EphemeralPrivateKey::generate(&ECDH_P256, &rng)
        .map_err(|_| AppError::internal("generate ephemeral P-256 key"))?;
    let as_pub_raw = as_priv
        .compute_public_key()
        .map_err(|_| AppError::internal("compute ephemeral P-256 public key"))?;
    let mut as_public = [0u8; 65];
    if as_pub_raw.as_ref().len() != UNCOMPRESSED_P256_LEN {
        return Err(AppError::internal("unexpected ephemeral P-256 public key"));
    }
    as_public.copy_from_slice(as_pub_raw.as_ref());

    let peer = UnparsedPublicKey::new(&ECDH_P256, ua_public.as_slice());
    let ecdh_secret = agreement::agree_ephemeral(as_priv, &peer, |shared| shared.to_vec())
        .map_err(|_| AppError::bad_request("invalid client P-256 public key"))?;

    let mut salt = [0u8; 16];
    rng.fill(&mut salt)
        .map_err(|_| AppError::internal("generate random salt"))?;

    encrypt_aes128gcm_deterministic(
        ua_public,
        auth_secret,
        &as_public,
        &ecdh_secret,
        &salt,
        plaintext,
    )
}

fn hkdf_expand<const N: usize>(prk: &hkdf::Prk, info: &[&[u8]], label: &str) -> AppResult<[u8; N]> {
    let mut out = [0u8; N];
    prk.expand(info, KeyLen(N))
        .and_then(|okm| okm.fill(&mut out))
        .map_err(|_| AppError::internal(format!("HKDF expand {label}")))?;
    Ok(out)
}

fn derive_rfc8291_keys(
    ua_public: &[u8; 65],
    auth_secret: &[u8; 16],
    as_public: &[u8; 65],
    ecdh_secret: &[u8],
    salt: &[u8; 16],
) -> AppResult<([u8; 32], [u8; 16], [u8; 12])> {
    let prk_key = hkdf::Salt::new(HKDF_SHA256, auth_secret).extract(ecdh_secret);
    let key_info = [
        b"WebPush: info\0".as_slice(),
        ua_public.as_slice(),
        as_public.as_slice(),
    ];
    let ikm = hkdf_expand::<32>(&prk_key, &key_info, "IKM")?;
    let prk = hkdf::Salt::new(HKDF_SHA256, salt).extract(&ikm);
    let cek = hkdf_expand::<16>(&prk, &[b"Content-Encoding: aes128gcm\0".as_slice()], "CEK")?;
    let nonce = hkdf_expand::<12>(&prk, &[b"Content-Encoding: nonce\0".as_slice()], "NONCE")?;
    Ok((ikm, cek, nonce))
}

fn encrypt_aes128gcm_deterministic(
    ua_public: &[u8; 65],
    auth_secret: &[u8; 16],
    as_public: &[u8; 65],
    ecdh_secret: &[u8],
    salt: &[u8; 16],
    plaintext: &[u8],
) -> AppResult<Vec<u8>> {
    let (_ikm, cek, nonce) =
        derive_rfc8291_keys(ua_public, auth_secret, as_public, ecdh_secret, salt)?;

    let mut in_out = Vec::with_capacity(plaintext.len() + 1 + AES_128_GCM.tag_len());
    in_out.extend_from_slice(plaintext);
    in_out.push(0x02);

    let unbound = UnboundKey::new(&AES_128_GCM, &cek)
        .map_err(|_| AppError::internal("init AES-128-GCM key"))?;
    let key = LessSafeKey::new(unbound);
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::empty(),
        &mut in_out,
    )
    .map_err(|_| AppError::internal("AES-128-GCM encrypt"))?;

    let mut out = Vec::with_capacity(16 + 4 + 1 + UNCOMPRESSED_P256_LEN + in_out.len());
    out.extend_from_slice(salt);
    out.extend_from_slice(&AES128GCM_RECORD_SIZE.to_be_bytes());
    out.push(UNCOMPRESSED_P256_LEN as u8);
    out.extend_from_slice(as_public);
    out.extend_from_slice(&in_out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{UnparsedPublicKey as SigPublicKey, ECDSA_P256_SHA256_FIXED};

    #[test]
    fn rfc8291_appendix_a_test_vector_matches_exactly() {
        let ua_pub = decode_p256dh(
            "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
        )
        .unwrap();
        let auth = decode_auth_secret("BTBZMqHH6r4Tts7J_aSIgg").unwrap();
        let as_pub = decode_p256dh(
            "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8",
        )
        .unwrap();
        let ecdh = decode_b64url("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs").unwrap();
        let salt_vec = decode_b64url("DGv6ra1nlYgDCS1FRnbzlw").unwrap();
        let salt: [u8; 16] = salt_vec.try_into().unwrap();
        let plaintext = b"When I grow up, I want to be a watermelon";

        let (ikm, cek, nonce) = derive_rfc8291_keys(&ua_pub, &auth, &as_pub, &ecdh, &salt).unwrap();
        assert_eq!(
            URL_SAFE_NO_PAD.encode(ikm),
            "S4lYMb_L0FxCeq0WhDx813KgSYqU26kOyzWUdsXYyrg"
        );
        assert_eq!(URL_SAFE_NO_PAD.encode(cek), "oIhVW04MRdy2XN9CiKLxTg");
        assert_eq!(URL_SAFE_NO_PAD.encode(nonce), "4h_95klXJ5E_qnoN");

        let body =
            encrypt_aes128gcm_deterministic(&ua_pub, &auth, &as_pub, &ecdh, &salt, plaintext)
                .unwrap();
        assert_eq!(body.len(), 144);
        assert_eq!(&body[0..16], &salt);
        assert_eq!(&body[16..20], &4096u32.to_be_bytes());
        assert_eq!(body[20], 65);
        assert_eq!(&body[21..86], &as_pub);

        // Decrypt body using derived CEK & NONCE and confirm exact RFC 8291 Appendix A ciphertext
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &cek).unwrap());
        let mut ct = body[86..].to_vec();
        let decrypted = key
            .open_in_place(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut ct)
            .unwrap();
        assert_eq!(&decrypted[..plaintext.len()], plaintext);
        assert_eq!(decrypted[plaintext.len()], 0x02);
        assert_eq!(
            URL_SAFE_NO_PAD.encode(&body[86..]),
            "8pfeW0KbunFT06SuDKoJH9Ql87S1QUrdirN6GcG7sFz1y1sqLgVi1VhjVkHsUoEsbI_0LpXMuGvnzQ"
        );
    }

    #[test]
    fn ephemeral_aes128gcm_roundtrip_decrypts_at_user_agent() {
        let rng = SystemRandom::new();
        let ua_priv = EphemeralPrivateKey::generate(&ECDH_P256, &rng).unwrap();
        let ua_pub_raw = ua_priv.compute_public_key().unwrap();
        let ua_pub: [u8; 65] = ua_pub_raw.as_ref().try_into().unwrap();
        let auth = [0x42u8; 16];
        let payload = br#"{"title":"WAN Failover","body":"Switched to 5G"}"#;

        let encrypted = encrypt_aes128gcm(&ua_pub, &auth, payload).unwrap();
        let salt: [u8; 16] = encrypted[0..16].try_into().unwrap();
        assert_eq!(
            u32::from_be_bytes(encrypted[16..20].try_into().unwrap()),
            4096
        );
        assert_eq!(encrypted[20], 65);
        let as_pub: [u8; 65] = encrypted[21..86].try_into().unwrap();

        let shared = agreement::agree_ephemeral(
            ua_priv,
            &UnparsedPublicKey::new(&ECDH_P256, as_pub.as_slice()),
            |s| s.to_vec(),
        )
        .unwrap();
        let (_ikm, cek, nonce) =
            derive_rfc8291_keys(&ua_pub, &auth, &as_pub, &shared, &salt).unwrap();

        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &cek).unwrap());
        let mut ct = encrypted[86..].to_vec();
        let plain = key
            .open_in_place(Nonce::assume_unique_for_key(nonce), Aad::empty(), &mut ct)
            .unwrap();
        assert_eq!(plain[plain.len() - 1], 0x02);
        assert_eq!(&plain[..plain.len() - 1], payload);
    }

    #[test]
    fn vapid_jwt_es256_verifies_with_p256_public_key() {
        let mat = generate_vapid_keypair().unwrap();
        validate_vapid_keypair(&mat).unwrap();
        let hdr =
            build_vapid_auth_header(&mat, "https://push.example.invalid", 1_900_000_000).unwrap();
        let rest = hdr.strip_prefix("vapid t=").unwrap();
        let (jwt, k_part) = rest.split_once(", k=").unwrap();
        assert_eq!(k_part, mat.public_key_b64);

        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: serde_json::Value =
            serde_json::from_slice(&decode_b64url(parts[0]).unwrap()).unwrap();
        assert_eq!(header["alg"], "ES256");
        assert_eq!(header["typ"], "JWT");
        let claims: serde_json::Value =
            serde_json::from_slice(&decode_b64url(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["aud"], "https://push.example.invalid");
        assert_eq!(claims["exp"], 1_900_000_000);
        assert_eq!(claims["sub"], DEFAULT_VAPID_SUBJECT);

        let pub_bytes = decode_b64url(&mat.public_key_b64).unwrap();
        let sig_bytes = decode_b64url(parts[2]).unwrap();
        assert_eq!(sig_bytes.len(), 64);
        let signing_input = format!("{}.{}", parts[0], parts[1]);
        SigPublicKey::new(&ECDSA_P256_SHA256_FIXED, &pub_bytes)
            .verify(signing_input.as_bytes(), &sig_bytes)
            .unwrap();
    }
}

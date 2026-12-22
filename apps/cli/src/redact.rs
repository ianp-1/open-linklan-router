use std::borrow::Cow;

use linklan_types::redact::{redact_json_keys, LogRedactor};
use serde_json::Value;

const SENSITIVE_HEADERS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
];

const EXTRA_CLI_JSON_KEYS: &[&str] = &[
    "confirmation_code",
    "qr_payload",
    "bark_key",
    "ntfy_token",
    "webhook_hmac_secret",
    "smtp_password",
];

const SENSITIVE_JSON_KEYS: &[&str] = &[
    "token",
    "password",
    "secret",
    "private_key",
    "preshared_key",
    "pre_shared_key",
    "activation_code",
    "confirmation_code",
    "otp_code",
    "passphrase",
    "psk",
    "wpa_passphrase",
    "authorization",
    "qr_payload",
    "bark_key",
    "ntfy_token",
    "webhook_hmac_secret",
    "smtp_password",
];

fn contains_ci(list: &[&str], key: &str) -> bool {
    list.iter().any(|k| k.eq_ignore_ascii_case(key))
}

pub fn redact_header_value(name: &str, value: &str) -> String {
    if contains_ci(SENSITIVE_HEADERS, name.trim()) {
        "[REDACTED]".to_string()
    } else {
        redact_text(value)
    }
}

pub fn mask_token_prefix(token: &str) -> String {
    let trimmed = token.trim();
    if trimmed.len() <= 12 {
        return "[REDACTED]".to_string();
    }
    let end = trimmed
        .char_indices()
        .nth(12)
        .map_or(trimmed.len(), |(i, _)| i);
    format!("{}...", &trimmed[..end])
}

pub fn mask_phone(phone: &str) -> String {
    let trimmed = phone.trim();
    let count = trimmed.chars().count();
    if count <= 4 {
        return "****".to_string();
    }
    let nth = |n| {
        trimmed
            .char_indices()
            .nth(n)
            .map_or(trimmed.len(), |(i, _)| i)
    };
    let tail = &trimmed[nth(count - 4)..];
    if trimmed.starts_with('+') && count > 6 {
        format!("{}***{tail}", &trimmed[..nth(2)])
    } else {
        format!("***{tail}")
    }
}

pub fn mask_sms_body(body: &str) -> String {
    format!("[masked {} chars; use --reveal]", body.chars().count())
}

pub fn redact_json_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let redacted = if contains_ci(SENSITIVE_JSON_KEYS, k) {
                        match v {
                            Value::Null => Value::Null,
                            Value::String(s) if s.starts_with("llk_") => {
                                Value::String(format!("{}[REDACTED]", mask_token_prefix(s)))
                            }
                            _ => Value::String("[REDACTED]".to_string()),
                        }
                    } else {
                        redact_json_value(v)
                    };
                    (k.clone(), redacted)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(redact_json_value).collect()),
        Value::String(s) => Value::String(redact_text(s)),
        other => other.clone(),
    }
}

pub fn redact_text(input: &str) -> String {
    let stage1 = redact_json_keys(input, EXTRA_CLI_JSON_KEYS);
    let stage2 = match stage1 {
        Cow::Borrowed(s) => redact_llk_tokens(s),
        Cow::Owned(o) => match redact_llk_tokens(&o) {
            Cow::Borrowed(_) => Cow::Owned(o),
            Cow::Owned(next) => Cow::Owned(next),
        },
    };
    LogRedactor::redact(&stage2)
}

fn redact_llk_tokens(input: &str) -> Cow<'_, str> {
    let Some(mut i) = input.find("llk_") else {
        return Cow::Borrowed(input);
    };
    let (bytes, mut out, mut copied) = (input.as_bytes(), None::<String>, 0usize);
    loop {
        let mut end = i + 4;
        while bytes
            .get(end)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
        {
            end += 1;
        }
        if end - i > 12 {
            let buf = out.get_or_insert_with(|| String::with_capacity(input.len()));
            buf.push_str(&input[copied..i]);
            buf.push_str(&mask_token_prefix(&input[i..end]));
            buf.push_str("[REDACTED]");
            copied = end;
        }
        let Some(rel) = input[end..].find("llk_") else {
            break;
        };
        i = end + rel;
    }
    match out {
        None => Cow::Borrowed(input),
        Some(mut buf) => {
            buf.push_str(&input[copied..]);
            Cow::Owned(buf)
        }
    }
}

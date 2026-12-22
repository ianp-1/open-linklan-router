use std::borrow::Cow;

pub struct LogRedactor;

const FLAG_JSON: u8 = 1 << 0;
const FLAG_CONNECT: u8 = 1 << 1;
const FLAG_BEARER: u8 = 1 << 2;
const FLAG_LLK: u8 = 1 << 3;
const FLAG_NON_ASCII: u8 = 1 << 4;

impl LogRedactor {
    pub fn redact(input: &str) -> String {
        let (flags, token_dirty) = prescan_ascii_and_flags(input);
        if flags == 0 && !token_dirty {
            return input.to_owned();
        }
        let mut s = Cow::Borrowed(input);
        if (flags & FLAG_JSON) != 0 {
            s = chain(s, |x| redact_json_keys(x, &[]));
        }
        if (flags & FLAG_CONNECT) != 0 {
            s = chain(s, redact_connect_network_args);
        }
        if (flags & FLAG_BEARER) != 0 {
            s = chain(s, redact_bearer_tokens);
        }
        if (flags & FLAG_LLK) != 0 {
            s = chain(s, redact_embedded_llk);
        }
        if token_dirty || flags != 0 {
            s = chain(s, redact_tokens);
        }
        s.into_owned()
    }

    pub fn mask_iccid(iccid: &str) -> String {
        mask_edge(iccid, 4, 4)
    }

    pub fn mask_eid(eid: &str) -> String {
        mask_edge(eid, 4, 4)
    }

    pub fn mask_mac(mac: &str) -> String {
        if is_mac(mac) {
            format!("{}:**:**:{}", &mac[..5], &mac[12..])
        } else {
            "**".to_string()
        }
    }

    pub fn mask_passphrase(pass: &str) -> String {
        let count = pass.chars().count();
        if count <= 4 {
            return "••••".to_string();
        }
        let nth_byte = |n| pass.char_indices().nth(n).map_or(pass.len(), |(i, _)| i);
        format!(
            "{}••••••••{}",
            &pass[..nth_byte(4.min(count - 3))],
            &pass[nth_byte(count - 3)..]
        )
    }
}

struct LazyCow<'a> {
    src: &'a str,
    copied: usize,
    buf: Option<String>,
}

impl<'a> LazyCow<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            copied: 0,
            buf: None,
        }
    }

    fn replace(&mut self, upto: usize, repl: &str, resume: usize) {
        let buf = self
            .buf
            .get_or_insert_with(|| String::with_capacity(self.src.len()));
        buf.push_str(&self.src[self.copied..upto]);
        buf.push_str(repl);
        self.copied = resume;
    }

    fn push_quoted_redacted(&mut self, start: usize, quote: u8, resume: usize) {
        let buf = self
            .buf
            .get_or_insert_with(|| String::with_capacity(self.src.len()));
        buf.push_str(&self.src[self.copied..start]);
        buf.push(quote as char);
        buf.push_str("[REDACTED]");
        buf.push(quote as char);
        self.copied = resume;
    }

    fn finish(self) -> Cow<'a, str> {
        match self.buf {
            None => Cow::Borrowed(self.src),
            Some(mut buf) => {
                buf.push_str(&self.src[self.copied..]);
                Cow::Owned(buf)
            }
        }
    }
}

fn chain<'a>(s: Cow<'a, str>, f: impl FnOnce(&str) -> Cow<'_, str>) -> Cow<'a, str> {
    match s {
        Cow::Borrowed(b) => f(b),
        Cow::Owned(o) => match f(&o) {
            Cow::Borrowed(_) => Cow::Owned(o),
            Cow::Owned(next) => Cow::Owned(next),
        },
    }
}

fn mask_edge(s: &str, head: usize, tail: usize) -> String {
    let trimmed = s.trim();
    let count = trimmed.chars().count();
    if count <= head.saturating_add(tail) {
        return "****".to_string();
    }
    let head_end = trimmed
        .char_indices()
        .nth(head)
        .map_or(trimmed.len(), |(i, _)| i);
    let tail_start = trimmed
        .char_indices()
        .nth(count - tail)
        .map_or(trimmed.len(), |(i, _)| i);
    format!("{}...{}", &trimmed[..head_end], &trimmed[tail_start..])
}

const LUT_INTERESTING: [u8; 256] = {
    let mut t = [0u8; 256];
    let delims = b" \t\n\x0b\x0c\r,;";
    let mut i = 0;
    while i < delims.len() {
        t[delims[i] as usize] = 1;
        i += 1;
    }
    let specials = b"\":=$+-_";
    let mut j = 0;
    while j < specials.len() {
        t[specials[j] as usize] = 2;
        j += 1;
    }
    let mut d = b'0';
    while d <= b'9' {
        t[d as usize] = 3;
        d += 1;
    }
    let mut hi = 0x80;
    while hi < 256 {
        t[hi] = 4;
        hi += 1;
    }
    t
};

fn prescan_ascii_and_flags(input: &str) -> (u8, bool) {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let (mut flags, mut saw_quote, mut saw_colon, mut token_dirty) = (0u8, false, false, false);
    let (mut tok_start, mut eq_count, mut first_eq, mut colons, mut digits, mut has_plus) =
        (0usize, 0usize, 0usize, 0usize, 0usize, false);

    let check_tok =
        |start: usize, end: usize, eqs: usize, feq: usize, cols: usize, plus: bool, digs: usize| {
            let tok = &bytes[start..end];
            if eqs == 1 && matches_eq_key_suffix(&tok[..feq]) {
                return true;
            }
            if eqs > 1
                && TOKEN_SECRET_KEYS
                    .iter()
                    .any(|k| find_ascii_ci(tok, k).is_some())
            {
                return true;
            }
            cols >= 5 || (plus && digs >= 7) || digs >= 15
        };

    let mut i = 0;
    while i < len {
        let b = bytes[i];
        match LUT_INTERESTING[b as usize] {
            0 => {}
            3 => digits += 1,
            4 => flags |= FLAG_NON_ASCII,
            1 => {
                if (b == b' ' || b == b'\t')
                    && i >= 6
                    && bytes[i - 6..i].eq_ignore_ascii_case(b"bearer")
                {
                    flags |= FLAG_BEARER;
                }
                if !token_dirty && i > tok_start {
                    token_dirty =
                        check_tok(tok_start, i, eq_count, first_eq, colons, has_plus, digits);
                }
                tok_start = i + 1;
                (eq_count, first_eq, colons, digits, has_plus) = (0, 0, 0, 0, false);
            }
            _ => match b {
                b'"' => saw_quote = true,
                b':' => {
                    saw_colon = true;
                    colons += 1;
                    if i >= tok_start + 13
                        && bytes[i - 13..i].eq_ignore_ascii_case(b"authorization")
                    {
                        token_dirty = true;
                    }
                }
                b'=' => {
                    if eq_count == 0 {
                        first_eq = i - tok_start;
                    }
                    eq_count += 1;
                }
                b'$' if i >= tok_start + 5 && bytes[i - 5..i].eq_ignore_ascii_case(b"lpa:1") => {
                    token_dirty = true;
                }
                b'+' => has_plus = true,
                b'-' => {
                    if i >= tok_start + 5 && bytes[i - 5..i].eq_ignore_ascii_case(b"tskey") {
                        token_dirty = true;
                    }
                    if i >= 7
                        && i + 8 <= len
                        && &bytes[i - 7..i] == b"connect"
                        && &bytes[i + 1..i + 8] == b"network"
                    {
                        flags |= FLAG_CONNECT;
                    }
                }
                b'_' if i >= 3 && bytes[i - 3..i].eq_ignore_ascii_case(b"llk") => flags |= FLAG_LLK,
                _ => {}
            },
        }
        i += 1;
    }
    if !token_dirty && len > tok_start {
        token_dirty = check_tok(tok_start, len, eq_count, first_eq, colons, has_plus, digits);
    }
    if saw_quote && saw_colon {
        flags |= FLAG_JSON;
    }
    (flags, token_dirty)
}

#[inline]
fn is_json_secret_key(key: &str, extra_keys: &[&str]) -> bool {
    let builtin = match key.len() {
        3 => key.eq_ignore_ascii_case("psk"),
        4 => key.eq_ignore_ascii_case("body"),
        5 => key.eq_ignore_ascii_case("token"),
        6 => key.eq_ignore_ascii_case("secret"),
        8 => key.eq_ignore_ascii_case("password") || key.eq_ignore_ascii_case("otp_code"),
        10 => key.eq_ignore_ascii_case("passphrase"),
        11 => key.eq_ignore_ascii_case("private_key"),
        13 => {
            key.eq_ignore_ascii_case("preshared_key") || key.eq_ignore_ascii_case("authorization")
        }
        14 => {
            key.eq_ignore_ascii_case("wpa_passphrase") || key.eq_ignore_ascii_case("pre_shared_key")
        }
        15 => key.eq_ignore_ascii_case("activation_code"),
        _ => false,
    };
    builtin || extra_keys.iter().any(|k| key.eq_ignore_ascii_case(k))
}

/// Redacts `"<secret_key>": "<value>"` JSON string fields for the built-in secret keys
/// plus any caller-provided `extra_keys`. Returns `Cow::Borrowed` when untouched.
pub fn redact_json_keys<'a>(input: &'a str, extra_keys: &[&str]) -> Cow<'a, str> {
    let bytes = input.as_bytes();
    let Some(mut i) = bytes.iter().position(|&b| b == b'"') else {
        return Cow::Borrowed(input);
    };
    if !bytes[i + 1..].contains(&b':') {
        return Cow::Borrowed(input);
    }
    let mut out = LazyCow::new(input);
    while let Some(rel) = bytes[i..].iter().position(|&b| b == b'"') {
        let pos = i + rel;
        if let Some((key_end, key)) = scan_quoted(input, pos) {
            if is_json_secret_key(key, extra_keys) {
                let after_key = skip_ws(input, key_end);
                if bytes.get(after_key) == Some(&b':') {
                    let after_colon = skip_ws(input, after_key + 1);
                    if bytes.get(after_colon) == Some(&b'"') {
                        if let Some((val_end, _)) = scan_quoted(input, after_colon) {
                            out.replace(after_colon + 1, "[REDACTED]\"", val_end);
                            i = val_end;
                            continue;
                        }
                    }
                }
            }
        }
        i = pos + 1;
    }
    out.finish()
}

fn redact_connect_network_args(input: &str) -> Cow<'_, str> {
    let Some(mut i) = input.find("connect-network") else {
        return Cow::Borrowed(input);
    };
    let mut out = LazyCow::new(input);
    loop {
        let after_kw = i + "connect-network".len();
        let ok_before = i == 0
            || input[..i]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        let ok_after = input[after_kw..].starts_with(char::is_whitespace);
        let mut next = after_kw;
        if ok_before && ok_after {
            if let Some((_, ssid_end, _)) = next_shell_arg(input, after_kw) {
                next = ssid_end;
                if let Some((_, sec_end, sec)) = next_shell_arg(input, ssid_end) {
                    next = sec_end;
                    if sec.eq_ignore_ascii_case("wpa2") || sec.eq_ignore_ascii_case("wpa3") {
                        if let Some((pw_start, pw_end, _)) = next_shell_arg(input, sec_end) {
                            let q = input.as_bytes()[pw_start];
                            if (q == b'"' || q == b'\'') && pw_end >= pw_start + 2 {
                                out.push_quoted_redacted(pw_start, q, pw_end);
                            } else {
                                out.replace(pw_start, "[REDACTED]", pw_end);
                            }
                            next = pw_end;
                        }
                    }
                }
            }
        }
        let Some(rel) = input[next..].find("connect-network") else {
            break;
        };
        i = next + rel;
    }
    out.finish()
}

fn redact_bearer_tokens(input: &str) -> Cow<'_, str> {
    let bytes = input.as_bytes();
    if bytes.len() < 8 {
        return Cow::Borrowed(input);
    }
    let mut out = LazyCow::new(input);
    let mut i = 0;
    while i + 6 < bytes.len() {
        let Some(rel) = bytes[i..bytes.len() - 6]
            .iter()
            .position(|&b| (b | 0x20) == b'b')
        else {
            break;
        };
        let pos = i + rel;
        let ok_before = pos == 0
            || if bytes[pos - 1] < 0x80 {
                !bytes[pos - 1].is_ascii_alphanumeric() && bytes[pos - 1] != b'_'
            } else {
                let p = input[..pos].chars().next_back().unwrap();
                !p.is_alphanumeric() && p != '_'
            };
        if ok_before && bytes[pos + 1..pos + 6].eq_ignore_ascii_case(b"earer") {
            let mut val_start = pos + 6;
            while matches!(bytes.get(val_start), Some(b' ' | b'\t')) {
                val_start += 1;
            }
            if val_start > pos + 6 && val_start < bytes.len() {
                let first = bytes[val_start];
                if (first == b'"' || first == b'\'') && scan_quoted(input, val_start).is_some() {
                    let (val_end, _) = scan_quoted(input, val_start).unwrap();
                    out.push_quoted_redacted(val_start, first, val_end);
                    i = val_end;
                    continue;
                }
                let val_end = input[val_start..]
                    .find(|ch: char| {
                        ch.is_whitespace() || matches!(ch, ',' | ';' | '"' | '\'' | '}' | ']' | ')')
                    })
                    .map_or(bytes.len(), |off| val_start + off);
                if val_end > val_start {
                    out.replace(val_start, "[REDACTED]", val_end);
                    i = val_end;
                    continue;
                }
            }
        }
        i = pos + 1;
    }
    out.finish()
}

fn redact_embedded_llk(input: &str) -> Cow<'_, str> {
    let bytes = input.as_bytes();
    if bytes.len() <= 12 {
        return Cow::Borrowed(input);
    }
    let mut out = LazyCow::new(input);
    let mut i = 0;
    while i + 12 < bytes.len() {
        let Some(rel) = bytes[i..bytes.len() - 12]
            .iter()
            .position(|&b| (b | 0x20) == b'l')
        else {
            break;
        };
        let pos = i + rel;
        if bytes[pos + 1..pos + 4].eq_ignore_ascii_case(b"lk_")
            && (pos == 0 || !bytes[pos - 1].is_ascii_alphanumeric())
        {
            let mut end = pos + 4;
            while bytes
                .get(end)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
            {
                end += 1;
            }
            if end - pos > 12 {
                out.replace(pos + 11, "...[REDACTED]", end);
                i = end;
                continue;
            }
        }
        i = pos + 1;
    }
    out.finish()
}

fn skip_ws(s: &str, idx: usize) -> usize {
    s[idx..]
        .find(|c: char| !c.is_whitespace())
        .map_or(s.len(), |off| idx + off)
}

fn scan_quoted(s: &str, start: usize) -> Option<(usize, &str)> {
    let bytes = s.as_bytes();
    let quote = *bytes.get(start)?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        if quote == b'"' && bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == quote {
            return Some((i + 1, &s[start + 1..i]));
        }
        i += 1;
    }
    None
}

fn next_shell_arg(s: &str, from: usize) -> Option<(usize, usize, &str)> {
    let start = skip_ws(s, from);
    if start >= s.len() {
        return None;
    }
    if matches!(s.as_bytes()[start], b'"' | b'\'') {
        if let Some((end, inner)) = scan_quoted(s, start) {
            return Some((start, end, inner));
        }
    }
    let end = s[start..]
        .find(char::is_whitespace)
        .map_or(s.len(), |off| start + off);
    Some((start, end, &s[start..end]))
}

const TOKEN_SECRET_KEYS: &[&[u8]] = &[
    b"token=",
    b"password=",
    b"secret=",
    b"authorization:",
    b"bark_key=",
    b"hmac=",
    b"smtp_password=",
    b"wpa_passphrase=",
    b"passphrase=",
    b"pre_shared_key=",
    b"psk=",
    b"imsi=",
    b"msisdn=",
    b"cookie=",
    b"linklan_session=",
    b"session=",
    b"imei=",
    b"eid=",
    b"iccid=",
    b"sn=",
];

#[inline]
fn ends_with_ascii_ci(haystack: &[u8], suffix: &[u8]) -> bool {
    haystack.len() >= suffix.len()
        && haystack[haystack.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

#[inline]
fn matches_eq_key_suffix(lhs: &[u8]) -> bool {
    let Some(&last) = lhs.last() else {
        return false;
    };
    match last | 0x20 {
        b'n' => {
            ends_with_ascii_ci(lhs, b"sn")
                || ends_with_ascii_ci(lhs, b"token")
                || ends_with_ascii_ci(lhs, b"msisdn")
                || ends_with_ascii_ci(lhs, b"session")
        }
        b'd' => {
            ends_with_ascii_ci(lhs, b"eid")
                || ends_with_ascii_ci(lhs, b"iccid")
                || ends_with_ascii_ci(lhs, b"password")
        }
        b'e' => ends_with_ascii_ci(lhs, b"cookie") || ends_with_ascii_ci(lhs, b"passphrase"),
        b'i' => ends_with_ascii_ci(lhs, b"imsi") || ends_with_ascii_ci(lhs, b"imei"),
        b'y' => ends_with_ascii_ci(lhs, b"bark_key") || ends_with_ascii_ci(lhs, b"pre_shared_key"),
        b't' => ends_with_ascii_ci(lhs, b"secret"),
        b'c' => ends_with_ascii_ci(lhs, b"hmac"),
        b'k' => ends_with_ascii_ci(lhs, b"psk"),
        _ => false,
    }
}

fn find_ascii_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    let nlen = needle.len();
    if nlen == 0 || haystack.len() < nlen {
        return None;
    }
    let (first, limit) = (needle[0], haystack.len() - nlen);
    let mut i = 0;
    while i <= limit {
        let rel = haystack[i..=limit]
            .iter()
            .position(|&b| b.to_ascii_lowercase() == first)?;
        let pos = i + rel;
        if haystack[pos..pos + nlen].eq_ignore_ascii_case(needle) {
            return Some(pos);
        }
        i = pos + 1;
    }
    None
}

#[derive(Clone, Copy)]
enum CoreAction {
    Keep,
    PrefixRedacted(usize),
    EqValue(usize),
    SlashSegments,
    Mac(usize, usize),
    Phone,
    EdgeMask(usize, usize),
}

fn classify_core(core: &str) -> CoreAction {
    let bytes = core.as_bytes();
    let first_eq = bytes.iter().position(|&b| b == b'=');
    let has_colon = bytes.contains(&b':');
    if let Some(eq) = first_eq {
        if !has_colon && !bytes[eq + 1..].contains(&b'=') {
            if matches_eq_key_suffix(&bytes[..eq]) {
                return CoreAction::PrefixRedacted(eq + 1);
            }
        } else {
            for &key in TOKEN_SECRET_KEYS {
                if let Some(idx) = find_ascii_ci(bytes, key) {
                    return CoreAction::PrefixRedacted(idx + key.len());
                }
            }
        }
    } else if has_colon {
        if let Some(idx) = find_ascii_ci(bytes, b"authorization:") {
            return CoreAction::PrefixRedacted(idx + "authorization:".len());
        }
    }
    if bytes.contains(&b'-') {
        if let Some(idx) = find_ascii_ci(bytes, b"tskey-") {
            return CoreAction::PrefixRedacted(idx);
        }
    }
    if has_colon && bytes.contains(&b'$') {
        if let Some(idx) = find_ascii_ci(bytes, b"lpa:1$") {
            return CoreAction::PrefixRedacted(idx);
        }
    }
    if let Some(eq) = first_eq {
        if !matches!(classify_core(&core[eq + 1..]), CoreAction::Keep) {
            return CoreAction::EqValue(eq);
        }
    }
    if bytes.contains(&b'/')
        && core
            .split('/')
            .any(|seg| !seg.is_empty() && !matches!(classify_core(seg), CoreAction::Keep))
    {
        return CoreAction::SlashSegments;
    }
    let trimmed = core.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '+' && c != ':');
    let tbytes = trimmed.as_bytes();
    let offset = trimmed.as_ptr() as usize - core.as_ptr() as usize;
    if tbytes.len() == 17 && has_colon && is_mac(trimmed) {
        return CoreAction::Mac(offset, offset + 17);
    }
    if tbytes.len() >= 8 {
        let digits = tbytes.iter().filter(|b| b.is_ascii_digit()).count();
        if tbytes[0] == b'+' && digits >= 7 {
            return CoreAction::Phone;
        }
        if (digits == tbytes.len() && (15..=32).contains(&digits)) || is_iccid_like(trimmed) {
            return CoreAction::EdgeMask(offset, offset + trimmed.len());
        }
    }
    CoreAction::Keep
}

fn write_core_action(core: &str, action: CoreAction, out: &mut String) {
    match action {
        CoreAction::Keep => out.push_str(core),
        CoreAction::PrefixRedacted(n) => {
            out.push_str(&core[..n]);
            out.push_str("[REDACTED]");
        }
        CoreAction::EqValue(eq) => {
            out.push_str(&core[..eq + 1]);
            let v = &core[eq + 1..];
            write_core_action(v, classify_core(v), out);
        }
        CoreAction::SlashSegments => {
            for (idx, seg) in core.split('/').enumerate() {
                if idx > 0 {
                    out.push('/');
                }
                if !seg.is_empty() {
                    write_core_action(seg, classify_core(seg), out);
                }
            }
        }
        CoreAction::Mac(s, e) => {
            let mac = &core[s..e];
            out.push_str(&mac[..5]);
            out.push_str(":**:**:");
            out.push_str(&mac[12..]);
        }
        CoreAction::Phone => out.push_str("[PHONE_REDACTED]"),
        CoreAction::EdgeMask(s, e) => {
            let sub = &core[s..e];
            if sub.len() <= 8 {
                out.push_str("****");
            } else {
                out.push_str(&sub[..4]);
                out.push_str("...");
                out.push_str(&sub[sub.len() - 4..]);
            }
        }
    }
}

fn redact_tokens(input: &str) -> Cow<'_, str> {
    let mut out: Option<String> = None;
    let mut offset = 0usize;
    for tok in input.split_inclusive(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let suffix_len = tok
            .bytes()
            .rev()
            .take_while(|b| b.is_ascii_whitespace() || *b == b',' || *b == b';')
            .count();
        let (core, suffix) = tok.split_at(tok.len() - suffix_len);
        match (&mut out, classify_core(core)) {
            (None, CoreAction::Keep) => {}
            (Some(buf), CoreAction::Keep) => buf.push_str(tok),
            (opt, act) => {
                let buf = opt.get_or_insert_with(|| {
                    let mut s = String::with_capacity(input.len());
                    s.push_str(&input[..offset]);
                    s
                });
                write_core_action(core, act, buf);
                buf.push_str(suffix);
            }
        }
        offset += tok.len();
    }
    out.map_or(Cow::Borrowed(input), Cow::Owned)
}

#[inline]
fn is_iccid_like(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() > 20 {
        return false;
    }
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    digits >= 18 && bytes[digits..].iter().all(|b| matches!(b, b'F' | b'f'))
}

#[inline]
fn is_mac(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 17
        && b.iter().enumerate().all(|(i, &ch)| {
            if i % 3 == 2 {
                ch == b':'
            } else {
                ch.is_ascii_hexdigit()
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redactor_masks_sensitive_tokens_and_ids() {
        let input = "token=secret12345 imei=89049032000000000000000000009012 mac=02:00:aa:bb:00:03 phone=+15550148820";
        let out = LogRedactor::redact(input);
        assert!(!out.contains("secret12345"));
        assert!(!out.contains("00000000000000"));
        assert!(!out.contains("aa:bb"));
        assert!(!out.contains("5550148820"));
    }

    #[test]
    fn redactor_masks_wifi_tailscale_esim_and_session_secrets() {
        let input = "passphrase=wifi1 psk=p2 pre_shared_key=p3 wpa_passphrase=p4 imsi=310410999888777 msisdn=+15550109999 cookie=abc linklan_session=sess1 session=sess2 tskey-auth-k999-xyz LPA:1$smdp.example.com$MATCH123 lpa:1$lower.example$code2";
        let out = LogRedactor::redact(input);
        for leaked in [
            "wifi1",
            "p2",
            "p3",
            "p4",
            "310410999888777",
            "5550109999",
            "cookie=abc",
            "sess1",
            "sess2",
            "tskey-auth-k999-xyz",
            "smdp.example.com",
            "MATCH123",
            "lower.example",
            "code2",
        ] {
            assert!(!out.contains(leaked), "leaked {leaked} in {out}");
        }
        assert!(out.contains("[REDACTED]"));
    }

    #[test]
    fn redactor_masks_f_padded_iccid_in_url_path() {
        let input = "POST /api/esim/profiles/8901000000000000099F/enable -> 500";
        let out = LogRedactor::redact(input);
        assert!(
            !out.contains("8901000000000000099F"),
            "leaked raw ICCID in {out}"
        );
        assert!(out.contains("8901...099F"), "missing masked ICCID in {out}");
    }

    #[test]
    fn redactor_masks_json_wifi_secrets_and_connect_network_passphrases() {
        let json_input = r#"{"ssid":"Hotel","psk":"s3cr3t p@ss","passphrase": "two \"words\"","wpa_passphrase":"wpapw","pre_shared_key":"prekey","empty":null}"#;
        let json_out = LogRedactor::redact(json_input);
        for leaked in ["s3cr3t", "p@ss", "two", "words", "wpapw", "prekey"] {
            assert!(!json_out.contains(leaked), "leaked {leaked} in {json_out}");
        }
        assert!(json_out.contains(r#""ssid":"Hotel""#), "got {json_out}");
        assert!(json_out.contains(r#""empty":null"#), "got {json_out}");

        let out1 = LogRedactor::redact(
            "cmd wifi connect-network HotelWifi wpa2 SuperSecret123 -b 02:00:aa:bb:00:03",
        );
        assert!(
            !out1.contains("SuperSecret123") && !out1.contains("aa:bb"),
            "got {out1}"
        );
        assert!(out1.contains("HotelWifi wpa2 [REDACTED]"), "got {out1}");

        let out2 = LogRedactor::redact(
            "cmd wifi connect-network \"My Hotel\" wpa3 \"pass with spaces\" -h",
        );
        assert!(!out2.contains("pass with spaces"), "got {out2}");
        assert!(
            out2.contains("\"My Hotel\" wpa3 \"[REDACTED]\" -h"),
            "got {out2}"
        );

        let out3 = LogRedactor::redact("cmd wifi connect-network 'Cafe' wpa2 'p@ss,semi;eq=1'");
        assert!(!out3.contains("p@ss"), "got {out3}");
        assert!(out3.contains("'Cafe' wpa2 '[REDACTED]'"), "got {out3}");

        let out4 =
            LogRedactor::redact("cmd wifi connect-network FreeWifi open -b 02:00:aa:bb:00:03");
        assert!(
            out4.contains("FreeWifi open -b 02:00:**:**:00:03"),
            "got {out4}"
        );
    }

    #[test]
    fn redactor_masks_expanded_json_secret_keys() {
        let input = r#"{"token":"tok_val_1","password":"pw_val_2","secret":"sec_val_3","private_key":"priv_val_4","preshared_key":"psk_val_5","activation_code":"LPA:1$host$code6","otp_code":"948271","body":"Your code is 948271","authorization":"Bearer auth_val_8","safe_field":"keep_me"}"#;
        let out = LogRedactor::redact(input);
        for leaked in [
            "tok_val_1",
            "pw_val_2",
            "sec_val_3",
            "priv_val_4",
            "psk_val_5",
            "code6",
            "948271",
            "Your code is",
            "auth_val_8",
        ] {
            assert!(!out.contains(leaked), "leaked {leaked} in {out}");
        }
        assert!(out.contains(r#""safe_field":"keep_me""#), "got {out}");
    }

    #[test]
    fn redactor_masks_quoted_and_embedded_llk_tokens_without_breaking_prefix() {
        let json_tok = r#"{"token":"llk_aaaa_aaaa_bbbb_bbbb_cccc_cccc","custom":"llk_dddd_dddd_eeee_eeee_ffff_ffff","token_prefix":"llk_aaaa_aaa"}"#;
        let out = LogRedactor::redact(json_tok);
        assert!(
            !out.contains("bbbb_bbbb_cccc") && !out.contains("eeee_eeee_ffff"),
            "got {out}"
        );
        assert!(out.contains(r#""token":"[REDACTED]""#), "got {out}");
        assert!(
            out.contains(r#""custom":"llk_dddd_dd...[REDACTED]""#),
            "got {out}"
        );
        assert!(
            out.contains(r#""token_prefix":"llk_aaaa_aaa""#),
            "got {out}"
        );

        let out_q = LogRedactor::redact(
            r#"auth failed for "llk_aabbccddeeff001122334455" in path /x/llk_99887766554433221100"#,
        );
        assert!(
            !out_q.contains("aabbccddeeff001122334455") && !out_q.contains("99887766554433221100"),
            "got {out_q}"
        );
        assert!(
            out_q.contains(r#""llk_aabbccd...[REDACTED]""#),
            "got {out_q}"
        );
    }

    #[test]
    fn redactor_masks_bearer_tokens_across_whitespace_boundaries() {
        for (input, secret) in [
            (
                "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig",
                "eyJhbGciOiJIUzI1NiJ9",
            ),
            (
                "header bearer non_llk_secret_token_42, ok=1",
                "non_llk_secret_token_42",
            ),
            ("raw=\"Bearer quoted_secret_99\" done", "quoted_secret_99"),
            ("Bearer \"space secret token\" next", "space secret token"),
        ] {
            let out = LogRedactor::redact(input);
            assert!(
                !out.contains(secret) && out.contains("[REDACTED]"),
                "got {out}"
            );
        }
        let nl_out = LogRedactor::redact("header Bearer\nnext_line_ok");
        assert!(nl_out.contains("next_line_ok"), "got {nl_out}");
    }

    #[test]
    fn mask_edge_is_utf8_safe_and_short_international_phones_redacted() {
        assert_eq!(LogRedactor::mask_iccid("123é567890"), "123é...7890");
        assert_eq!(LogRedactor::mask_eid("éééééééééé"), "éééé...éééé");
        assert_eq!(LogRedactor::mask_iccid("éééééééé"), "****");
        let short_phones = LogRedactor::redact("call +1234567 and +441234567 ok +123456");
        assert!(!short_phones.contains("1234567") && !short_phones.contains("441234567"));
        assert!(short_phones.contains("[PHONE_REDACTED]") && short_phones.contains("+123456"));
    }
}

fn extract_extended_cmd(seg: &str) -> Option<&str> {
    if seg.starts_with('+') {
        return Some(seg);
    }
    let after_at = seg.strip_prefix("AT")?;
    if after_at.starts_with('+') {
        return Some(after_at);
    }
    let plus_idx = after_at.find('+')?;
    let prefix = &after_at[..plus_idx];
    if prefix
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'&')
    {
        Some(&after_at[plus_idx..])
    } else {
        None
    }
}

fn is_mode_one(rest: &str) -> bool {
    let first_arg = rest.split(',').next().unwrap_or("");
    let trimmed = first_arg.trim_start_matches('0');
    trimmed == "1"
}

fn is_cfun_reset(rest: &str) -> bool {
    rest.split(',')
        .nth(1)
        .is_some_and(|arg| arg.trim_start_matches('0') == "1")
}

/// Normalize one AT segment (strip whitespace/control chars, ASCII uppercase)
/// into a stack buffer when possible, with zero-copy fast path when already
/// normalized uppercase ASCII.
#[inline]
fn with_normalized_segment(raw_seg: &str, mut f: impl FnMut(&str) -> bool) -> bool {
    let bytes = raw_seg.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    if bytes.len() <= 256 {
        let mut needs_norm = false;
        let mut is_ascii = true;
        for &b in bytes {
            if b >= 0x80 {
                is_ascii = false;
                break;
            }
            if b.is_ascii_lowercase() || b.is_ascii_whitespace() || b.is_ascii_control() {
                needs_norm = true;
            }
        }
        if is_ascii {
            if !needs_norm {
                return f(raw_seg);
            }
            let mut buf = [0u8; 256];
            let mut len = 0usize;
            for &b in bytes {
                if !b.is_ascii_whitespace() && !b.is_ascii_control() {
                    buf[len] = b.to_ascii_uppercase();
                    len += 1;
                }
            }
            if len == 0 {
                return false;
            }
            // SAFETY: Every written byte is a valid ASCII byte (<= 0x7F).
            let seg = unsafe { std::str::from_utf8_unchecked(&buf[..len]) };
            return f(seg);
        }
    }

    let mut owned = String::with_capacity(raw_seg.len());
    for c in raw_seg.chars() {
        if !c.is_whitespace() && !c.is_control() {
            owned.push(c.to_ascii_uppercase());
        }
    }
    if owned.is_empty() {
        return false;
    }
    f(&owned)
}

#[inline]
fn is_base_seg_denylisted(seg: &str) -> bool {
    if seg.len() >= 7 && seg.as_bytes().contains(&b'=') && seg.contains("WIFIPA=") {
        return true;
    }
    if let Some(ext) = extract_extended_cmd(seg) {
        if ext.as_bytes().get(1) != Some(&b'E') {
            return false;
        }
        if ext.starts_with("+EMACW")
            || ext.starts_with("+EIMEI")
            || ext.starts_with("+ERFTX=")
            || ext.starts_with("+ETXANT=")
        {
            return true;
        }
        if let Some(rest) = ext.strip_prefix("+EGMC=") {
            if is_mode_one(rest) && (rest.contains("NRFORCETXRX") || rest.contains("NRFORCEDTX")) {
                return true;
            }
        }
        if let Some(rest) = ext.strip_prefix("+EGMR=") {
            if is_mode_one(rest) {
                return true;
            }
        }
        if let Some(rest) = ext.strip_prefix("+EUSBMODE=") {
            if is_mode_one(rest) {
                return true;
            }
        }
    }
    false
}

#[inline]
fn is_user_extra_seg_denylisted(seg: &str) -> bool {
    if seg.as_bytes().contains(&b'^') && seg.contains("^NVWR") {
        return true;
    }
    if let Some(ext) = extract_extended_cmd(seg) {
        match ext.as_bytes().get(1).copied() {
            Some(b'C') => {
                if ext.starts_with("+CPIN=")
                    || ext.starts_with("+CGLA=")
                    || ext.starts_with("+CSIM=")
                    || ext.starts_with("+CRSM=")
                    || ext.starts_with("+CLCK")
                    || ext.starts_with("+CPWD")
                    || ext.starts_with("+CCHO")
                {
                    return true;
                }
                if let Some(rest) = ext.strip_prefix("+CFUN=") {
                    if is_cfun_reset(rest) {
                        return true;
                    }
                }
            }
            Some(b'E')
                if ext.starts_with("+ECGLA=")
                    || ext.starts_with("+ECRLA=")
                    || ext.starts_with("+ECLCK")
                    || ext.starts_with("+EBOOT")
                    || ext.starts_with("+EPIN")
                    || ext.starts_with("+ESUO")
                    || ext.starts_with("+EAPVSIM=")
                    || ext.starts_with("+ESIMPOWER=")
                    || ext.starts_with("+EBTSAP=")
                    || ext.starts_with("+EMMCHLCK=") =>
            {
                return true;
            }
            Some(b'Q') if ext.starts_with("+QNVW") || ext.starts_with("+QPRTPARA") => {
                return true;
            }
            _ => {}
        }
    }
    false
}

pub fn is_at_denylisted(cmd: &str) -> bool {
    for raw_seg in cmd.split([';', '\r', '\n']) {
        if with_normalized_segment(raw_seg, is_base_seg_denylisted) {
            return true;
        }
    }
    false
}

/// Stricter denylist enforced on user-submitted `/api/modem/at` commands.
/// Blocks modem resets (`+CFUN=*,1`), SIM PIN writes (`+CPIN=`), and raw UICC/SIM
/// APDU channels (`+CGLA=`, `+CSIM=`, `+CRSM=`) while still allowing internal
/// services (eSIM ISD-R / modem reset endpoint) to use `is_at_denylisted`.
pub fn is_user_at_denylisted(cmd: &str) -> bool {
    for raw_seg in cmd.split([';', '\r', '\n']) {
        if with_normalized_segment(raw_seg, |seg| {
            is_base_seg_denylisted(seg) || is_user_extra_seg_denylisted(seg)
        }) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_chained_and_whitespace_denylist_bypasses() {
        for blocked in [
            "AT+EGMR=1,7,\"123\"",
            "at+egmr=1,7,\"0\"",
            "AT + EGMR = 1 , 7 , \"123\"",
            "AT;+EGMR=1,7,\"123\"",
            "AT; +EGMR = 1,7,\"123\"",
            "ATE0;+EUSBMODE=1",
            "ATE0; AT + EUSBMODE = 1",
            "ATE0+EGMR=1,7,\"123\"",
            "ATQ0V1+EUSBMODE=1",
            "AT\r+EGMR=1,7,\"123\"",
            "AT\n+EMACW=1,\"001122334455\"",
            "AT;+EIMEI=\"123\"",
            "AT+ECSQ; WIFIPA = test",
            "AT+EGMR=01,7,\"123\"",
            "AT+ERFTX=1,0,0,0",
            "at + etxant = 1,5,0,78,1",
            "AT+EGMC=1,\"NrForceTxRx\",1,0,0,1",
            "AT; +egmc = 01 , \"NrForcedTx\" , 1",
        ] {
            assert!(is_at_denylisted(blocked), "should block: {blocked}");
        }

        for allowed in [
            "AT",
            "ATE0",
            "AT+ECSQ",
            "AT+EGMR=0,7",
            "AT+EUSBMODE=0",
            "AT+EUSBMODE?",
            "AT+COPS=?",
            "AT+EPBSEH?",
            "AT+EGMC=1,\"endc_deactivation\",0,0",
            "AT+EGMC=0,\"endc_deactivation\"",
            "AT;+ECSQ;+ECELL",
        ] {
            assert!(!is_at_denylisted(allowed), "should allow: {allowed}");
        }
    }

    #[test]
    fn user_at_denylist_blocks_reset_pin_and_raw_apdu_while_allowing_reads() {
        for blocked in [
            "AT+CFUN=1,1",
            "at + cfun = 1 , 01",
            "AT;+CFUN=0,1",
            "AT+CPIN=\"1234\"",
            "AT+CPIN=1234",
            "AT; +CPIN = \"0000\"",
            "AT+CGLA=1,10,\"80E2910000\"",
            "AT+CSIM=14,\"00A40400023F00\"",
            "AT+CRSM=176,12258,0,0,10",
            "AT+EGMR=1,7,\"0\"",
            "AT+CLCK=\"SC\",1,\"1234\"",
            "AT+CPWD=\"SC\",\"1234\",\"5678\"",
            "AT+CCHO=\"A0000005591010FFFFFFFF8900000100\"",
            "AT+EBOOT=1",
            "AT+EPIN=1",
            "AT+ESUO=4",
            "AT^NVWR=50001,4,01 02 03 04",
            "at; ^nvwr=1,1,00",
            "AT+QNVW=1,0,\"00\"",
            "AT+QPRTPARA=1",
            "AT+EMMCHLCK=1,7,0,300,42,3",
            "AT+EMMCHLCK=0",
            "AT+ECGLA=0,1,10,\"80E2910000\"",
            "AT+ECRLA=0,176,12258,0,0,10,0",
            "AT+ECLCK=0,\"SC\",1,\"1234\"",
            "AT+EAPVSIM=1,1",
            "AT+ESIMPOWER=0",
            "AT+EBTSAP=1",
            "AT+ERFTX=1,0,0,0",
            "AT+EGMC=1,\"NrForceTxRx\",1,0,0,1",
        ] {
            assert!(
                is_user_at_denylisted(blocked),
                "user AT denylist should block: {blocked}"
            );
        }

        for allowed in [
            "AT",
            "AT+CPIN?",
            "AT+CSQ",
            "AT+ECSQ",
            "AT+CFUN?",
            "AT+COPS?",
            "AT+EMMCHLCK?",
            "AT+EGMC=0,\"endc_deactivation\"",
        ] {
            assert!(
                !is_user_at_denylisted(allowed),
                "user AT denylist should allow: {allowed}"
            );
        }

        // Internal hardware denylist must still permit eSIM APDU and modem reset.
        assert!(!is_at_denylisted("AT+CGLA=1,10,\"80E2910000\""));
        assert!(!is_at_denylisted("AT+CFUN=1,1"));
        assert!(!is_at_denylisted("AT+EMMCHLCK=1,7,0,300,42,3"));
        assert!(!is_at_denylisted(
            "AT+CCHO=\"A0000005591010FFFFFFFF8900000100\""
        ));
    }
}

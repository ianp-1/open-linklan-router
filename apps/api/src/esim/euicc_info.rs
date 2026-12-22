use crate::types::EuiccHardwareInfo;
use linklan_modem::ber::{
    decode_be_u64, find_child_bytes, find_child_utf8, parse_tlv, parse_tlv_sequence,
};

fn format_version(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    if bytes.len() <= 4 {
        Some(
            bytes
                .iter()
                .map(|b| b.to_string())
                .collect::<Vec<_>>()
                .join("."),
        )
    } else {
        Some(hex::encode_upper(bytes))
    }
}

fn count_child_tlvs(bytes: &[u8]) -> Option<u32> {
    let seq = parse_tlv_sequence(bytes).ok()?;
    u32::try_from(seq.len()).ok()
}

pub(crate) fn parse_euicc_info2(bf22: &[u8], bf20: Option<&[u8]>) -> Option<EuiccHardwareInfo> {
    let raw_info1_hex = bf20.filter(|b| !b.is_empty()).map(hex::encode_upper);
    let Ok((0xBF22, val, _)) = parse_tlv(bf22) else {
        return raw_info1_hex.map(|h| EuiccHardwareInfo {
            raw_info1_hex: Some(h),
            ..Default::default()
        });
    };
    let ext_res = find_child_bytes(val, 0x84);
    let free_nvm_bytes = ext_res
        .and_then(|r| find_child_bytes(r, 0x82))
        .and_then(|b| decode_be_u64(b).ok());
    let free_ram_bytes = ext_res
        .and_then(|r| find_child_bytes(r, 0x83))
        .and_then(|b| decode_be_u64(b).ok());
    let ci_key_count = find_child_bytes(val, 0xA9)
        .or_else(|| find_child_bytes(val, 0xAA))
        .and_then(count_child_tlvs);

    Some(EuiccHardwareInfo {
        svn: find_child_bytes(val, 0x82).and_then(format_version),
        profile_version: find_child_bytes(val, 0x81).and_then(format_version),
        firmware_version: find_child_bytes(val, 0x83).and_then(format_version),
        pp_version: find_child_bytes(val, 0x04).and_then(format_version),
        sas_accreditation: find_child_utf8(val, 0x8C)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        free_nvm_bytes,
        free_ram_bytes,
        ci_key_count,
        raw_info1_hex,
        raw_info2_hex: Some(hex::encode_upper(bf22)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use linklan_modem::ber::encode_tlv;

    #[test]
    fn parses_full_bf22_and_raw_bf20() {
        let mut ext = encode_tlv(0x82, &0x04_00_00u32.to_be_bytes()[1..]);
        ext.extend_from_slice(&encode_tlv(0x83, &0x01_00_00u32.to_be_bytes()[1..]));

        let mut ci_list = encode_tlv(0x04, &[0x01; 20]);
        ci_list.extend_from_slice(&encode_tlv(0x04, &[0x02; 20]));

        let mut body = encode_tlv(0x81, &[2, 3, 1]);
        body.extend_from_slice(&encode_tlv(0x82, &[2, 2, 0]));
        body.extend_from_slice(&encode_tlv(0x83, &[4, 1, 2]));
        body.extend_from_slice(&encode_tlv(0x84, &ext));
        body.extend_from_slice(&encode_tlv(0x04, &[2, 2, 1]));
        body.extend_from_slice(&encode_tlv(0x8C, b"GSMA-SAS-UP-TEST"));
        body.extend_from_slice(&encode_tlv(0xA9, &ci_list));

        let bf22 = encode_tlv(0xBF22, &body);
        let bf20 = encode_tlv(0xBF20, &encode_tlv(0x82, &[2, 2, 0]));

        let info = parse_euicc_info2(&bf22, Some(&bf20)).unwrap();
        assert_eq!(info.profile_version.as_deref(), Some("2.3.1"));
        assert_eq!(info.svn.as_deref(), Some("2.2.0"));
        assert_eq!(info.firmware_version.as_deref(), Some("4.1.2"));
        assert_eq!(info.pp_version.as_deref(), Some("2.2.1"));
        assert_eq!(info.sas_accreditation.as_deref(), Some("GSMA-SAS-UP-TEST"));
        assert_eq!(info.free_nvm_bytes, Some(262_144));
        assert_eq!(info.free_ram_bytes, Some(65_536));
        assert_eq!(info.ci_key_count, Some(2));
        assert_eq!(
            info.raw_info2_hex.as_deref(),
            Some(hex::encode_upper(&bf22).as_str())
        );
        assert_eq!(
            info.raw_info1_hex.as_deref(),
            Some(hex::encode_upper(&bf20).as_str())
        );
    }

    #[test]
    fn parses_minimal_sim_la7_bf22_and_handles_invalid_input() {
        let minimal = encode_tlv(0xBF22, &[0x82, 0x02, 0x02, 0x02, 0x83, 0x01, 0x01]);
        let info = parse_euicc_info2(&minimal, None).unwrap();
        assert_eq!(info.svn.as_deref(), Some("2.2"));
        assert_eq!(info.firmware_version.as_deref(), Some("1"));
        assert_eq!(info.raw_info1_hex, None);
        assert!(parse_euicc_info2(&[0x00, 0x01], None).is_none());
    }
}

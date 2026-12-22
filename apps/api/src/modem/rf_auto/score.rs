use crate::types::{LteAnchorMetrics, NrLegMetrics};

#[derive(Debug, Clone, Copy)]
pub struct RfScoreInput<'a> {
    pub network_mode: &'a str,
    pub rsrp: f64,
    pub rsrq: f64,
    pub sinr: f64,
    pub ca_bandwidth_mhz: f64,
    pub ca_summary: &'a str,
    pub rtt_ms: Option<u32>,
    pub lte_anchor: Option<&'a LteAnchorMetrics>,
    pub nr_leg: Option<&'a NrLegMetrics>,
}

/// Compute composite 0..=100 RF quality score from:
/// - SINR (30 pts)
/// - RSRP (30 pts)
/// - RSRQ (15 pts)
/// - CA Bandwidth MHz (15 pts)
/// - RTT ms (10 pts)
pub fn compute_rf_score(inp: RfScoreInput<'_>) -> u8 {
    let RfScoreInput {
        network_mode,
        rsrp,
        rsrq,
        sinr,
        ca_bandwidth_mhz,
        ca_summary,
        rtt_ms,
        lte_anchor,
        nr_leg,
    } = inp;
    if network_mode.eq_ignore_ascii_case("No Service")
        || network_mode.eq_ignore_ascii_case("Unknown")
        || !rsrp.is_finite()
        || rsrp >= 0.0
        || rsrp <= -138.0
    {
        return 0;
    }

    // In 5G NSA, blend LTE anchor and NR leg if both are present so a weak anchor or weak SCG
    // accurately lowers composite RF quality.
    let (eff_rsrp, eff_rsrq, eff_sinr) = match (lte_anchor, nr_leg) {
        (Some(lte), Some(nr)) => (
            (lte.rsrp * 0.4) + (nr.rsrp * 0.6),
            (lte.rsrq * 0.4) + (nr.rsrq * 0.6),
            (lte.sinr * 0.4) + (nr.sinr * 0.6),
        ),
        _ => (rsrp, rsrq, sinr),
    };

    let sinr_pts = normalize_linear(eff_sinr, -5.0, 25.0) * 30.0;
    let rsrp_pts = normalize_linear(eff_rsrp, -120.0, -75.0) * 30.0;
    let rsrq_pts = normalize_linear(eff_rsrq, -20.0, -6.0) * 15.0;

    let eff_bw = if ca_bandwidth_mhz > 0.0 {
        ca_bandwidth_mhz
    } else if ca_summary.contains('+') {
        30.0
    } else if !ca_summary.is_empty() {
        10.0
    } else {
        0.0
    };
    let bw_pts = if eff_bw >= 80.0 {
        15.0
    } else if eff_bw >= 40.0 {
        12.0 + ((eff_bw - 40.0) / 40.0) * 3.0
    } else if eff_bw >= 20.0 {
        9.0 + ((eff_bw - 20.0) / 20.0) * 3.0
    } else if eff_bw >= 10.0 {
        5.0 + ((eff_bw - 10.0) / 10.0) * 4.0
    } else if eff_bw > 0.0 {
        (eff_bw / 10.0) * 5.0
    } else {
        0.0
    };

    let rtt_pts = match rtt_ms {
        Some(ms) => (1.0 - normalize_linear(f64::from(ms), 25.0, 250.0)) * 10.0,
        None => 6.0,
    };

    (sinr_pts + rsrp_pts + rsrq_pts + bw_pts + rtt_pts)
        .round()
        .clamp(0.0, 100.0) as u8
}

fn normalize_linear(val: f64, low: f64, high: f64) -> f64 {
    if !val.is_finite() || high <= low {
        return 0.0;
    }
    ((val - low) / (high - low)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_no_service_weak_and_strong_5g_appropriately() {
        assert_eq!(
            compute_rf_score(RfScoreInput {
                network_mode: "No Service",
                rsrp: -120.0,
                rsrq: -20.0,
                sinr: -5.0,
                ca_bandwidth_mhz: 0.0,
                ca_summary: "",
                rtt_ms: None,
                lte_anchor: None,
                nr_leg: None,
            }),
            0
        );
        let strong = compute_rf_score(RfScoreInput {
            network_mode: "5G NSA",
            rsrp: -78.0,
            rsrq: -7.0,
            sinr: 24.0,
            ca_bandwidth_mhz: 100.0,
            ca_summary: "B7 + n78",
            rtt_ms: Some(22),
            lte_anchor: None,
            nr_leg: None,
        });
        assert!(strong >= 90, "expected strong 5G >= 90, got {strong}");

        let weak = compute_rf_score(RfScoreInput {
            network_mode: "LTE",
            rsrp: -118.0,
            rsrq: -18.0,
            sinr: -2.0,
            ca_bandwidth_mhz: 5.0,
            ca_summary: "B28",
            rtt_ms: Some(220),
            lte_anchor: None,
            nr_leg: None,
        });
        assert!(weak <= 20, "expected weak LTE <= 20, got {weak}");
    }
}

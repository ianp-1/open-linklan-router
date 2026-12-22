use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::clock::now_rfc3339;
use crate::error::{AppError, AppResult};
use crate::events::publish_power_event;
use crate::sysfs::battery::{MAX_TOP_UP_TIMEOUT_SECS, MIN_TOP_UP_TIMEOUT_SECS};
use crate::types::{
    DeskChargePreset, PowerChargingStatus, PowerChargingUpdateRequest, PowerHardwareResponse,
    PowerLedsStatus, PowerThermalsStatus, PowerTopUpRequest, ThermalGovernorResponse,
    ThermalGovernorUpdateRequest,
};

use super::auth::{Authed, AuthedOrLcd};
use super::HttpContext;

pub fn router() -> Router<HttpContext> {
    Router::new()
        .route(
            "/api/power/charging",
            get(get_power_charging).put(put_power_charging),
        )
        .route("/api/power/top-up", post(post_power_top_up))
        .route("/api/power/hardware", get(get_power_hardware))
        .route(
            "/api/power/thermal-governor",
            get(get_thermal_governor).put(put_thermal_governor),
        )
        .route(
            "/api/power/leds",
            get(power_leds_static).put(power_leds_static),
        )
        .route("/api/power/thermals", get(get_power_thermals))
}

pub async fn get_power_charging(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<PowerChargingStatus>> {
    Ok(Json(ctx.app.sysfs.get_enriched_charging().await?))
}

pub async fn put_power_charging(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
    Json(req): Json<PowerChargingUpdateRequest>,
) -> AppResult<Json<PowerChargingStatus>> {
    let updated = ctx.app.sysfs.update_charging(req).await?;
    let (persist_en, persist_soc, persist_ibat) = ctx
        .app
        .sysfs
        .desired_user_cap()
        .map(|u| (u.enable_sc, u.sc_tuisoc, u.sc_ibat_limit))
        .unwrap_or((updated.enable_sc, updated.sc_tuisoc, updated.sc_ibat_limit));
    let preset = DeskChargePreset::from_settings(persist_en, persist_soc);
    ctx.app
        .config_store
        .update(|cfg| {
            cfg.power.enable_sc = persist_en;
            cfg.power.sc_tuisoc = persist_soc;
            cfg.power.sc_ibat_limit = persist_ibat;
            cfg.power.desk_preset = preset;
        })
        .await?;
    publish_power_event(&ctx.app.events, &ctx.app.sysfs, &updated, now_rfc3339()).await;
    Ok(Json(updated))
}

pub async fn post_power_top_up(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
    Json(req): Json<PowerTopUpRequest>,
) -> AppResult<Json<PowerChargingStatus>> {
    if let Some(t) = req.timeout_s {
        if !(MIN_TOP_UP_TIMEOUT_SECS..=MAX_TOP_UP_TIMEOUT_SECS).contains(&t) {
            return Err(AppError::bad_request(format!(
                "timeout_s must be between {MIN_TOP_UP_TIMEOUT_SECS} and {MAX_TOP_UP_TIMEOUT_SECS} seconds"
            )));
        }
    }
    if req.enabled {
        ctx.app.sysfs.start_top_up(req.timeout_s).await?;
    } else {
        ctx.app.sysfs.cancel_top_up().await?;
    }
    let updated = ctx.app.sysfs.get_enriched_charging().await?;
    publish_power_event(&ctx.app.events, &ctx.app.sysfs, &updated, now_rfc3339()).await;
    Ok(Json(updated))
}

pub async fn get_power_hardware(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<PowerHardwareResponse>> {
    // Keep sysfs blocking calls sequential to uphold MaxBlockingThreads <= 4.
    let hw = ctx.app.sysfs.get_power_hardware_telemetry().await?;
    let usb_inventory = ctx.app.sysfs.get_usb_inventory().await?;
    Ok(Json(PowerHardwareResponse {
        adc: hw.adc,
        usb_pd: hw.usb_pd,
        usb_inventory,
    }))
}

pub async fn get_thermal_governor(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<ThermalGovernorResponse>> {
    Ok(Json(
        ctx.app
            .services
            .thermal
            .get_response(&ctx.app.modem)
            .await?,
    ))
}

pub async fn put_thermal_governor(
    _auth: AuthedOrLcd,
    State(ctx): State<HttpContext>,
    Json(req): Json<ThermalGovernorUpdateRequest>,
) -> AppResult<Json<ThermalGovernorResponse>> {
    let resp = ctx
        .app
        .services
        .thermal
        .set_profile(req.profile, &ctx.app.modem)
        .await?;
    ctx.app
        .config_store
        .update(|cfg| {
            cfg.power.power_profile = req.profile;
        })
        .await?;
    Ok(Json(resp))
}

pub async fn power_leds_static(_auth: AuthedOrLcd) -> Json<PowerLedsStatus> {
    Json(PowerLedsStatus {
        stealth_mode: true,
        leds: vec![],
    })
}

pub async fn get_power_thermals(
    _auth: Authed,
    State(ctx): State<HttpContext>,
) -> AppResult<Json<PowerThermalsStatus>> {
    Ok(Json(ctx.app.sysfs.get_thermals().await?))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use reqwest::header::{AUTHORIZATION, HOST};
    use reqwest::StatusCode;

    use crate::config::AgentConfig;
    use crate::httpd::spawn_test_server;
    use crate::test_support::test_app_state;
    use crate::types::{
        DeskChargePreset, PowerChargingStatus, PowerHardwareResponse, PowerProfile, RouterStatus,
        ThermalGovernorResponse,
    };

    fn write_node(root: &Path, rel: &str, val: &str) {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, format!("{val}\n")).unwrap();
    }

    fn seed_power_sysfs(root: &Path) {
        for (rel, val) in [
            ("class/power_supply/battery/capacity", "72"),
            ("class/power_supply/battery/status", "Charging"),
            ("class/power_supply/battery/voltage_now", "4120000"),
            ("class/power_supply/battery/current_now", "900000"),
            ("class/power_supply/battery/temp", "325"),
            ("class/power_supply/battery/cycle_count", "8"),
            ("class/power_supply/battery/health", "Good"),
            ("class/power_supply/battery/charge_full", "2946000"),
            ("class/power_supply/battery/charge_full_design", "2940000"),
            ("devices/platform/charger/enable_sc", "0"),
            ("devices/platform/charger/sc_tuisoc", "80"),
            ("devices/platform/charger/sc_ibat_limit", "2000"),
            ("devices/platform/charger/sc_stime", "0"),
            ("devices/platform/charger/sc_etime", "80000"),
            ("devices/platform/charger/chg1_current", "1500"),
            ("devices/platform/charger/input_current", "1500"),
            ("devices/platform/charger/pdc_max_watt", "15000000"),
            ("bus/iio/devices/iio:device2/in_voltage1_input", "5050000"),
            ("bus/iio/devices/iio:device2/in_voltage3_input", "4200000"),
            ("bus/iio/devices/iio:device2/in_voltage4_input", "4120000"),
            ("bus/iio/devices/iio:device2/in_current5_input", "1200000"),
            ("bus/iio/devices/iio:device2/in_current6_input", "900000"),
            ("bus/iio/devices/iio:device2/in_temp8_input", "36000"),
            ("class/tcpc/type_c_port0/pe_ready", "1"),
            (
                "class/tcpc/type_c_port0/dual-role-type_c_port0/power_role",
                "sink",
            ),
            (
                "class/tcpc/type_c_port0/dual-role-type_c_port0/data_role",
                "device",
            ),
            ("class/tcpc/type_c_port0/dual-role-type_c_port0/mode", "ufp"),
            (
                "class/tcpc/type_c_port0/caps_info",
                "Remote Cap:\n0: 5000mV 3000mA\n1: 9000mV 2000mA\nLocal Cap:\n0: 5000mV 3000mA",
            ),
            ("bus/usb/devices/1-1/idVendor", "0bda"),
            ("bus/usb/devices/1-1/idProduct", "8153"),
            ("bus/usb/devices/1-1/product", "USB Gigabit LAN"),
            ("bus/usb/devices/1-1/manufacturer", "Realtek"),
            ("bus/usb/devices/1-1/serial", "TOP-SECRET-SERIAL-999"),
            ("bus/usb/devices/1-1:1.0/driver", "r8152"),
        ] {
            write_node(root, rel, val);
        }
    }

    #[tokio::test]
    async fn power_routes_persist_desk_care_top_up_hardware_and_thermal_governor() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, tokens) = test_app_state(tmp.path());
        seed_power_sysfs(&state.args.sysfs_root);
        let cfg_path = state.args.data_dir.join("config.toml");
        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let lcd_auth = format!("Bearer {}", tokens.lcd_token);

        // 1. PUT /api/power/charging with desk_50 preset persists to config.toml and returns ADC fields.
        let r = client
            .put(format!("{base}/api/power/charging"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .json(&serde_json::json!({ "desk_preset": "desk_50" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let chg: PowerChargingStatus = r.json().await.unwrap();
        assert!(chg.enable_sc);
        assert_eq!(chg.sc_tuisoc, 50);
        assert_eq!(chg.desk_preset, Some(DeskChargePreset::Desk50));
        assert_eq!(chg.top_up_active, Some(false));
        assert_eq!(chg.vbus_mv, Some(5050));
        assert_eq!(chg.pd_ready, Some(true));
        // 5.05V * 1.2A = 6.06W USB input minus 4.12V * 0.9A = 3.708W battery charge -> 2.352W device draw.
        // At 72% with desk_50 active, state is Capped so charging_watts is 0.0.
        assert!((chg.router_watts.unwrap_or(0.0) - 2.352).abs() < 0.01);
        assert_eq!(chg.charging_watts, 0.0);

        let persisted = AgentConfig::load_or_default(&cfg_path);
        assert!(persisted.power.enable_sc);
        assert_eq!(persisted.power.sc_tuisoc, 50);
        assert_eq!(persisted.power.desk_preset, DeskChargePreset::Desk50);

        // 2. POST /api/power/top-up starts & cancels travel top-up cleanly.
        let r = client
            .post(format!("{base}/api/power/top-up"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .json(&serde_json::json!({ "enabled": true, "timeout_s": 3600 }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let top_up: PowerChargingStatus = r.json().await.unwrap();
        assert_eq!(top_up.top_up_active, Some(true));
        assert!(!top_up.enable_sc);
        assert_eq!(top_up.sc_tuisoc, 100);
        assert!((top_up.charging_watts - 3.708).abs() < 0.01);
        assert!((top_up.router_watts.unwrap_or(0.0) - 2.352).abs() < 0.01);

        let r = client
            .post(format!("{base}/api/power/top-up"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .json(&serde_json::json!({ "enabled": false }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let restored: PowerChargingStatus = r.json().await.unwrap();
        assert_eq!(restored.top_up_active, Some(false));
        assert!(restored.enable_sc);
        assert_eq!(restored.sc_tuisoc, 50);

        // 3. PUT /api/power/thermal-governor persists power_profile and surfaces in /api/status.
        let r = client
            .put(format!("{base}/api/power/thermal-governor"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .json(&serde_json::json!({ "profile": "eco" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let gov: ThermalGovernorResponse = r.json().await.unwrap();
        assert_eq!(gov.configured_profile, PowerProfile::Eco);
        assert_eq!(gov.effective_profile, PowerProfile::Eco);
        assert_eq!(gov.cpu_caps.big_max_khz, Some(1_540_000));

        let persisted2 = AgentConfig::load_or_default(&cfg_path);
        assert_eq!(persisted2.power.power_profile, PowerProfile::Eco);

        let r = client
            .get(format!("{base}/api/status"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let st: RouterStatus = r.json().await.unwrap();
        assert_eq!(st.power_profile, Some(PowerProfile::Eco));
        assert!((st.router_watts.unwrap_or(0.0) - 2.352).abs() < 0.01);
        assert!(st.thermal_stage.is_some());

        // 4. GET /api/power/hardware requires Authed (not LCD token) and exposes ZERO serials.
        let r_unauth = client
            .get(format!("{base}/api/power/hardware"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .send()
            .await
            .unwrap();
        assert_eq!(r_unauth.status(), StatusCode::UNAUTHORIZED);

        // Setup password + login to test Authed /api/power/hardware.
        let setup = client
            .post(format!("{base}/api/auth/setup"))
            .header(HOST, "127.0.0.1")
            .header("Origin", "http://127.0.0.1")
            .json(&serde_json::json!({ "password": "TestPassword123!" }))
            .send()
            .await
            .unwrap();
        assert_eq!(setup.status(), StatusCode::CREATED);
        let cookie = setup
            .headers()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let hw_res = client
            .get(format!("{base}/api/power/hardware"))
            .header(HOST, "127.0.0.1")
            .header("Cookie", &cookie)
            .send()
            .await
            .unwrap();
        assert_eq!(hw_res.status(), StatusCode::OK);
        let hw_text = hw_res.text().await.unwrap();
        assert!(
            !hw_text.contains("TOP-SECRET-SERIAL-999"),
            "hardware endpoint must never leak USB serial numbers"
        );
        let hw: PowerHardwareResponse = serde_json::from_str(&hw_text).unwrap();
        assert!(hw.adc.available);
        assert!(hw.usb_pd.pe_ready);
        assert_eq!(hw.usb_inventory.external_device_count, 1);

        handle.abort();
    }

    #[tokio::test]
    async fn thermal_pause_preserves_saved_policy_emits_sse_and_reports_charging_paused() {
        use crate::types::SseEvent;
        use std::time::Duration;

        let tmp = tempfile::tempdir().unwrap();
        let (state, tokens) = test_app_state(tmp.path());
        seed_power_sysfs(&state.args.sysfs_root);
        write_node(
            &state.args.sysfs_root,
            "class/power_supply/battery/capacity",
            "75",
        );
        write_node(
            &state.args.sysfs_root,
            "class/power_supply/battery/status",
            "Charging",
        );
        write_node(
            &state.args.sysfs_root,
            "devices/platform/charger/enable_sc",
            "1",
        );
        write_node(
            &state.args.sysfs_root,
            "devices/platform/charger/sc_tuisoc",
            "60",
        );
        write_node(
            &state.args.sysfs_root,
            "class/thermal/thermal_zone0/type",
            "mtktsbattery",
        );
        write_node(
            &state.args.sysfs_root,
            "class/thermal/thermal_zone0/temp",
            "42000",
        );
        write_node(
            &state.args.sysfs_root,
            "class/thermal/thermal_zone3/type",
            "mtktsbtsnrpa",
        );
        write_node(
            &state.args.sysfs_root,
            "class/thermal/thermal_zone3/temp",
            "45000",
        );
        write_node(
            &state.args.sysfs_root,
            "class/thermal/thermal_zone4/type",
            "mtktscpu",
        );
        write_node(
            &state.args.sysfs_root,
            "class/thermal/thermal_zone4/temp",
            "50000",
        );

        state.services.thermal.tick(&state.modem).await;
        let sysfs_root = state.args.sysfs_root.clone();
        let sysfs = state.sysfs.clone();
        let (mut sub, _) = state.events.subscribe(None);
        let (base, handle) = spawn_test_server(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let lcd_auth = format!("Bearer {}", tokens.lcd_token);

        let put_80: serde_json::Value = client
            .put(format!("{base}/api/power/charging"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .json(&serde_json::json!({ "desk_preset": "daily_80" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            put_80.get("enable_sc").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(put_80.get("sc_tuisoc").and_then(|v| v.as_u64()), Some(80));
        assert_eq!(
            put_80.get("desk_preset").and_then(|v| v.as_str()),
            Some("daily_80")
        );
        assert_eq!(
            put_80.get("thermal_cap_active").and_then(|v| v.as_bool()),
            Some(true)
        );

        let get_chg: serde_json::Value = client
            .get(format!("{base}/api/power/charging"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(get_chg.get("sc_tuisoc").and_then(|v| v.as_u64()), Some(80));
        assert_eq!(
            get_chg.get("desk_preset").and_then(|v| v.as_str()),
            Some("daily_80")
        );
        assert_eq!(
            get_chg.get("thermal_cap_active").and_then(|v| v.as_bool()),
            Some(true)
        );

        let st: RouterStatus = client
            .get(format!("{base}/api/status"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(st.enable_sc);
        assert_eq!(st.sc_tuisoc, 80);

        let evt_80 = tokio::time::timeout(Duration::from_millis(500), sub.rx.recv())
            .await
            .expect("expected immediate SseEvent::Power after PUT /api/power/charging")
            .unwrap();
        match evt_80.event {
            SseEvent::Power(p) => {
                assert!(p.enable_sc);
                assert_eq!(p.sc_tuisoc, 80);
            }
            other => panic!("expected SseEvent::Power, got {other:?}"),
        }

        assert_eq!(
            fs::read_to_string(sysfs_root.join("devices/platform/charger/enable_sc"))
                .unwrap()
                .trim(),
            "1"
        );
        assert_eq!(
            fs::read_to_string(sysfs_root.join("devices/platform/charger/sc_tuisoc"))
                .unwrap()
                .trim(),
            "50"
        );

        let put_off: serde_json::Value = client
            .put(format!("{base}/api/power/charging"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .json(&serde_json::json!({ "desk_preset": "off" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            put_off.get("enable_sc").and_then(|v| v.as_bool()),
            Some(false)
        );
        assert_eq!(
            put_off.get("desk_preset").and_then(|v| v.as_str()),
            Some("off")
        );
        assert_eq!(
            put_off.get("thermal_cap_active").and_then(|v| v.as_bool()),
            Some(true)
        );
        let gov_hot: ThermalGovernorResponse = client
            .get(format!("{base}/api/power/thermal-governor"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(gov_hot.charging_paused);

        let evt_off = tokio::time::timeout(Duration::from_millis(500), sub.rx.recv())
            .await
            .expect("expected immediate SseEvent::Power after Off PUT")
            .unwrap();
        match evt_off.event {
            SseEvent::Power(p) => assert!(!p.enable_sc),
            other => panic!("expected SseEvent::Power, got {other:?}"),
        }

        write_node(
            &sysfs_root,
            "class/power_supply/battery/status",
            "Discharging",
        );
        sysfs.invalidate_charging_cache();
        let gov_batt: ThermalGovernorResponse = client
            .get(format!("{base}/api/power/thermal-governor"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(!gov_batt.charging_paused);

        let put_batt: serde_json::Value = client
            .put(format!("{base}/api/power/charging"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .json(&serde_json::json!({ "desk_preset": "daily_80" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(put_batt.get("sc_tuisoc").and_then(|v| v.as_u64()), Some(80));
        assert_eq!(
            put_batt.get("thermal_cap_active").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(
            fs::read_to_string(sysfs_root.join("devices/platform/charger/sc_tuisoc"))
                .unwrap()
                .trim(),
            "50"
        );

        sysfs
            .desk_charge()
            .set_thermal_pause(&sysfs_root, false, &sysfs.smart_charge_cache())
            .unwrap();
        sysfs.invalidate_charging_cache();
        assert_eq!(
            fs::read_to_string(sysfs_root.join("devices/platform/charger/sc_tuisoc"))
                .unwrap()
                .trim(),
            "80"
        );
        let after_cool: serde_json::Value = client
            .get(format!("{base}/api/power/charging"))
            .header(HOST, "127.0.0.1")
            .header(AUTHORIZATION, &lcd_auth)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            after_cool
                .get("thermal_cap_active")
                .and_then(|v| v.as_bool()),
            Some(false)
        );
        assert_eq!(
            after_cool.get("sc_tuisoc").and_then(|v| v.as_u64()),
            Some(80)
        );

        handle.abort();
    }
}

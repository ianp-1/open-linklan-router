import { describe, expect, test } from "bun:test";
import { resolveRequestTimeoutMs } from "@/api/client";
import type {
  AdblockStatus,
  ClientVpnPolicyEntry,
  DataplaneStatus,
  PowerChargingStatus,
  PowerHardwareResponse,
  SoftApConfig,
  ThermalGovernorResponse,
  VpnListResponse,
  WifiAcsResponse,
  WireGuardProfilesResponse,
} from "@/api/types";
import { softApConfigToDraft, validateAndBuildSoftApRequest } from "@/components/clients/softapConfig";
import { initPlatformState } from "../scripts/demo-platform-routes.mjs";
import {
  applyDeskPresetToCharging,
  handleWave2DemoRoute,
  initWave2State,
} from "../scripts/demo-routes-wave2.mjs";
import { readFixture } from "./test-helpers";

type DemoState = Record<string, unknown> & {
  status: Record<string, unknown>;
  charging: PowerChargingStatus;
  powerHardware: PowerHardwareResponse;
  thermalGovernor: ThermalGovernorResponse;
  softAp: SoftApConfig;
  vpn: VpnListResponse;
  plugins: Record<string, unknown>;
  diagnosticsNet: Record<string, unknown>;
  debloat: { targets: Array<{ id: string; tier: number }> };
};

function createWave2DemoState(): DemoState {
  const state = {
    status: readFixture<Record<string, unknown>>("status.json"),
    charging: readFixture<PowerChargingStatus>("power-charging.json"),
    powerHardware: readFixture<PowerHardwareResponse>("power-hardware.json"),
    thermalGovernor: readFixture<ThermalGovernorResponse>("power-thermal-governor.json"),
    softAp: readFixture<SoftApConfig>("wifi-softap.json"),
    vpn: readFixture<VpnListResponse>("vpn.json"),
    plugins: readFixture<Record<string, unknown>>("plugins.json"),
    diagnosticsNet: readFixture<Record<string, unknown>>("diagnostics-net.json"),
    debloat: readFixture<{ targets: Array<{ id: string; tier: number }> }>("system-debloat.json"),
  } as DemoState;
  initPlatformState(state);
  initWave2State(state);
  return state;
}

function callWave2(state: DemoState, method: string, urlPath: string, body: Record<string, unknown> = {}) {
  let status = 0;
  let raw = "";
  const sendJson = (_res: unknown, code: number, payload: unknown) => {
    status = code;
    raw = JSON.stringify(payload);
  };
  const handled = handleWave2DemoRoute(method, urlPath, body, state, {}, sendJson);
  return {
    handled,
    status,
    raw,
    json: <T>() => JSON.parse(raw) as T,
  };
}

describe("Wave 2 API client & golden fixtures", () => {
  test("assigns slow-hardware timeouts to Wave 2 routes", () => {
    expect(resolveRequestTimeoutMs({ method: "POST", url: "http://127.0.0.1/api/wifi/acs" })).toBe(30_000);
    expect(resolveRequestTimeoutMs({ method: "PUT", url: "http://127.0.0.1/api/net/dataplane" })).toBe(
      30_000,
    );
    expect(resolveRequestTimeoutMs({ method: "PUT", url: "http://127.0.0.1/api/services/adblock" })).toBe(
      30_000,
    );
    expect(resolveRequestTimeoutMs({ method: "PUT", url: "http://127.0.0.1/api/vpn/kill-switch" })).toBe(
      30_000,
    );
  });

  test("power-hardware.json and power-thermal-governor.json match schema with zero PII", () => {
    const hw = readFixture<PowerHardwareResponse>("power-hardware.json");
    expect(hw.adc.available).toBe(true);
    expect(hw.usb_pd.remote_src_pdos.length).toBeGreaterThan(0);
    expect(hw.usb_inventory.devices.length).toBeGreaterThan(0);
    expect(JSON.stringify(hw)).not.toContain('"serial"');

    const gov = readFixture<ThermalGovernorResponse>("power-thermal-governor.json");
    expect(gov.configured_profile).toBe("auto");
    expect(gov.stage).toBe("normal");
    expect(gov.little_cluster.cpuinfo_max_khz).toBeGreaterThan(0);
  });

  test("softapConfig emits bandwidth_80mhz and auto_country safely across bands", () => {
    const fixture = readFixture<SoftApConfig>("wifi-softap.json");
    const draft = softApConfigToDraft({ ...fixture, bandwidth_80mhz: true, auto_country: true });
    const built5g = validateAndBuildSoftApRequest(draft, fixture);
    expect(built5g.ok).toBe(true);
    if (built5g.ok) {
      expect(built5g.value.bandwidth_80mhz).toBe(true);
      expect(built5g.value.auto_country).toBe(true);
    }

    const built24 = validateAndBuildSoftApRequest(
      { ...draft, band: "2.4ghz", channel: "6", channelWidth: "40mhz" },
      fixture,
    );
    expect(built24.ok).toBe(true);
    if (built24.ok) {
      expect(built24.value.bandwidth_80mhz).toBe(false);
    }
  });
});

describe("Wave 2 demo middleware routes", () => {
  test("handles dataplane QoS, TTL, BPF bypass, Wi-Fi ACS, and adblock", () => {
    const state = createWave2DemoState();

    const dp0 = callWave2(state, "GET", "/api/net/dataplane");
    expect(dp0.status).toBe(200);
    expect(dp0.json<DataplaneStatus>().tuner.tcp_congestion).toBe("cubic");

    const dp1 = callWave2(state, "PUT", "/api/net/dataplane", {
      reapply_tuner: true,
      qos: {
        enabled: true,
        download_mbps: 180,
        upload_mbps: 45,
        client_caps: [{ client_id: "c1", download_mbps: 25 }],
      },
      ttl: { enabled: true, ipv4_ttl: 65, ipv6_hl: 65 },
    });
    expect(dp1.status).toBe(200);
    const dpData = dp1.json<DataplaneStatus>();
    expect(dpData.qos.enabled).toBe(true);
    expect(dpData.bpf_offload.effectively_bypassed).toBe(true);
    expect(dpData.ttl.enabled).toBe(true);

    const acs = callWave2(state, "POST", "/api/wifi/acs", { apply: true, band: "5ghz" });
    expect(acs.status).toBe(200);
    const acsData = acs.json<WifiAcsResponse>();
    expect(acsData.recommended_channel).toBe(149);
    expect(acsData.candidates.length).toBeGreaterThan(0);

    const ab = callWave2(state, "PUT", "/api/services/adblock", {
      enabled: true,
      local_lan_dns: true,
      custom_deny: ["ads.example.test"],
      custom_allow: ["ok.example.test"],
    });
    expect(ab.status).toBe(200);
    expect(ab.json<AdblockStatus>().enabled).toBe(true);
    expect(ab.json<AdblockStatus>().custom_deny).toEqual(["ads.example.test"]);
  });

  test("handles WireGuard profiles, .conf import, kill switch, and per-client VPN policy", () => {
    const state = createWave2DemoState();

    const list0 = callWave2(state, "GET", "/api/vpn/wireguard/profiles").json<WireGuardProfilesResponse>();
    expect(list0.profiles).toHaveLength(1);

    const imported = callWave2(state, "POST", "/api/vpn/wireguard/import-conf", {
      name: "Travel Exit",
      conf: "[Interface]\nPrivateKey = syntheticPrivKeyNotReal12345=\nAddress = 10.9.0.8/32\n\n[Peer]\nPublicKey = AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=\nEndpoint = 198.51.100.30:51820\nAllowedIPs = 0.0.0.0/0",
      activate: true,
    });
    expect(imported.status).toBe(200);
    expect(imported.raw).not.toContain("syntheticPrivKeyNotReal12345");
    const impData = imported.json<WireGuardProfilesResponse>();
    expect(impData.profiles).toHaveLength(2);
    expect(impData.active_profile_id).toBe("travel-exit");

    const del = callWave2(state, "DELETE", "/api/vpn/wireguard/profiles/travel-exit");
    expect(del.status).toBe(200);
    expect(del.json<WireGuardProfilesResponse>().profiles).toHaveLength(1);

    const ks = callWave2(state, "PUT", "/api/vpn/kill-switch", { enabled: true });
    expect(ks.status).toBe(200);
    expect(ks.json<VpnListResponse>().kill_switch).toBe(true);

    const pol = callWave2(state, "PUT", "/api/vpn/client-policy", {
      client_id: "c_laptop",
      ip: "192.168.43.20",
      policy: "wireguard",
    });
    expect(pol.status).toBe(200);
    expect(pol.json<ClientVpnPolicyEntry>().policy).toBe("wireguard");
  });

  test("handles Desk Battery Care presets, Top-Up 100%, hardware telemetry, and thermal governor", () => {
    const state = createWave2DemoState();

    applyDeskPresetToCharging(state, { desk_preset: "desk_50" });
    expect(state.charging.enable_sc).toBe(true);
    expect(state.charging.sc_tuisoc).toBe(50);

    const topUpOn = callWave2(state, "POST", "/api/power/top-up", { enabled: true, timeout_s: 7200 });
    expect(topUpOn.status).toBe(200);
    expect(topUpOn.json<PowerChargingStatus>().top_up_active).toBe(true);
    expect(topUpOn.json<PowerChargingStatus>().enable_sc).toBe(false);

    const topUpOff = callWave2(state, "POST", "/api/power/top-up", { enabled: false });
    expect(topUpOff.status).toBe(200);
    expect(topUpOff.json<PowerChargingStatus>().top_up_active).toBe(false);
    expect(topUpOff.json<PowerChargingStatus>().sc_tuisoc).toBe(50);

    const hw = callWave2(state, "GET", "/api/power/hardware");
    expect(hw.status).toBe(200);
    expect(hw.json<PowerHardwareResponse>().adc.router_watts).toBeGreaterThan(0);

    const gov = callWave2(state, "PUT", "/api/power/thermal-governor", { profile: "eco" });
    expect(gov.status).toBe(200);
    expect(gov.json<ThermalGovernorResponse>().effective_profile).toBe("eco");
    expect(gov.json<ThermalGovernorResponse>().cpu_caps.big_max_khz).toBe(1600000);

    expect(state.debloat.targets.some((t) => t.id === "zygote_secondary")).toBe(true);
    expect(state.debloat.targets.some((t) => t.id === "vendor.vibrator-default")).toBe(true);
  });
});

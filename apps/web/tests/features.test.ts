import { describe, expect, test } from "bun:test";
import type { OtaStatus, SmsThreadsResponse, TelemetryHistory } from "@/api/types";
import { applySmsDelete, applySmsMarkRead } from "@/components/cellular/SmsTab";
import { formatClientIdentitySubtitle, resolveClientIconKey } from "@/components/clients/ClientDeviceIcon";
import { buildMonotonePath, computeChartLayout } from "@/components/dashboard/chartLayout";
import { isSafeExternalHttpUrl } from "@/components/services/TailscaleTab";
import { deriveOtaProgressView } from "@/components/settings/UpdatesTab";
import { formatInfoHintAriaLabel } from "@/components/ui/info-hint";
import {
  buildQrSvgPath,
  buildWifiQrPayload,
  encodeQrMatrix,
  isAtCommandDenylisted,
  parseLpaActivationCode,
} from "@/lib/qr";
import { readFixture } from "./test-helpers";

describe("Chart geometry", () => {
  const history = readFixture<TelemetryHistory>("telemetry-history.json");

  test("keeps non-overlapping X ticks and splits curve at gaps", () => {
    for (const width of [280, 320, 390, 560, 768]) {
      const layout = computeChartLayout({
        samples: history.samples,
        metric: "throughput",
        width,
        airplaneMode: false,
      });
      expect(layout.plotW).toBeGreaterThan(80);
      expect(layout.xLabels.length).toBeGreaterThanOrEqual(2);
      for (let i = 1; i < layout.xLabels.length; i++) {
        expect(layout.xLabels[i].x - layout.xLabels[i - 1].x).toBeGreaterThan(45);
      }
    }

    const layout = computeChartLayout({
      samples: [...history.samples.slice(0, 10), ...history.samples.slice(30, 40)],
      metric: "rf",
      width: 560,
      airplaneMode: false,
    });
    expect(layout.gapIndices).toEqual([10]);
    expect(layout.primaryRuns).toHaveLength(2);
    const path = buildMonotonePath(layout.primaryRuns[0]);
    expect(path.startsWith("M ")).toBe(true);
    expect(path).not.toContain("NaN");
  });
});

describe("QR, LPA, AT denylist, URL guard, SMS delete, InfoHint", () => {
  test("encodes Wi-Fi QR payloads and checks LPA + AT denylist", () => {
    const payload = buildWifiQrPayload({
      ssid: "Open;Linklan",
      passphrase: "Pass:Word\\123",
      hidden: false,
      securityType: "wpa2",
    });
    expect(payload).toBe("WIFI:T:WPA;S:Open\\;Linklan;P:Pass\\:Word\\\\123;H:false;;");
    expect(buildQrSvgPath(encodeQrMatrix(payload)).length).toBeGreaterThan(100);

    expect(parseLpaActivationCode("LPA:1$smdp.example.test$TEST-MATCHING-001$1.2.3$1")).toEqual({
      valid: true,
      smdp: "smdp.example.test",
      matchingId: "TEST-MATCHING-001",
      oid: "1.2.3",
      ccRequired: true,
    });
    expect(parseLpaActivationCode("LPA:1$smdp.example$")).toEqual({
      valid: true,
      smdp: "smdp.example",
      matchingId: "",
      oid: null,
      ccRequired: false,
    });
    expect(parseLpaActivationCode("LPA:1$smdp.example")).toEqual({
      valid: true,
      smdp: "smdp.example",
      matchingId: "",
      oid: null,
      ccRequired: false,
    });
    expect(parseLpaActivationCode("LPA:1$smdp.example$$1.2.3$1")).toEqual({
      valid: true,
      smdp: "smdp.example",
      matchingId: "",
      oid: "1.2.3",
      ccRequired: true,
    });
    expect(parseLpaActivationCode("1$smdp.example$MATCH-123")).toEqual({
      valid: true,
      smdp: "smdp.example",
      matchingId: "MATCH-123",
      oid: null,
      ccRequired: false,
    });
    expect(parseLpaActivationCode("not-an-lpa").valid).toBe(false);
    expect(parseLpaActivationCode("LPA:1$").valid).toBe(false);
    expect(parseLpaActivationCode("LPA:1$$MATCHING-ID").valid).toBe(false);
    expect(parseLpaActivationCode("1$").valid).toBe(false);
    expect(parseLpaActivationCode("1$$MATCH").valid).toBe(false);
    expect(parseLpaActivationCode("2$smdp$M").valid).toBe(false);

    expect(isAtCommandDenylisted('AT+EGMR=1,7,"000000000000000"')).toBe(true);
    expect(isAtCommandDenylisted("at+emacw=0")).toBe(true);
    expect(isAtCommandDenylisted("AT+EIMEI?")).toBe(true);
    expect(isAtCommandDenylisted("AT+EUSBMODE=1")).toBe(true);
    expect(isAtCommandDenylisted("AT+KTECMD=WIFIPA=1")).toBe(true);
    expect(isAtCommandDenylisted("AT+CGMI")).toBe(false);
  });

  test("validates external URLs, SMS deletion rollup, and InfoHint labels", () => {
    expect(isSafeExternalHttpUrl("https://login.tailscale.com/a/demo")).toBe(true);
    expect(isSafeExternalHttpUrl("javascript:alert(1)")).toBe(false);
    expect(formatInfoHintAriaLabel("About Remote Telemetry")).toBe("About Remote Telemetry");
    expect(formatInfoHintAriaLabel("SINR")).toBe("About SINR");

    const base: SmsThreadsResponse = {
      total_unread: 2,
      threads: [
        {
          thread_id: "thr_1",
          address: "+15550101",
          last_message_at: "2026-12-18T10:01:00Z",
          unread_count: 2,
          latest_otp_code: "999999",
          messages: [
            {
              id: "m1",
              thread_id: "thr_1",
              address: "+15550101",
              body: "Old 111111",
              direction: "inbound",
              slot: 1,
              subscription_id: 5,
              timestamp: "2026-12-18T10:00:00Z",
              unread: true,
              is_flash: false,
              otp_code: "111111",
              delivery_status: "received",
              segments: 1,
              encoding: "gsm7",
            },
            {
              id: "m2",
              thread_id: "thr_1",
              address: "+15550101",
              body: "New 999999",
              direction: "inbound",
              slot: 1,
              subscription_id: 5,
              timestamp: "2026-12-18T10:01:00Z",
              unread: true,
              is_flash: false,
              otp_code: "999999",
              delivery_status: "received",
              segments: 1,
              encoding: "gsm7",
            },
          ],
        },
      ],
    };
    const afterFirst = applySmsDelete(base, { id: "m2" });
    expect(afterFirst.total_unread).toBe(1);
    expect(afterFirst.threads[0]?.latest_otp_code).toBe("111111");
    expect(applySmsDelete(afterFirst, { id: "m1" }).threads).toHaveLength(0);

    const afterMarkMsg = applySmsMarkRead(base, { message_id: "m1" });
    expect(afterMarkMsg.total_unread).toBe(1);
    expect(afterMarkMsg.threads[0]?.messages[0]?.unread).toBe(false);
    expect(afterMarkMsg.threads[0]?.messages[1]?.unread).toBe(true);

    const afterMarkIds = applySmsMarkRead(base, { message_ids: ["m1"] });
    expect(afterMarkIds.total_unread).toBe(1);
    expect(afterMarkIds.threads[0]?.messages[0]?.unread).toBe(false);
    expect(afterMarkIds.threads[0]?.messages[1]?.unread).toBe(true);

    const afterMarkThr = applySmsMarkRead(afterMarkMsg, { thread_id: "thr_1" });
    expect(afterMarkThr.total_unread).toBe(0);
    expect(afterMarkThr.threads[0]?.unread_count).toBe(0);
    expect(applySmsMarkRead(afterMarkThr, { thread_id: "thr_1" })).toBe(afterMarkThr);
  });

  test("resolves client device icons and identity subtitles cleanly", () => {
    expect(resolveClientIconKey("phone", "iphone")).toBe("iphone");
    expect(resolveClientIconKey("unknown", "console")).toBe("console");
    expect(resolveClientIconKey("unknown", null)).toBe("device");
    expect(resolveClientIconKey("unknown", "not-a-real-icon")).toBe("device");
    expect(
      formatClientIdentitySubtitle({ name: "Travel Phone", vendor: "Apple", model: "iPhone 16 Pro" }),
    ).toBe("Apple · iPhone 16 Pro");
    expect(formatClientIdentitySubtitle({ name: "Apple", vendor: "Apple", model: null })).toBeNull();
    expect(formatClientIdentitySubtitle({ name: "MacBook Pro", vendor: "Apple", model: "MacBook Pro" })).toBe(
      "Apple · MacBook Pro",
    );
  });

  test("derives OTA progress bar state across all install phases", () => {
    const base = readFixture<OtaStatus>("ota-status.json");
    expect(deriveOtaProgressView({ ota: base, installingTarget: null, completedVersion: null })).toBeNull();

    const checking = deriveOtaProgressView({
      ota: base,
      installingTarget: { version: "1.1.0", restarting: false },
      completedVersion: null,
    });
    expect(checking?.phase).toBe("checking");
    expect(checking?.percent).toBe(3);

    const downloading = deriveOtaProgressView({
      ota: {
        ...base,
        progress: {
          phase: "downloading",
          percent: 45,
          bytes_downloaded: 2_500_000,
          total_bytes: 5_000_000,
          target_version: "1.1.0",
          detail: "Downloading firmware",
        },
      },
      installingTarget: { version: "1.1.0", restarting: false },
      completedVersion: null,
    });
    expect(downloading?.phase).toBe("downloading");
    expect(downloading?.percent).toBe(45);
    expect(downloading?.bytesText).toContain("/");

    const verifying = deriveOtaProgressView({
      ota: {
        ...base,
        progress: {
          phase: "verifying",
          percent: 86,
          bytes_downloaded: 5_000_000,
          total_bytes: 5_000_000,
          target_version: "1.1.0",
          detail: "Verifying SHA-256 and staging slot",
        },
      },
      installingTarget: null,
      completedVersion: null,
    });
    expect(verifying?.percent).toBe(86);

    const restarting = deriveOtaProgressView({
      ota: { ...base, progress: null },
      installingTarget: { version: "1.1.0", restarting: true },
      completedVersion: null,
    });
    expect(restarting?.phase).toBe("restarting");
    expect(restarting?.percent).toBe(94);

    const verifyingBoot = deriveOtaProgressView({
      ota: {
        ...base,
        trial_active: true,
        trial_seconds_remaining: 30,
        pending_version: "1.1.0",
        progress: null,
      },
      installingTarget: null,
      completedVersion: null,
    });
    expect(verifyingBoot?.phase).toBe("verifying_boot");
    expect(verifyingBoot?.percent).toBeGreaterThanOrEqual(94);

    const complete = deriveOtaProgressView({
      ota: base,
      installingTarget: null,
      completedVersion: "1.1.0",
    });
    expect(complete?.phase).toBe("complete");
    expect(complete?.percent).toBe(100);
    expect(complete?.tone).toBe("good");
  });
});

import { describe, expect, test } from "bun:test";
import {
  calculateSmsSegments,
  formatCellLockModeLabel,
  formatPlmnRatLabel,
  formatServingRatLabel,
  validateCellLockInput,
} from "@/lib/cellular";

describe("SMS GSM-7 and UCS-2 segment calculation", () => {
  test("counts empty and single/multi-part GSM-7 messages accurately", () => {
    expect(calculateSmsSegments("")).toEqual({
      encoding: "gsm7",
      chars: 0,
      units: 0,
      singleLimit: 160,
      multiLimit: 153,
      segments: 0,
    });

    const at160 = calculateSmsSegments("a".repeat(160));
    expect(at160.encoding).toBe("gsm7");
    expect(at160.units).toBe(160);
    expect(at160.segments).toBe(1);

    const at161 = calculateSmsSegments("a".repeat(161));
    expect(at161.encoding).toBe("gsm7");
    expect(at161.units).toBe(161);
    expect(at161.segments).toBe(2);

    expect(calculateSmsSegments("a".repeat(306)).segments).toBe(2);
    expect(calculateSmsSegments("a".repeat(307)).segments).toBe(3);
  });

  test("counts GSM-7 extended characters as 2 septets", () => {
    const ext = calculateSmsSegments("€".repeat(80));
    expect(ext.encoding).toBe("gsm7");
    expect(ext.chars).toBe(80);
    expect(ext.units).toBe(160);
    expect(ext.segments).toBe(1);

    const extOver = calculateSmsSegments(`${"a".repeat(159)}€`);
    expect(extOver.encoding).toBe("gsm7");
    expect(extOver.units).toBe(161);
    expect(extOver.segments).toBe(2);
  });

  test("switches to UCS-2 for non-GSM-7 characters and uses 70/67 limits", () => {
    const cjk = calculateSmsSegments("你好");
    expect(cjk.encoding).toBe("ucs2");
    expect(cjk.units).toBe(2);
    expect(cjk.singleLimit).toBe(70);
    expect(cjk.multiLimit).toBe(67);
    expect(cjk.segments).toBe(1);

    expect(calculateSmsSegments("中".repeat(70)).segments).toBe(1);
    expect(calculateSmsSegments("中".repeat(71)).segments).toBe(2);
    expect(calculateSmsSegments("中".repeat(134)).segments).toBe(2);
    expect(calculateSmsSegments("中".repeat(135)).segments).toBe(3);

    const emoji = calculateSmsSegments("hi 😀");
    expect(emoji.encoding).toBe("ucs2");
    expect(emoji.units).toBe(5);
    expect(emoji.segments).toBe(1);
  });
});

describe("PLMN and serving RAT label formatting", () => {
  test("formats every PlmnNetwork.rat enum value cleanly", () => {
    expect(formatPlmnRatLabel("5G_NR")).toBe("5G NR");
    expect(formatPlmnRatLabel("5G_NSA")).toBe("5G NSA");
    expect(formatPlmnRatLabel("LTE")).toBe("4G LTE");
    expect(formatPlmnRatLabel("UMTS")).toBe("3G UMTS");
    expect(formatPlmnRatLabel("GSM")).toBe("2G GSM");
    expect(formatPlmnRatLabel("UNKNOWN")).toBe("Unknown");
    expect(formatPlmnRatLabel(null)).toBe("Unknown");
    expect(formatPlmnRatLabel("OTHER")).toBe("Unknown");
  });

  test("formats MediaTek serving_rat codes", () => {
    expect(formatServingRatLabel(null)).toBeNull();
    expect(formatServingRatLabel(undefined)).toBeNull();
    expect(formatServingRatLabel(0)).toBe("GSM");
    expect(formatServingRatLabel(2)).toBe("UMTS");
    expect(formatServingRatLabel(7)).toBe("LTE");
    expect(formatServingRatLabel(11)).toBe("5G NR");
    expect(formatServingRatLabel(99)).toBe("RAT 99");
  });
});

describe("Cell lock mode labels and validation", () => {
  test("uses MediaTek AT+EMMCHLCK labels", () => {
    expect(formatCellLockModeLabel(0)).toBe("0 · Frequency (ARFCN)");
    expect(formatCellLockModeLabel(3)).toBe("3 · Cell (ARFCN + PCI)");
  });

  test("allows optional PCI for lock_mode 0 and enforces range when entered", () => {
    expect(
      validateCellLockInput({
        rat: "NR",
        lockMode: 0,
        arfcnRaw: "636666",
        pciRaw: "",
      }),
    ).toEqual({
      ok: true,
      value: { rat: "NR", arfcn: 636666, pci: null, lock_mode: 0 },
    });

    expect(
      validateCellLockInput({
        rat: "LTE",
        lockMode: 0,
        arfcnRaw: "1850",
        pciRaw: "142",
      }),
    ).toEqual({
      ok: true,
      value: { rat: "LTE", arfcn: 1850, pci: 142, lock_mode: 0 },
    });

    expect(
      validateCellLockInput({
        rat: "LTE",
        lockMode: 0,
        arfcnRaw: "1850",
        pciRaw: "1008",
      }).ok,
    ).toBe(false);
  });

  test("requires valid PCI (0..=1007) for lock_mode 3 and passes gsm1900 for GSM", () => {
    expect(
      validateCellLockInput({
        rat: "NR",
        lockMode: 3,
        arfcnRaw: "636666",
        pciRaw: "",
      }).ok,
    ).toBe(false);

    expect(
      validateCellLockInput({
        rat: "NR",
        lockMode: 3,
        arfcnRaw: "636666",
        pciRaw: "0",
      }).ok,
    ).toBe(true);

    expect(
      validateCellLockInput({
        rat: "NR",
        lockMode: 3,
        arfcnRaw: "636666",
        pciRaw: "1007",
      }).ok,
    ).toBe(true);

    expect(
      validateCellLockInput({
        rat: "NR",
        lockMode: 3,
        arfcnRaw: "636666",
        pciRaw: "1008",
      }).ok,
    ).toBe(false);

    expect(
      validateCellLockInput({
        rat: "UMTS",
        lockMode: 0,
        arfcnRaw: "abc",
        pciRaw: "",
      }).ok,
    ).toBe(false);

    expect(
      validateCellLockInput({
        rat: "GSM",
        lockMode: 0,
        arfcnRaw: "512",
        pciRaw: "",
        gsm1900: true,
      }),
    ).toEqual({
      ok: true,
      value: { rat: "GSM", arfcn: 512, pci: null, lock_mode: 0, gsm1900: true },
    });
  });
});

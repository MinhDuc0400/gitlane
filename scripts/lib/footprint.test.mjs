import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { sumMB, sumPeakMB, totalsFromFootprintJson } from "./footprint.mjs";

const fixture = JSON.parse(
  readFileSync(new URL("./fixtures/footprint-sample.json", import.meta.url), "utf8"),
);

describe("totalsFromFootprintJson", () => {
  it("returns one row per process with pid, name and bytes", () => {
    const rows = totalsFromFootprintJson(fixture);
    expect(rows.length).toBeGreaterThanOrEqual(1);
    for (const r of rows) {
      expect(typeof r.pid).toBe("number");
      expect(r.name.length).toBeGreaterThan(0);
      expect(r.bytes).toBeGreaterThan(0);
    }
  });

  it("parses exact footprint and peak values from the fixture", () => {
    const rows = totalsFromFootprintJson(fixture);
    expect(rows.map((r) => [r.name, r.bytes, r.peakBytes])).toEqual([
      ["zsh", 2212200, 2244968],
      ["sleep", 901312, 934080],
    ]);
  });

  it("applies the bytes-per-unit factor", () => {
    const rows = totalsFromFootprintJson({
      "bytes per unit": 1024,
      processes: [{ name: "x", pid: 1, footprint: 2 }],
    });
    expect(rows).toEqual([{ pid: 1, name: "x", bytes: 2048, peakBytes: 2048 }]);
  });
});

describe("sumMB", () => {
  it("sums MiB with one decimal", () => {
    expect(sumMB([{ bytes: 1048576 }, { bytes: 524288 }])).toBe(1.5);
  });
});

describe("sumPeakMB", () => {
  it("sums peaks, falling back to bytes", () => {
    expect(sumPeakMB([{ bytes: 1, peakBytes: 1048576 }, { bytes: 524288 }])).toBe(1.5);
  });
});

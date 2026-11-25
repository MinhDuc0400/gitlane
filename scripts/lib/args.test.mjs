import { describe, expect, it } from "vitest";
import { parseArgs, parsePeakDiff } from "./args.mjs";

describe("parsePeakDiff", () => {
  it("splits at the first colon", () => {
    expect(parsePeakDiff("abc:package-lock.json")).toEqual({ sha: "abc", path: "package-lock.json" });
    expect(parsePeakDiff("abc:a:b")).toEqual({ sha: "abc", path: "a:b" });
  });
  it("rejects missing parts", () => {
    for (const v of ["", "abc", ":p", "abc:", undefined]) expect(parsePeakDiff(v)).toBeNull();
  });
});

describe("parseArgs", () => {
  it("parses gitlane options with the 60 s default settle", () => {
    expect(parseArgs(["gitlane", "--binary", "b", "--repo", "r"])).toEqual({ mode: "gitlane", settle: 60, binary: "b", repo: "r" });
  });
  it("parses --settle and --peak-diff", () => {
    const o = parseArgs(["gitlane", "--binary", "b", "--repo", "r", "--settle", "5", "--peak-diff", "abc:x.json"]);
    expect(o.settle).toBe(5);
    expect(o.peakDiff).toEqual({ sha: "abc", path: "x.json" });
  });
  it("throws on unknown arguments, missing values and a bad --peak-diff", () => {
    expect(() => parseArgs(["gitlane", "--nope"])).toThrow("unknown argument: --nope");
    expect(() => parseArgs(["gitlane", "--repo"])).toThrow("--repo needs a value");
    expect(() => parseArgs(["gitlane", "--peak-diff", "abc"])).toThrow("--peak-diff expects");
  });
});

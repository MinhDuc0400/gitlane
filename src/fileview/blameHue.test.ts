import { expect, test } from "vitest";
import { shaHue } from "./blameHue";

test("the hue comes from the first six hex digits, modulo 360", () => {
  expect(shaHue("000000" + "0".repeat(34))).toBe(0);
  expect(shaHue("000168" + "0".repeat(34))).toBe(0); // 0x168 = 360
  expect(shaHue("000169" + "0".repeat(34))).toBe(1);
  expect(shaHue("ffffff" + "0".repeat(34))).toBe(0xffffff % 360);
});

test("it is stable, case-insensitive and always in 0..359", () => {
  const sha = "1a2b3c4d5e".repeat(4);
  expect(shaHue(sha)).toBe(shaHue(sha));
  expect(shaHue("ABCDEF" + "0".repeat(34))).toBe(shaHue("abcdef" + "0".repeat(34)));
  for (const s of ["0123456789", "fedcba9876", "deadbeef00"]) {
    const h = shaHue(s.repeat(4));
    expect(h).toBeGreaterThanOrEqual(0);
    expect(h).toBeLessThan(360);
  }
});

test("text that is not a sha falls back to 0", () => {
  expect(shaHue("")).toBe(0);
  expect(shaHue("zzzzzz")).toBe(0);
});

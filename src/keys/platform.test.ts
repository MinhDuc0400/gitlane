import { afterEach, expect, test, vi } from "vitest";
import { modPressed, platform, setPlatformForTest } from "./platform";

afterEach(() => {
  vi.unstubAllGlobals();
  setPlatformForTest("mac");
});

// The setup file pins "mac" for every test; these cases read the user agent themselves.
const withAgent = (userAgent: string) => {
  vi.stubGlobal("navigator", { userAgent });
  setPlatformForTest(null);
};

test("windows_user_agent_is_other", () => {
  withAgent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
  expect(platform()).toBe("other");
});

test("linux_user_agent_is_other_case_insensitively", () => {
  withAgent("Mozilla/5.0 (X11; Linux x86_64)");
  expect(platform()).toBe("other");
  withAgent("mozilla/5.0 (linux) jsdom");
  expect(platform()).toBe("other");
});

test("mac_user_agent_is_mac", () => {
  withAgent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");
  expect(platform()).toBe("mac");
});

test("empty_user_agent_is_mac", () => {
  withAgent("");
  expect(platform()).toBe("mac");
});

test("set_platform_for_test_overrides_and_null_restores", () => {
  withAgent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
  setPlatformForTest("mac");
  expect(platform()).toBe("mac");
  setPlatformForTest("other");
  expect(platform()).toBe("other");
  setPlatformForTest(null);
  expect(platform()).toBe("other");
  withAgent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");
  expect(platform()).toBe("mac");
});

test("mod_pressed_is_meta_on_mac_and_ctrl_on_other", () => {
  const meta = { metaKey: true, ctrlKey: false } as KeyboardEvent;
  const ctrl = { metaKey: false, ctrlKey: true } as KeyboardEvent;
  setPlatformForTest("mac");
  expect(modPressed(meta)).toBe(true);
  expect(modPressed(ctrl)).toBe(false);
  setPlatformForTest("other");
  expect(modPressed(meta)).toBe(false);
  expect(modPressed(ctrl)).toBe(true);
});

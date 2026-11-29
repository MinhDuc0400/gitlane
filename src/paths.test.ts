import { afterEach, expect, test } from "vitest";
import { setPlatformForTest } from "./keys/platform";
import { joinPath, revealLabel } from "./paths";

afterEach(() => setPlatformForTest("mac"));

test("joins with a slash on a Mac", () => {
  expect(joinPath("/Users/x/repo", "src/a.txt")).toBe("/Users/x/repo/src/a.txt");
  expect(joinPath("/Users/x/repo/", "a.txt")).toBe("/Users/x/repo/a.txt");
  expect(joinPath("/", "a.txt")).toBe("/a.txt");
});

test("joins with backslashes on Windows, whatever separators the parts bring", () => {
  setPlatformForTest("other");
  expect(joinPath(String.raw`C:\Users\x\repo`, "src/a.txt")).toBe(String.raw`C:\Users\x\repo\src\a.txt`);
  expect(joinPath("C:/Users/x/repo", "a.txt")).toBe(String.raw`C:/Users/x/repo\a.txt`);
  expect(joinPath("C:\\Users\\x\\repo\\", "a b, c/d.txt")).toBe("C:\\Users\\x\\repo\\a b, c\\d.txt");
  expect(joinPath("C:\\", "a.txt")).toBe("C:\\a.txt");
});

test("the reveal item says Finder on a Mac and Explorer on Windows", () => {
  expect(revealLabel()).toBe("Reveal in Finder");
  setPlatformForTest("other");
  expect(revealLabel()).toBe("Show in Explorer");
});

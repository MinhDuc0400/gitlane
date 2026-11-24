// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { RepoPlaceholder, headText } from "./RepoPlaceholder";
import type { TabView } from "../types";

afterEach(cleanup);

test("headText formats each state", () => {
  expect(headText({ kind: "Branch", name: "main" })).toBe("main");
  expect(headText({ kind: "Detached", sha: "1a2b3c4" })).toBe("detached at 1a2b3c4");
  expect(headText({ kind: "Detached", sha: "1a2b3c4d5e6f7081920a" })).toBe("detached at 1a2b3c4");
  expect(headText({ kind: "Unborn", name: "main" })).toBe("main (no commits yet)");
});

test("shows error text and path for a failed tab", () => {
  const tab: TabView = { path: "/x/y", repo: null, error: "Not a Git repository: /x/y" };
  render(<RepoPlaceholder tab={tab} />);
  expect(screen.getByText("Not a Git repository: /x/y")).toBeInTheDocument();
});

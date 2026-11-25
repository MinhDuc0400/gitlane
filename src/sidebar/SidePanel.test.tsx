// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { GraphFilter, SidePanelData } from "../types";
import { SidePanel } from "./SidePanel";

afterEach(cleanup);

const data: SidePanelData = {
  local: [
    { name: "main", full: "refs/heads/main", sha: "a1", upstream: "origin/main", ahead: 2, behind: 0, gone: false, is_head: true },
    { name: "feature/x", full: "refs/heads/feature/x", sha: "b2", upstream: "origin/feature/x", ahead: 0, behind: 3, gone: false, is_head: false },
    { name: "old", full: "refs/heads/old", sha: "c3", upstream: "origin/old", ahead: 0, behind: 0, gone: true, is_head: false },
  ],
  remote: [
    { name: "origin/main", full: "refs/remotes/origin/main", remote: "origin", sha: "a1" },
    { name: "origin/feature/x", full: "refs/remotes/origin/feature/x", remote: "origin", sha: "b2" },
    { name: "origin/other", full: "refs/remotes/origin/other", remote: "origin", sha: "d4" },
  ],
  tags: [{ name: "v1", full: "refs/tags/v1", sha: "e5" }],
  stashes: [{ index: 0, name: "stash@{0}", sha: "f6", message: "WIP on main" }],
  worktrees: [
    { path: "/repo", branch: "main", sha: "a1", is_current: true, locked: false, prunable: false },
    { path: "/wt", branch: "wtb", sha: "a1", is_current: false, locked: false, prunable: false },
  ],
};
const none: GraphFilter = { solo: [], hidden: [] };

function setup(filter: GraphFilter = none) {
  const props = {
    root: "/repo",
    data,
    filter,
    onJump: vi.fn(),
    onShowCommit: vi.fn(),
    onSetFilter: vi.fn(),
    onOpenRepo: vi.fn(),
  };
  render(<SidePanel {...props} />);
  return props;
}

const section = (name: RegExp) => screen.getByRole("button", { name });

test("sections show counts and rows", () => {
  setup();
  expect(section(/^Local \(3\)/)).toBeTruthy();
  expect(section(/^Remote \(3\)/)).toBeTruthy();
  expect(section(/^Tags \(1\)/)).toBeTruthy();
  expect(section(/^Stashes \(1\)/)).toBeTruthy();
  expect(section(/^Worktrees \(2\)/)).toBeTruthy();
  expect(screen.getByText("↑2")).toBeTruthy();
  expect(screen.getByText("↓3")).toBeTruthy();
  expect(screen.getByText("gone")).toBeTruthy();
});

test("typing filters rows case-insensitively and updates counts", () => {
  setup();
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "FEAT" } });
  expect(section(/^Local \(1\)/)).toBeTruthy();
  expect(section(/^Remote \(1\)/)).toBeTruthy();
  expect(section(/^Tags \(0\)/)).toBeTruthy();
  expect(screen.queryByText("origin/other")).toBeNull();
  expect(screen.queryByText("old")).toBeNull();
  expect(screen.getByText("feature/x")).toBeTruthy();
});

test("Solo and Hide toggle filter membership", () => {
  const p = setup();
  fireEvent.click(screen.getByRole("button", { name: "Solo main" }));
  expect(p.onSetFilter).toHaveBeenLastCalledWith({ solo: ["refs/heads/main"], hidden: [] });
  fireEvent.click(screen.getByRole("button", { name: "Hide v1" }));
  expect(p.onSetFilter).toHaveBeenLastCalledWith({ solo: [], hidden: ["refs/tags/v1"] });
});

test("an active Solo or Hide is marked and a second click removes it", () => {
  const p = setup({ solo: ["refs/heads/main"], hidden: ["refs/heads/old"] });
  const main = screen.getByRole("button", { name: "Solo main" });
  expect(main.getAttribute("aria-pressed")).toBe("true");
  expect(screen.getByText("old").closest(".sp-row")?.classList.contains("hidden-ref")).toBe(true);
  fireEvent.click(main);
  expect(p.onSetFilter).toHaveBeenLastCalledWith({ solo: [], hidden: ["refs/heads/old"] });
  // Hiding something that is soloed replaces the solo.
  fireEvent.click(screen.getByRole("button", { name: "Hide main" }));
  expect(p.onSetFilter).toHaveBeenLastCalledWith({ solo: [], hidden: ["refs/heads/old", "refs/heads/main"] });
});

test("clicking a branch, tag or stash reveals its commit", () => {
  const p = setup();
  fireEvent.click(screen.getByText("feature/x"));
  expect(p.onJump).toHaveBeenLastCalledWith("b2");
  fireEvent.click(screen.getByText("v1"));
  expect(p.onJump).toHaveBeenLastCalledWith("e5");
  fireEvent.click(screen.getByText("stash@{0}"));
  expect(p.onShowCommit).toHaveBeenCalledWith("f6");
});

test("double-clicking a worktree opens it", () => {
  const p = setup();
  fireEvent.doubleClick(screen.getByText("/wt"));
  expect(p.onOpenRepo).toHaveBeenCalledWith("/wt");
});

test("sections collapse", () => {
  setup();
  fireEvent.click(section(/^Tags/));
  expect(screen.queryByText("v1")).toBeNull();
  expect(section(/^Tags/).getAttribute("aria-expanded")).toBe("false");
});

test("the checked-out branch is marked", () => {
  setup();
  const row = screen.getByText("main", { selector: ".sp-name" }).closest(".sp-row") as HTMLElement;
  expect(within(row).getByLabelText("Checked out")).toBeTruthy();
});

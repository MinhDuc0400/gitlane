// @vitest-environment jsdom
import { afterEach, expect, test, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { SideStrip } from "./SideStrip";
import { loadSideCollapsed, saveSideCollapsed } from "./collapsed";
import type { SidePanelData } from "../types";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const data = (over: Partial<SidePanelData> = {}): SidePanelData => ({
  local: [],
  remote: [],
  tags: [],
  stashes: [],
  worktrees: [],
  errors: [],
  ...over,
});

test("strip_shows_a_button_per_section_with_its_count", () => {
  const d = data({
    local: [{ name: "main" }, { name: "dev" }] as SidePanelData["local"],
    tags: [{ name: "v1" }] as SidePanelData["tags"],
  });
  render(<SideStrip data={d} onExpand={() => {}} />);
  expect(screen.getByRole("button", { name: "Local branches, 2" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Remote branches, 0" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Tags, 1" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Stashes, 0" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Worktrees, 0" })).toBeInTheDocument();
});

test("strip_without_data_shows_names_only", () => {
  render(<SideStrip data={null} onExpand={() => {}} />);
  expect(screen.getByRole("button", { name: "Local branches" })).toBeInTheDocument();
});

test("any_strip_button_expands_the_panel", () => {
  const onExpand = vi.fn();
  render(<SideStrip data={data()} onExpand={onExpand} />);
  fireEvent.click(screen.getByRole("button", { name: "Show side panel" }));
  fireEvent.click(screen.getByRole("button", { name: "Tags, 0" }));
  expect(onExpand).toHaveBeenCalledTimes(2);
});

test("the_expand_button_names_the_shortcut", () => {
  render(<SideStrip data={null} onExpand={() => {}} />);
  expect(screen.getByRole("button", { name: "Show side panel" })).toHaveAttribute("title", "Show side panel (⌘\\)");
});

test("collapsed_state_round_trips_and_defaults_to_expanded", () => {
  const store = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
  });
  expect(loadSideCollapsed()).toBe(false);
  saveSideCollapsed(true);
  expect(loadSideCollapsed()).toBe(true);
  saveSideCollapsed(false);
  expect(loadSideCollapsed()).toBe(false);
});

test("unavailable_storage_means_expanded_and_never_throws", () => {
  vi.stubGlobal("localStorage", {
    getItem: () => {
      throw new Error("blocked");
    },
    setItem: () => {
      throw new Error("blocked");
    },
  });
  expect(loadSideCollapsed()).toBe(false);
  expect(() => saveSideCollapsed(true)).not.toThrow();
});

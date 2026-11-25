// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { RefPills } from "./RefPill";
import type { RefLabel } from "../types";

afterEach(cleanup);

const refs: RefLabel[] = [
  { full: "refs/heads/main", name: "main", kind: "LocalBranch", is_head: true },
  { full: "refs/remotes/origin/main", name: "origin/main", kind: "RemoteBranch", is_head: false },
  { full: "refs/tags/v1", name: "v1", kind: "Tag", is_head: false },
  { full: "refs/tags/v2", name: "v2", kind: "Tag", is_head: false },
];

test("more_than_two_labels_collapse_into_plus_n", () => {
  render(<RefPills refs={refs} />);
  expect(screen.getByText("main")).toHaveClass("pill", "local", "current");
  expect(screen.getByText("origin/main")).toHaveClass("pill", "remote");
  expect(screen.queryByText("v1")).toBeNull();
  const more = screen.getByText("+2");
  expect(more).toHaveAttribute("title", "v1, v2");
});

test("detached_head_and_tag_have_their_own_style", () => {
  render(
    <RefPills
      refs={[
        { full: "HEAD", name: "HEAD", kind: "DetachedHead", is_head: true },
        { full: "refs/tags/v1", name: "v1", kind: "Tag", is_head: false },
      ]}
    />,
  );
  expect(screen.getByText("HEAD")).toHaveClass("pill", "head");
  expect(screen.getByText("v1")).toHaveClass("pill", "tag");
  expect(screen.queryByText(/^\+/)).toBeNull();
});

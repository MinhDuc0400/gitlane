import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

import { fileBlame, fileHistory } from "./api";

const SHA = "a".repeat(40);

describe("file history and blame wrappers", () => {
  beforeEach(() => {
    invoke.mockReset();
    invoke.mockResolvedValue({});
  });

  it("fileHistory invokes file_history with root, path, rev and skip", async () => {
    await fileHistory("/repo", "src/a.ts", SHA, 200);
    expect(invoke).toHaveBeenCalledWith("file_history", { root: "/repo", path: "src/a.ts", rev: SHA, skip: 200 });
  });

  it("fileHistory passes a null rev through", async () => {
    await fileHistory("/repo", "a.ts", null, 0);
    expect(invoke).toHaveBeenCalledWith("file_history", { root: "/repo", path: "a.ts", rev: null, skip: 0 });
  });

  it("fileBlame invokes file_blame with root, path and rev", async () => {
    await fileBlame("/repo", "src/a.ts", SHA);
    expect(invoke).toHaveBeenCalledWith("file_blame", { root: "/repo", path: "src/a.ts", rev: SHA });
    await fileBlame("/repo", "a.ts", null);
    expect(invoke).toHaveBeenLastCalledWith("file_blame", { root: "/repo", path: "a.ts", rev: null });
  });
});

import { useCallback, useState } from "react";
import { confirmAction } from "../dialogs/confirm";
import { useShortcuts } from "../keys/useShortcuts";
import type { Prompt } from "../dialogs/InputDialog";
import { showContextMenu, type MenuEntry } from "../menu";
import { noteText, type OpOutcome, type RunOp } from "../ops/useOps";
import { createBranchFlow, type RefMenuCtx } from "../sidebar/refMenus";
import type { PullMode, StashEntry, WorkingStatus } from "../types";
import { useAutoFetch } from "./useAutoFetch";

export interface ToastAction {
  label: string;
  run: () => void;
}
export type ToastFn = (text: string, action?: ToastAction) => void;

const FETCH_KEY = "gitlane.fetch.minutes";
const PULL_KEY = "gitlane.pull.mode";

const FETCH_CHOICES: { minutes: number; label: string }[] = [
  { minutes: 0, label: "Auto-fetch: Off" },
  { minutes: 1, label: "Every minute" },
  { minutes: 5, label: "Every 5 minutes" },
  { minutes: 15, label: "Every 15 minutes" },
];
const DEFAULT_MINUTES = 1;
/** As the backend says it; shown instead of a force-push confirm that cannot succeed. */
const NOT_ON_BRANCH = "You are not on a branch. Create a branch first, then push.";

const PULL_CHOICES: { mode: PullMode; label: string }[] = [
  { mode: "Default", label: "Pull (repo default)" },
  { mode: "Merge", label: "Pull (merge)" },
  { mode: "Rebase", label: "Pull (rebase)" },
  { mode: "FfOnly", label: "Pull (fast-forward only)" },
];

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* storage unavailable: the choice just is not remembered */
  }
}

function storedMinutes(): number {
  const v = read(FETCH_KEY);
  return FETCH_CHOICES.find((c) => String(c.minutes) === v)?.minutes ?? DEFAULT_MINUTES;
}

function storedPullMode(): PullMode {
  const v = read(PULL_KEY);
  return PULL_CHOICES.find((c) => c.mode === v)?.mode ?? "Default";
}

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

interface Props {
  root: string;
  status: WorkingStatus | null;
  /** `busy`: this tab's queue has an op running or waiting; fetch, pull, push and branch wait. */
  ops: { run: RunOp; busy: boolean };
  toast: ToastFn;
  /** Newest first; `Pop` takes the first. */
  stashes: StashEntry[];
  prompt: Prompt;
}

/** Fetch / Pull / Push, each with a ▾ menu, plus auto-fetch; Branch, Stash and Pop. */
export function Toolbar({ root, status, ops, toast, stashes, prompt }: Props) {
  const [minutes, setMinutes] = useState(storedMinutes);
  const [pullMode, setPullMode] = useState(storedPullMode);
  const { run, busy } = ops;

  const backgroundFetch = useCallback(
    () => run({ kind: "Fetch", background: true }, { background: true, quietError: true }),
    [run],
  );
  const { lastError } = useAutoFetch(root, minutes, backgroundFetch);

  const done = (out: OpOutcome) => {
    const text = noteText(out);
    if (text) toast(text);
  };

  const fetch = async () => done(await run({ kind: "Fetch", background: false }, { stream: true, label: "Fetch" }));

  const pull = async (mode: PullMode) => done(await run({ kind: "Pull", mode }, { stream: true, label: "Pull" }));

  const push = async (force: boolean): Promise<void> => {
    const out = await run({ kind: "Push", force }, { stream: true, label: force ? "Force push" : "Push" });
    done(out);
    if (out.ok || out.cancelled) return;
    if (out.error.includes("[rejected]") && out.error.includes("non-fast-forward")) {
      toast("Push was rejected.", { label: "Force push…", run: () => void forcePush() });
    } else if (out.error.includes("fetch first")) {
      toast("The remote has commits you don't have. Pull first.");
    }
  };

  const detached = status !== null && status.branch === null;

  // The one force-push confirmation (menu item and the rejected-push toast both use it).
  const forcePush = async () => {
    if (detached) {
      toast(NOT_ON_BRANCH);
      return;
    }
    const branch = status?.branch ?? "this branch";
    const upstream = status?.upstream ?? "its upstream";
    const yes = await confirmAction(
      `Force push ${branch}? This overwrites ${upstream} on the remote. It is refused if the remote has commits you haven't integrated.`,
      "Force push",
    );
    if (yes) await push(true);
  };

  const menu = (items: MenuEntry[]) => void showContextMenu(items).catch((e) => toast(message(e)));

  const fetchMenu = () =>
    menu(
      FETCH_CHOICES.map((c) => ({
        label: c.minutes === minutes ? `✓ ${c.label}` : c.label,
        action: () => {
          write(FETCH_KEY, String(c.minutes));
          setMinutes(c.minutes);
        },
      })),
    );

  const pullMenu = () =>
    menu(
      PULL_CHOICES.map((c) => ({
        label: c.label,
        action: () => {
          write(PULL_KEY, c.mode);
          setPullMode(c.mode);
          void pull(c.mode);
        },
      })),
    );

  const pushMenu = () =>
    menu([{ label: "Force push (with lease)…", enabled: !detached, action: () => void forcePush() }]);

  const refCtx: RefMenuCtx = { run, prompt, confirm: confirmAction, toast };

  const branch = () => createBranchFlow(refCtx, null);

  const stash = async () => {
    const v = await prompt({
      title: "Stash changes",
      fields: [{ name: "message", label: "Message", optional: true }],
      okLabel: "Stash",
    });
    if (v) done(await run({ kind: "StashSave", message: (v.message as string) || null }));
  };

  const newest = stashes[0];
  const pop = async () => {
    if (newest) done(await run({ kind: "StashPop", sha: newest.sha }));
  };

  // The registry's toolbar keys run the same functions as the buttons (pull uses the repo default);
  // a key whose button is disabled does nothing.
  useShortcuts(
    {
      fetch: busy ? undefined : () => void fetch(),
      pull: busy ? undefined : () => void pull("Default"),
      push: busy ? undefined : () => void push(false),
      newBranch: busy ? undefined : () => void branch(),
      stash: () => void stash(),
    },
    true,
  );

  const ahead = status?.ahead ?? 0;
  const behind = status?.behind ?? 0;

  return (
    <div className="toolbar" role="toolbar" aria-label="Remote">
      <div className="tool">
        <button
          className="tool-main"
          disabled={busy}
          title={lastError ? `Background fetch failed:\n${lastError}` : undefined}
          onClick={() => void fetch()}
        >
          Fetch
          {lastError && <span className="fetch-error" aria-hidden="true" />}
        </button>
        <button className="tool-more" aria-label="Fetch options" onClick={fetchMenu}>
          ▾
        </button>
      </div>
      <div className="tool">
        <button className="tool-main" disabled={busy} onClick={() => void pull(pullMode)}>
          Pull
          {behind > 0 && <span className="badge">↓{behind}</span>}
        </button>
        <button className="tool-more" aria-label="Pull options" disabled={busy} onClick={pullMenu}>
          ▾
        </button>
      </div>
      <div className="tool">
        <button className="tool-main" disabled={busy} onClick={() => void push(false)}>
          Push
          {ahead > 0 && <span className="badge">↑{ahead}</span>}
        </button>
        <button className="tool-more" aria-label="Push options" disabled={busy} onClick={pushMenu}>
          ▾
        </button>
      </div>
      <div className="tool">
        <button className="tool-main" disabled={busy} onClick={() => void branch()}>
          Branch
        </button>
      </div>
      <div className="tool">
        <button className="tool-main" onClick={() => void stash()}>
          Stash
        </button>
      </div>
      <div className="tool">
        <button
          className="tool-main"
          disabled={!newest}
          title={newest ? `Pop ${newest.name}` : "No stashes"}
          onClick={() => void pop()}
        >
          Pop
        </button>
      </div>
    </div>
  );
}

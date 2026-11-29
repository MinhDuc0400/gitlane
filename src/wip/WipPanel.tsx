import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { useState } from "react";
import { openInEditor, revealInFinder } from "../api";
import { confirmAction } from "../dialogs/confirm";
import type { FileViewState } from "../fileview/FileView";
import { showContextMenu } from "../menu";
import { joinPath, revealLabel } from "../paths";
import type { RunOp } from "../ops/useOps";
import type { WipFile, WorkingStatus } from "../types";
import { CommitBox } from "./CommitBox";
import { WipFileList } from "./WipFileList";

interface Props {
  root: string;
  status: WorkingStatus;
  ops: { run: RunOp; busy: boolean };
  onOpenFile: (file: WipFile, staged: boolean) => void;
  /** Open the file's history or blame of the working copy; without it the file menu has no such entries. */
  onFileView?: (state: FileViewState) => void;
  /** A conflicted file opens the conflict editor instead of a diff. */
  onOpenConflict: (file: WipFile) => void;
  onError: (message: string) => void;
}

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

/** The working copy: unstaged, staged and conflicted files, and the commit box. */
export function WipPanel({ root, status, ops, onOpenFile, onFileView, onOpenConflict, onError }: Props) {
  const { run, busy } = ops;
  const [selected, setSelected] = useState<string | null>(null);
  const { staged, unstaged, conflicted } = status;

  // Selection is per section: the same path can be both staged and unstaged.
  const open = (f: WipFile, section: "c" | "u" | "s") => {
    setSelected(`${section}:${f.path}`);
    if (section === "c") onOpenConflict(f);
    else onOpenFile(f, section === "s");
  };
  const selectedIn = (prefix: string) => (selected?.startsWith(prefix) ? selected.slice(2) : null);

  const discard = async (f: WipFile) => {
    if (await confirmAction(`Discard changes to ${f.path}? This can't be undone.`, "Discard")) {
      await run({ kind: "DiscardFiles", paths: [f.path] });
    }
  };

  const discardAll = async () => {
    const untracked = unstaged.filter((f) => f.status === "Untracked").length;
    const text = `Discard all unstaged changes and delete ${untracked} untracked files? Staged changes are kept. This can't be undone.`;
    if (await confirmAction(text, "Discard")) await run({ kind: "DiscardAll" });
  };

  const menu = (f: WipFile, canDiscard: boolean) => {
    const abs = joinPath(root, f.path);
    const report = (p: Promise<unknown>) => p.catch((e) => onError(message(e)));
    showContextMenu([
      { label: "Open in editor", action: () => void report(openInEditor(abs)) },
      { label: revealLabel(), action: () => void report(revealInFinder(abs)) },
      { label: "Copy path", action: () => void report(writeText(f.path)) },
      ...(onFileView
        ? [
            { label: "File history", action: () => onFileView({ path: f.path, rev: null, mode: "history" }) },
            { label: "Blame", action: () => onFileView({ path: f.path, rev: null, mode: "blame" }) },
          ]
        : []),
      ...(canDiscard ? [{ label: "Discard changes…", action: () => void discard(f) }] : []),
    ]).catch((e) => onError(message(e)));
  };

  // A cancel that landed after HEAD moved still made the commit, so the box clears then too.
  const commit = async (msg: string, amend: boolean) => {
    const out = await run({ kind: "Commit", message: msg, amend }, { stream: true, label: "Commit" });
    return out.ok || (out.cancelled && out.restore !== undefined);
  };

  return (
    <div className="wip-panel">
      <div className="wip-sections">
        {conflicted.length > 0 && (
          <section className="wip-section" aria-label={`Conflicted (${conflicted.length})`}>
            <header>
              <h3>Conflicted ({conflicted.length})</h3>
            </header>
            <p className="wip-note">Open a file to resolve it</p>
            <WipFileList
              files={conflicted}
              kind="conflicted"
              selectedPath={selectedIn("c:")}
              onOpen={(f) => open(f, "c")}
              onContext={(f) => menu(f, false)}
            />
          </section>
        )}
        <section className="wip-section" aria-label={`Unstaged (${unstaged.length})`}>
          <header>
            <h3>Unstaged ({unstaged.length})</h3>
            <button disabled={unstaged.length === 0} onClick={() => void run({ kind: "StageAll" })}>
              Stage all
            </button>
            <button disabled={unstaged.length === 0} onClick={() => void discardAll()}>
              Discard all…
            </button>
          </header>
          <WipFileList
            files={unstaged}
            kind="unstaged"
            selectedPath={selectedIn("u:")}
            onOpen={(f) => open(f, "u")}
            onAction={(f) => void run({ kind: "StageFiles", paths: [f.path] })}
            actionLabel="Stage"
            onContext={(f) => menu(f, true)}
          />
        </section>
        <section className="wip-section" aria-label={`Staged (${staged.length})`}>
          <header>
            <h3>Staged ({staged.length})</h3>
            <button disabled={staged.length === 0} onClick={() => void run({ kind: "UnstageAll" })}>
              Unstage all
            </button>
          </header>
          <WipFileList
            files={staged}
            kind="staged"
            selectedPath={selectedIn("s:")}
            onOpen={(f) => open(f, "s")}
            // A staged rename is the new path added and the old one deleted: unstage both.
            onAction={(f) =>
              void run({ kind: "UnstageFiles", paths: f.old_path ? [f.path, f.old_path] : [f.path] })
            }
            actionLabel="Unstage"
            onContext={(f) => menu(f, false)}
          />
        </section>
      </div>
      <CommitBox root={root} head={status.head} stagedCount={staged.length} busy={busy} onCommit={commit} />
    </div>
  );
}

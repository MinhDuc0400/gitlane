import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { useEffect, useState } from "react";
import { commitDetails, commitFiles, openInEditor, revealInFinder } from "../api";
import { showContextMenu } from "../menu";
import { joinPath, revealLabel } from "../paths";
import { Avatar } from "../components/Avatar";
import type { FileViewState } from "../fileview/FileView";
import type { CommitDetails as Details, FileChange, Person } from "../types";
import { FileList } from "./FileList";

interface Props {
  root: string;
  sha: string;
  /** `parent` is 1-based, or null for the first parent. */
  onOpenFile: (file: FileChange, parent: number | null) => void;
  /** Open the file's history or blame as of this commit; without it the file menu has no such entries. */
  onFileView?: (state: FileViewState) => void;
  onJump: (sha: string) => void;
  onError: (message: string) => void;
}

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));
const short = (sha: string) => sha.slice(0, 7);
const when = (p: Person) => new Date(p.time * 1000).toLocaleString();

function split(text: string): { summary: string; body: string } {
  const t = text.replace(/\s+$/, "");
  const nl = t.indexOf("\n");
  return nl < 0 ? { summary: t, body: "" } : { summary: t.slice(0, nl), body: t.slice(nl + 1).replace(/^\s*\n/, "") };
}

/** Details of one commit. The caller re-mounts it (`key`) when the selected commit changes. */
export function CommitDetails({ root, sha, onOpenFile, onFileView, onJump, onError }: Props) {
  const [details, setDetails] = useState<Details | null>(null);
  const [parent, setParent] = useState<number | null>(null);
  const [files, setFiles] = useState<FileChange[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    commitDetails(root, sha).then(
      (d) => {
        if (!live) return;
        setDetails(d);
        setParent(d.parents.length > 1 ? 1 : null);
      },
      (e) => live && setError(message(e)),
    );
    return () => {
      live = false;
    };
  }, [root, sha]);

  useEffect(() => {
    if (!details) return;
    let live = true;
    setFiles(null);
    commitFiles(root, sha, parent).then(
      (f) => live && setFiles(f),
      (e) => live && setError(message(e)),
    );
    return () => {
      live = false;
    };
  }, [root, sha, details, parent]);

  if (error) return <div className="details-error" role="alert">{error}</div>;
  if (!details) return <div className="details-loading">Loading…</div>;

  const { summary, body } = split(details.message);
  const c = details.committer;
  const a = details.author;
  const sameCommitter = c.name === a.name && c.email === a.email && c.time === a.time;

  const run = (job: Promise<unknown>) => job.catch((e) => onError(message(e)));
  const onContext = (f: FileChange) => {
    const abs = joinPath(root, f.path);
    void showContextMenu([
      { label: "Open in editor", action: () => void run(openInEditor(abs)) },
      { label: revealLabel(), action: () => void run(revealInFinder(abs)) },
      { label: "Copy path", action: () => void run(writeText(abs)) },
      ...(onFileView
        ? [
            { label: "File history", action: () => onFileView({ path: f.path, rev: sha, mode: "history" }) },
            { label: "Blame", action: () => onFileView({ path: f.path, rev: sha, mode: "blame" }) },
          ]
        : []),
    ]).catch((e) => onError(message(e)));
  };

  return (
    <div className="commit-details">
      <div className="details-head">
        <div className="details-summary">{summary}</div>
        {body && <div className="details-body">{body}</div>}
        <div className="details-meta">
          <div className="details-person">
            <Avatar name={a.name} />
            <span>
              {a.name} &lt;{a.email}&gt; · {when(a)}
            </span>
          </div>
          {!sameCommitter && (
            <div className="details-person">
              <Avatar name={c.name} />
              <span>
                Committer: {c.name} &lt;{c.email}&gt; · {when(c)}
              </span>
            </div>
          )}
          <div className="details-sha">
            <span className="mono">{details.sha}</span>
            <button aria-label="Copy SHA" onClick={() => void run(writeText(details.sha))}>
              Copy
            </button>
          </div>
          {details.parents.length > 0 && (
            <div className="details-parents">
              Parents:{" "}
              {details.parents.map((p) => (
                <button key={p} className="link mono" onClick={() => onJump(p)}>
                  {short(p)}
                </button>
              ))}
            </div>
          )}
          {details.parents.length > 1 && (
            <div className="details-picker">
              Changes vs:{" "}
              {details.parents.map((p, i) => (
                <button
                  key={p}
                  className={`link${parent === i + 1 ? " active" : ""}`}
                  aria-pressed={parent === i + 1}
                  onClick={() => setParent(i + 1)}
                >
                  parent {i + 1} {short(p)}
                </button>
              ))}
            </div>
          )}
        </div>
      </div>
      {files ? (
        <FileList files={files} onOpen={(f) => onOpenFile(f, parent)} onContext={onContext} />
      ) : (
        <div className="details-loading">Loading files…</div>
      )}
    </div>
  );
}

import { listen } from "@tauri-apps/api/event";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  closeTab,
  commitDetails,
  commitFiles,
  conflictFiles,
  createPatch,
  getTabs,
  graphSetFilter,
  openInEditor,
  openRepoTab,
  perfDiffTarget,
  rewriteInfo,
  refreshTab,
  reportPerf,
  revealInFinder,
  setActiveTab,
} from "./api";
import { RepoPlaceholder } from "./components/RepoPlaceholder";
import { TabStrip } from "./components/TabStrip";
import { CommitDetails } from "./details/CommitDetails";
import { DiffView, type DiffSource } from "./diff/DiffView";
import { FileView, type FileViewState } from "./fileview/FileView";
import { ConflictView } from "./conflicts/ConflictView";
import { OperationBanner } from "./banner/OperationBanner";
import { commitMenu, patchFileName } from "./graph/commitMenu";
import { GraphPane } from "./graph/GraphPane";
import { HelpOverlay } from "./keys/HelpOverlay";
import { useShortcuts } from "./keys/useShortcuts";
import { isFiltered } from "./graph/FilterChip";
import { confirmAction } from "./dialogs/confirm";
import { usePrompt } from "./dialogs/InputDialog";
import { showContextMenu, type MenuEntry } from "./menu";
import { useRebaseEditor } from "./rebase/RebaseEditor";
import { OpPanel } from "./ops/OpPanel";
import { noteText, useOps, type RunOp } from "./ops/useOps";
import { dropMenu } from "./sidebar/dropMenu";
import { SidePanel } from "./sidebar/SidePanel";
import { SideStrip } from "./sidebar/SideStrip";
import { Resizer } from "./components/Resizer";
import { loadWidth, saveWidth } from "./components/panelWidth";
import { loadSideCollapsed, saveSideCollapsed } from "./sidebar/collapsed";
import {
  checkoutLocal,
  checkoutRemote,
  localBranchMenu,
  remoteBranchMenu,
  stashMenu,
  tagMenu,
  type RefMenuCtx,
} from "./sidebar/refMenus";
import { Toolbar, type ToastAction } from "./toolbar/Toolbar";
import { useSidePanelData } from "./sidebar/useSidePanelData";
import { revealLabel } from "./paths";
import { WipPanel } from "./wip/WipPanel";
import { useWorkingStatus } from "./wip/useWorkingStatus";
import type { ConflictFile, FileChange, GraphFilter, GraphRow, GraphSummary, Op, RepoChangedEvent, RestorePoint, TabsView, TabView } from "./types";
import "./App.css";

const TOAST_MS = 4000;
/** Perf hook (`GITLANE_PERF_DIFF`): wait this long after the repo shows, then open the diff; close it this long after it loaded. */
const PERF_OPEN_MS = 5000;
const PERF_CLOSE_MS = 30000;
/** A toast with an action button stays longer, so there is time to use it. */
const ACTION_TOAST_MS = 8000;

const NO_FILTER: GraphFilter = { solo: [], hidden: [] };

const diffKey = (s: DiffSource) =>
  s.kind === "commit" ? `c:${s.sha}:${s.parent}:${s.file.path}` : `w:${s.staged}:${s.file.path}`;

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

/** The repo's name for a message: the last component of its root. */
const repoName = (root: string) => root.replace(/\/+$/, "").split("/").pop() || root;

/** Side panel widths in pixels: the saved key, the default and the limits the lines can be dragged between. */
const SIDE_PANEL = { key: "gitlane.sidebar.width", def: 240, min: 160, max: 520 };
const DETAILS_PANEL = { key: "gitlane.details.width", def: 320, min: 240, max: 640 };
/** The commit list always keeps at least this much room. */
const CENTRE_MIN = 320;
/** The collapsed side panel (see SideStrip). */
const STRIP_WIDTH = 40;

export default function App() {
  const [view, setView] = useState<TabsView>({ tabs: [], active: null });
  // Error banners by repo root; "" is the app-level one (opening a tab, `run()` failures). The
  // banner shows the active repo's entry, else the app-level one. Switching tabs clears nothing.
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [toastMsg, setToastMsg] = useState<{ text: string; action?: ToastAction } | null>(null);
  const [selectedSha, setSelectedSha] = useState<string | null>(null);
  // The working copy and a commit are never selected together.
  const [wipSelected, setWipSelected] = useState(false);
  // Set by the panels of later tasks (branch list, details) to reveal a commit in the graph.
  const [jumpTo, setJumpTo] = useState<{ sha: string; nonce: number } | null>(null);

  // The file whose diff replaces the graph in the centre area.
  const [diff, setDiff] = useState<{ source: DiffSource; initialForce?: boolean } | null>(null);
  // The conflicted file whose editor replaces the graph; it and a diff are never shown together.
  const [conflict, setConflict] = useState<ConflictFile | null>(null);
  // The file whose history (or blame) replaces the graph while no diff is open; it stays under a diff.
  const [fileView, setFileView] = useState<FileViewState | null>(null);
  // Counts file-view closes and history-row diff requests; see `closeFileView`.
  const fileDiffSeq = useRef(0);
  // Bumped on every open, so re-opening the same file remounts its view and reloads it.
  const [conflictNonce, setConflictNonce] = useState(0);

  // The graph's filter, mirrored here for the side panel; `pushed` hands a new summary back to the graph.
  const [filter, setFilter] = useState<GraphFilter>(NO_FILTER);
  const [pushed, setPushed] = useState<{ root: string; summary: GraphSummary } | null>(null);

  const latest = useRef(0);

  // Only the most recently started request may update the UI; older, slower ones are dropped.
  const run = useCallback(async (action: () => Promise<TabsView>) => {
    const id = ++latest.current;
    try {
      const next = await action();
      if (id !== latest.current) return;
      setView(next);
      setErrors(({ "": _, ...rest }) => rest);
    } catch (e) {
      if (id === latest.current) setErrors((m) => ({ ...m, "": message(e) }));
    }
  }, []);

  // Watcher refreshes have their own sequence: a refresh applies only if no user action
  // started since it was issued and no newer refresh exists, and it never touches the banner.
  const refreshSeq = useRef(0);
  const refresh = useCallback(async (path: string) => {
    const mine = ++refreshSeq.current;
    const user = latest.current;
    try {
      const next = await refreshTab(path);
      if (mine === refreshSeq.current && user === latest.current) setView(next);
    } catch {
      // Background refresh: the next user action or event shows any persistent problem.
    }
  }, []);

  useEffect(() => {
    void run(getTabs);
  }, [run]);

  // A short notice, distinct from the error banner; the newest one replaces the last.
  const toastTimer = useRef<ReturnType<typeof setTimeout>>();
  const toast = useCallback((text: string, action?: ToastAction) => {
    clearTimeout(toastTimer.current);
    setToastMsg({ text, action });
    toastTimer.current = setTimeout(() => setToastMsg(null), action ? ACTION_TOAST_MS : TOAST_MS);
  }, []);
  const runToastAction = (action: ToastAction) => {
    clearTimeout(toastTimer.current);
    setToastMsg(null);
    action.run();
  };
  useEffect(() => () => clearTimeout(toastTimer.current), []);

  // A second launch (single instance) changed the tabs from the Rust side.
  useEffect(() => {
    let off: (() => void) | undefined;
    let disposed = false;
    void listen("tabs-changed", () => void run(getTabs)).then((un) => {
      if (disposed) un();
      else off = un;
    });
    return () => {
      disposed = true;
      off?.();
    };
  }, [run]);

  const onAdd = async () => {
    try {
      const picked = await open({ directory: true, multiple: false });
      if (typeof picked === "string") await run(() => openRepoTab(picked));
    } catch (e) {
      setErrors((m) => ({ ...m, "": message(e) }));
    }
  };

  const current = view.active !== null ? view.tabs[view.active] : undefined;
  const root = current?.repo?.root ?? null;

  // The active root and the roots with an open tab, read by ops that finish later. A closing
  // tab's root leaves `openRoots` as soon as it is released, before the new tab list renders.
  const activeRoot = useRef<string | null>(root);
  activeRoot.current = root;
  const openRoots = useRef(new Set<string>());
  openRoots.current = new Set(view.tabs.flatMap((t) => (t.repo ? [t.repo.root] : [])));
  // A message about a repo that is not the active tab says which repo it is ("team-repo: …").
  const named = useCallback(
    (r: string | null, text: string) => (r !== null && r !== activeRoot.current ? `${repoName(r)}: ${text}` : text),
    [],
  );
  const toastFor = useCallback(
    (r: string | null) => (text: string, action?: ToastAction) => toast(named(r, text), action),
    [toast, named],
  );
  // The toast every root-bound caller gets: its later messages still name their repo.
  const rootToast = useMemo(() => toastFor(root), [toastFor, root]);

  const errorKey = root !== null && root in errors ? root : "";
  const shownError: string | undefined = errors[errorKey];

  // Every write runs through here, one at a time per repo; a failure shows git's error in its
  // repo's banner. One that arrives after its tab closed is dropped; one for a repo that is not
  // the active tab also raises a toast naming it, so it is not silent.
  const opError = useCallback(
    (text: string, r: string | null) => {
      if (r === null) return setErrors((m) => ({ ...m, "": text }));
      if (!openRoots.current.has(r)) return;
      setErrors((m) => ({ ...m, [r]: text }));
      if (r !== activeRoot.current) toast(`${repoName(r)}: ${text}`);
    },
    [toast],
  );
  const rawOps = useOps(root, opError);
  const { run: rawRun, release, runningLabel } = rawOps;

  // The newest restore point per repo; one is valid only while HEAD is still where the op left it
  // (the commit menu checks that, and core refuses otherwise).
  const [restorePoints, setRestorePoints] = useState<Record<string, RestorePoint>>({});
  const trackedRun = useCallback<RunOp>(
    async (op, opts) => {
      const out = await rawRun(op, opts);
      // Its tab closed while the op ran (a cancel that came too late): it must not bring the
      // repo's restore point or a toast back.
      if (root === null || !openRoots.current.has(root)) return out;
      const say = toastFor(root);
      const keep = (restore: RestorePoint, text: string) => {
        setRestorePoints((m) => ({ ...m, [root]: restore }));
        // The one toast for this result: callers skip their own when there is a restore point.
        say(text, {
          label: "Restore previous state",
          run: () =>
            void rawRun({ kind: "Restore", point: restore }, { stream: false }).then((r) => {
              if (r.ok && r.result.message) say(r.result.message);
            }),
        });
      };
      if (!out.ok) {
        // Cancelled after HEAD moved: the change exists, and can still be undone.
        if (out.restore) keep(out.restore, `Cancelled, but the ${out.restore.label} was already made.`);
        return out;
      }
      const { restore, open_path } = out.result;
      if (restore && op.kind !== "Restore") keep(restore, out.result.message ?? `${restore.label} done.`);
      if (open_path) void run(() => openRepoTab(open_path));
      return out;
    },
    [rawRun, root, toastFor, run],
  );
  const ops = { ...rawOps, run: trackedRun };

  // Closing a tab ends its repo's ops: the running one is cancelled, queued ones dropped, and its
  // restore point forgotten. Another tab on the same repo keeps them. Cancelling a running op
  // asks first.
  const closeRepoTab = async (path: string) => {
    const closing = view.tabs.find((t) => t.path === path)?.repo?.root ?? null;
    const last = closing !== null && view.tabs.filter((t) => t.repo?.root === closing).length === 1;
    const label = last ? runningLabel(closing) : null;
    if (label !== null && !(await confirmAction(`Close this tab? The running ${label.toLowerCase()} will be cancelled.`, "Close tab"))) {
      return;
    }
    await run(async () => {
      const next = await closeTab(path);
      if (closing !== null && !next.tabs.some((t) => t.repo?.root === closing)) {
        openRoots.current.delete(closing);
        release(closing);
        setErrors(({ [closing]: _, ...rest }) => rest);
        setRestorePoints(({ [closing]: _, ...rest }) => rest);
      }
      return next;
    });
  };
  // Continue / skip from the banner: a finished rebase's message (with Restore when it has a
  // restore point, which trackedRun shows) or any other message git's step returned.
  // Either one moves the operation on (or ends it), so an open conflict view is stale: close it.
  // Skip is a confirmed discard and closes first; Continue closes only once git accepts it, so a
  // refusal leaves the view (and its unsaved Output edits) open.
  const step = async (op: Op, label: string, stream = true) => {
    if (op.kind !== "Continue") setConflict(null);
    const out = await ops.run(op, { stream, label });
    if (op.kind === "Continue" && out.ok) setConflict(null);
    const text = noteText(out);
    if (text) rootToast(text);
  };

  // Refs changed outside the app (terminal, agents): refresh the active tab's HEAD label and
  // side panel. The graph follows the same event itself; other tabs are current on activation.
  const [sideReload, setSideReload] = useState(0);
  const active = useRef<{ root: string | null; path: string | null }>({ root: null, path: null });
  active.current = { root, path: current?.path ?? null };
  useEffect(() => {
    let off: (() => void) | undefined;
    let disposed = false;
    void listen<RepoChangedEvent>("repo-changed", (e) => {
      const { root, path } = active.current;
      if (!e.payload.refs || e.payload.root !== root || path === null) return;
      void refresh(path);
      setSideReload((n) => n + 1);
    }).then((un) => {
      if (disposed) un();
      else off = un;
    });
    return () => {
      disposed = true;
      off?.();
    };
  }, [refresh]);

  // Selection and pending jumps belong to one repo.
  useEffect(() => {
    setSelectedSha(null);
    setWipSelected(false);
    setJumpTo(null);
    setFilter(NO_FILTER);
    setPushed(null);
  }, [root]);

  // A diff belongs to the selected commit.
  useEffect(() => setDiff(null), [root, selectedSha]);
  // A conflict belongs to its repo; opening a diff replaces it.
  useEffect(() => setConflict(null), [root]);
  // A file view belongs to its repo, not to the selected commit.
  useEffect(() => {
    fileDiffSeq.current++;
    setFileView(null);
  }, [root]);
  useEffect(() => {
    if (diff) setConflict(null);
  }, [diff]);

  // Perf hook: with `GITLANE_PERF_DIFF=<sha>:<path>` the first repo shown opens that commit's file
  // diff (forced past the size cap), reports how long it took to load, and closes it again.
  // The timer starts when the repo appears; the graph's first paint follows within about 0.5 s.
  const [perfTarget, setPerfTarget] = useState<{ sha: string; path: string } | null>(null);
  const [perfFile, setPerfFile] = useState<FileChange | null>(null);
  const perf = useRef<{ started: boolean; openedAt: number | null; timers: ReturnType<typeof setTimeout>[] }>({
    started: false,
    openedAt: null,
    timers: [],
  });
  useEffect(() => {
    void (async () => {
      try {
        const t = await perfDiffTarget();
        if (t) setPerfTarget({ sha: t[0], path: t[1] });
      } catch {
        // no hook
      }
    })();
    const timers = perf.current.timers;
    return () => timers.forEach(clearTimeout);
  }, []);
  useEffect(() => {
    if (!perfTarget || !root || perf.current.started) return;
    perf.current.started = true;
    perf.current.timers.push(
      setTimeout(async () => {
        try {
          const files = await commitFiles(root, perfTarget.sha, null);
          const file = files.find((f) => f.path === perfTarget.path);
          if (!file) return;
          perf.current.openedAt = performance.now();
          setSelectedSha(perfTarget.sha);
          setPerfFile(file);
        } catch {
          // measurement hook only
        }
      }, PERF_OPEN_MS),
    );
  }, [perfTarget, root]);
  // After the selection change cleared any old diff (the effect above), show the file.
  useEffect(() => {
    if (!perfTarget || !perfFile || selectedSha !== perfTarget.sha) return;
    setDiff({ source: { kind: "commit", sha: perfTarget.sha, parent: null, file: perfFile }, initialForce: true });
    setPerfFile(null);
  }, [perfTarget, perfFile, selectedSha]);
  const onPerfDiffLoaded = useCallback(() => {
    const { openedAt } = perf.current;
    if (openedAt === null) return;
    perf.current.openedAt = null;
    void reportPerf("diff_open", performance.now() - openedAt).catch(() => {});
    perf.current.timers.push(
      setTimeout(() => {
        setDiff(null);
        void reportPerf("diff_closed", 0).catch(() => {});
      }, PERF_CLOSE_MS),
    );
  }, []);

  // The graph only follows `jumpTo`, so moving the selection from outside goes through it.
  const jump = useCallback(
    (sha: string) => setJumpTo((j) => ({ sha, nonce: (j?.nonce ?? 0) + 1 })),
    [],
  );

  const onGraphFilter = useCallback(
    (next: GraphFilter) => setFilter((f) => (JSON.stringify(f) === JSON.stringify(next) ? f : next)),
    [],
  );

  const setGraphFilter = async (next: GraphFilter): Promise<boolean> => {
    if (!root) return false;
    try {
      const summary = await graphSetFilter(root, next);
      setPushed({ root, summary });
      onGraphFilter(summary.filter);
      return true;
    } catch (e) {
      rootToast(message(e));
      return false;
    }
  };

  // `null` from the graph (its commit is gone) must not drop a working-copy selection.
  const selectCommit = useCallback((sha: string | null) => {
    setSelectedSha(sha);
    if (sha !== null) setWipSelected(false);
  }, []);
  const selectWip = useCallback(() => {
    setSelectedSha(null);
    setWipSelected(true);
  }, []);

  const { status: wipStatus, version: wipVersion } = useWorkingStatus(root, toast);
  const wipCount = wipStatus ? wipStatus.staged.length + wipStatus.unstaged.length + wipStatus.conflicted.length : 0;
  const wip = wipStatus
    ? { label: wipCount > 0 ? `${wipCount} ${wipCount === 1 ? "change" : "changes"}` : "Working copy clean", selected: wipSelected, onSelect: selectWip }
    : null;

  // The conflicted files with their kinds, reloaded with the working status. Listed whether or not
  // an operation is in progress: a stash pop can conflict without one.
  const [conflicts, setConflicts] = useState<{ root: string; files: ConflictFile[] } | null>(null);
  const conflictedCount = wipStatus?.conflicted.length ?? 0;
  const wipStatusLoaded = wipStatus !== null;
  const conflictSeq = useRef(0);
  useEffect(() => {
    const mine = ++conflictSeq.current;
    if (!root || conflictedCount === 0) {
      setConflicts(null);
      // Nothing is in conflict any more (a root change clears the view on its own).
      if (root && wipStatusLoaded) setConflict(null);
      return;
    }
    conflictFiles(root).then(
      (files) => {
        if (mine !== conflictSeq.current) return;
        setConflicts({ root, files });
        // A file that is no longer in conflict closes its view; one still listed gets its fresh entry.
        setConflict((open) => (open ? (files.find((f) => f.path === open.path) ?? null) : null));
      },
      (e) => {
        if (mine !== conflictSeq.current) return;
        // The error is shown; the list counts as loaded (empty) so clicks don't claim it is loading.
        setConflicts({ root, files: [] });
        toast(message(e));
      },
    );
  }, [root, wipVersion, conflictedCount, wipStatusLoaded, toast]);
  const listLoaded = conflicts !== null && conflicts.root === root;
  const conflictList = listLoaded ? conflicts.files : [];
  // A file view and a conflict editor are never shown together; the latest one opened wins. It
  // also replaces an open diff (it would be hidden behind it) and drops a history-row diff request
  // still on its way.
  const openFileView = (state: FileViewState) => {
    fileDiffSeq.current++;
    setDiff(null);
    setConflict(null);
    setFileView(state);
  };
  // The view's own History / Blame switch and "Blame at this commit": no diff is open then (a
  // row's diff is closed first), but a request still on its way must not open one over the new mode.
  const changeFileMode = (state: FileViewState) => {
    fileDiffSeq.current++;
    setFileView(state);
  };
  // A history row opens that commit's diff of the row's file (its name in that commit). Closing
  // the file view bumps the sequence, so a `commitFiles` answer that is still on its way cannot
  // open a diff over the graph afterwards.
  const closeFileView = () => {
    fileDiffSeq.current++;
    setFileView(null);
  };
  // Show in graph: select the commit, scroll to it and leave the file view.
  const showInGraph = (sha: string) => {
    closeFileView();
    selectCommit(sha);
    jump(sha);
  };
  const openFileDiff = async (sha: string, path: string) => {
    if (!root) return;
    const mine = ++fileDiffSeq.current;
    try {
      const file = (await commitFiles(root, sha, null)).find((f) => f.path === path);
      if (mine !== fileDiffSeq.current || root !== activeRoot.current) return;
      if (!file) return rootToast("That commit does not change this file in its first-parent diff.");
      setDiff({ source: { kind: "commit", sha, parent: null, file } });
    } catch (e) {
      if (mine === fileDiffSeq.current) rootToast(message(e));
    }
  };
  const openConflict = (file: ConflictFile | undefined) => {
    if (!file) {
      toast(listLoaded ? "That file is no longer in conflict." : "Conflict list is still loading.");
      return;
    }
    setDiff(null);
    closeFileView();
    setConflict(file);
    setConflictNonce((n) => n + 1);
  };

  // A working-copy diff follows its file's current status (staging part of an untracked file makes it tracked).
  const diffSource = ((): DiffSource | null => {
    if (!diff) return null;
    const src = diff.source;
    if (src.kind !== "wip" || !wipStatus) return src;
    const file = (src.staged ? wipStatus.staged : wipStatus.unstaged).find((f) => f.path === src.file.path);
    return file ? { ...src, file } : src;
  })();

  const side = useSidePanelData(root, `${JSON.stringify(filter)}#${sideReload}`);
  const { prompt, host: promptHost } = usePrompt();
  const { openEditor, host: rebaseHost } = useRebaseEditor();
  const refCtx: RefMenuCtx = { run: ops.run, prompt, confirm: confirmAction, toast: rootToast };
  const refMenu = (items: MenuEntry[]) => void showContextMenu(items).catch((e) => toast(message(e)));

  const savePatch = async (sha: string, summary: string) => {
    if (!root) return;
    try {
      const dest = await save({
        defaultPath: patchFileName(sha, summary),
        filters: [{ name: "Patch", extensions: ["patch"] }],
      });
      if (!dest) return;
      await createPatch(root, sha, dest);
      rootToast("Patch saved.");
    } catch (e) {
      rootToast(message(e));
    }
  };
  const rowMenu = async (row: GraphRow): Promise<MenuEntry[]> => {
    // What can be rewritten depends on the repo right now, so ask the core each time.
    const info = root !== null ? await rewriteInfo(root, row.sha).catch(() => null) : null;
    return commitMenu(row, {
      info,
      openEditor,
      details: (sha) => commitDetails(root ?? "", sha),
      root: root ?? "",
      status: wipStatus,
      restore: root !== null ? (restorePoints[root] ?? null) : null,
      run: ops.run,
      prompt,
      confirm: confirmAction,
      toast: rootToast,
      savePatch,
      copy: (text) => void writeText(text).catch((e) => toast(message(e))),
    });
  };

  // App-wide keys (the toolbar and the graph register their own). Esc closes the topmost view:
  // the shortcut list, then a diff, then a conflict; with none open it is left alone.
  const [helpOpen, setHelpOpen] = useState(false);
  const [sideCollapsed, setSideCollapsed] = useState(loadSideCollapsed);
  const asideRef = useRef<HTMLElement>(null);
  const sideMounted = useRef(false);
  useEffect(() => {
    saveSideCollapsed(sideCollapsed);
    // Hiding the focused control, or showing the panel from the keyboard, must not drop focus on the page:
    // move it to the one toggle that is visible now. Focus elsewhere is left alone.
    if (!sideMounted.current) {
      sideMounted.current = true;
      return;
    }
    const active = document.activeElement;
    if (!active || active === document.body || asideRef.current?.contains(active)) {
      asideRef.current?.querySelector<HTMLElement>("[data-side-toggle]:not([hidden])")?.focus();
    }
  }, [sideCollapsed]);
  const [sideWidth, setSideWidth] = useState(() => loadWidth(SIDE_PANEL.key, SIDE_PANEL.def, SIDE_PANEL.min, SIDE_PANEL.max));
  const [detailsWidth, setDetailsWidth] = useState(() =>
    loadWidth(DETAILS_PANEL.key, DETAILS_PANEL.def, DETAILS_PANEL.min, DETAILS_PANEL.max),
  );
  const layoutRef = useRef<HTMLDivElement>(null);
  useEffect(() => saveWidth(SIDE_PANEL.key, sideWidth), [sideWidth]);
  useEffect(() => saveWidth(DETAILS_PANEL.key, detailsWidth), [detailsWidth]);
  const tabPath = current?.path ?? null;
  const closeView = helpOpen
    ? () => setHelpOpen(false)
    : diff
      ? () => setDiff(null)
      : fileView
        ? closeFileView
        : conflict
          ? () => setConflict(null)
          : undefined;
  useShortcuts(
    {
      help: () => setHelpOpen((o) => !o),
      closeView,
      reload:
        tabPath !== null
          ? () => {
              void run(() => refreshTab(tabPath));
              setSideReload((n) => n + 1);
            }
          : undefined,
      closeTab: tabPath !== null ? () => void closeRepoTab(tabPath) : undefined,
      toggleSidebar: root ? () => setSideCollapsed((c) => !c) : undefined,
    },
    true,
  );

  const onTabMenu = (tab: TabView) => {
    const path = tab.repo?.root ?? tab.path;
    const report = (p: Promise<unknown>) => p.catch((e) => toast(message(e)));
    void showContextMenu([
      { label: "Open in editor", action: () => void report(openInEditor(path)) },
      { label: revealLabel(), action: () => void report(revealInFinder(path)) },
      { label: "Close tab", action: () => void closeRepoTab(tab.path) },
    ]).catch((e) => toast(message(e)));
  };

  return (
    <div className="app">
      <TabStrip
        tabs={view.tabs}
        active={view.active}
        onSelect={(p) => void run(() => setActiveTab(p))}
        onClose={(p) => void closeRepoTab(p)}
        onAdd={() => void onAdd()}
        onContextMenu={onTabMenu}
      />
      {root && <Toolbar root={root} status={wipStatus} ops={ops} toast={rootToast} stashes={side.data?.stashes ?? []} prompt={prompt} />}
      {root && wipStatus?.operation && (
        <OperationBanner
          op={wipStatus.operation}
          conflicted={wipStatus.conflicted.length}
          busy={ops.busy}
          onContinue={() => void step({ kind: "Continue" }, "Continue")}
          onSkip={() => void step({ kind: "Skip" }, "Skip")}
          onAbort={() => void step({ kind: "Abort" }, "Abort", false)}
          onResolve={() => openConflict(conflictList[0])}
        />
      )}
      {shownError !== undefined && (
        <div className="banner" role="alert">
          <span>{shownError}</span>
          <button
            aria-label="Dismiss"
            onClick={() => setErrors(({ [errorKey]: _, ...rest }) => rest)}
          >
            ×
          </button>
        </div>
      )}
      <main>
        {root ? (
          <div
            ref={layoutRef}
            className={`repo-layout${sideCollapsed ? " side-collapsed" : ""}`}
            style={{ "--side-w": `${sideCollapsed ? STRIP_WIDTH : sideWidth}px`, "--details-w": `${detailsWidth}px` } as React.CSSProperties}
          >
            <aside className="side-panel" aria-label="Side panel" ref={asideRef}>
              {sideCollapsed && <SideStrip data={side.data} onExpand={() => setSideCollapsed(false)} />}
              <div className="sp-host" hidden={sideCollapsed}>
              <SidePanel
                onCollapse={() => setSideCollapsed(true)}
                root={root}
                data={side.data}
                error={side.error}
                onRetry={side.retry}
                filter={filter}
                onJump={jump}
                onShowCommit={selectCommit}
                onSetFilter={setGraphFilter}
                onOpenRepo={(p) => void run(() => openRepoTab(p))}
                onLocalMenu={(b) => refMenu(localBranchMenu(b, refCtx))}
                onRemoteMenu={(b) => refMenu(remoteBranchMenu(b, refCtx))}
                onTagMenu={(t) => refMenu(tagMenu(t, refCtx))}
                onStashMenu={(s) => refMenu(stashMenu(s, refCtx))}
                onLocalOpen={(b) => void checkoutLocal(b, refCtx)}
                onRemoteOpen={(b) => void checkoutRemote(b, refCtx)}
                onBranchDrop={(src, dst) => refMenu(dropMenu(src, dst, wipStatus?.branch ?? null, { ...refCtx, status: wipStatus }))}
              />
              </div>
            </aside>
            {!sideCollapsed && (
              <Resizer
                panel="left"
                label="Resize side panel"
                value={sideWidth}
                min={SIDE_PANEL.min}
                max={Math.min(SIDE_PANEL.max, window.innerWidth - detailsWidth - CENTRE_MIN)}
                def={SIDE_PANEL.def}
                target={layoutRef}
                cssVar="--side-w"
                onChange={setSideWidth}
              />
            )}
            <Resizer
              panel="right"
              label="Resize details panel"
              value={detailsWidth}
              min={DETAILS_PANEL.min}
              max={Math.min(DETAILS_PANEL.max, window.innerWidth - (sideCollapsed ? STRIP_WIDTH : sideWidth) - CENTRE_MIN)}
              def={DETAILS_PANEL.def}
              target={layoutRef}
              cssVar="--details-w"
              onChange={setDetailsWidth}
            />
            <div className="centre">
              {/* Stays mounted (just hidden) while a diff is open, so its scroll position survives. */}
              <div className={`centre-graph${diff || conflict || fileView ? " hidden" : ""}`}>
                <GraphPane
                  root={root}
                  selectedSha={selectedSha}
                  onSelect={selectCommit}
                  wip={wip}
                  jumpTo={jumpTo}
                  onJumpMissing={() =>
                    toast(isFiltered(filter) ? "Commit is hidden by the current filter" : "Commit is not in the graph")
                  }
                  pushed={pushed}
                  onFilterChange={onGraphFilter}
                  shortcuts={!diff && !conflict && !fileView}
                  rowMenu={rowMenu}
                />
              </div>
              {diff && diffSource && (
                <DiffView
                  key={diffKey(diffSource)}
                  root={root}
                  source={diffSource}
                  onClose={() => setDiff(null)}
                  run={diffSource.kind === "wip" ? ops.run : undefined}
                  // A commit diff never changes: reloading it on every working-status refresh
                  // (each background fetch) would refetch a possibly huge diff for nothing.
                  reloadKey={diffSource.kind === "wip" ? wipVersion : undefined}
                  initialForce={diff.initialForce}
                  onLoaded={onPerfDiffLoaded}
                />
              )}
              {/* Also stays mounted under a diff opened from one of its rows. */}
              {fileView && (
                <div className={`centre-file${diff ? " hidden" : ""}`}>
                  <FileView
                    // A fresh view per file and commit (scroll and state reset); the mode switch keeps it.
                    key={`${root}\u0000${fileView.path}\u0000${fileView.rev ?? ""}`}
                    root={root}
                    state={fileView}
                    onMode={changeFileMode}
                    onClose={closeFileView}
                    onShowCommit={showInGraph}
                    onOpenDiff={(sha, path) => void openFileDiff(sha, path)}
                  />
                </div>
              )}
              {conflict && !diff && (
                <ConflictView
                  key={`${root}:${conflict.path}:${conflictNonce}`}
                  root={root}
                  file={conflict}
                  run={ops.run}
                  onClose={() => setConflict(null)}
                />
              )}
              {ops.panel && <OpPanel state={ops.panel} onCancel={ops.cancel} onClose={ops.closePanel} />}
            </div>
            <aside className="details-panel" aria-label="Details">
              {wipSelected && wipStatus && (
                <WipPanel
                  key={root}
                  root={root}
                  status={wipStatus}
                  ops={ops}
                  onOpenFile={(file, staged) => setDiff({ source: { kind: "wip", file, staged } })}
                  onFileView={openFileView}
                  onOpenConflict={(file) => openConflict(conflictList.find((c) => c.path === file.path))}
                  onError={rootToast}
                />
              )}
              {selectedSha && (
                <CommitDetails
                  key={`${root}:${selectedSha}`}
                  root={root}
                  sha={selectedSha}
                  onOpenFile={(file, parent) => setDiff({ source: { kind: "commit", sha: selectedSha, parent, file } })}
                  onFileView={openFileView}
                  onJump={jump}
                  onError={rootToast}
                />
              )}
            </aside>
          </div>
        ) : current ? (
          <RepoPlaceholder tab={current} />
        ) : (
          <p className="empty">Open a repository with +</p>
        )}
      </main>
      {promptHost}
      {rebaseHost}
      <HelpOverlay open={helpOpen} onClose={() => setHelpOpen(false)} />
      {toastMsg && (
        <div className="toast" role="status">
          <span>{toastMsg.text}</span>
          {toastMsg.action && (
            <button className="toast-action" onClick={() => runToastAction(toastMsg.action!)}>
              {toastMsg.action.label}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

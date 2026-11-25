import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useRef, useState } from "react";
import { closeTab, getTabs, openRepoTab, setActiveTab } from "./api";
import { RepoPlaceholder } from "./components/RepoPlaceholder";
import { TabStrip } from "./components/TabStrip";
import { GraphPane } from "./graph/GraphPane";
import type { TabsView } from "./types";
import "./App.css";

const TOAST_MS = 4000;

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

export default function App() {
  const [view, setView] = useState<TabsView>({ tabs: [], active: null });
  const [error, setError] = useState<string | null>(null);
  const [toastText, setToastText] = useState<string | null>(null);
  const [selectedSha, setSelectedSha] = useState<string | null>(null);
  // Set by the panels of later tasks (branch list, details) to reveal a commit in the graph.
  const [jumpTo, setJumpTo] = useState<{ sha: string; nonce: number } | null>(null);

  const latest = useRef(0);

  // Only the most recently started request may update the UI; older, slower ones are dropped.
  const run = useCallback(async (action: () => Promise<TabsView>) => {
    const id = ++latest.current;
    try {
      const next = await action();
      if (id !== latest.current) return;
      setView(next);
      setError(null);
    } catch (e) {
      if (id === latest.current) setError(message(e));
    }
  }, []);

  useEffect(() => {
    void run(getTabs);
  }, [run]);

  // A short notice, distinct from the error banner; the newest one replaces the last.
  const toastTimer = useRef<ReturnType<typeof setTimeout>>();
  const toast = useCallback((text: string) => {
    clearTimeout(toastTimer.current);
    setToastText(text);
    toastTimer.current = setTimeout(() => setToastText(null), TOAST_MS);
  }, []);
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
      setError(message(e));
    }
  };

  const current = view.active !== null ? view.tabs[view.active] : undefined;
  const root = current?.repo?.root ?? null;

  // Selection and pending jumps belong to one repo.
  useEffect(() => {
    setSelectedSha(null);
    setJumpTo(null);
  }, [root]);

  return (
    <div className="app">
      <TabStrip
        tabs={view.tabs}
        active={view.active}
        onSelect={(p) => void run(() => setActiveTab(p))}
        onClose={(p) => void run(() => closeTab(p))}
        onAdd={() => void onAdd()}
      />
      {error && (
        <div className="banner" role="alert">
          <span>{error}</span>
          <button aria-label="Dismiss" onClick={() => setError(null)}>
            ×
          </button>
        </div>
      )}
      <main>
        {root ? (
          <div className="repo-layout">
            <aside className="side-panel" aria-label="Side panel" />
            <GraphPane
              root={root}
              selectedSha={selectedSha}
              onSelect={setSelectedSha}
              jumpTo={jumpTo}
              onJumpMissing={() => toast("Commit is hidden by the current filter")}
            />
            <aside className="details-panel" aria-label="Details" />
          </div>
        ) : current ? (
          <RepoPlaceholder tab={current} />
        ) : (
          <p className="empty">Open a repository with +</p>
        )}
      </main>
      {toastText && (
        <div className="toast" role="status">
          {toastText}
        </div>
      )}
    </div>
  );
}

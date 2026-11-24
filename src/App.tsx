import { open } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useState } from "react";
import { closeTab, getTabs, openRepoTab, setActiveTab } from "./api";
import { RepoPlaceholder } from "./components/RepoPlaceholder";
import { TabStrip } from "./components/TabStrip";
import type { TabsView } from "./types";
import "./App.css";

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

export default function App() {
  const [view, setView] = useState<TabsView>({ tabs: [], active: null });
  const [error, setError] = useState<string | null>(null);

  const run = useCallback(async (action: () => Promise<TabsView>) => {
    try {
      setView(await action());
    } catch (e) {
      setError(message(e));
    }
  }, []);

  useEffect(() => {
    void run(getTabs);
  }, [run]);

  const onAdd = async () => {
    const picked = await open({ directory: true, multiple: false });
    if (typeof picked === "string") await run(() => openRepoTab(picked));
  };

  const current = view.active !== null ? view.tabs[view.active] : undefined;

  return (
    <div className="app">
      <TabStrip
        tabs={view.tabs}
        active={view.active}
        onSelect={(i) => void run(() => setActiveTab(i))}
        onClose={(i) => void run(() => closeTab(i))}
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
      <main>{current ? <RepoPlaceholder tab={current} /> : <p className="empty">Open a repository with +</p>}</main>
    </div>
  );
}

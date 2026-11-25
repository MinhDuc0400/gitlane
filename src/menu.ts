import { Menu } from "@tauri-apps/api/menu";

export interface MenuEntry {
  label: string;
  action: () => void;
  enabled?: boolean;
}

// The previous menu is released when the next one opens: its item actions may still be
// delivered after `popup()` resolves, so it is not closed straight away.
let open: Menu | null = null;

/** Shows a native context menu at the mouse position. */
export async function showContextMenu(items: MenuEntry[]): Promise<void> {
  const menu = await Menu.new({
    items: items.map((i) => ({ text: i.label, enabled: i.enabled ?? true, action: () => i.action() })),
  });
  const previous = open;
  open = menu;
  void previous?.close();
  await menu.popup();
}

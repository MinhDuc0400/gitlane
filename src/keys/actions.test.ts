// @vitest-environment jsdom
import { expect, test } from "vitest";
import { ACTIONS, formatKey, isTyping, matches } from "./actions";
import { setPlatformForTest } from "./platform";

const key = (init: KeyboardEventInit) => new KeyboardEvent("keydown", init);

test("matches_mod_is_command_and_modifiers_must_agree", () => {
  expect(matches(key({ key: "f", metaKey: true }), "mod+f")).toBe(true);
  expect(matches(key({ key: "F", metaKey: true, shiftKey: true }), "mod+shift+f")).toBe(true);
  expect(matches(key({ key: "F", metaKey: true, shiftKey: true }), "mod+f")).toBe(false);
  expect(matches(key({ key: "f", metaKey: true }), "mod+shift+f")).toBe(false);
  expect(matches(key({ key: "f" }), "mod+f")).toBe(false);
  expect(matches(key({ key: "f", ctrlKey: true }), "mod+f")).toBe(false);
  expect(matches(key({ key: "Escape" }), "escape")).toBe(true);
  expect(matches(key({ key: "Escape", metaKey: true }), "escape")).toBe(false);
  expect(matches(key({ key: "Enter", metaKey: true }), "mod+enter")).toBe(true);
  expect(matches(key({ key: "/", metaKey: true }), "mod+/")).toBe(true);
});

test("is_typing_for_text_fields_select_and_contenteditable", () => {
  const make = (html: string) => {
    const host = document.createElement("div");
    host.innerHTML = html;
    document.body.appendChild(host);
    return host.firstElementChild!;
  };
  expect(isTyping(make("<input>"))).toBe(true);
  expect(isTyping(make('<input type="search">'))).toBe(true);
  expect(isTyping(make("<textarea></textarea>"))).toBe(true);
  expect(isTyping(make("<select><option>a</option></select>"))).toBe(true);
  expect(isTyping(make('<div contenteditable="true"><span>x</span></div>').firstElementChild)).toBe(true);
  expect(isTyping(make('<div contenteditable="false"></div>'))).toBe(false);
  // A focused checkbox or button takes no text: Esc still closes the view (as DiffView did).
  expect(isTyping(make('<input type="checkbox">'))).toBe(false);
  expect(isTyping(make("<button>b</button>"))).toBe(false);
  expect(isTyping(document.body)).toBe(false);
  expect(isTyping(null)).toBe(false);
  document.body.innerHTML = "";
});

test("registry_has_the_builder_call_set_with_unique_ids_and_keys", () => {
  const byId = Object.fromEntries(ACTIONS.map((a) => [a.id, a.key]));
  expect(byId).toEqual({
    find: "mod+f",
    reload: "mod+r",
    fetch: "mod+shift+f",
    pull: "mod+shift+l",
    push: "mod+shift+p",
    newBranch: "mod+b",
    stash: "mod+shift+s",
    closeTab: "mod+w",
    toggleSidebar: "mod+\\",
    help: "mod+/",
    closeView: "escape",
    commit: "mod+enter",
  });
  expect(new Set(ACTIONS.map((a) => a.key)).size).toBe(ACTIONS.length);
  expect(new Set(ACTIONS.map((a) => a.label)).size).toBe(ACTIONS.length);
});

test("format_key_uses_mac_symbols", () => {
  expect(formatKey("mod+shift+f")).toBe("⌘⇧F");
  expect(formatKey("mod+/")).toBe("⌘/");
  expect(formatKey("escape")).toBe("Esc");
  expect(formatKey("mod+enter")).toBe("⌘⏎");
});

test("matches_mod_is_ctrl_on_other_and_meta_must_be_up", () => {
  setPlatformForTest("other");
  expect(matches(key({ key: "f", ctrlKey: true }), "mod+f")).toBe(true);
  expect(matches(key({ key: "F", ctrlKey: true, shiftKey: true }), "mod+shift+f")).toBe(true);
  expect(matches(key({ key: "f", metaKey: true }), "mod+f")).toBe(false);
  expect(matches(key({ key: "f", ctrlKey: true, metaKey: true }), "mod+f")).toBe(false);
  expect(matches(key({ key: "f" }), "mod+f")).toBe(false);
  expect(matches(key({ key: "Escape" }), "escape")).toBe(true);
  expect(matches(key({ key: "Escape", ctrlKey: true }), "escape")).toBe(false);
  expect(matches(key({ key: "Enter", ctrlKey: true }), "mod+enter")).toBe(true);
});

test("format_key_spells_modifiers_out_on_other", () => {
  setPlatformForTest("other");
  expect(formatKey("mod+shift+f")).toBe("Ctrl+Shift+F");
  expect(formatKey("mod+/")).toBe("Ctrl+/");
  expect(formatKey("mod+enter")).toBe("Ctrl+Enter");
  expect(formatKey("mod+alt+x")).toBe("Ctrl+Alt+X");
  expect(formatKey("escape")).toBe("Esc");
  setPlatformForTest("mac");
  expect(formatKey("mod+shift+f")).toBe("⌘⇧F");
});

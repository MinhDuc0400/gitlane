// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { expect, test } from "vitest";

// jsdom applies no CSS, so a class that the file view shares with an older rule (the details and
// working-copy file lists once lost their layout this way) shows in no component test. Every class
// the file view uses must be styled only in its own section of App.css, except the toolbar buttons
// it reuses on purpose.
const REUSED = new Set(["diff-modes", "diff-close"]);
const SECTION = "/* File view";

const classesIn = (file: string) =>
  [...readFileSync(`${process.cwd()}/src/fileview/${file}`, "utf8").matchAll(/className="([^"]+)"/g)].flatMap((m) =>
    m[1].split(/\s+/),
  );
const used = [...new Set(["FileView.tsx", "FileHistoryList.tsx"].flatMap(classesIn))].filter((c) => !REUSED.has(c));
const isStyled = (css: string, name: string) => new RegExp(`\\.${name}(?![\\w-])`).test(css);

test("the file view's classes are found in its components", () => {
  expect(used.length).toBeGreaterThan(10);
});

test("no class of the file view is styled by any rule outside its own section of App.css", () => {
  const app = readFileSync(`${process.cwd()}/src/App.css`, "utf8");
  const at = app.indexOf(SECTION);
  expect(at).toBeGreaterThan(0);
  const others = [
    app.slice(0, at),
    readFileSync(`${process.cwd()}/src/conflicts/conflicts.css`, "utf8"),
    readFileSync(`${process.cwd()}/src/rebase/rebase.css`, "utf8"),
  ].join("\n");
  const shared = used.filter((c) => isStyled(others, c));
  expect(shared).toEqual([]);
});

test("each class of the file view is styled in its section", () => {
  const app = readFileSync(`${process.cwd()}/src/App.css`, "utf8");
  const section = app.slice(app.indexOf(SECTION));
  const unstyled = used.filter((c) => !isStyled(section, c));
  expect(unstyled).toEqual([]);
});

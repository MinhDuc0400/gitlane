// @vitest-environment jsdom
import { readdirSync, readFileSync } from "node:fs";
import { expect, test } from "vitest";

// jsdom applies no CSS, so a class that the file views share with another rule (the details and
// working-copy file lists once lost their layout this way) shows in no component test. Every class
// of the file views (prefixes fv-, fh-, bl-) must be styled only in their own section of App.css,
// by any number of rules there, and by no rule anywhere else: not before the section, not after it
// and not in any other stylesheet. The toolbar buttons the file view reuses on purpose are exempt.
const REUSED = new Set(["diff-modes", "diff-close"]);
const COMPONENTS = ["FileView.tsx", "FileHistoryList.tsx", "BlameView.tsx"];
const SECTION = "/* File view";
const ROOT = process.cwd();

const read = (path: string) => readFileSync(`${ROOT}/${path}`, "utf8");

// A class counts when it is a whole literal of a className, or when it is written anywhere in a
// component (a template literal, a conditional or a constant) as a prefixed token.
export function classesIn(source: string): string[] {
  const literals = [...source.matchAll(/className="([^"]+)"/g)].flatMap((m) => m[1].split(/\s+/));
  const tokens = [...source.matchAll(/(?<![\w-])(?:fv|fh|bl)-[a-z][\w-]*/g)].map((m) => m[0].replace(/-+$/, ""));
  return [...literals, ...tokens];
}
const used = [...new Set(COMPONENTS.flatMap((f) => classesIn(read(`src/fileview/${f}`))))].filter((c) => !REUSED.has(c));

const isStyled = (css: string, name: string) => new RegExp(`\\.${name}(?![\\w-])`).test(css);

function stylesheets(dir = "src"): string[] {
  return readdirSync(`${ROOT}/${dir}`, { withFileTypes: true }).flatMap((e) =>
    e.isDirectory() ? stylesheets(`${dir}/${e.name}`) : e.name.endsWith(".css") ? [`${dir}/${e.name}`] : [],
  );
}

/** App.css split into the file views' section (up to the next top-level comment) and the rest. */
export function splitApp(app: string): { section: string; rest: string } {
  const at = app.indexOf(SECTION);
  if (at < 0) return { section: "", rest: app };
  const end = app.indexOf("\n/*", at + SECTION.length);
  return { section: app.slice(at, end < 0 ? undefined : end), rest: app.slice(0, at) + (end < 0 ? "" : app.slice(end)) };
}

export function collisions(names: string[], files: Record<string, string>): string[] {
  const { section, rest } = splitApp(files["src/App.css"]);
  const others = [rest, ...Object.entries(files).filter(([f]) => f !== "src/App.css").map(([, css]) => css)].join("\n");
  void section;
  return names.filter((c) => isStyled(others, c));
}

const allCss = () => Object.fromEntries(stylesheets().map((f) => [f, read(f)]));

test("the file views' classes are found in their components", () => {
  expect(used.length).toBeGreaterThan(10);
  expect(used.filter((c) => c.startsWith("bl-")).length).toBeGreaterThan(5);
  expect(used.filter((c) => c.startsWith("fh-")).length).toBeGreaterThan(5);
});

test("classes written as template literals or expressions are found too", () => {
  expect(classesIn('<i className={`bl-row${x ? " bl-first" : ""}`} />')).toEqual(expect.arrayContaining(["bl-row", "bl-first"]));
  expect(classesIn("const k = cond ? 'fv-a' : 'fh-b-c';")).toEqual(["fv-a", "fh-b-c"]);
  expect(classesIn('<i className="plain other" />')).toEqual(["plain", "other"]);
});

test("no class of the file views is styled outside their section of App.css", () => {
  expect(collisions(used, allCss())).toEqual([]);
});

test("a rule for such a class before the section, after it or in another stylesheet is flagged", () => {
  const app = read("src/App.css");
  const css = allCss();
  const name = used[0];
  expect(collisions([name], { ...css, "src/App.css": `.${name}:hover { color: red; }\n${app}` })).toEqual([name]);
  expect(collisions([name], { ...css, "src/App.css": `${app}\n.x .${name} { color: red; }\n` })).toEqual([name]);
  expect(collisions([name], { ...css, "src/other.css": `.a.${name}{color:red}` })).toEqual([name]);
  // A longer class name that merely starts with it is a different class.
  expect(collisions([name], { ...css, "src/other.css": `.${name}-more{color:red}` })).toEqual([]);
});

test("the section is found and ends at the next top-level comment", () => {
  const { section, rest } = splitApp(read("src/App.css"));
  expect(section.startsWith(SECTION)).toBe(true);
  expect(section).toContain(".fh-row");
  expect(section).not.toContain(".diff-view");
  expect(rest).toContain(".diff-view");
});

test("each class of the file views is styled in its section", () => {
  const { section } = splitApp(read("src/App.css"));
  expect(used.filter((c) => !isStyled(section, c))).toEqual([]);
});

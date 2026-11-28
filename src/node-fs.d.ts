// The Node APIs one test uses (DiffView.test.tsx reads App.css from the project root), typed
// here so the project needs no @types/node dependency.
declare module "node:fs" {
  export function readFileSync(path: string, encoding: "utf8"): string;
}
declare const process: { cwd(): string };

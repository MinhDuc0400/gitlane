// The Node APIs a few tests use (DiffView.test.tsx and the file views' class guard read the
// stylesheets from the project root), typed
// here so the project needs no @types/node dependency.
declare module "node:fs" {
  export function readFileSync(path: string, encoding: "utf8"): string;
  export function readdirSync(path: string, options: { withFileTypes: true }): { name: string; isDirectory(): boolean }[];
}
declare const process: { cwd(): string };

import { describe, expect, it } from "vitest";
import { readFileSync, readdirSync } from "node:fs";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const sourceRoot = join(root, "src");
const libPath = join(root, "src-tauri", "src", "lib.rs");

const INVOKE_CALL =
  /\b(?:invoke|invokeTauri|invokeTauriRequired)\s*(?:<[^(]*?>)?\s*\(\s*(["'])([a-z][a-z0-9_]*)\1/g;

function sourceFiles(dir) {
  const files = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) {
      files.push(...sourceFiles(path));
    } else if (
      [".ts", ".svelte", ".js"].includes(extname(entry.name)) &&
      !/\.(test|spec)\./.test(entry.name)
    ) {
      files.push(path);
    }
  }
  return files;
}

function frontendCommands() {
  const commands = new Set();
  for (const file of sourceFiles(sourceRoot)) {
    const source = readFileSync(file, "utf8");
    for (const match of source.matchAll(INVOKE_CALL)) {
      commands.add(match[2]);
    }
  }
  return commands;
}

function registeredCommands() {
  const source = readFileSync(libPath, "utf8");
  const marker = "tauri::generate_handler![";
  const start = source.indexOf(marker);
  if (start < 0) throw new Error("generate_handler! block not found");
  const open = source.indexOf("[", start);
  const close = source.indexOf("]", open);
  if (open < 0 || close < 0) throw new Error("generate_handler! block is malformed");
  return source
    .slice(open + 1, close)
    .split(",")
    .map((entry) => entry.trim())
    .filter(Boolean)
    .map((entry) => entry.split("::").pop().trim());
}

describe("Tauri command contract", () => {
  it("registers every command invoked by the frontend", () => {
    const invoked = frontendCommands();
    const registered = registeredCommands();

    // Guard the scanner itself: a silent regex break would make this test vacuous.
    expect(invoked.has("write_clipboard_html")).toBe(true);
    expect(registered).toContain("write_clipboard_html");
    expect(new Set(registered).size).toBe(registered.length);

    const missing = [...invoked].filter((command) => !registered.includes(command)).sort();
    expect(missing).toEqual([]);
  });
});

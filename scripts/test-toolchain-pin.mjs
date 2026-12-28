import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const toolchainFile = readFileSync(join(root, "rust-toolchain.toml"), "utf8");
const channel = toolchainFile.match(/^channel\s*=\s*"([^"]+)"/m)?.[1];
const componentsMatch = toolchainFile.match(/^components\s*=\s*\[([^\]]*)\]/m)?.[1];
const components = componentsMatch
  ? [...componentsMatch.matchAll(/"([^"]+)"/g)].map((match) => match[1])
  : [];

function actionStepBlocks(text) {
  const lines = text.split(/\r?\n/);
  const blocks = [];
  for (let index = 0; index < lines.length; index++) {
    if (!lines[index].includes("uses: dtolnay/rust-toolchain")) continue;
    const indent = lines[index].match(/^(\s*)/)[1].length;
    let end = index + 1;
    while (end < lines.length) {
      const line = lines[end];
      if (line.trim() && line.match(/^(\s*)/)[1].length <= indent && line.trim().startsWith("- ")) {
        break;
      }
      end++;
    }
    blocks.push(lines.slice(index, end).join("\n"));
  }
  return blocks;
}

test("every workflow installs the rust-toolchain.toml channel and components", () => {
  assert.match(channel, /^\d+\.\d+\.\d+$/);
  assert.deepEqual(components, ["rustfmt", "clippy"]);
  const workflows = readdirSync(join(root, ".github/workflows")).filter((name) =>
    name.endsWith(".yml"),
  );
  let steps = 0;
  for (const workflow of workflows) {
    const text = readFileSync(join(root, ".github/workflows", workflow), "utf8");
    if (!text.includes("dtolnay/rust-toolchain")) continue;
    const blocks = actionStepBlocks(text);
    assert.ok(blocks.length > 0, `${workflow}: rust-toolchain step was not parsed`);
    for (const block of blocks) {
      steps++;
      assert.match(
        block,
        new RegExp(`^\\s+toolchain:\\s*${channel.replaceAll(".", "\\.")}\\s*$`, "m"),
        `${workflow}: toolchain must match rust-toolchain.toml (${channel})`,
      );
      for (const component of components) {
        assert.match(
          block,
          new RegExp(`^\\s+components:.*\\b${component}\\b`, "m"),
          `${workflow}: missing component ${component}`,
        );
      }
    }
  }
  assert.ok(steps >= 4, `expected at least 4 rust-toolchain steps, found ${steps}`);
});

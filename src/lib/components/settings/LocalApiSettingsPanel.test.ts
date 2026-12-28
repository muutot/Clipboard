import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import { locale, t } from "#lib/i18n/index.ts";
import { currentConfirm, settleConfirm } from "#lib/services/ui/confirm.svelte.ts";
import ConfirmHost from "../common/ConfirmDialog.svelte";
import Panel from "./LocalApiSettingsPanel.svelte";

const bridge = vi.hoisted(() => ({ invoke: vi.fn(), feedback: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: bridge.invoke }));

const initialInfo = {
  enabled: true,
  running: true,
  port: 39281,
  token: "a".repeat(64),
};
const resetInfo = { ...initialInfo, token: "b".repeat(64) };

function response(command: string, args?: unknown) {
  if (command === "get_local_api_settings") return initialInfo;
  if (command === "set_local_api_enabled") {
    const enabled = (args as { enabled: boolean }).enabled;
    return { ...initialInfo, enabled, running: enabled };
  }
  if (command === "reset_local_api_token") return resetInfo;
  if (command === "write_clipboard_text") return null;
  throw new Error(`Unexpected fixture command: ${command}`);
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: Error) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

let target: HTMLDivElement;
let hostTarget: HTMLDivElement;
let panel: ReturnType<typeof mount> | undefined;
let host: ReturnType<typeof mount>;

async function settle() {
  for (let i = 0; i < 20; i++) {
    await Promise.resolve();
    flushSync();
  }
}

async function mountPanel() {
  panel = mount(Panel, { target, props: { onfeedback: bridge.feedback } });
  flushSync();
  await settle();
}

async function closePanel() {
  await unmount(panel!);
  panel = undefined;
}

const toggle = () => target.querySelector<HTMLButtonElement>('[role="switch"]')!;
const tokenInput = () => target.querySelector<HTMLInputElement>(".api-token-input")!;
const tokenButtons = () => target.querySelectorAll<HTMLButtonElement>(".api-token-actions button");
const calls = (command: string) => bridge.invoke.mock.calls.filter(([name]) => name === command);

beforeAll(() => {
  // jsdom has no native modal API; keep the production confirmation state and host.
  HTMLDialogElement.prototype.showModal = function () {
    this.setAttribute("open", "");
  };
});

beforeEach(() => {
  vi.stubGlobal("__TAURI_INTERNALS__", {});
  bridge.invoke.mockReset().mockImplementation(async (command, args) => response(command, args));
  bridge.feedback.mockReset();
  settleConfirm(false);
  locale.set("en");
  target = document.createElement("div");
  hostTarget = document.createElement("div");
  document.body.append(target, hostTarget);
  host = mount(ConfirmHost, { target: hostTarget });
});

afterEach(async () => {
  settleConfirm(false);
  await settle();
  if (panel) await closePanel();
  await unmount(host);
  target.remove();
  hostTarget.remove();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("gates controls until the backend settings arrive", async () => {
  const pending = deferred<typeof initialInfo>();
  bridge.invoke.mockImplementation((command) =>
    command === "get_local_api_settings" ? pending.promise : Promise.resolve(response(command)),
  );
  panel = mount(Panel, { target, props: { onfeedback: bridge.feedback } });
  flushSync();
  await settle();
  expect(target.textContent).toContain(t("storage.readingConfig"));
  expect(target.querySelector('[role="switch"]')).toBeNull();

  pending.resolve(initialInfo);
  await settle();
  expect(toggle().getAttribute("aria-checked")).toBe("true");
  expect(target.querySelector(".api-endpoint")!.textContent).toBe("http://127.0.0.1:39281");
  expect(tokenInput().value).toBe(initialInfo.token);
  expect(target.textContent).toContain(t("localApi.running"));
});

it("keeps a failed load gated and retries on demand", async () => {
  let fail = true;
  bridge.invoke.mockImplementation(async (command) => {
    if (command === "get_local_api_settings" && fail) throw new Error("fixture load failure");
    return response(command);
  });
  await mountPanel();
  expect(target.textContent).toContain(t("localApi.loadFailed"));
  expect(target.querySelector('[role="switch"]')).toBeNull();

  fail = false;
  target.querySelector<HTMLButtonElement>(".settings-state button")!.click();
  await settle();
  expect(calls("get_local_api_settings")).toHaveLength(2);
  expect(toggle().getAttribute("aria-checked")).toBe("true");
  expect(tokenInput().value).toBe(initialInfo.token);
});

it("toggles the listener and updates the status and endpoint", async () => {
  await mountPanel();
  toggle().click();
  await settle();
  expect(calls("set_local_api_enabled")).toEqual([["set_local_api_enabled", { enabled: false }]]);
  expect(toggle().getAttribute("aria-checked")).toBe("false");
  expect(target.textContent).toContain(t("localApi.stopped"));
  expect(target.querySelector(".api-endpoint")).toBeNull();
  expect(target.textContent).toContain(t("localApi.notRunning"));
  expect(bridge.feedback).toHaveBeenCalledWith(t("localApi.disabledSaved"), true);

  bridge.invoke.mockImplementation(async (command, args) => {
    if (command === "set_local_api_enabled") {
      return { ...initialInfo, enabled: true, running: true };
    }
    return response(command, args);
  });
  toggle().click();
  await settle();
  expect(toggle().getAttribute("aria-checked")).toBe("true");
  expect(target.querySelector(".api-endpoint")!.textContent).toBe("http://127.0.0.1:39281");
  expect(bridge.feedback).toHaveBeenCalledWith(t("localApi.enabledSaved"), true);
});

it("keeps the previous state and reports failure when toggling fails", async () => {
  await mountPanel();
  bridge.invoke.mockImplementation(async (command, args) => {
    if (command === "set_local_api_enabled") throw new Error("fixture bind failure");
    return response(command, args);
  });
  toggle().click();
  await settle();
  expect(toggle().getAttribute("aria-checked")).toBe("true");
  expect(target.querySelector(".api-endpoint")!.textContent).toBe("http://127.0.0.1:39281");
  expect(bridge.feedback).toHaveBeenCalledWith(
    t("localApi.toggleFailed", { error: "fixture bind failure" }),
    false,
  );
  expect(toggle().disabled).toBe(false);
});

it("copies the token through the backend clipboard writer", async () => {
  await mountPanel();
  tokenButtons()[0].click();
  await settle();
  expect(calls("write_clipboard_text")).toEqual([
    ["write_clipboard_text", { text: initialInfo.token }],
  ]);
  expect(bridge.feedback).toHaveBeenCalledWith(t("localApi.tokenCopied"), true);
});

it("reports a copy failure without changing the token", async () => {
  await mountPanel();
  bridge.invoke.mockImplementation(async (command, args) => {
    if (command === "write_clipboard_text") throw new Error("fixture clipboard failure");
    return response(command, args);
  });
  tokenButtons()[0].click();
  await settle();
  expect(tokenInput().value).toBe(initialInfo.token);
  expect(bridge.feedback).toHaveBeenCalledWith(
    t("localApi.tokenCopyFailed", { error: "fixture clipboard failure" }),
    false,
  );
});

it("requires confirmation before resetting the token", async () => {
  await mountPanel();
  tokenButtons()[1].click();
  await settle();
  expect(currentConfirm()?.danger).toBe(true);
  expect(calls("reset_local_api_token")).toHaveLength(0);

  hostTarget.querySelector<HTMLButtonElement>(".confirm-cancel")!.click();
  await settle();
  expect(calls("reset_local_api_token")).toHaveLength(0);
  expect(tokenInput().value).toBe(initialInfo.token);
  expect(bridge.feedback).not.toHaveBeenCalled();

  tokenButtons()[1].click();
  await settle();
  hostTarget.querySelector<HTMLButtonElement>(".confirm-accept")!.click();
  await settle();
  expect(calls("reset_local_api_token")).toHaveLength(1);
  expect(tokenInput().value).toBe(resetInfo.token);
  expect(bridge.feedback).toHaveBeenCalledWith(t("localApi.tokenReset"), true);
  expect(tokenButtons()[1].disabled).toBe(false);
});

it("keeps the old token and reports a reset failure", async () => {
  await mountPanel();
  bridge.invoke.mockImplementation(async (command, args) => {
    if (command === "reset_local_api_token") throw new Error("fixture reset failure");
    return response(command, args);
  });
  tokenButtons()[1].click();
  await settle();
  hostTarget.querySelector<HTMLButtonElement>(".confirm-accept")!.click();
  await settle();
  expect(tokenInput().value).toBe(initialInfo.token);
  expect(bridge.feedback).toHaveBeenCalledWith(
    t("localApi.tokenResetFailed", { error: "fixture reset failure" }),
    false,
  );
  expect(tokenButtons()[1].disabled).toBe(false);
});

it("cancels a pending reset confirmation when the panel is torn down", async () => {
  await mountPanel();
  tokenButtons()[1].click();
  await settle();
  expect(currentConfirm()?.danger).toBe(true);
  await closePanel();
  await settle();
  expect(currentConfirm()).toBeNull();
  expect(calls("reset_local_api_token")).toHaveLength(0);
});

it("ignores a late toggle result after teardown", async () => {
  const pendingToggle = deferred<typeof initialInfo>();
  await mountPanel();
  bridge.invoke.mockImplementation((command) => {
    if (command === "set_local_api_enabled") return pendingToggle.promise;
    return Promise.resolve(response(command));
  });

  toggle().click();
  await settle();
  await closePanel();
  pendingToggle.resolve(initialInfo);
  await settle();
  expect(bridge.feedback).not.toHaveBeenCalled();
});

it("ignores a late reset result after teardown", async () => {
  const pendingReset = deferred<typeof resetInfo>();
  await mountPanel();
  bridge.invoke.mockImplementation((command) => {
    if (command === "reset_local_api_token") return pendingReset.promise;
    return Promise.resolve(response(command));
  });

  tokenButtons()[1].click();
  await settle();
  hostTarget.querySelector<HTMLButtonElement>(".confirm-accept")!.click();
  await settle();
  await closePanel();
  pendingReset.resolve(resetInfo);
  await settle();
  expect(bridge.feedback).not.toHaveBeenCalled();
});

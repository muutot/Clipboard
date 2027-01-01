import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { generalSettings, DEFAULT_GENERAL_SETTINGS } from "#lib/services/settings.ts";
import { t } from "#lib/i18n/index.ts";
import DetailOcrTab from "./DetailOcrTab.svelte";
import type { ClipboardItem } from "#lib/types/clipboard.ts";
const bridge = vi.hoisted(() => ({
  write: vi.fn(),
  invoke: vi.fn(),
  settings: vi.fn(),
  desktop: false,
  listeners: new Map<string, (event: { payload: unknown }) => void>(),
}));
vi.mock("#lib/services/clipboard.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/clipboard.ts")>()),
  writeClipboardText: bridge.write,
}));
vi.mock("#lib/services/runtime.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/runtime.ts")>()),
  isTauriRuntime: () => bridge.desktop,
}));
vi.mock("#lib/services/settings-window.ts", () => ({
  openSettingsWindow: bridge.settings,
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: bridge.invoke,
  convertFileSrc: (p: string) => p,
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, callback: (event: { payload: unknown }) => void) => {
    bridge.listeners.set(name, callback);
    return () => bridge.listeners.delete(name);
  }),
}));
vi.mock("#lib/utils/content/format.ts", async (original) => ({
  ...(await original<typeof import("#lib/utils/content/format.ts")>()),
  assetUrl: (path: string) => path,
}));
let target: HTMLDivElement;
let app: ReturnType<typeof mount>;
const update = vi.fn();
const item: ClipboardItem = {
  id: "ocr",
  kind: "image",
  title: "Receipt",
  preview: "",
  sourceApp: "test",
  sourceTone: "neutral",
  sizeLabel: "1KB",
  favorite: false,
  createdAt: 1,
  imageMeta: { width: 1000, height: 500 },
  resourcePath: "/sample.png",
  ocrStatus: "completed",
  ocrText: "Invoice\nTotal",
  ocrBlocks: [
    { text: "Invoice", left: 100, top: 50, width: 200, height: 50, confidence: 0.9 },
    { text: "Total", left: 100, top: 100, width: 100, height: 50, confidence: 0.8 },
  ],
};
const noOcrItem: ClipboardItem = {
  ...item,
  ocrStatus: "none",
  ocrText: undefined,
  ocrBlocks: undefined,
  ocrError: undefined,
};
async function settle() {
  for (let i = 0; i < 10; i++) {
    await Promise.resolve();
    flushSync();
  }
}
function mountTab(record: ClipboardItem = item) {
  target = document.createElement("div");
  document.body.append(target);
  app = mount(DetailOcrTab, {
    target,
    props: { item: record, query: "invoice", onocrupdate: update },
  });
  flushSync();
}
async function remount(record: ClipboardItem) {
  await unmount(app);
  target.remove();
  mountTab(record);
}
beforeEach(() => {
  generalSettings.set({ ...DEFAULT_GENERAL_SETTINGS, language: "en" });
  bridge.write.mockReset().mockResolvedValue(undefined);
  bridge.invoke.mockReset().mockResolvedValue(true);
  bridge.settings.mockReset().mockResolvedValue(undefined);
  bridge.desktop = false;
  bridge.listeners.clear();
  mountTab();
});
afterEach(async () => {
  await unmount(app);
  target.remove();
  vi.clearAllMocks();
});
it("links image-region selection with text selection and copies in reading order", async () => {
  const regions = [...target.querySelectorAll<HTMLButtonElement>(".ocr-box")];
  expect(regions[0].classList.contains("matched")).toBe(true);
  expect(regions[0].style.left).toBe("10%");
  regions[1].click();
  regions[0].click();
  flushSync();
  expect(target.querySelectorAll("input:checked")).toHaveLength(2);
  const copy = [...target.querySelectorAll<HTMLButtonElement>("button")].find((b) =>
    b.textContent?.includes("Copy selected"),
  )!;
  copy.click();
  await settle();
  expect(bridge.write).toHaveBeenCalledWith("Invoice\nTotal");
});
it("clears block geometry when regeneration is queued", async () => {
  target.querySelector<HTMLButtonElement>(".ocr-regenerate-btn")!.click();
  await settle();
  expect(update).toHaveBeenCalledWith(
    "ocr",
    expect.objectContaining({ ocrStatus: "pending", ocrBlocks: undefined }),
  );
});

it("prompts to open OCR settings when no engine is installed", async () => {
  bridge.desktop = true;
  bridge.invoke.mockImplementation(async (command) => {
    if (command === "get_ocr_status") return { usableEngine: false };
    return null;
  });
  await remount(noOcrItem);
  await settle();
  expect(target.textContent).toContain(t("detail.ocrNoEngine"));
  expect(
    [...target.querySelectorAll("button")].some(
      (button) => button.textContent?.trim() === t("detail.regenerate"),
    ),
  ).toBe(false);
  const settingsButton = [...target.querySelectorAll<HTMLButtonElement>("button")].find(
    (button) => button.textContent?.trim() === t("detail.openOcrSettings"),
  )!;
  expect(settingsButton).toBeDefined();
  settingsButton.click();
  await settle();
  expect(bridge.settings).toHaveBeenCalledWith("ocr");
});

it("localizes a failed OCR reason and offers retry and settings actions", async () => {
  bridge.desktop = true;
  bridge.invoke.mockImplementation(async (command) => {
    if (command === "get_ocr_status") return { usableEngine: true };
    if (command === "regenerate_clipboard_item_ocr") return true;
    return null;
  });
  await remount({
    ...item,
    ocrStatus: "failed",
    ocrText: undefined,
    ocrBlocks: undefined,
    ocrError: "no OCR engine configured — install tesseract or configure PP-OCR",
  });
  await settle();
  expect(target.textContent).toContain(t("detail.ocrReasonNoEngine"));
  expect(target.textContent).not.toContain("no OCR engine configured");
  const buttons = [...target.querySelectorAll<HTMLButtonElement>("button")];
  expect(buttons.some((button) => button.textContent?.trim() === t("detail.regenerate"))).toBe(
    false,
  );
  const retry = buttons.find((button) => button.textContent?.trim() === t("detail.retryOcr"))!;
  const settings = buttons.find(
    (button) => button.textContent?.trim() === t("detail.openOcrSettings"),
  )!;
  expect(retry.disabled).toBe(false);
  expect(settings).toBeDefined();
  retry.click();
  await settle();
  expect(update).toHaveBeenCalledWith(
    "ocr",
    expect.objectContaining({ ocrStatus: "pending", ocrError: undefined }),
  );
  settings.click();
  await settle();
  expect(bridge.settings).toHaveBeenCalledWith("ocr");
});

it("keeps retry disabled while no engine is usable", async () => {
  bridge.desktop = true;
  bridge.invoke.mockImplementation(async (command) => {
    if (command === "get_ocr_status") return { usableEngine: false };
    if (command === "regenerate_clipboard_item_ocr") return false;
    return null;
  });
  await remount({
    ...item,
    ocrStatus: "failed",
    ocrText: undefined,
    ocrBlocks: undefined,
    ocrError: "no OCR engine configured — install tesseract or configure PP-OCR",
  });
  await settle();
  const retry = [...target.querySelectorAll<HTMLButtonElement>("button")].find(
    (button) => button.textContent?.trim() === t("detail.retryOcr"),
  )!;
  expect(retry.disabled).toBe(true);
  expect(target.textContent).toContain(t("detail.ocrReasonNoEngine"));
});

it("shows an unknown failed reason verbatim and refreshes after engine changes", async () => {
  bridge.desktop = true;
  let usable = false;
  let record: {
    fullText: string;
    blocks: [];
    status: "pending";
    errorMessage: null;
  } | null = null;
  bridge.invoke.mockImplementation(async (command) => {
    if (command === "get_ocr_status") return { usableEngine: usable };
    if (command === "get_clipboard_item_ocr") return record;
    return null;
  });
  await remount({
    ...item,
    ocrStatus: "failed",
    ocrText: undefined,
    ocrBlocks: undefined,
    ocrError: "decoder unavailable",
  });
  await settle();
  expect(target.textContent).toContain(t("detail.ocrFailed"));
  expect(target.textContent).toContain("decoder unavailable");

  usable = true;
  record = { fullText: "Queued image", blocks: [], status: "pending", errorMessage: null };
  await vi.waitFor(() => expect(bridge.listeners.has("ocr-config-changed")).toBe(true));
  bridge.listeners.get("ocr-config-changed")?.({ payload: null });
  await vi.waitFor(() =>
    expect(update).toHaveBeenCalledWith(
      "ocr",
      expect.objectContaining({ ocrStatus: "pending", ocrText: "Queued image" }),
    ),
  );
});

it("offers on-demand OCR for supported image file entries", async () => {
  bridge.desktop = true;
  bridge.invoke.mockImplementation(async (command) => {
    if (command === "get_ocr_status") return { usableEngine: true };
    if (command === "regenerate_clipboard_item_ocr") return true;
    return null;
  });
  await remount({
    ...noOcrItem,
    id: "photo-file",
    kind: "file",
    title: "photo.png",
    fileName: "photo.png",
    mimeType: "image/png",
    resourcePath: "/files/photo.png",
    fileMeta: [{ name: "photo.png", size: 10, sizeBytes: 10, mimeType: "image/png" }],
  });
  await settle();
  const regenerate = [...target.querySelectorAll<HTMLButtonElement>("button")].find(
    (button) => button.textContent?.trim() === t("detail.regenerate"),
  );
  expect(regenerate).toBeDefined();
  regenerate!.click();
  await settle();
  expect(bridge.invoke).toHaveBeenCalledWith("regenerate_clipboard_item_ocr", {
    id: "photo-file",
  });
  expect(update).toHaveBeenCalledWith(
    "photo-file",
    expect.objectContaining({ ocrStatus: "pending" }),
  );
});

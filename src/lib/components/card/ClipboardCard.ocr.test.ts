import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { locale, t } from "#lib/i18n/index.ts";
import type { ClipboardItem } from "#lib/types/clipboard.ts";
import ClipboardCard from "./ClipboardCard.svelte";

const bridge = vi.hoisted(() => ({
  write: vi.fn(),
  invoke: vi.fn(),
  toast: vi.fn(),
  desktop: true,
}));

vi.mock("#lib/services/clipboard.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/clipboard.ts")>()),
  writeClipboardText: bridge.write,
}));
vi.mock("#lib/services/runtime.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/runtime.ts")>()),
  isTauriRuntime: () => bridge.desktop,
}));
vi.mock("#lib/services/toast.ts", () => ({
  showToast: bridge.toast,
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: bridge.invoke,
  convertFileSrc: (path: string) => path,
}));

function imageItem(overrides: Partial<ClipboardItem> = {}): ClipboardItem {
  return {
    id: "ocr-card",
    kind: "image",
    title: "Receipt screenshot",
    preview: "",
    sourceApp: "test",
    sourceTone: "neutral",
    sizeLabel: "1 KB",
    createdAt: 0,
    favorite: false,
    ...overrides,
  };
}

let host: HTMLDivElement;
let app: ReturnType<typeof mount> | null = null;

function render(record: ClipboardItem) {
  host = document.createElement("div");
  document.body.append(host);
  app = mount(ClipboardCard, {
    target: host,
    props: {
      item: record,
      index: 0,
      now: 0,
      selected: false,
      checked: false,
      showCheckbox: false,
      onselect: vi.fn(),
      ontoggleSelect: vi.fn(),
      ontoggleFavorite: vi.fn(),
      ondelete: vi.fn(),
      oncopy: vi.fn(),
      ondetail: vi.fn(),
      onedit: vi.fn(),
      onsaveedit: vi.fn(),
      onplainpaste: vi.fn(),
      onformatpaste: vi.fn(),
      oncleanpaste: vi.fn(),
      ondblclickpaste: vi.fn(),
      onsaveasnew: vi.fn(),
      oncanceledit: vi.fn(),
    },
  });
  flushSync();
}

async function settle(rounds = 10) {
  for (let i = 0; i < rounds; i++) {
    await Promise.resolve();
    flushSync();
  }
}

function openContextMenu() {
  host
    .querySelector<HTMLElement>(".clip-card")!
    .dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, clientX: 12, clientY: 12 }));
  flushSync();
}

function contextMenuLabels(): string[] {
  return [...host.querySelectorAll<HTMLButtonElement>(".context-menu button.menu-item")].map(
    (button) => button.textContent?.trim() ?? "",
  );
}

function clickContextAction(label: string) {
  const action = [
    ...host.querySelectorAll<HTMLButtonElement>(".context-menu button.menu-item"),
  ].find((button) => button.textContent?.trim() === label);
  expect(action).toBeDefined();
  action!.click();
}

function hoverActionButton(label: string): HTMLButtonElement | undefined {
  return [...host.querySelectorAll<HTMLButtonElement>(".actions button")].find(
    (button) => button.getAttribute("aria-label") === label,
  );
}

beforeEach(() => {
  locale.set("en");
  bridge.desktop = true;
  bridge.write.mockReset().mockResolvedValue(undefined);
  bridge.invoke.mockReset().mockResolvedValue(null);
  bridge.toast.mockReset();
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
});

afterEach(async () => {
  if (app) await unmount(app);
  app = null;
  host?.remove();
  vi.unstubAllGlobals();
});

describe("ClipboardCard copy OCR text", () => {
  it("copies recognized text from the image context menu", async () => {
    bridge.invoke.mockResolvedValue({
      fullText: "Invoice 2026\nTotal 42.00",
      blocks: [],
      status: "completed",
      errorMessage: null,
    });
    render(imageItem());

    openContextMenu();
    expect(contextMenuLabels()).toContain(t("card.copyOcrText"));
    clickContextAction(t("card.copyOcrText"));
    await settle();

    expect(bridge.invoke).toHaveBeenCalledWith("get_clipboard_item_ocr", { id: "ocr-card" });
    expect(bridge.write).toHaveBeenCalledWith("Invoice 2026\nTotal 42.00");
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.copySuccess"), "success");
  });

  it("copies recognized text from the hover action row", async () => {
    bridge.invoke.mockResolvedValue({
      fullText: "Recognized line",
      blocks: [],
      status: "completed",
      errorMessage: null,
    });
    render(imageItem());

    const button = hoverActionButton(t("card.copyOcrText"));
    expect(button).toBeDefined();
    button!.click();
    await settle();

    expect(bridge.write).toHaveBeenCalledWith("Recognized line");
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.copySuccess"), "success");
  });

  it("only offers the OCR action on image and image file cards", () => {
    render(imageItem());
    expect(hoverActionButton(t("card.copyOcrText"))).toBeDefined();
    openContextMenu();
    expect(contextMenuLabels()).toContain(t("card.copyOcrText"));
    expect(hoverActionButton(t("card.copyPath"))).toBeDefined();

    for (const kind of ["text", "link", "file"] as const) {
      if (app) unmount(app);
      app = null;
      host.remove();
      render(
        imageItem({
          kind,
          title: kind === "text" ? "Plain text" : "File",
          textContent: kind === "text" ? "Plain text" : undefined,
        }),
      );
      expect(hoverActionButton(t("card.copyOcrText"))).toBeUndefined();
      openContextMenu();
      expect(contextMenuLabels()).not.toContain(t("card.copyOcrText"));
    }
  });

  it("shows a recognizing hint while OCR is pending or processing", async () => {
    for (const status of ["pending", "processing"] as const) {
      bridge.invoke.mockResolvedValue({
        fullText: "",
        blocks: [],
        status,
        errorMessage: null,
      });
      bridge.toast.mockReset();
      render(imageItem());
      hoverActionButton(t("card.copyOcrText"))!.click();
      await settle();
      expect(bridge.write).not.toHaveBeenCalled();
      expect(bridge.toast).toHaveBeenCalledWith(t("card.ocrRecognizing"), "info");
      await unmount(app!);
      app = null;
      host.remove();
    }
  });

  it("shows a localized failure reason for failed OCR", async () => {
    bridge.invoke.mockResolvedValue({
      fullText: "",
      blocks: [],
      status: "failed",
      errorMessage: "no OCR engine configured — install tesseract or configure PP-OCR",
    });
    render(imageItem());

    hoverActionButton(t("card.copyOcrText"))!.click();
    await settle();

    expect(bridge.write).not.toHaveBeenCalled();
    expect(bridge.toast).toHaveBeenCalledWith(t("detail.ocrReasonNoEngine"), "error");
  });

  it("treats an empty recognition result as informational", async () => {
    bridge.invoke.mockResolvedValue({
      fullText: "",
      blocks: [],
      status: "failed",
      errorMessage: "OCR returned no text",
    });
    render(imageItem());

    hoverActionButton(t("card.copyOcrText"))!.click();
    await settle();

    expect(bridge.write).not.toHaveBeenCalled();
    expect(bridge.toast).toHaveBeenCalledWith(t("detail.ocrReasonNoText"), "info");
  });

  it("hints when the image has no OCR result or no recognized text", async () => {
    bridge.invoke.mockResolvedValue(null);
    render(imageItem());
    hoverActionButton(t("card.copyOcrText"))!.click();
    await settle();
    expect(bridge.write).not.toHaveBeenCalled();
    expect(bridge.toast).toHaveBeenCalledWith(t("card.ocrNoResult"), "info");

    await unmount(app!);
    app = null;
    host.remove();
    bridge.toast.mockReset();
    bridge.invoke.mockResolvedValue({
      fullText: "   ",
      blocks: [],
      status: "completed",
      errorMessage: null,
    });
    render(imageItem());
    hoverActionButton(t("card.copyOcrText"))!.click();
    await settle();
    expect(bridge.write).not.toHaveBeenCalled();
    expect(bridge.toast).toHaveBeenCalledWith(t("detail.ocrReasonNoText"), "info");
  });

  it("reports OCR lookup and clipboard write failures", async () => {
    bridge.invoke.mockRejectedValue(new Error("database locked"));
    render(imageItem());
    hoverActionButton(t("card.copyOcrText"))!.click();
    await settle();
    expect(bridge.toast).toHaveBeenCalledWith(t("detail.ocrReadFailed"), "error");

    await unmount(app!);
    app = null;
    host.remove();
    bridge.toast.mockReset();
    bridge.invoke.mockResolvedValue({
      fullText: "Recognized line",
      blocks: [],
      status: "completed",
      errorMessage: null,
    });
    bridge.write.mockRejectedValue(new Error("clipboard busy"));
    render(imageItem());
    hoverActionButton(t("card.copyOcrText"))!.click();
    await settle();
    expect(bridge.toast).toHaveBeenCalledWith(t("toast.copyFailed"), "error");
  });

  it("offers the OCR action on supported image file cards", async () => {
    bridge.invoke.mockResolvedValue({
      fullText: "Photo text",
      blocks: [],
      status: "completed",
      errorMessage: null,
    });
    render(
      imageItem({
        id: "photo-file",
        kind: "file",
        title: "photo.png",
        mimeType: "image/png",
        resourcePath: "/files/photo.png",
        previewPath: "/previews/photo.jpg",
        fileMeta: [{ name: "photo.png", size: 10, sizeBytes: 10, mimeType: "image/png" }],
      }),
    );

    expect(hoverActionButton(t("card.copyOcrText"))).toBeDefined();
    openContextMenu();
    expect(contextMenuLabels()).toContain(t("card.copyOcrText"));
    clickContextAction(t("card.copyOcrText"));
    await settle();
    expect(bridge.invoke).toHaveBeenCalledWith("get_clipboard_item_ocr", { id: "photo-file" });
    expect(bridge.write).toHaveBeenCalledWith("Photo text");
  });

  it("does not invoke the backend outside the desktop runtime", async () => {
    bridge.desktop = false;
    render(imageItem());
    hoverActionButton(t("card.copyOcrText"))!.click();
    await settle();
    expect(bridge.invoke).not.toHaveBeenCalled();
    expect(bridge.toast).toHaveBeenCalledWith(t("card.ocrNoResult"), "info");
  });
});

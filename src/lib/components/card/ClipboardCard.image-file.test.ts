import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { locale } from "#lib/i18n/index.ts";
import type { ClipboardItem } from "#lib/types/clipboard.ts";
import ClipboardCard from "./ClipboardCard.svelte";

const bridge = vi.hoisted(() => ({ desktop: true }));

vi.mock("#lib/services/runtime.ts", async (original) => ({
  ...(await original<typeof import("#lib/services/runtime.ts")>()),
  isTauriRuntime: () => bridge.desktop,
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
  convertFileSrc: (path: string) => `asset://${path.replace(/\\/g, "/")}`,
}));

function fileItem(overrides: Partial<ClipboardItem> = {}): ClipboardItem {
  return {
    id: "photo",
    kind: "file",
    title: "photo.png",
    preview: "photo.png",
    sourceApp: "test",
    sourceTone: "neutral",
    sizeLabel: "10 B",
    createdAt: 0,
    favorite: false,
    mimeType: "image/png",
    resourcePath: "/managed/photo.png",
    previewPath: "/previews/photo.jpg",
    fileMeta: [{ name: "photo.png", size: 10, sizeBytes: 10, mimeType: "image/png" }],
    ...overrides,
  };
}

let host: HTMLDivElement;
let app: ReturnType<typeof mount> | null = null;

function render(record: ClipboardItem, onimagefullscreen = vi.fn()) {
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
      onimagefullscreen,
    },
  });
  flushSync();
  return onimagefullscreen;
}

beforeEach(() => {
  locale.set("en");
});

afterEach(async () => {
  if (app) await unmount(app);
  app = null;
  host?.remove();
});

describe("ClipboardCard image file preview", () => {
  it("renders a thumbnail with a fullscreen action for image file entries", () => {
    const onimagefullscreen = render(fileItem());
    const thumb = host.querySelector<HTMLImageElement>(".file-image-preview img");
    expect(thumb?.getAttribute("src")).toBe("asset:///previews/photo.jpg");
    expect(host.querySelector(".file-title.file-image-title")).not.toBeNull();

    host.querySelector<HTMLButtonElement>(".file-image-preview .image-fullscreen-btn")!.click();
    expect(onimagefullscreen).toHaveBeenCalledWith("photo");
  });

  it("keeps the plain filename row for non-image files", () => {
    render(
      fileItem({
        id: "zip",
        title: "archive.zip",
        preview: "archive.zip",
        mimeType: "application/zip",
        resourcePath: "/managed/archive.zip",
        previewPath: null,
        fileMeta: [{ name: "archive.zip", size: 10, sizeBytes: 10, mimeType: "application/zip" }],
      }),
    );
    expect(host.querySelector(".file-image-preview")).toBeNull();
    expect(host.querySelector(".file-title.file-image-title")).toBeNull();
  });
});

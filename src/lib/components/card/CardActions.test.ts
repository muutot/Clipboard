import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { locale } from "#lib/i18n/index.ts";
import type { QuickAction } from "#lib/services/clipboard.ts";
import type { ClipboardItem } from "#lib/types/clipboard.ts";
import CardActions from "./CardActions.svelte";

function item(overrides: Partial<ClipboardItem> = {}): ClipboardItem {
  return {
    id: "item",
    kind: "text",
    title: "Contact",
    preview: "user@example.com",
    textContent: "user@example.com",
    sourceApp: "test",
    sourceTone: "neutral",
    sizeLabel: "16 B",
    createdAt: 0,
    favorite: false,
    ...overrides,
  };
}

let host: HTMLDivElement;
let app: ReturnType<typeof mount> | null = null;

function render(contentActions: QuickAction[]) {
  host = document.createElement("div");
  document.body.append(host);
  app = mount(CardActions, {
    target: host,
    props: {
      item: item(),
      index: 0,
      quickCopyBadgeAlwaysVisible: false,
      contentActions,
      dateViewIso: null,
      canEdit: true,
      canRestore: false,
      onquickaction: vi.fn(),
      onrunaction: vi.fn(),
      onsaveas: vi.fn(),
    },
  });
  flushSync();
}

beforeEach(() => {
  locale.set("en");
});

afterEach(async () => {
  if (app) await unmount(app);
  app = null;
  host?.remove();
});

describe("CardActions quick action labels", () => {
  it("localizes quick action titles and updates when the locale changes", () => {
    render([
      {
        label: "Send email to user@example.com",
        actionType: "open",
        payload: "mailto:user@example.com",
        labelKind: "email",
        displayValue: "user@example.com",
      },
    ]);

    const button = () => host.querySelector<HTMLButtonElement>(".actions button");
    expect(button()?.title).toBe("Send email to user@example.com");
    expect(button()?.getAttribute("aria-label")).toBe("Send email to user@example.com");

    locale.set("zh-CN");
    flushSync();
    expect(button()?.title).toBe("发送邮件至 user@example.com");
    expect(button()?.getAttribute("aria-label")).toBe("发送邮件至 user@example.com");

    locale.set("zh-TW");
    flushSync();
    expect(button()?.title).toBe("傳送電子郵件至 user@example.com");
    expect(button()?.getAttribute("aria-label")).toBe("傳送電子郵件至 user@example.com");
  });

  it("renders verification-code actions with the lock icon", () => {
    render([
      {
        label: "Copy verification code 123456",
        actionType: "copy",
        payload: "123456",
        labelKind: "otp",
        displayValue: "123456",
      },
    ]);

    const button = host.querySelector<HTMLButtonElement>(".actions button");
    expect(button?.title).toBe("Copy verification code 123456");
    expect(button?.innerHTML).toContain("M7 11V7");
  });
});

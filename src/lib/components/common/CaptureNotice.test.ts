import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import CaptureNotice from "./CaptureNotice.svelte";
import { locale } from "#lib/i18n/index.ts";
import type { CaptureNoticeReason, SensitiveContentKind } from "#lib/services/capture-notice.ts";

let target: HTMLDivElement;
let app: ReturnType<typeof mount> | undefined;

beforeEach(() => {
  locale.set("en");
  target = document.createElement("div");
  document.body.append(target);
});

afterEach(async () => {
  if (app) await unmount(app);
  app = undefined;
  target.remove();
});

function render(reason: CaptureNoticeReason, sensitiveKind?: SensitiveContentKind) {
  const onsettings = vi.fn();
  const onclose = vi.fn();
  app = mount(CaptureNotice, { target, props: { reason, sensitiveKind, onsettings, onclose } });
  flushSync();
  return { onsettings, onclose };
}

describe("CaptureNotice", () => {
  it("renders the reason without any captured content and wires actions", () => {
    const { onsettings, onclose } = render("paused");

    const notice = target.querySelector(".capture-notice")!;
    const message = target.querySelector(".capture-notice-message")!;
    expect(message.getAttribute("role")).toBe("status");
    expect(message.getAttribute("aria-live")).toBe("polite");
    expect(notice.classList.contains("error")).toBe(false);
    expect(message.textContent?.trim()).toBe(
      "Capture is paused, so new clipboard content is not saved.",
    );

    target.querySelector<HTMLButtonElement>(".capture-notice-action")!.click();
    expect(onsettings).toHaveBeenCalledTimes(1);

    target.querySelector<HTMLButtonElement>(".capture-notice-close")!.click();
    expect(onclose).toHaveBeenCalledTimes(1);
  });

  it("marks storage failures as errors", () => {
    render("saveFailed");

    const notice = target.querySelector(".capture-notice")!;
    expect(notice.classList.contains("error")).toBe(true);
    expect(target.querySelector(".capture-notice-message")?.textContent).toBe(
      "Saving failed; this copy was not saved.",
    );
  });

  it("names the matched sensitive-content rule category", () => {
    render("sensitiveContent", "cardNumber");

    expect(target.querySelector(".capture-notice-message")?.textContent).toBe(
      "This copy looks like a card number and was not saved.",
    );
  });

  it("renders the one-time skip notice", () => {
    render("skippedOnce");

    expect(target.querySelector(".capture-notice-message")?.textContent).toBe(
      "This copy was skipped once and was not saved.",
    );
  });

  it("uses the active locale", () => {
    locale.set("zh-CN");
    render("ignoredApp");

    expect(target.querySelector(".capture-notice-message")?.textContent).toBe(
      "当前应用在忽略列表中，本次复制未保存。",
    );
  });
});

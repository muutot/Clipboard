import { flushSync, mount, unmount } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import HotkeyNotice from "./HotkeyNotice.svelte";
import { locale } from "#lib/i18n/index.ts";
import type { HotkeyRegistrationFailure } from "#lib/services/hotkey-notice.ts";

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

function render(failures: HotkeyRegistrationFailure[]) {
  const onsettings = vi.fn();
  const onclose = vi.fn();
  app = mount(HotkeyNotice, { target, props: { failures, onsettings, onclose } });
  flushSync();
  return { onsettings, onclose };
}

describe("HotkeyNotice", () => {
  it("renders the rollback outcome and wires both actions", () => {
    const { onsettings, onclose } = render([
      {
        action: "toggleWindow",
        error: "RegisterHotKey failed for id=1",
        fallback: "previous",
        restoredShortcuts: ["Alt+C"],
      },
    ]);

    const messages = target.querySelectorAll(".hotkey-notice-message");
    expect(messages).toHaveLength(1);
    expect(messages[0].textContent?.trim()).toBe(
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. Restored previous binding: Alt+C',
    );
    expect(target.querySelector(".hotkey-notice-messages")?.getAttribute("role")).toBe("status");

    target.querySelector<HTMLButtonElement>(".hotkey-notice-action")!.click();
    expect(onsettings).toHaveBeenCalledTimes(1);
    target.querySelector<HTMLButtonElement>(".hotkey-notice-close")!.click();
    expect(onclose).toHaveBeenCalledTimes(1);
  });

  it("renders one message per unresolved action", () => {
    render([
      {
        action: "toggleWindow",
        error: "occupied",
        fallback: "disabled",
        restoredShortcuts: [],
      },
      {
        action: "toggleFloatPanel",
        error: "occupied",
        fallback: "default",
        restoredShortcuts: ["Alt+V"],
      },
    ]);

    expect(
      [...target.querySelectorAll(".hotkey-notice-message")].map((message) =>
        message.textContent?.trim(),
      ),
    ).toEqual([
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. The binding was disabled.',
      '"Toggle or hide float panel" failed to register — another app may already own this shortcut. Restored default binding: Alt+V',
    ]);
  });

  it("uses the active locale and keeps a raw conflict message when no fallback is reported", () => {
    locale.set("zh-CN");
    render([{ action: "customAction", error: "occupied" }]);

    expect(target.querySelector(".hotkey-notice-message")?.textContent).toBe(
      "「customAction」注册失败：该快捷键可能已被其他应用占用",
    );
  });
});

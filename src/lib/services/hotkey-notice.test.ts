import { describe, expect, it } from "vitest";
import en from "../i18n/locales/en";
import zhCN from "../i18n/locales/zh-CN";
import zhTW from "../i18n/locales/zh-TW";
import { resolvePath } from "../i18n/index.ts";
import { isSettingsSection } from "#lib/settings-navigation.ts";
import {
  HOTKEY_REGISTRATION_CLEARED_EVENT,
  HOTKEY_REGISTRATION_FAILED_EVENT,
  HOTKEY_REGISTRATION_FALLBACKS,
  hotkeyActionLabel,
  hotkeyNoticeSettingsSection,
  hotkeyRegistrationMessage,
  isHotkeyRegistrationFallback,
  parseHotkeyRegistrationFailure,
  parseHotkeyRegistrationFailures,
  upsertHotkeyRegistrationFailure,
  type HotkeyRegistrationFailure,
} from "./hotkey-notice.ts";

describe("hotkey-notice contract", () => {
  it("accepts only well-formed failure payloads", () => {
    expect(HOTKEY_REGISTRATION_FAILED_EVENT).toBe("hotkey-registration-failed");
    expect(HOTKEY_REGISTRATION_CLEARED_EVENT).toBe("hotkey-registration-cleared");
    expect(
      parseHotkeyRegistrationFailure({
        action: "toggleWindow",
        error: "RegisterHotKey failed for id=1",
        fallback: "previous",
        restoredShortcuts: ["Alt+C"],
      }),
    ).toEqual({
      action: "toggleWindow",
      error: "RegisterHotKey failed for id=1",
      fallback: "previous",
      restoredShortcuts: ["Alt+C"],
    });
    expect(parseHotkeyRegistrationFailure({ action: "toggleWindow", error: "denied" })).toEqual({
      action: "toggleWindow",
      error: "denied",
    });
    for (const fallback of HOTKEY_REGISTRATION_FALLBACKS) {
      expect(isHotkeyRegistrationFallback(fallback)).toBe(true);
    }
    expect(isHotkeyRegistrationFallback("other")).toBe(false);
    expect(parseHotkeyRegistrationFailure(null)).toBeNull();
    expect(parseHotkeyRegistrationFailure("toggleWindow")).toBeNull();
    expect(parseHotkeyRegistrationFailure({ action: "", error: "denied" })).toBeNull();
    expect(parseHotkeyRegistrationFailure({ action: "toggleWindow", error: 1 })).toBeNull();
  });

  it("drops fallback fields that are incomplete or malformed", () => {
    expect(
      parseHotkeyRegistrationFailure({
        action: "toggleWindow",
        error: "denied",
        fallback: "unknown",
        restoredShortcuts: ["Alt+C"],
      }),
    ).toEqual({ action: "toggleWindow", error: "denied" });
    expect(
      parseHotkeyRegistrationFailure({
        action: "toggleWindow",
        error: "denied",
        fallback: "previous",
        restoredShortcuts: ["Alt+C", 3],
      }),
    ).toEqual({ action: "toggleWindow", error: "denied" });
    expect(
      parseHotkeyRegistrationFailure({
        action: "toggleWindow",
        error: "denied",
        fallback: "disabled",
      }),
    ).toEqual({ action: "toggleWindow", error: "denied" });
  });

  it("filters invalid entries from a failure list", () => {
    expect(parseHotkeyRegistrationFailures(null)).toEqual([]);
    expect(
      parseHotkeyRegistrationFailures([
        { action: "toggleWindow", error: "occupied" },
        { action: "", error: "malformed" },
        "nope",
        {
          action: "toggleFloatPanel",
          error: "occupied",
          fallback: "disabled",
          restoredShortcuts: [],
        },
      ]),
    ).toEqual([
      { action: "toggleWindow", error: "occupied" },
      {
        action: "toggleFloatPanel",
        error: "occupied",
        fallback: "disabled",
        restoredShortcuts: [],
      },
    ]);
  });

  it("resolves localized messages for every fallback outcome", () => {
    const failures: HotkeyRegistrationFailure[] = [
      {
        action: "toggleWindow",
        error: "occupied",
        fallback: "previous",
        restoredShortcuts: ["Alt+C"],
      },
      {
        action: "toggleWindow",
        error: "occupied",
        fallback: "previous",
        restoredShortcuts: [],
      },
      {
        action: "toggleWindow",
        error: "occupied",
        fallback: "default",
        restoredShortcuts: ["Alt+C"],
      },
      {
        action: "toggleWindow",
        error: "occupied",
        fallback: "disabled",
        restoredShortcuts: [],
      },
      { action: "toggleWindow", error: "occupied" },
    ];
    const expectedKeys = [
      "keyboard.registrationRolledBack",
      "keyboard.registrationRolledBackUnbound",
      "keyboard.registrationDefaultRestored",
      "keyboard.registrationDisabled",
      "keyboard.registrationConflict",
    ];
    for (const locale of [en, zhCN, zhTW]) {
      const t = (path: string, params?: Record<string, string | number>) =>
        resolvePath(locale, path, params);
      failures.forEach((failure, index) => {
        const message = hotkeyRegistrationMessage(failure, t);
        expect(message).not.toContain("{");
        expect(message).not.toBe(expectedKeys[index]);
        expect(message).toContain(hotkeyActionLabel("toggleWindow", t));
      });
      expect(hotkeyRegistrationMessage(failures[0], t)).toContain("Alt+C");
    }
    const t = (path: string, params?: Record<string, string | number>) =>
      resolvePath(en, path, params);
    expect(hotkeyRegistrationMessage(failures[0], t)).toBe(
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. Restored previous binding: Alt+C',
    );
    expect(hotkeyRegistrationMessage(failures[1], t)).toBe(
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. Restored the previous unbound state.',
    );
    expect(hotkeyRegistrationMessage(failures[2], t)).toBe(
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. Restored default binding: Alt+C',
    );
    expect(hotkeyRegistrationMessage(failures[3], t)).toBe(
      '"Toggle or hide main window" failed to register — another app may already own this shortcut. The binding was disabled.',
    );
    expect(hotkeyRegistrationMessage(failures[4], t)).toBe(
      '"Toggle or hide main window" failed to register — another app may already own this shortcut',
    );
  });

  it("labels numbered actions and keeps unknown identifiers", () => {
    const t = (path: string, params?: Record<string, string | number>) =>
      resolvePath(en, path, params);
    expect(hotkeyActionLabel("toggleFloatPanel", t)).toBe("Toggle or hide float panel");
    expect(hotkeyActionLabel("quickCopy3", t)).toBe("Quick copy item #3");
    expect(hotkeyActionLabel("customAction", t)).toBe("customAction");
  });

  it("routes the notice to the system keyboard settings section", () => {
    expect(hotkeyNoticeSettingsSection("toggleWindow")).toBe("keyboard_system");
    expect(isSettingsSection(hotkeyNoticeSettingsSection("toggleFloatPanel"))).toBe(true);
  });

  it("replaces the failure for the same action and appends new actions", () => {
    const first: HotkeyRegistrationFailure = { action: "toggleWindow", error: "first" };
    const second: HotkeyRegistrationFailure = { action: "toggleFloatPanel", error: "other" };
    const updated: HotkeyRegistrationFailure = {
      action: "toggleWindow",
      error: "updated",
      fallback: "previous",
      restoredShortcuts: ["Alt+C"],
    };
    expect(upsertHotkeyRegistrationFailure([first], updated)).toEqual([updated]);
    expect(upsertHotkeyRegistrationFailure([first], second)).toEqual([first, second]);
  });
});

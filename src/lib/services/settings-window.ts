// Opens (or focuses) the standalone settings window, optionally landing on a
// specific settings section. Shared by the main toolbar and detail panels so
// "Open OCR Settings" uses the same window lifecycle and error toast.

import { t } from "#lib/i18n/index.ts";
import { SETTINGS_NAVIGATE_EVENT, type SettingsSection } from "#lib/settings-navigation.ts";
import { isTauriRuntime } from "#lib/services/runtime.ts";
import { showToast } from "#lib/services/toast.ts";

let openingSettingsWindow = false;

export async function openSettingsWindow(section?: SettingsSection): Promise<void> {
  if (!isTauriRuntime() || openingSettingsWindow) return;
  openingSettingsWindow = true;
  try {
    const { WebviewWindow } = await import("@tauri-apps/api/webviewWindow");
    const existing = await WebviewWindow.getByLabel("settings");
    if (existing) {
      if (section) {
        const { emitTo } = await import("@tauri-apps/api/event");
        try {
          await emitTo("settings", SETTINGS_NAVIGATE_EVENT, { section });
        } catch (error) {
          console.error("Unable to navigate settings window", error);
        }
      }
      await existing.setFocus();
      return;
    }

    const settingsBg =
      getComputedStyle(document.documentElement).getPropertyValue("--bg-settings").trim() ||
      "#1b1b1b";
    const settingsWindow = new WebviewWindow("settings", {
      url: section ? `/settings?section=${encodeURIComponent(section)}` : "/settings",
      title: "Settings",
      width: 760,
      height: 640,
      minWidth: 730,
      minHeight: 480,
      center: true,
      resizable: true,
      decorations: false,
      focus: true,
      visible: false,
      backgroundColor: settingsBg,
    });
    const revealFallback = setTimeout(() => {
      void settingsWindow.show().catch(() => {});
    }, 3000);
    settingsWindow.once("tauri://error", (event) => {
      clearTimeout(revealFallback);
      console.error("settings window creation failed:", event.payload);
      showToast(t("app.settingsOpenFailed"), "error");
    });
  } catch (error) {
    console.error("Unable to open settings window", error);
    showToast(t("app.settingsOpenFailed"), "error");
  } finally {
    openingSettingsWindow = false;
  }
}

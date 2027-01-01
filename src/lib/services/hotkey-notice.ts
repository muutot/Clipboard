// Contract for OS hotkey registration failures. The backend emits
// `hotkey-registration-failed` with the refused action and how it recovered
// (rollback to the previous binding, fallback to the default, or disabled),
// and keeps the unresolved set so a window that mounts after startup failures
// can still show the persistent notice. Messages name only actions and
// configured shortcuts, never raw OS errors.

import { HOTKEY_ACTIONS } from "#lib/keyboard-registry.ts";
import type { SettingsSection } from "#lib/settings-navigation.ts";

export const HOTKEY_REGISTRATION_FAILED_EVENT = "hotkey-registration-failed";
export const HOTKEY_REGISTRATION_CLEARED_EVENT = "hotkey-registration-cleared";

export const HOTKEY_REGISTRATION_FALLBACKS = ["previous", "default", "disabled"] as const;

export type HotkeyRegistrationFallback = (typeof HOTKEY_REGISTRATION_FALLBACKS)[number];

export interface HotkeyRegistrationFailure {
  action: string;
  error: string;
  fallback?: HotkeyRegistrationFallback;
  restoredShortcuts?: string[];
}

const FALLBACK_SET: ReadonlySet<string> = new Set(HOTKEY_REGISTRATION_FALLBACKS);

export function isHotkeyRegistrationFallback(value: unknown): value is HotkeyRegistrationFallback {
  return typeof value === "string" && FALLBACK_SET.has(value);
}

/** Validates an untrusted event or command payload; malformed entries are ignored. */
export function parseHotkeyRegistrationFailure(payload: unknown): HotkeyRegistrationFailure | null {
  if (!payload || typeof payload !== "object") return null;
  const { action, error, fallback, restoredShortcuts } = payload as {
    action?: unknown;
    error?: unknown;
    fallback?: unknown;
    restoredShortcuts?: unknown;
  };
  if (typeof action !== "string" || action.length === 0 || typeof error !== "string") {
    return null;
  }
  const failure: HotkeyRegistrationFailure = { action, error };
  if (
    isHotkeyRegistrationFallback(fallback) &&
    Array.isArray(restoredShortcuts) &&
    restoredShortcuts.every((shortcut) => typeof shortcut === "string")
  ) {
    failure.fallback = fallback;
    failure.restoredShortcuts = [...restoredShortcuts];
  }
  return failure;
}

export function parseHotkeyRegistrationFailures(payload: unknown): HotkeyRegistrationFailure[] {
  if (!Array.isArray(payload)) return [];
  return payload
    .map(parseHotkeyRegistrationFailure)
    .filter((failure): failure is HotkeyRegistrationFailure => failure !== null);
}

/** Replace the failure for the same action or append a new one. */
export function upsertHotkeyRegistrationFailure(
  current: HotkeyRegistrationFailure[],
  incoming: HotkeyRegistrationFailure,
): HotkeyRegistrationFailure[] {
  const index = current.findIndex((failure) => failure.action === incoming.action);
  if (index === -1) return [...current, incoming];
  const next = current.slice();
  next[index] = incoming;
  return next;
}

/** Translate lookup matching `resolvePath($messages, path, params)`. */
export type HotkeyTranslate = (path: string, params?: Record<string, string | number>) => string;

export function hotkeyActionLabel(actionId: string, t: HotkeyTranslate): string {
  const def = HOTKEY_ACTIONS.find((entry) => entry.id === actionId);
  if (def?.labelKey) {
    const label = t(def.labelKey);
    if (label && label !== def.labelKey) return label;
  }
  const quickCopy = actionId.match(/^quickCopy(\d+)$/);
  if (quickCopy) return t("keyboard.quickCopyDesc", { n: Number(quickCopy[1]) });
  return actionId;
}

export function hotkeyRegistrationMessage(
  failure: HotkeyRegistrationFailure,
  t: HotkeyTranslate,
): string {
  const action = hotkeyActionLabel(failure.action, t);
  const restored = failure.restoredShortcuts ?? [];
  const shortcuts = restored.join(", ");
  switch (failure.fallback) {
    case "previous":
      return restored.length > 0
        ? t("keyboard.registrationRolledBack", { action, shortcuts })
        : t("keyboard.registrationRolledBackUnbound", { action });
    case "default":
      return restored.length > 0
        ? t("keyboard.registrationDefaultRestored", { action, shortcuts })
        : t("keyboard.registrationDisabled", { action });
    case "disabled":
      return t("keyboard.registrationDisabled", { action });
    default:
      return t("keyboard.registrationConflict", { action });
  }
}

/** Global shortcuts live in the system keyboard section of the settings window. */
export function hotkeyNoticeSettingsSection(_action: string): SettingsSection {
  return "keyboard_system";
}

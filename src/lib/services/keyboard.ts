import { invokeTauri, invokeTauriRequired } from "#lib/services/runtime.ts";
import {
  parseHotkeyRegistrationFailures,
  type HotkeyRegistrationFailure,
} from "#lib/services/hotkey-notice.ts";

export interface KeyboardConfig {
  shortcuts: Record<string, string[]>;
  [key: string]: unknown;
}

export interface KeyboardShortcutConflict {
  kind: "shortcut-conflict";
  shortcut: string;
  firstAction: string;
  secondAction: string;
}

/** Structured rejection when the OS refused a global chord and the backend
 * rolled back or fell back. `config` is the effective configuration now
 * applied, so callers can replace their optimistic bindings. */
export interface KeyboardRegistrationFailure {
  kind: "registration-failed";
  config: KeyboardConfig;
  failures: HotkeyRegistrationFailure[];
}

export function isKeyboardShortcutConflict(error: unknown): error is KeyboardShortcutConflict {
  if (!error || typeof error !== "object") return false;
  const value = error as Partial<KeyboardShortcutConflict>;
  return (
    value.kind === "shortcut-conflict" &&
    typeof value.shortcut === "string" &&
    typeof value.firstAction === "string" &&
    typeof value.secondAction === "string"
  );
}

function isKeyboardConfig(value: unknown): value is KeyboardConfig {
  if (!value || typeof value !== "object") return false;
  const shortcuts = (value as { shortcuts?: unknown }).shortcuts;
  if (!shortcuts || typeof shortcuts !== "object" || Array.isArray(shortcuts)) return false;
  return Object.values(shortcuts).every(
    (chords) => Array.isArray(chords) && chords.every((chord) => typeof chord === "string"),
  );
}

/** Validates a rejected command payload; malformed rejections return null. */
export function parseKeyboardRegistrationFailure(
  error: unknown,
): KeyboardRegistrationFailure | null {
  if (!error || typeof error !== "object") return null;
  const value = error as { kind?: unknown; config?: unknown; failures?: unknown };
  if (value.kind !== "registration-failed" || !isKeyboardConfig(value.config)) return null;
  if (!Array.isArray(value.failures)) return null;
  const failures = parseHotkeyRegistrationFailures(value.failures);
  if (failures.length !== value.failures.length) return null;
  return { kind: "registration-failed", config: value.config, failures };
}

export function isKeyboardRegistrationFailure(
  error: unknown,
): error is KeyboardRegistrationFailure {
  return parseKeyboardRegistrationFailure(error) !== null;
}

export async function getKeyboardConfig(): Promise<KeyboardConfig | null> {
  return invokeTauri<KeyboardConfig>("get_keyboard_config");
}

export async function getHotkeyRegistrationFailures(): Promise<HotkeyRegistrationFailure[]> {
  const payload = await invokeTauri<unknown>("get_hotkey_registration_failures");
  return parseHotkeyRegistrationFailures(payload);
}

export async function dismissHotkeyRegistrationFailures(): Promise<void> {
  await invokeTauri<void>("dismiss_hotkey_registration_failures");
}

export async function configureKeyboardShortcuts(
  action: string,
  shortcuts: string[],
): Promise<string[]> {
  return invokeTauriRequired<string[]>(
    "configure_keyboard_shortcuts",
    { action, shortcuts },
    "Keyboard configuration is only available in the desktop app",
  );
}

export async function deleteKeyboardAction(action: string): Promise<void> {
  return invokeTauriRequired<void>(
    "delete_keyboard_action",
    { action },
    "Keyboard configuration is only available in the desktop app",
  );
}

export async function resetKeyboardConfig(): Promise<KeyboardConfig> {
  return invokeTauriRequired<KeyboardConfig>(
    "reset_keyboard_config",
    undefined,
    "Keyboard configuration is only available in the desktop app",
  );
}

import { invokeTauri, invokeTauriRequired } from "#lib/services/runtime.ts";

export const PRIVACY_PAUSE_CHANGED_EVENT = "privacy-pause-changed";
export const TIMED_PAUSE_MINUTES = [15, 30, 60] as const;
export type TimedPauseMinutes = (typeof TIMED_PAUSE_MINUTES)[number];

export interface PrivacyPauseState {
  paused: boolean;
  pauseUntilMs: number | null;
  skipNextCapture: boolean;
}

export interface PrivacyStatus extends PrivacyPauseState {
  masterPasswordHashSet: boolean;
}

function isNullableFiniteNumber(value: unknown): value is number | null {
  return value === null || (typeof value === "number" && Number.isFinite(value));
}

/** Validates the untrusted `privacy-pause-changed` event payload. */
export function parsePrivacyPauseState(value: unknown): PrivacyPauseState | null {
  if (!value || typeof value !== "object") return null;
  const { paused, pauseUntilMs, skipNextCapture } = value as {
    paused?: unknown;
    pauseUntilMs?: unknown;
    skipNextCapture?: unknown;
  };
  if (
    typeof paused !== "boolean" ||
    !isNullableFiniteNumber(pauseUntilMs) ||
    typeof skipNextCapture !== "boolean"
  ) {
    return null;
  }
  return { paused, pauseUntilMs, skipNextCapture };
}

export function parsePrivacyStatus(value: unknown): PrivacyStatus | null {
  const pause = parsePrivacyPauseState(value);
  if (!pause) return null;
  const masterPasswordHashSet = (value as { masterPasswordHashSet?: unknown })
    .masterPasswordHashSet;
  return {
    ...pause,
    masterPasswordHashSet:
      typeof masterPasswordHashSet === "boolean" ? masterPasswordHashSet : false,
  };
}

/** Formats a timed-pause countdown as `m:ss` without showing negative time. */
export function formatPauseRemaining(remainingMs: number): string {
  const totalSeconds = Math.max(0, Math.ceil(remainingMs / 1000));
  const minutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  return `${minutes}:${String(seconds).padStart(2, "0")}`;
}

/** Formats the local clock time when a timed pause ends as 24-hour `HH:MM`. */
export function formatPauseUntil(untilMs: number): string {
  const date = new Date(untilMs);
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
}

export async function getPrivacyStatus(): Promise<PrivacyStatus | null> {
  const status = await invokeTauri<PrivacyStatus>("get_privacy_status");
  return status ? parsePrivacyStatus(status) : null;
}

export async function togglePrivacyPause(): Promise<PrivacyStatus> {
  const status = await invokeTauriRequired<PrivacyStatus>(
    "toggle_privacy_pause",
    undefined,
    "Privacy settings are only available in the desktop app",
  );
  const parsed = parsePrivacyStatus(status);
  if (!parsed) throw new Error("Invalid privacy status response");
  return parsed;
}

export async function pausePrivacyFor(minutes: TimedPauseMinutes): Promise<PrivacyStatus> {
  const status = await invokeTauriRequired<PrivacyStatus>(
    "pause_privacy_for",
    { minutes },
    "Privacy settings are only available in the desktop app",
  );
  const parsed = parsePrivacyStatus(status);
  if (!parsed) throw new Error("Invalid privacy status response");
  return parsed;
}

export async function setSkipNextCapture(enabled: boolean): Promise<PrivacyPauseState> {
  const state = await invokeTauriRequired<PrivacyPauseState>(
    "set_skip_next_capture",
    { enabled },
    "Privacy settings are only available in the desktop app",
  );
  const parsed = parsePrivacyPauseState(state);
  if (!parsed) throw new Error("Invalid privacy pause response");
  return parsed;
}

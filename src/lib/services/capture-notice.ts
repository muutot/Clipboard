// Contract for the worker's lightweight `capture-notice` event. The payload
// carries only a reason key: never captured text, source app names or raw
// backend errors. The main route renders a dismissible inline strip and can
// jump to the settings section that controls the reason.

import type { SettingsSection } from "#lib/settings-navigation.ts";

export const CAPTURE_NOTICE_EVENT = "capture-notice";

export const CAPTURE_NOTICE_REASONS = [
  "paused",
  "ignoredApp",
  "sensitiveContent",
  "clipboardUnstable",
  "unsupportedContent",
  "storageUnavailable",
  "saveFailed",
] as const;

export type CaptureNoticeReason = (typeof CAPTURE_NOTICE_REASONS)[number];

export interface CaptureNoticePayload {
  reason: CaptureNoticeReason;
}

export type CaptureNoticeTone = "warning" | "error";

const REASON_SET: ReadonlySet<string> = new Set(CAPTURE_NOTICE_REASONS);

export function isCaptureNoticeReason(value: unknown): value is CaptureNoticeReason {
  return typeof value === "string" && REASON_SET.has(value);
}

/** Validates an untrusted event payload; malformed payloads are ignored. */
export function parseCaptureNoticePayload(payload: unknown): CaptureNoticePayload | null {
  if (!payload || typeof payload !== "object") return null;
  const reason = (payload as { reason?: unknown }).reason;
  return isCaptureNoticeReason(reason) ? { reason } : null;
}

const MESSAGE_KEYS: Record<CaptureNoticeReason, string> = {
  paused: "captureNotice.paused",
  ignoredApp: "captureNotice.ignoredApp",
  sensitiveContent: "captureNotice.sensitiveContent",
  clipboardUnstable: "captureNotice.clipboardUnstable",
  unsupportedContent: "captureNotice.unsupportedContent",
  storageUnavailable: "captureNotice.storageUnavailable",
  saveFailed: "captureNotice.saveFailed",
};

export function captureNoticeMessageKey(reason: CaptureNoticeReason): string {
  return MESSAGE_KEYS[reason];
}

const SETTINGS_SECTIONS: Record<CaptureNoticeReason, SettingsSection> = {
  paused: "capture_privacy",
  ignoredApp: "capture_privacy",
  sensitiveContent: "capture_privacy",
  clipboardUnstable: "capture",
  unsupportedContent: "capture",
  storageUnavailable: "storage_paths",
  saveFailed: "storage_paths",
};

export function captureNoticeSettingsSection(reason: CaptureNoticeReason): SettingsSection {
  return SETTINGS_SECTIONS[reason];
}

export function captureNoticeTone(reason: CaptureNoticeReason): CaptureNoticeTone {
  return reason === "storageUnavailable" || reason === "saveFailed" ? "error" : "warning";
}

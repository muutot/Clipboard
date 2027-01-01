// Contract for the worker's lightweight `capture-notice` event. The payload
// carries only a reason key (plus an optional sensitive-rule category): never
// captured text, source app names or raw backend errors. The main route
// renders a dismissible inline strip and can jump to the settings section that
// controls the reason.

import type { SettingsSection } from "#lib/settings-navigation.ts";

export const CAPTURE_NOTICE_EVENT = "capture-notice";

export const CAPTURE_NOTICE_REASONS = [
  "paused",
  "skippedOnce",
  "ignoredApp",
  "sensitiveContent",
  "clipboardUnstable",
  "unsupportedContent",
  "storageUnavailable",
  "saveFailed",
] as const;

export type CaptureNoticeReason = (typeof CAPTURE_NOTICE_REASONS)[number];

export const SENSITIVE_CONTENT_KINDS = [
  "cardNumber",
  "apiKey",
  "jwt",
  "privateKey",
  "credential",
  "ssn",
  "customPattern",
] as const;

export type SensitiveContentKind = (typeof SENSITIVE_CONTENT_KINDS)[number];

export interface CaptureNoticePayload {
  reason: CaptureNoticeReason;
  sensitiveKind?: SensitiveContentKind;
}

export type CaptureNoticeTone = "warning" | "error";

const REASON_SET: ReadonlySet<string> = new Set(CAPTURE_NOTICE_REASONS);
const SENSITIVE_KIND_SET: ReadonlySet<string> = new Set(SENSITIVE_CONTENT_KINDS);

export function isCaptureNoticeReason(value: unknown): value is CaptureNoticeReason {
  return typeof value === "string" && REASON_SET.has(value);
}

export function isSensitiveContentKind(value: unknown): value is SensitiveContentKind {
  return typeof value === "string" && SENSITIVE_KIND_SET.has(value);
}

/** Validates an untrusted event payload; malformed payloads are ignored. */
export function parseCaptureNoticePayload(payload: unknown): CaptureNoticePayload | null {
  if (!payload || typeof payload !== "object") return null;
  const { reason, sensitiveKind } = payload as {
    reason?: unknown;
    sensitiveKind?: unknown;
  };
  if (!isCaptureNoticeReason(reason)) return null;
  if (reason === "sensitiveContent" && isSensitiveContentKind(sensitiveKind)) {
    return { reason, sensitiveKind };
  }
  return { reason };
}

const MESSAGE_KEYS: Record<CaptureNoticeReason, string> = {
  paused: "captureNotice.paused",
  skippedOnce: "captureNotice.skippedOnce",
  ignoredApp: "captureNotice.ignoredApp",
  sensitiveContent: "captureNotice.sensitiveContent",
  clipboardUnstable: "captureNotice.clipboardUnstable",
  unsupportedContent: "captureNotice.unsupportedContent",
  storageUnavailable: "captureNotice.storageUnavailable",
  saveFailed: "captureNotice.saveFailed",
};

const SENSITIVE_MESSAGE_KEYS: Record<SensitiveContentKind, string> = {
  cardNumber: "captureNotice.sensitiveCardNumber",
  apiKey: "captureNotice.sensitiveApiKey",
  jwt: "captureNotice.sensitiveJwt",
  privateKey: "captureNotice.sensitivePrivateKey",
  credential: "captureNotice.sensitiveCredential",
  ssn: "captureNotice.sensitiveSsn",
  customPattern: "captureNotice.sensitiveCustomPattern",
};

export function captureNoticeMessageKey(
  reason: CaptureNoticeReason,
  sensitiveKind?: SensitiveContentKind,
): string {
  if (reason === "sensitiveContent" && sensitiveKind) {
    return SENSITIVE_MESSAGE_KEYS[sensitiveKind];
  }
  return MESSAGE_KEYS[reason];
}

const SETTINGS_SECTIONS: Record<CaptureNoticeReason, SettingsSection> = {
  paused: "capture_privacy",
  skippedOnce: "capture_privacy",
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

import { describe, expect, it } from "vitest";
import en from "../i18n/locales/en";
import zhCN from "../i18n/locales/zh-CN";
import zhTW from "../i18n/locales/zh-TW";
import { resolvePath } from "../i18n/index.ts";
import { isSettingsSection } from "#lib/settings-navigation.ts";
import {
  CAPTURE_NOTICE_EVENT,
  CAPTURE_NOTICE_REASONS,
  SENSITIVE_CONTENT_KINDS,
  captureNoticeMessageKey,
  captureNoticeSettingsSection,
  captureNoticeTone,
  isCaptureNoticeReason,
  isSensitiveContentKind,
  parseCaptureNoticePayload,
} from "./capture-notice.ts";

describe("capture-notice contract", () => {
  it("accepts only known reason payloads", () => {
    expect(CAPTURE_NOTICE_EVENT).toBe("capture-notice");
    for (const reason of CAPTURE_NOTICE_REASONS) {
      expect(parseCaptureNoticePayload({ reason })).toEqual({ reason });
      expect(isCaptureNoticeReason(reason)).toBe(true);
    }
    expect(parseCaptureNoticePayload(null)).toBeNull();
    expect(parseCaptureNoticePayload("paused")).toBeNull();
    expect(parseCaptureNoticePayload({ reason: "unknown" })).toBeNull();
    expect(parseCaptureNoticePayload({ reason: "paused", text: "secret" })).toEqual({
      reason: "paused",
    });
  });

  it("accepts a known sensitive-rule category only on sensitive-content notices", () => {
    for (const sensitiveKind of SENSITIVE_CONTENT_KINDS) {
      expect(isSensitiveContentKind(sensitiveKind)).toBe(true);
      expect(parseCaptureNoticePayload({ reason: "sensitiveContent", sensitiveKind })).toEqual({
        reason: "sensitiveContent",
        sensitiveKind,
      });
    }
    expect(
      parseCaptureNoticePayload({ reason: "sensitiveContent", sensitiveKind: "unknown" }),
    ).toEqual({ reason: "sensitiveContent" });
    expect(parseCaptureNoticePayload({ reason: "paused", sensitiveKind: "cardNumber" })).toEqual({
      reason: "paused",
    });
    expect(isSensitiveContentKind("unknown")).toBe(false);
  });

  it("maps every reason and sensitive kind to a resolvable message", () => {
    for (const reason of CAPTURE_NOTICE_REASONS) {
      const key = captureNoticeMessageKey(reason);
      for (const locale of [en, zhCN, zhTW]) {
        expect(resolvePath(locale, key)).not.toBe(key);
      }
      expect(isSettingsSection(captureNoticeSettingsSection(reason))).toBe(true);
    }
    for (const sensitiveKind of SENSITIVE_CONTENT_KINDS) {
      const key = captureNoticeMessageKey("sensitiveContent", sensitiveKind);
      for (const locale of [en, zhCN, zhTW]) {
        expect(resolvePath(locale, key)).not.toBe(key);
      }
    }
    expect(captureNoticeMessageKey("sensitiveContent")).toBe("captureNotice.sensitiveContent");
  });

  it("uses danger tone for storage and save failures", () => {
    expect(captureNoticeTone("paused")).toBe("warning");
    expect(captureNoticeTone("skippedOnce")).toBe("warning");
    expect(captureNoticeTone("sensitiveContent")).toBe("warning");
    expect(captureNoticeTone("storageUnavailable")).toBe("error");
    expect(captureNoticeTone("saveFailed")).toBe("error");
  });

  it("routes privacy skips to capture privacy and storage failures to paths", () => {
    expect(captureNoticeSettingsSection("paused")).toBe("capture_privacy");
    expect(captureNoticeSettingsSection("skippedOnce")).toBe("capture_privacy");
    expect(captureNoticeSettingsSection("ignoredApp")).toBe("capture_privacy");
    expect(captureNoticeSettingsSection("sensitiveContent")).toBe("capture_privacy");
    expect(captureNoticeSettingsSection("clipboardUnstable")).toBe("capture");
    expect(captureNoticeSettingsSection("unsupportedContent")).toBe("capture");
    expect(captureNoticeSettingsSection("storageUnavailable")).toBe("storage_paths");
    expect(captureNoticeSettingsSection("saveFailed")).toBe("storage_paths");
  });
});

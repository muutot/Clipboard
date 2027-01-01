import { expect, it } from "vitest";
import { isLocalOnlyBlockedError } from "./capture.ts";

it.each([
  "update check is disabled: local-only mode is on",
  "release notes are unavailable: local-only mode is on",
  "network access is disabled by local-only privacy mode",
  "local-only mode is on: downloading OCR models requires network access; turn it off in Settings -> Privacy",
  "本地模式已开启：下载 OCR 模型需要访问网络，请先在隐私设置中关闭“仅本地模式”",
])("recognizes the local-only backend error %s", (message) => {
  expect(isLocalOnlyBlockedError(new Error(message))).toBe(true);
  expect(isLocalOnlyBlockedError(message)).toBe(true);
});

it("does not treat unrelated network failures as local-only blocks", () => {
  expect(isLocalOnlyBlockedError(new Error("request timed out"))).toBe(false);
  expect(isLocalOnlyBlockedError(null)).toBe(false);
  expect(isLocalOnlyBlockedError(undefined)).toBe(false);
});

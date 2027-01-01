import { describe, expect, it } from "vitest";
import {
  COLOR_RE,
  detectQuickActions,
  extractColors,
  extractVerificationCodes,
  quickActionKind,
  quickActionLabelKind,
} from "./patterns";
import type { QuickAction } from "#lib/services/clipboard.ts";

function action(overrides: Partial<QuickAction> & { payload: string }): QuickAction {
  return { label: "action", actionType: "open", ...overrides };
}

describe("COLOR_RE", () => {
  it("matches shorthand, 6-digit, and 8-digit HEX colors", () => {
    expect(extractColors("#f00 accent #ff0000 bold #ff000080 alpha")).toEqual([
      "#f00",
      "#ff0000",
      "#ff000080",
    ]);
    // A 7-digit run is not a color and must not be truncated into one.
    expect([..."#abcdefg".matchAll(COLOR_RE)]).toEqual([]);
  });
});

describe("quickActionLabelKind", () => {
  it("prefers the backend label kind", () => {
    expect(quickActionLabelKind(action({ payload: "anything", labelKind: "amount" }))).toBe(
      "amount",
    );
    expect(quickActionLabelKind(action({ payload: "anything", labelKind: "ip" }))).toBe("ip");
    expect(quickActionLabelKind(action({ payload: "123456", labelKind: "otp" }))).toBe("otp");
  });

  it("classifies open and date actions from their type or scheme", () => {
    expect(quickActionLabelKind(action({ payload: "mailto:a@b.com" }))).toBe("email");
    expect(quickActionLabelKind(action({ payload: "tel:+123" }))).toBe("phone");
    expect(quickActionLabelKind(action({ payload: "https://example.com" }))).toBe("url");
    expect(quickActionLabelKind(action({ payload: "2026-09-11", actionType: "viewDate" }))).toBe(
      "date",
    );
  });

  it("splits copy actions into color, ip, and amount buckets", () => {
    for (const payload of [
      "#ff0000",
      "#f00",
      "#ff000080",
      "rgb(255, 0, 0)",
      "hsla(0, 0%, 0%, 1)",
    ]) {
      expect(quickActionLabelKind(action({ payload, actionType: "copy" }))).toBe("color");
    }
    for (const payload of ["192.168.1.1", "2001:db8:85a3:0000:0000:8a2e:0370:7334"]) {
      expect(quickActionLabelKind(action({ payload, actionType: "copy" }))).toBe("ip");
    }
    expect(quickActionLabelKind(action({ payload: "$1,234.56", actionType: "copy" }))).toBe(
      "amount",
    );
  });
});

describe("quickActionKind", () => {
  it("prefers the backend-provided kind", () => {
    expect(quickActionKind(action({ payload: "anything", kind: "phone" }))).toBe("phone");
    expect(
      quickActionKind(action({ payload: "https://x", actionType: "open", kind: "color" })),
    ).toBe("color");
    expect(
      quickActionKind(action({ payload: "123456", actionType: "copy", labelKind: "otp" })),
    ).toBe("otp");
  });

  it("derives the kind from the action type and payload", () => {
    expect(quickActionKind(action({ payload: "2026-09-11", actionType: "viewDate" }))).toBe("date");
    expect(quickActionKind(action({ payload: "mailto:a@b.com" }))).toBe("email");
    expect(quickActionKind(action({ payload: "tel:+123" }))).toBe("phone");
    expect(quickActionKind(action({ payload: "https://example.com" }))).toBe("url");
    expect(quickActionKind(action({ payload: "http://example.com" }))).toBe("url");
    expect(quickActionKind(action({ payload: "#ff0000", actionType: "copy" }))).toBe("color");
  });

  it("falls back to copy for unknown payloads", () => {
    expect(quickActionKind(action({ payload: "plain text" }))).toBe("copy");
    expect(quickActionKind(action({ payload: "ftp://example.com" }))).toBe("copy");
    expect(quickActionKind(action({ payload: "#ff0000", actionType: "open" }))).toBe("copy");
    expect(quickActionKind(action({ payload: "#12345", actionType: "copy" }))).toBe("copy");
    expect(quickActionKind(action({ payload: "#1234567", actionType: "copy" }))).toBe("copy");
  });

  it("detects 4/8-digit HEX colors in firstOnly mode", () => {
    const actions = detectQuickActions("paint #ff000080 now", true);
    expect(actions.find((entry) => entry.kind === "color")?.payload).toBe("#ff000080");
  });

  it("skips invalid date candidates instead of abandoning the scan (firstOnly)", () => {
    // 13/45/2024 parses under neither d/m/y reading; findFirstDate must keep
    // scanning and find the valid 15/6/2024 instead of returning nothing.
    const actions = detectQuickActions("13/45/2024 x 15/6/2024", true);
    const dateAction = actions.find((entry) => entry.kind === "date");
    expect(dateAction?.payload).toBe("2024-06-15");
  });

  it("keeps scanning y/m/d matches after an invalid one (firstOnly)", () => {
    // 9999-99-99 matches the y/m/d shape but fails calendar validation;
    // findFirstDate must continue to the valid 2024-05-01.
    const actions = detectQuickActions("9999-99-99 and 2024-05-01", true);
    const dateAction = actions.find((entry) => entry.kind === "date");
    expect(dateAction?.payload).toBe("2024-05-01");
  });

  it("strips trailing sentence punctuation from URLs (firstOnly)", () => {
    // Sentence punctuation glued to the address is not part of it, in both
    // half-width and full-width (CJK) forms.
    for (const [text, expected] of [
      ["visit https://example.com/a, thanks", "https://example.com/a"],
      ["visit https://example.com/a. done", "https://example.com/a"],
      ["visit https://example.com/a。好的", "https://example.com/a"],
      ["visit（https://example.com/a）好吗", "https://example.com/a"],
    ] as const) {
      const actions = detectQuickActions(text, true);
      const urlAction = actions.find((entry) => entry.kind === "url");
      expect(urlAction?.payload).toBe(expected);
    }
    // Legitimate trailing path punctuation survives: dots inside the URL
    // body (e.g. file extensions) are not touched.
    const keep = detectQuickActions("open https://example.com/a.b.c", true);
    expect(keep.find((entry) => entry.kind === "url")?.payload).toBe("https://example.com/a.b.c");
  });
});

describe("extractVerificationCodes", () => {
  it("detects verification codes only in high-confidence keyword contexts", () => {
    for (const [text, expected] of [
      ["Your verification code is 123456.", ["123456"]],
      ["【示例】验证码：G-123456，5分钟内有效", ["G-123456"]],
      ["123456是您的验证码", ["123456"]],
      ["Use 482913 as your security code", ["482913"]],
      ["123456 is your OTP", ["123456"]],
      ["G-123456 is your Google verification code", ["G-123456"]],
      ["OTP: 654321", ["654321"]],
      ["the code is 246810", ["246810"]],
      ["您的动态码为：135790", ["135790"]],
    ] as const) {
      expect(extractVerificationCodes(text), text).toEqual([...expected]);
    }
  });

  it("rejects low-confidence lookalikes", () => {
    for (const text of [
      "zip code 12345",
      "postal code: 123456",
      "promo code SAVE20",
      "error code 500",
      "your verification code is required",
      "验证码已发送，请查收",
      "Your verification code: 2024-01-15",
      "hotpot 123456",
      "your code is abcd",
      "Your verification code is not 123456",
      "123456 is not your verification code",
      "123456 is your old verification code",
      "Your old verification code is 123456",
      "这不是验证码 123456",
      "Order 123456 verification code",
      "Your verification code is 123456789",
    ]) {
      expect(extractVerificationCodes(text), text).toEqual([]);
    }
  });

  it("deduplicates repeated values", () => {
    expect(extractVerificationCodes("Your code is 123456. 123456 is your code.")).toEqual([
      "123456",
    ]);
  });

  it("surfaces verification codes as copy actions in firstOnly and full modes", () => {
    const text = "Your verification code is 123456. Color #ff4655.";
    for (const actions of [detectQuickActions(text, true), detectQuickActions(text)]) {
      expect(actions.find((entry) => entry.kind === "otp")).toMatchObject({
        actionType: "copy",
        payload: "123456",
        labelKind: "otp",
        displayValue: "123456",
      });
    }
  });
});

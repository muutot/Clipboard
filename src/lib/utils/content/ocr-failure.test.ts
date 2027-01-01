import { expect, it } from "vitest";
import { ocrFailureKey, ocrFailureReason } from "./ocr-failure";

it("maps known backend OCR failure strings to localized reason keys", () => {
  expect(ocrFailureKey("no OCR engine configured — install tesseract")).toBe(
    "detail.ocrReasonNoEngine",
  );
  expect(ocrFailureKey("OCR engine unavailable")).toBe("detail.ocrReasonNoEngine");
  expect(ocrFailureKey("Model files are not installed")).toBe("detail.ocrReasonModelMissing");
  expect(ocrFailureKey("tesseract is not available")).toBe("detail.ocrReasonTesseractUnavailable");
  expect(ocrFailureKey("failed to run tesseract: exit status 1")).toBe(
    "detail.ocrReasonTesseractUnavailable",
  );
  expect(ocrFailureKey("image file not found")).toBe("detail.ocrReasonImageUnreadable");
  expect(ocrFailureKey("failed to load image")).toBe("detail.ocrReasonImageUnreadable");
  expect(ocrFailureKey("OCR timed out after 30s")).toBe("detail.ocrReasonTimeout");
  expect(ocrFailureKey("OCR returned no text")).toBe("detail.ocrReasonNoText");
  expect(ocrFailureKey("ocr returned empty text")).toBe("detail.ocrReasonNoText");
});

it("returns null for empty or unknown errors", () => {
  expect(ocrFailureKey(undefined)).toBeNull();
  expect(ocrFailureKey(null)).toBeNull();
  expect(ocrFailureKey("")).toBeNull();
  expect(ocrFailureKey("unexpected native crash")).toBeNull();
});

it("falls back to the generic OCR failure message for unknown errors", () => {
  const t = (key: string) => `t:${key}`;
  expect(ocrFailureReason("model files are not installed", t)).toBe(
    "t:detail.ocrReasonModelMissing",
  );
  expect(ocrFailureReason("unexpected native crash", t)).toBe("t:detail.ocrFailed");
  expect(ocrFailureReason(undefined, t)).toBe("t:detail.ocrFailed");
});

/** Translate lookup matching `resolvePath($messages, path, params)`. */
export type OcrTranslate = (path: string, params?: Record<string, string | number>) => string;

/**
 * Map known backend OCR failure strings to localized `detail.ocrReason*` keys.
 * Unknown errors return null so callers can keep the raw message for diagnostics.
 */
export function ocrFailureKey(error: string | null | undefined): string | null {
  const raw = (error ?? "").toLowerCase();
  if (!raw) return null;
  if (raw.includes("no ocr engine configured") || raw.includes("ocr engine unavailable")) {
    return "detail.ocrReasonNoEngine";
  }
  if (raw.includes("model files are not installed")) return "detail.ocrReasonModelMissing";
  if (raw.includes("tesseract is not available") || raw.includes("failed to run tesseract")) {
    return "detail.ocrReasonTesseractUnavailable";
  }
  if (
    raw.includes("image file not found") ||
    raw.includes("failed to load image") ||
    raw.includes("failed to open image")
  ) {
    return "detail.ocrReasonImageUnreadable";
  }
  if (raw.includes("timed out")) return "detail.ocrReasonTimeout";
  if (
    raw.includes("ocr returned no text") ||
    raw.includes("ocr returned empty text") ||
    raw.includes("ocr returned no results")
  ) {
    return "detail.ocrReasonNoText";
  }
  return null;
}

export function ocrFailureReason(error: string | null | undefined, t: OcrTranslate): string {
  const key = ocrFailureKey(error);
  return key ? t(key) : t("detail.ocrFailed");
}

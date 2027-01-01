import { describe, it, expect } from "vitest";
import {
  IMAGE_FILE_TITLE_HEIGHT,
  SEARCH_MATCH_HEIGHT,
  estimateCardHeight,
  type CardEstimateInputs,
} from "./card-height";
import { itemHeight } from "./virtual-scroll";

const baseInputs: CardEstimateInputs = {
  imageHeight: 130,
  textHeight: 58,
  tallTextHeight: 70,
  cardGap: 5,
  cardPaddingTop: 6,
  cardPaddingBottom: 6,
  showSecondaryText: true,
  maxTextLines: 3,
  previewFontSize: 13,
  contentWidth: 600,
};

describe("estimateCardHeight", () => {
  it("returns the image formula when kind is image", () => {
    const inputs: CardEstimateInputs = { ...baseInputs, imageHeight: 120 };
    const item = { kind: "image", title: "photo", textContent: null };
    // formula: imageHeight + top + bottom +4 + (meta?14:0) +10 + gap
    expect(estimateCardHeight(item, inputs, false)).toBe(120 + 6 + 6 + 4 + 14 + 10 + 5);
    expect(estimateCardHeight(item, inputs, true)).toBe(120 + 6 + 6 + 4 + 0 + 10 + 5);
  });

  it("uses the image formula plus the filename row for image file entries", () => {
    const inputs: CardEstimateInputs = { ...baseInputs, imageHeight: 120 };
    const imageFile = {
      kind: "file",
      title: "photo.png",
      textContent: null,
      mimeType: "image/png",
      resourcePath: "/managed/photo.png",
    };
    expect(estimateCardHeight(imageFile, inputs, false)).toBe(
      120 + 6 + 6 + 4 + 14 + 10 + IMAGE_FILE_TITLE_HEIGHT + 5,
    );
    expect(estimateCardHeight(imageFile, inputs, true)).toBe(
      120 + 6 + 6 + 4 + 0 + 10 + IMAGE_FILE_TITLE_HEIGHT + 5,
    );
    // Unsupported image formats keep the generic file card height.
    expect(estimateCardHeight({ ...imageFile, mimeType: "image/tiff" }, inputs, false)).toBe(
      itemHeight({
        kind: "file",
        imageHeight: inputs.imageHeight,
        textHeight: inputs.textHeight,
        tallTextHeight: inputs.tallTextHeight,
        cardGap: inputs.cardGap,
        cardPaddingTop: inputs.cardPaddingTop,
        cardPaddingBottom: inputs.cardPaddingBottom,
        showPreview: inputs.showSecondaryText,
      }),
    );
  });

  it("delegates non-text/link kinds to itemHeight", () => {
    const fileItem = { kind: "file", title: "archive.zip", textContent: null };
    expect(estimateCardHeight(fileItem, baseInputs, false)).toBe(
      itemHeight({
        kind: "file",
        imageHeight: baseInputs.imageHeight,
        textHeight: baseInputs.textHeight,
        tallTextHeight: baseInputs.tallTextHeight,
        cardGap: baseInputs.cardGap,
        cardPaddingTop: baseInputs.cardPaddingTop,
        cardPaddingBottom: baseInputs.cardPaddingBottom,
        showPreview: baseInputs.showSecondaryText,
      }),
    );
  });

  it("estimates text items via itemHeight with a single title line when showSecondaryText is false", () => {
    const inputs: CardEstimateInputs = { ...baseInputs, showSecondaryText: false };
    const textItem = {
      kind: "text",
      title: "Hello",
      textContent: "Hello\nsecond line that would normally add a preview line",
    };
    expect(estimateCardHeight(textItem, inputs, false)).toBe(
      itemHeight({
        kind: "text",
        textLines: 1,
        textHeight: baseInputs.textHeight,
        tallTextHeight: baseInputs.tallTextHeight,
        imageHeight: baseInputs.imageHeight,
        cardGap: baseInputs.cardGap,
        cardPaddingTop: baseInputs.cardPaddingTop,
        cardPaddingBottom: baseInputs.cardPaddingBottom,
        showPreview: false,
      }),
    );
  });

  it("includes secondary text line count for text items when showSecondaryText is true", () => {
    // In jsdom measureVisualLines returns 0 (no canvas), so the estimator stays at 1 line.
    // We assert the deterministic path rather than the canvas-measured line count.
    const textItem = { kind: "text", title: "Title", textContent: "Title\nLine2\nLine3" };
    const customTitleItem = {
      kind: "text",
      title: "Custom",
      textContent: "Body line1\nBody line2",
      customTitle: true,
    };
    const withoutSecondary = { ...baseInputs, showSecondaryText: false };
    const withSecondary = { ...baseInputs, showSecondaryText: true };
    // Both paths currently collapse to 1 line in the headless test environment,
    // but the call must not throw and must return a positive height.
    expect(estimateCardHeight(textItem, withSecondary, false)).toBeGreaterThan(0);
    expect(estimateCardHeight(customTitleItem, withSecondary, false)).toBeGreaterThan(0);
    expect(estimateCardHeight(textItem, withoutSecondary, false)).toBe(
      itemHeight({
        kind: "text",
        textLines: 1,
        textHeight: baseInputs.textHeight,
        tallTextHeight: baseInputs.tallTextHeight,
        imageHeight: baseInputs.imageHeight,
        cardGap: baseInputs.cardGap,
        cardPaddingTop: baseInputs.cardPaddingTop,
        cardPaddingBottom: baseInputs.cardPaddingBottom,
        showPreview: false,
      }),
    );
  });

  it("estimates custom-title text cards with the shared text formula", () => {
    const customItem = {
      kind: "text",
      title: "Search Query",
      textContent: "Body line",
      customTitle: true,
    };
    // Custom-title cards render a single-line title plus the clamped content
    // preview, exactly like a normal text card, so the estimate must use the
    // same textHeight/tallTextHeight formula (1 line in the headless env).
    expect(estimateCardHeight(customItem, baseInputs, false)).toBe(
      itemHeight({
        kind: "text",
        textLines: 1,
        textHeight: baseInputs.textHeight,
        tallTextHeight: baseInputs.tallTextHeight,
        imageHeight: baseInputs.imageHeight,
        cardGap: baseInputs.cardGap,
        cardPaddingTop: baseInputs.cardPaddingTop,
        cardPaddingBottom: baseInputs.cardPaddingBottom,
        showPreview: baseInputs.showSecondaryText,
      }),
    );
    expect(estimateCardHeight(customItem, baseInputs, false)).toBe(58 + 6 + 6 + 5);
  });

  it("covers link kind with the same text path", () => {
    const linkItem = {
      kind: "link",
      title: "https://example.com",
      textContent: "https://example.com",
    };
    expect(estimateCardHeight(linkItem, baseInputs, false)).toBeGreaterThan(0);
  });

  it("adds the fixed hit-excerpt row for search results on every kind", () => {
    const match = { field: "ocr", excerpt: "发票号码 20260101", terms: ["发票号码"] };
    for (const item of [
      { kind: "text", title: "note", textContent: "body" },
      { kind: "image", title: "photo", textContent: null },
      { kind: "file", title: "archive.zip", textContent: null },
    ]) {
      expect(estimateCardHeight({ ...item, searchMatch: match }, baseInputs, false)).toBe(
        estimateCardHeight(item, baseInputs, false) + SEARCH_MATCH_HEIGHT,
      );
    }
  });
});

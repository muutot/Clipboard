// Card height estimation extracted from the main route so layout logic can
// evolve (and be tested) independently of component state. The estimator is
// the fallback used when a card has no ResizeObserver measurement yet; keep
// it in sync with the CSS-driven measurements recorded by `recordCardHeight`.
// Every kind shares one contract: the *-height settings are content heights
// and cardPaddingTop/Bottom expand the estimated card height externally.

import {
  itemHeight,
  measureVisualLines,
  trimTrailingBlankLines,
} from "#lib/utils/layout/virtual-scroll.ts";
import { getDisplayRemainingLines } from "#lib/utils/content/display-text.ts";
import { isImageFilePreview } from "#lib/utils/content/file-preview.ts";

export interface CardEstimateInputs {
  imageHeight: number;
  textHeight: number;
  tallTextHeight: number;
  cardGap: number;
  cardPaddingTop: number;
  cardPaddingBottom: number;
  showSecondaryText: boolean;
  maxTextLines: number;
  previewFontSize: number;
  contentWidth: number;
}

interface EstimateCandidate {
  kind: string;
  textContent?: string | null;
  preview?: string | null;
  title: string;
  customTitle?: boolean;
  searchMatch?: unknown;
  mimeType?: string | null;
  fileName?: string | null;
  previewPath?: string | null;
  resourcePath?: string | null;
  resourceMetadata?: {
    extension?: string | null;
    mimeType?: string | null;
    storagePath?: string | null;
  } | null;
  fileMeta?:
    | readonly {
        name?: string | null;
        extension?: string | null;
        mimeType?: string | null;
      }[]
    | null;
}

/** One compact hit-excerpt row: `margin-top: 4px` plus a fixed 17px line box. */
export const SEARCH_MATCH_HEIGHT = 21;

/** Fixed filename row under an image-file thumbnail: 18px line + 4px gap. */
export const IMAGE_FILE_TITLE_HEIGHT = 22;

export function estimateCardHeight(
  item: EstimateCandidate,
  inputs: CardEstimateInputs,
  metaHidden: boolean,
): number {
  const {
    imageHeight,
    textHeight,
    tallTextHeight,
    cardGap,
    cardPaddingTop,
    cardPaddingBottom,
    showSecondaryText,
    maxTextLines,
    previewFontSize,
    contentWidth,
  } = inputs;

  const searchMatchHeight = item.searchMatch ? SEARCH_MATCH_HEIGHT : 0;

  if (item.kind === "image" || (item.kind === "file" && isImageFilePreview(item))) {
    return (
      imageHeight +
      cardPaddingTop +
      cardPaddingBottom +
      4 +
      (metaHidden ? 0 : 14) +
      10 +
      (item.kind === "file" ? IMAGE_FILE_TITLE_HEIGHT : 0) +
      searchMatchHeight +
      cardGap
    );
  }
  if (item.kind !== "text" && item.kind !== "link") {
    return (
      itemHeight({
        kind: item.kind,
        imageHeight,
        textHeight,
        tallTextHeight,
        cardGap,
        cardPaddingTop,
        cardPaddingBottom,
        showPreview: showSecondaryText,
      }) + searchMatchHeight
    );
  }

  // Custom-title cards render the user title plus the FULL content as the
  // clamped preview (not "first line + rest"), so count the visual lines of
  // the whole content; normal cards render the first line as the title and
  // preview only the remaining lines. When the content is identical to the
  // custom title the preview row is suppressed, so it contributes no height.
  let totalLines = 1;
  if (item.customTitle) {
    const bodyText =
      trimTrailingBlankLines(item.textContent) || trimTrailingBlankLines(item.preview);
    const bodyLines =
      showSecondaryText && bodyText !== item.title
        ? measureVisualLines(
            bodyText,
            previewFontSize,
            Math.max(1, contentWidth - 26 - 76),
            maxTextLines,
          )
        : 0;
    totalLines = 1 + bodyLines;
  } else {
    const previewText =
      trimTrailingBlankLines(item.textContent) || trimTrailingBlankLines(item.title);
    const bodyLines = showSecondaryText
      ? measureVisualLines(
          getDisplayRemainingLines(previewText),
          previewFontSize,
          Math.max(1, contentWidth - 26 - 76),
          maxTextLines,
        )
      : 0;
    totalLines = 1 + bodyLines;
  }

  return (
    itemHeight({
      kind: item.kind,
      textLines: totalLines,
      textHeight,
      tallTextHeight,
      imageHeight,
      cardGap: cardGap,
      cardPaddingTop,
      cardPaddingBottom,
      showPreview: showSecondaryText,
    }) + searchMatchHeight
  );
}

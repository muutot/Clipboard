import type { IconName } from "#lib/types/clipboard.ts";

/** Text transforms exposed through card/detail menus and the backend command. */
export type TextTransformOperation =
  | "trimWhitespace"
  | "stripUrlTrackingParams"
  | "stripHtml"
  | "stripMarkdown"
  | "removeBlankLines"
  | "sortLines"
  | "dedupeLines"
  | "jsonFormat"
  | "jsonCompact"
  | "timestamp"
  | "base64Encode"
  | "base64Decode"
  | "urlEncode"
  | "urlDecode"
  | "toUpperCase"
  | "toLowerCase"
  | "stripWhitespace"
  | "stripNewlines"
  | "collapseWhitespace"
  | "md5"
  | "sha256"
  | "sha512";

export interface TextTransformAction {
  readonly operation: TextTransformOperation;
  readonly labelKey: string;
  readonly icon: IconName;
}

export const PRIMARY_TEXT_TRANSFORM_ACTIONS: readonly TextTransformAction[] = [
  {
    operation: "trimWhitespace",
    labelKey: "card.transformTrimWhitespace",
    icon: "type",
  },
  {
    operation: "stripUrlTrackingParams",
    labelKey: "card.transformStripUrlTrackingParams",
    icon: "link",
  },
  {
    operation: "stripHtml",
    labelKey: "card.transformStripHtml",
    icon: "code",
  },
  {
    operation: "stripMarkdown",
    labelKey: "card.transformStripMarkdown",
    icon: "type",
  },
  {
    operation: "removeBlankLines",
    labelKey: "card.transformRemoveBlankLines",
    icon: "filter",
  },
  {
    operation: "sortLines",
    labelKey: "card.transformSortLines",
    icon: "arrow-down",
  },
  {
    operation: "dedupeLines",
    labelKey: "card.transformDedupeLines",
    icon: "layers",
  },
  {
    operation: "jsonFormat",
    labelKey: "card.transformJsonFormat",
    icon: "code",
  },
  {
    operation: "jsonCompact",
    labelKey: "card.transformJsonCompact",
    icon: "code",
  },
  {
    operation: "timestamp",
    labelKey: "card.transformTimestamp",
    icon: "clock",
  },
  {
    operation: "base64Encode",
    labelKey: "card.transformBase64Encode",
    icon: "upload",
  },
  {
    operation: "base64Decode",
    labelKey: "card.transformBase64Decode",
    icon: "download",
  },
  {
    operation: "urlEncode",
    labelKey: "card.transformUrlEncode",
    icon: "globe",
  },
  {
    operation: "urlDecode",
    labelKey: "card.transformUrlDecode",
    icon: "link",
  },
  {
    operation: "toUpperCase",
    labelKey: "card.transformUpperCase",
    icon: "arrow-up",
  },
  {
    operation: "toLowerCase",
    labelKey: "card.transformLowerCase",
    icon: "arrow-down",
  },
];

export const MORE_TEXT_TRANSFORM_ACTIONS: readonly TextTransformAction[] = [
  {
    operation: "stripWhitespace",
    labelKey: "card.transformStripWhitespace",
    icon: "type",
  },
  {
    operation: "stripNewlines",
    labelKey: "card.transformStripNewlines",
    icon: "arrow-right",
  },
  {
    operation: "collapseWhitespace",
    labelKey: "card.transformCollapseWhitespace",
    icon: "filter",
  },
  {
    operation: "md5",
    labelKey: "card.transformMd5",
    icon: "lock",
  },
  {
    operation: "sha256",
    labelKey: "card.transformSha256",
    icon: "lock",
  },
  {
    operation: "sha512",
    labelKey: "card.transformSha512",
    icon: "lock",
  },
];

export interface TextTransformMenuNode {
  id: string;
  label: string;
  icon: IconName;
  children?: TextTransformMenuNode[];
}

/**
 * Builds the common transforms plus a nested `more` submenu. Leaf ids are
 * prefixed with `prefix` so one context menu can distinguish copy and paste
 * variants of the same operation.
 */
export function buildTextTransformMenu(
  resolve: (key: string) => string,
  prefix: string,
): TextTransformMenuNode[] {
  const leaf = (action: TextTransformAction): TextTransformMenuNode => ({
    id: `${prefix}${action.operation}`,
    label: resolve(action.labelKey),
    icon: action.icon,
  });
  return [
    ...PRIMARY_TEXT_TRANSFORM_ACTIONS.map(leaf),
    {
      id: `more:${prefix}`,
      label: resolve("card.transformMore"),
      icon: "layers",
      children: MORE_TEXT_TRANSFORM_ACTIONS.map(leaf),
    },
  ];
}

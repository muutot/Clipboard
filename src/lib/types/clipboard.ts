export const clipboardKinds = ["text", "link", "image", "file"] as const;

export type ClipboardKind = (typeof clipboardKinds)[number];
export type ClipboardFilter = "all" | ClipboardKind | "favorite" | "deleted";

/** Backend filter payload accepted by `list_clipboard_items`. */
export interface HistoryFilterArgs {
  kind?: ClipboardKind | null;
  favorite?: boolean;
  tag?: string | null;
  sourceApp?: string | null;
  dateFromMs?: number | null;
  dateToMs?: number | null;
  /** Keyset pagination anchor; when set the backend ignores `offset`. */
  cursor?: HistoryCursorPayload | null;
}

/**
 * Keyset pagination anchor: the (last_used_at, id) pair of the
 * last row of the previous page, mirroring the backend's MRU ordering
 * (`last_used_at_ms DESC, id DESC`). Resume strictly after this row. Unlike OFFSET pagination
 * this is immune to rows being promoted between page fetches.
 */
export interface HistoryCursorPayload {
  lastUsedAtMs: number;
  id: string;
}

/** Card action ids shared by the card action row and the context menu. */
export const CARD_ACTION_IDS = [
  "copy",
  "copyPath",
  "copyOcrText",
  "plainpaste",
  "formatpaste",
  "cleanpaste",
  "detail",
  "edit",
  "favorite",
  "delete",
  "restore",
  "addTag",
] as const;
export type CardActionId = (typeof CARD_ACTION_IDS)[number];

export interface ResourceFileMetadata {
  name: string;
  size: number;
  sizeBytes: number;
  extension?: string;
  mimeType?: string;
  storagePath?: string;
  originalPath?: string;
  contentHash?: string;
  copied?: boolean;
  createdAtMs?: number;
  modifiedAtMs?: number;
  accessedAtMs?: number;
  readOnly?: boolean;
  isDirectory?: boolean;
}

export interface ResourceMetadata {
  schemaVersion?: number;
  mimeType?: string;
  extension?: string;
  sizeBytes?: number;
  resourcePath?: string;
  previewPath?: string;
  storagePath?: string;
  originalPath?: string;
  contentHash?: string;
  width?: number;
  height?: number;
  files?: ResourceFileMetadata[];
}

export interface ClipboardItem {
  contentLoaded?: boolean;
  hasHtml?: boolean;
  id: string;
  kind: ClipboardKind;
  title: string;
  preview: string;
  sourceApp: string;
  sourceTone: "red" | "blue" | "violet" | "neutral";
  sizeLabel: string;
  sizeBytes?: number;
  createdAt: number;
  /** Raw reuse timestamp from the backend; drives keyset pagination cursors. */
  lastUsedAtMs?: number | null;
  favorite: boolean;
  deleted?: boolean;
  customTitle?: boolean;
  fileName?: string;
  imageMeta?: {
    width: number;
    height: number;
  };
  fileMeta?: ResourceFileMetadata[];
  resourceMetadata?: ResourceMetadata;
  mimeType?: string;
  ocrText?: string;
  ocrBlocks?: OcrTextBlock[];
  ocrStatus?: OcrRecordStatus | "none";
  ocrError?: string;
  contentHash?: string;
  previewPath?: string | null;
  resourcePath?: string | null;
  textContent?: string | null;
  htmlContent?: string | null;
  rtfContent?: string | null;
  iconPath?: string | null;
  metadataJson?: string | null;
  /** True when capture cut an oversized text record at the configured limit. */
  truncated?: boolean;
  /** Original UTF-8 byte length before capture truncation, when reported. */
  originalSizeBytes?: number;
  tags?: string[];
  /** Web-page attribution written by the capture worker for browser copies. */
  webSource?: WebSourceMetadata;
  /** Present only on search results with content terms: why the row matched. */
  searchMatch?: SearchMatch;
}

export type SearchMatchField = "title" | "text" | "ocr" | "source" | "tag";

/** Backend hit excerpt: matched field, short context, and the parsed terms to highlight. */
export interface SearchMatch {
  field: SearchMatchField;
  excerpt: string;
  terms: string[];
}

/** The `web` blob of the backend `metadata_json` (schema version 2). */
export interface WebSourceMetadata {
  title?: string;
  url?: string;
  domain?: string;
}

/** OCR coordinates are pixels in the original image, even when a thumbnail is displayed. */
export interface OcrTextBlock {
  text: string;
  confidence: number;
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Backend OCR job states; view items add the frontend-only `"none"` sentinel. */
export type OcrRecordStatus = "pending" | "processing" | "completed" | "failed";

/** Result returned by `get_clipboard_item_ocr` (camelCase `OcrResult`). */
export interface OcrItemRecord {
  fullText: string;
  blocks: OcrTextBlock[];
  status: OcrRecordStatus;
  errorMessage: string | null;
}

export type ThemeMode = "system" | "dark" | "light" | "custom";

export interface ThemePreset {
  id: string;
  name: string;
  colors: ThemeColors;
}

export interface ThemeColors {
  bg: string;
  settingsBg: string;
  accent: string;
  textPrimary: string;
  textMuted: string;
  border: string;
  cardBg: string;
  surfaceBg: string;
  statusBarBg: string;
  hoverBg: string;
  inputBg: string;
  textSecondary: string;
  textFaint: string;
  placeholderColor: string;
  borderSubtle: string;
  selectionColor: string;
  successColor: string;
  dangerColor: string;
  warningColor: string;
  scrollbarColor: string;
}

export const DARK_THEME_COLORS: ThemeColors = {
  bg: "#1b1b1b",
  settingsBg: "#1b1b1b",
  accent: "#2576f8",
  textPrimary: "#f5f5f5",
  textMuted: "#999999",
  border: "#3a3a3a",
  cardBg: "#1e1e1e",
  surfaceBg: "#1e1e1e",
  statusBarBg: "#181818",
  hoverBg: "#2c2c2c",
  inputBg: "#1a1a1a",
  textSecondary: "#b2b2b2",
  textFaint: "#909090",
  placeholderColor: "#8a8a8a",
  borderSubtle: "#292929",
  selectionColor: "#4c8dff",
  successColor: "#51b96b",
  dangerColor: "#e85d5d",
  warningColor: "#e2c05d",
  scrollbarColor: "#858585",
};

export const LIGHT_THEME_COLORS: ThemeColors = {
  bg: "#f8f8f9",
  settingsBg: "#f7f8fa",
  accent: "#1a6ae8",
  textPrimary: "#1a1a1a",
  textMuted: "#5c5c5c",
  border: "#cccccc",
  cardBg: "#ffffff",
  surfaceBg: "#ffffff",
  statusBarBg: "#e8e8e8",
  hoverBg: "#e0e0e0",
  inputBg: "#f0f0f0",
  textSecondary: "#444444",
  textFaint: "#6b6b6b",
  placeholderColor: "#6b6b6b",
  borderSubtle: "#dddddd",
  selectionColor: "#1a73e8",
  successColor: "#237233",
  dangerColor: "#bd2828",
  warningColor: "#8a5300",
  scrollbarColor: "#aaaaaa",
};

export const ICON_NAMES = [
  "grid",
  "text",
  "link",
  "image",
  "file",
  "star",
  "trash",
  "restore",
  "settings",
  "pin",
  "help",
  "copy",
  "scissors",
  "download",
  "search",
  "clipboard",
  "keyboard",
  "filter",
  "mail",
  "phone",
  "globe",
  "palette",
  "check",
  "calendar",
  "x",
  "chevron-down",
  "chevron-left",
  "chevron-right",
  "eye",
  "edit",
  "code",
  "bar-chart",
  "sliders",
  "type",
  "copy-plus",
  "info",
  "clock",
  "mime",
  "maximize",
  "window-top",
  "ruler",
  "scan",
  "pause",
  "tag",
  "plus",
  "arrow-up",
  "arrow-down",
  "arrow-left",
  "arrow-right",
  "cloud",
  "upload",
  "lock",
  "layers",
] as const;

export type IconName = (typeof ICON_NAMES)[number];

export type IconColors = Partial<Record<IconName, string>>;

export const DEFAULT_ICON_COLORS: Record<IconName, string> = {
  grid: "#4aa8ff",
  text: "#4aa8ff",
  link: "#2cc3a3",
  image: "#a06bff",
  file: "#f0914a",
  lock: "#8a8f98",
  star: "#e2c05d",
  trash: "#e85d5d",
  restore: "#51b96b",
  settings: "#8a8f98",
  pin: "#e85d5d",
  help: "#4aa8ff",
  copy: "#4aa8ff",
  scissors: "#8a8f98",
  download: "#4aa8ff",
  search: "#4aa8ff",
  clipboard: "#4aa8ff",
  keyboard: "#a06bff",
  filter: "#e2c05d",
  mail: "#4aa8ff",
  phone: "#51b96b",
  globe: "#2cc3a3",
  palette: "#ff6fa8",
  check: "#51b96b",
  calendar: "#4aa8ff",
  x: "#8a8f98",
  "chevron-down": "#8a8f98",
  "chevron-left": "#8a8f98",
  "chevron-right": "#8a8f98",
  eye: "#4aa8ff",
  edit: "#e2c05d",
  code: "#51b96b",
  "bar-chart": "#4aa8ff",
  sliders: "#8a8f98",
  type: "#4aa8ff",
  "copy-plus": "#4aa8ff",
  info: "#4aa8ff",
  clock: "#4aa8ff",
  mime: "#f0914a",
  maximize: "#8a8f98",
  "window-top": "#8a8f98",
  ruler: "#4aa8ff",
  scan: "#51b96b",
  pause: "#e2c05d",
  tag: "#a06bff",
  plus: "#8a8f98",
  "arrow-up": "#8a8f98",
  "arrow-down": "#8a8f98",
  "arrow-left": "#8a8f98",
  "arrow-right": "#8a8f98",
  cloud: "#4aa8ff",
  upload: "#4aa8ff",
  layers: "#4aa8ff",
};

/**
 * Light-scheme overrides for built-in icon colors. The amber family (favorite
 * star and the yellow warning-family icons) is tuned for dark surfaces; its
 * dark-palette `#e2c05d` drops below 3:1 on light surfaces, so light resolves
 * the deeper `#9a6b00` instead. The remaining families keep the shared hex
 * until the color-icon palette is reviewed as a whole.
 */
export const LIGHT_ICON_COLOR_OVERRIDES: Partial<Record<IconName, string>> = {
  star: "#9a6b00",
  filter: "#9a6b00",
  edit: "#9a6b00",
  pause: "#9a6b00",
};

/** Built-in palette color for an icon under the resolved theme scheme. */
export function defaultIconColor(name: IconName, scheme: "light" | "dark"): string {
  return (
    (scheme === "light" ? LIGHT_ICON_COLOR_OVERRIDES[name] : undefined) ?? DEFAULT_ICON_COLORS[name]
  );
}

export type SearchSuggestionMode = "off" | "panel" | "inline";

export type CardActionsDisplay = "hover" | "always";

/** 分组筛选标签的显示方式：图标+文字 | 仅图标 | 仅文字 */
export type GroupDisplayMode = "iconText" | "iconOnly" | "textOnly";

/** 悬浮窗口初始位置：左上/右上/左下/右下/中间 */
export type FloatPanelPosition = "topLeft" | "topRight" | "bottomLeft" | "bottomRight" | "center";

/** 悬浮面板条目点击行为 */
export type FloatPanelClickAction =
  "none" | "copy" | "copyPaste" | "favorite" | "detail" | "delete";

export interface FontSizeSettings {
  base: number;
  secondary: number;
  tiny: number;
  cardTitle: number;
  cardPreview: number;
}

export interface DisplaySettings {
  showSecondaryText: boolean;
  maxTextLines: number;
  pageSize: number;
  searchPageSize: number;
}

/** `"system"` follows the OS locale: zh-Hant/TW/HK/MO → `zh-TW`, other zh → `zh-CN`, anything else → `en`. */
export type Language = "system" | "zh-CN" | "zh-TW" | "en";

export type WindowEffect = "off" | "acrylic" | "mica";

/** Native backdrop effects the running OS can apply (from `get_window_effect_capabilities`). */
export interface WindowEffectCapabilities {
  acrylic: boolean;
  mica: boolean;
}

/** Result of the latest native material application (`window-effect-result` event). */
export interface WindowEffectResult {
  effect: WindowEffect;
  applied: boolean;
  error?: string | null;
}

/** Minimum severity written to the diagnostics log; lower levels are dropped. */
export type LogLevel = "error" | "warn" | "info" | "debug";

/** 界面字体族：mono 等宽（默认）| system 跟随系统 UI 字体 */
export type UiFontFamily = "mono" | "system";

export interface GeneralSettings {
  language: Language;
  /** 界面字体族；代码预览/编辑器始终使用专用等宽字体 */
  uiFontFamily: UiFontFamily;
  fontSizes: FontSizeSettings;
  display: DisplaySettings;
  windowTransparency: number;
  windowEffect: WindowEffect;
  /** 文字是否随窗口不透明度/毛玻璃一并变透明；关闭时文字保持完全不透明 */
  windowOpacityAffectsText: boolean;
  cardPaddingTop: number;
  cardPaddingBottom: number;
  cardGap: number;
  cardTextHeight: number;
  cardTallTextHeight: number;
  cardImageHeight: number;
  searchHeight: number;
  searchFontSize: number;
  cardBorderRadius: number;
  pinCopiedToTop: boolean;
  useRecycleBin: boolean;
  pasteCleaningEnabled: boolean;
  /** 双击条目时直接粘贴（有格式按原格式、纯文本/图片/文件直接粘贴）；关闭则双击打开详情面板 */
  doubleClickPaste: boolean;
  /** 新手导引是否已看完；完成后不再自动弹出，可在常规设置中重新观看 */
  onboardingCompleted: boolean;
  showToastNotifications: boolean;
  rememberWindowPosition: boolean;
  alwaysOnTop: boolean;
  useSystemTitleBar: boolean;
  theme: ThemeMode;
  /** 代码预览/编辑器的语法高亮主题；"auto" 随应用主题选择亮/暗配色 */
  codeTheme: import("#lib/utils/content/code-theme.ts").CodeThemeId;
  customCssEnabled: boolean;
  customCss: string;
  themeColors?: ThemeColors;
  customPresets: ThemePreset[];
  activePresetId?: string;
  imageFullscreenMode: "overlay" | "desktop";
  viewerBackdropOpacity: number;
  /** 悬浮窗口初始位置，默认右下 */
  floatPanelPosition: FloatPanelPosition;
  /** 悬浮面板左/右/中键点击条目行为 */
  floatPanelLeftClick: FloatPanelClickAction;
  floatPanelRightClick: FloatPanelClickAction;
  floatPanelMiddleClick: FloatPanelClickAction;
  searchSuggestionMode: SearchSuggestionMode;
  searchHistoryEnabled: boolean;
  /** 主窗口隐藏或失焦 N 秒后自动清空搜索框；false 表示不清空 */
  clearSearchOnBlur: boolean;
  /** 失焦后清空搜索框的延迟秒数 */
  clearSearchOnBlurSeconds: number;
  /** 搜索框自定义占位文案；空字符串表示使用默认（随语言本地化）文案 */
  searchPlaceholder: string;
  cardActionsDisplay: CardActionsDisplay;
  quickCopyBadgeAlwaysVisible: boolean;
  showSettingsCloseButton: boolean;
  /** 分组筛选标签的显示方式：'iconText' 图标+文字 | 'iconOnly' 仅图标 | 'textOnly' 仅文字 */
  groupDisplayMode: GroupDisplayMode;
  /** 详情展示模式：'overlay' 同画布切入 | 'split' 左右分栏 */
  detailDisplayMode: "overlay" | "split";
  searchSortRules: SortRule[];
  savedSearches: import("#lib/utils/settings/saved-searches.ts").SavedSearch[];
  pageSizeLimit: number;
  searchPageSizeLimit: number;
  /** 纯文本/HTML/RTF 捕获大小上限（字节），超限的剪贴板内容不保存 */
  maxTextCaptureBytes: number;
  searchCacheSize: number;
  searchCacheEviction: "fifo" | "lru";
  /** 输入到触发搜索的防抖毫秒数；0 表示每次输入立即搜索 */
  searchDebounceMs: number;
  /** 搜索索引同步模式：'lazy' 搜索前排空 outbox | 'background' 后台 worker 实时同步 */
  searchIndexSyncMode: "lazy" | "background";
  /** 更新检查来源：'github' 上游仓库 | 'gitcode' 镜像仓库 */
  updateSource: "github" | "gitcode";
  /** 使用彩色图标渲染 AppIcon（false = 沿用 currentColor 单色图标） */
  colorIcons: boolean;
  /** F12 快捷键开关：开启后任意窗口按 F12 打开 WebView 开发者控制台；默认关闭 */
  devtoolsShortcutEnabled: boolean;
  /** 每个 AppIcon 的可选自定义颜色；缺省时使用 DEFAULT_ICON_COLORS 内置色板 */
  iconColors?: IconColors;
  loadTolerance: number;
  /** 写入诊断日志的最低等级；低于该等级的日志会被丢弃 */
  logLevel: LogLevel;
  /** 是否随应用启动本地环回 HTTP API；关闭后立即停止监听，默认开启 */
  localApiEnabled: boolean;
}

export type SortField = "createdAt" | "lastUsedAt" | "title" | "size" | "kind" | "favorite";

export interface SortRule {
  field: SortField;
  direction: "asc" | "desc";
}

export interface GeneralSettingsInfo {
  settings: GeneralSettings;
  legacyMigrationRequired: boolean;
}

export interface WindowPosition {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface WindowConfig {
  launchAtStartup: boolean;
  closeToTray: boolean;
  singleInstance: boolean;
}

export interface CaptureSettings {
  retentionPeriodDays: number;
  maxItemCount: number;
  recycleBinDays: number;
  maxFileCopySize: number;
}

export interface AppSettings {
  general: GeneralSettings;
  capture: CaptureSettings;
}

export interface TagsChangedPayload {
  renamed?: { old: string; new: string };
  deleted?: string;
}

/**
 * Payload of the backend `clipboard-items-changed` event. Every window keeps
 * its own copy of the loaded rows, so an item-level mutation performed in one
 * window is broadcast to the others.
 *
 * The split is not stylistic: `deleted` is not part of a stored record, it is
 * which query produced the row (`list_recent` vs `list_deleted`), and the flag
 * lives in the receiving window's display state. Content changes therefore
 * arrive as records and the three membership transitions as ids.
 */
export interface ClipboardItemsChangedPayload {
  /** Rows whose content changed and that still exist. */
  items: PersistedClipboardItem[];
  /** Ids that moved into the recycle bin: the receiver marks them deleted. */
  deletedIds: string[];
  /** Ids that came back out of the recycle bin: the receiver clears the flag. */
  restoredIds: string[];
  /** Ids that are gone for good: the receiver drops them from every view. */
  removedIds: string[];
  /**
   * Ids whose usage changed; timestamps are carried in usageUpdates.
   */
  usedIds: string[];
  /** Persisted usage timestamps; optional for older event producers. */
  usageUpdates?: { id: string; lastUsedAtMs: number }[];
}

export interface PersistedClipboardItem {
  contentLoaded?: boolean;
  id: string;
  kind: ClipboardKind;
  title: string;
  textContent: string | null;
  htmlContent: string | null;
  rtfContent: string | null;
  resourcePath: string | null;
  previewPath: string | null;
  contentHash: string;
  sourceApp: string | null;
  iconPath: string | null;
  metadataJson: string | null;
  sizeBytes: number;
  createdAtMs: number;
  lastUsedAtMs: number | null;
  isFavorite: boolean;
  searchMatch?: SearchMatch;
}

/**
 * Result of `update_clipboard_text`. Older backends answer a bare boolean;
 * newer ones answer this object. `merged` is present only when the edit
 * collided with an existing identical record and was folded into it.
 */
export interface TextEditResult {
  saved: boolean;
  merged?: { survivorId: string; mergedId: string };
}

export interface RuntimeInfo {
  appVersion: string;
  operatingSystem: string;
  architecture: string;
  executablePath: string;
  capabilities: {
    clipboardMonitoring: boolean;
    globalShortcut: boolean;
    quickPaste: boolean;
    systemTray: boolean;
    requiresAccessibilityPermission: boolean;
  };
}

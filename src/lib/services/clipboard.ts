import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { showToast } from "#lib/services/toast.ts";
import {
  getRuntimeInfo,
  invokeTauri,
  invokeTauriRequired,
  isTauriRuntime,
} from "#lib/services/runtime.ts";
import { logFrontendError, logFrontendMessage } from "#lib/services/log.ts";
import { generalSettings } from "#lib/services/settings.ts";
import { get } from "svelte/store";
import type {
  ClipboardItem,
  HistoryFilterArgs,
  PersistedClipboardItem,
  SortRule,
} from "#lib/types/clipboard.ts";
import { getLocale, resolvePath } from "#lib/i18n/index.ts";
import { generatedClipboardTitle, getDisplayTitle } from "#lib/utils/content/display-text.ts";
import { formatTextLength, toClipboardItem } from "#lib/services/clipboard/mapping.ts";
import type { BulkPastePayload } from "#lib/utils/store/bulk-actions.ts";
import type { TextTransformOperation } from "#lib/utils/content/text-transforms.ts";
export type { TextTransformOperation };
import zhCN from "#lib/i18n/locales/zh-CN.ts";
import zhTW from "#lib/i18n/locales/zh-TW.ts";
import en from "#lib/i18n/locales/en.ts";

const locales = { "zh-CN": zhCN, "zh-TW": zhTW, en };
const materializationRequests = new Map<string, Promise<ClipboardItem>>();
const contentRequests = new Map<string, Promise<ClipboardItem>>();

/** Coalesce in-flight hydration only; retained bodies belong to the single item store. */
export async function hydrateClipboardItem(item: ClipboardItem): Promise<ClipboardItem> {
  if (item.contentLoaded !== false) return item;
  if (!isTauriRuntime()) throw new Error("Full clipboard content is unavailable");
  const existing = contentRequests.get(item.id);
  if (existing) return existing;
  const request = invoke<PersistedClipboardItem | null>("get_clipboard_item", { id: item.id })
    .then(async (record) => {
      if (!record) {
        if (await wasClipboardItemCleaned(item.id)) {
          throw new ClipboardItemCleanedError(item.id);
        }
        throw new Error("Clipboard record no longer exists");
      }
      return { ...toClipboardItem(record), deleted: item.deleted };
    })
    .finally(() => contentRequests.delete(item.id));
  contentRequests.set(item.id, request);
  return request;
}

export async function writeClipboardText(text: string): Promise<void> {
  if (isTauriRuntime()) {
    // WebView2 rejects clipboard writes from a hidden document, and bulk paste
    // stages each item after the previous delivery already hid the window. The
    // backend writer attaches the native self-trigger marker instead.
    await invokeTauriRequired<void>(
      "write_clipboard_text",
      { text },
      "Clipboard writes require the desktop backend",
    );
    return;
  }
  await navigator.clipboard.writeText(text);
}

/**
 * Reads the current system clipboard text (empty when it holds no text).
 * Tauri reads through the backend platform adapter so the editor context
 * menu's Paste does not depend on the WebView's clipboard-read permission.
 */
export async function readClipboardText(): Promise<string> {
  if (isTauriRuntime()) {
    const text = await invoke<string | null>("read_clipboard_text");
    return text ?? "";
  }
  return await navigator.clipboard.readText();
}

export async function writeClipboardImage(
  blob: Blob,
  resourcePath?: string | null,
  contentHash?: string,
): Promise<void> {
  const shouldMark = isTauriRuntime() && Boolean(resourcePath || contentHash);
  let registrations: string[] = [];
  if (shouldMark) {
    try {
      registrations = await invoke<string[]>("mark_self_triggered_image", {
        resourcePath: resourcePath ?? null,
        contentHash: contentHash ?? null,
      });
    } catch (error) {
      console.warn("Unable to register image self-trigger", error);
    }
  }

  try {
    await navigator.clipboard.write([new ClipboardItem({ [blob.type || "image/png"]: blob })]);
  } catch (error) {
    if (registrations.length > 0) {
      try {
        await invoke("unmark_self_triggered_image", {
          registrations,
        });
      } catch (unmarkError) {
        console.warn("Unable to clear image self-trigger", unmarkError);
      }
    }
    throw error;
  }
}

/** Copies the files behind an image/file record back to the system clipboard
 * as dropped file references (CF_HDROP on Windows). The backend resolves the
 * paths from the record, so no arbitrary paths cross the IPC boundary. */
export async function copyClipboardItemFiles(id: string): Promise<void> {
  await invoke("copy_clipboard_item_files", { id });
}

/**
 * Rejection shape of `copy_clipboard_item_files`.
 *
 * The backend tags the failure so "the file is gone from disk" does not look
 * like "the clipboard was busy": the first is permanent for that record, the
 * second is worth a retry. Anything else (a plain string, or a rejection from a
 * command that has not been converted) is treated as the generic failure.
 */
interface FilesCopyFailure {
  kind?: string;
  message?: string;
}

/** True when the copy failed because the record's files are no longer on disk. */
export function isFilesCopySourceMissing(error: unknown): boolean {
  if (typeof error !== "object" || error === null) return false;
  return (error as FilesCopyFailure).kind === "resource-missing";
}

/**
 * Raised when a history record is missing because automatic cleanup removed it
 * (retention, capacity limit, or expired recycle bin). Callers show a
 * cleanup-specific toast instead of a generic copy/paste failure.
 */
export class ClipboardItemCleanedError extends Error {
  readonly itemId: string;

  constructor(itemId: string, message = "Clipboard record was removed by automatic cleanup") {
    super(message);
    this.name = "ClipboardItemCleanedError";
    this.itemId = itemId;
  }
}

/** True when a rejection says the record was removed by automatic cleanup. */
export function isClipboardItemCleaned(error: unknown): boolean {
  if (error instanceof ClipboardItemCleanedError) return true;
  if (typeof error !== "object" || error === null) return false;
  return (error as FilesCopyFailure).kind === "cleaned";
}

/**
 * Asks the backend whether automatic cleanup removed this id. Returns false
 * outside Tauri and on any failure so callers keep their existing handling for
 * a missing record.
 */
export async function wasClipboardItemCleaned(id: string): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  try {
    return await invoke<boolean>("was_clipboard_item_cleaned", { id });
  } catch {
    return false;
  }
}

/** Renders a rejection for the console, whether it is a tag or a plain string. */
function describeInvokeFailure(error: unknown): string {
  if (typeof error === "string") return error;
  if (typeof error === "object" && error !== null) {
    const { kind, message } = error as FilesCopyFailure;
    if (kind) return `${kind}: ${message ?? ""}`.trim();
  }
  return String(error);
}

const UNSUPPORTED_HTML_WRITE_MESSAGE = "clipboard HTML writing is not supported on this platform";

function isUnsupportedHtmlWrite(error: unknown): boolean {
  const message = error instanceof Error ? error.message : String(error);
  return message === UNSUPPORTED_HTML_WRITE_MESSAGE;
}

export async function writeClipboardHtml(
  html: string,
  plainText?: string | null,
  rtf?: string | null,
): Promise<void> {
  if (isTauriRuntime()) {
    try {
      // Same reason as writeClipboardText: WebView2 rejects
      // navigator.clipboard.write with NotAllowedError once the window is
      // hidden, and bulk paste stages each item after the previous delivery
      // already hid the window. The backend writer attaches the native
      // self-trigger marker from the plain text itself, so the hash-receipt
      // mark/unmark round-trips are not needed on this path.
      await invokeTauriRequired<void>(
        "write_clipboard_html",
        { html, plainText: plainText ?? null, rtf: rtf ?? null },
        "Clipboard writes require the desktop backend",
      );
      return;
    } catch (error) {
      // Only the Windows adapter implements the native CF_HTML writer.
      // macOS/Linux report it as unsupported and keep the WebView clipboard
      // path; real write failures must still propagate.
      if (!isUnsupportedHtmlWrite(error)) throw error;
    }
  }
  const payload: Record<string, Blob> = {
    "text/html": new Blob([html], { type: "text/html" }),
  };
  if (plainText) {
    payload["text/plain"] = new Blob([plainText], { type: "text/plain" });
  }
  if (rtf) {
    payload["text/rtf"] = new Blob([rtf], { type: "text/rtf" });
  }
  await navigator.clipboard.write([new ClipboardItem(payload)]);
}

export async function loadClipboardHistory(
  limit = 100,
  offset = 0,
  filter: HistoryFilterArgs = {},
): Promise<ClipboardItem[] | null> {
  if (!isTauriRuntime()) return null;

  const records =
    (await invokeTauri<PersistedClipboardItem[]>("list_clipboard_items", {
      limit,
      offset,
      filter,
    })) ?? [];

  return records.map(toClipboardItem);
}

/** Loads the persisted recycle-bin page. Deleted records are marked locally
 * because the regular ClipboardItem payload intentionally represents active
 * history only. */
export async function loadDeletedClipboardHistory(
  limit = 1000,
  offset = 0,
): Promise<ClipboardItem[] | null> {
  if (!isTauriRuntime()) return null;

  const records =
    (await invokeTauri<PersistedClipboardItem[]>("list_deleted_clipboard_items", {
      limit,
      offset,
    })) ?? [];

  return records.map((record) => ({ ...toClipboardItem(record), deleted: true }));
}

/** Ensures every remotely referenced image/file/icon for one record has a
 * verified local path. Concurrent callers share one in-flight backend request
 * so copy, preview, fullscreen and save never download the same blob twice. */
export async function materializeClipboardItem(item: ClipboardItem): Promise<ClipboardItem> {
  item = await hydrateClipboardItem(item);
  if (!isTauriRuntime() || (item.kind !== "image" && item.kind !== "file")) return item;

  const existing = materializationRequests.get(item.id);
  if (existing) return existing;

  const request = invoke<PersistedClipboardItem>("materialize_clipboard_item", { id: item.id })
    .then(toClipboardItem)
    .catch(async (error) => {
      if (isClipboardItemCleaned(error)) throw error;
      if (await wasClipboardItemCleaned(item.id)) {
        throw new ClipboardItemCleanedError(item.id);
      }
      throw error;
    })
    .finally(() => materializationRequests.delete(item.id));
  materializationRequests.set(item.id, request);
  return request;
}

export interface SearchPage {
  items: ClipboardItem[];
  totalCount: number;
  truncated: boolean;
}

interface PersistedSearchPage {
  items: PersistedClipboardItem[];
  totalCount: number;
  truncated: boolean;
}

export async function searchClipboardHistory(
  query: string,
  limit = 100,
  offset = 0,
  sortRules?: SortRule[],
  filter?: HistoryFilterArgs,
): Promise<SearchPage | null> {
  if (!isTauriRuntime()) return null;

  const page = await invokeTauri<PersistedSearchPage>("search_clipboard_items", {
    query,
    limit,
    offset,
    sortRules,
    filter,
  });
  if (!page) return null;

  return {
    items: (page.items ?? []).map(toClipboardItem),
    totalCount: page.totalCount ?? 0,
    truncated: page.truncated ?? false,
  };
}

export async function persistFavorite(id: string, isFavorite: boolean): Promise<boolean | null> {
  return invokeTauri<boolean>("set_clipboard_item_favorite", { id, isFavorite });
}

export async function persistDelete(id: string): Promise<boolean | null> {
  return invokeTauri<boolean>("soft_delete_clipboard_item", { id });
}

export async function persistHardDelete(id: string): Promise<boolean | null> {
  return invokeTauri<boolean>("delete_clipboard_item", { id });
}

export async function persistRestore(id: string): Promise<boolean | null> {
  return invokeTauri<boolean>("restore_clipboard_item", { id });
}

export async function persistBatchRestore(ids: string[]): Promise<boolean | null> {
  return invokeTauri<boolean>("batch_restore_clipboard_items", { ids });
}

export async function persistPermanentDelete(id: string): Promise<boolean | null> {
  return invokeTauri<boolean>("permanently_delete_clipboard_item", { id });
}

export async function persistBatchPermanentDelete(ids: string[]): Promise<boolean | null> {
  return invokeTauri<boolean>("batch_permanently_delete_clipboard_items", { ids });
}

export async function persistBatchFavorite(
  ids: string[],
  isFavorite: boolean,
): Promise<boolean | null> {
  return invokeTauri<boolean>("batch_set_favorite", { ids, isFavorite });
}

export async function persistBatchDelete(ids: string[]): Promise<boolean | null> {
  return invokeTauri<boolean>("batch_delete_clipboard_items", { ids });
}

export async function persistTags(id: string, tags: string[]): Promise<boolean | null> {
  return invokeTauri<boolean>("set_clipboard_item_tags", { id, tags });
}

export async function persistBatchAddTags(ids: string[], tags: string[]): Promise<boolean | null> {
  return invokeTauri<boolean>("batch_add_tags", { ids, tags });
}

/** Records that a record was reused (copied/pasted out from history) so the
 * optional `LastUsedAt` search sort reflects successful clipboard writes. */
export async function persistLastUsed(id: string): Promise<boolean | null> {
  return invokeTauri<boolean>("set_clipboard_item_last_used", { id });
}

export interface TagInfo {
  name: string;
  count: number;
  color: string;
}

export async function listAllTags(): Promise<TagInfo[] | null> {
  return invokeTauri<TagInfo[]>("list_all_tags");
}

export async function renameTag(old: string, newName: string): Promise<number | null> {
  return invokeTauri<number>("rename_tag", { old, new: newName });
}

export async function deleteTag(name: string): Promise<number | null> {
  return invokeTauri<number>("delete_tag", { name });
}

export async function setTagColor(name: string, color: string): Promise<boolean | null> {
  return invokeTauri<boolean>("set_tag_color", { name, color });
}

export interface AutoTagRule {
  pattern: string;
  tag: string;
  sourceApp?: string;
  kind?: ClipboardItem["kind"] | null;
}

export interface AutoTagHistoryPreview {
  matchedCount: number;
  changedCount: number;
  samples: { id: string; title: string; tags: string[] }[];
}
export async function previewAutoTagRules(
  rules: AutoTagRule[],
  text: string,
  sourceApp: string,
  kind: ClipboardItem["kind"],
) {
  return invokeTauriRequired<string[]>(
    "preview_auto_tag_rules",
    { rules, text, sourceApp, kind },
    "Auto-tag preview requires the desktop app",
  );
}
export async function previewAutoTagHistory(rules: AutoTagRule[]) {
  return invokeTauriRequired<AutoTagHistoryPreview>(
    "preview_auto_tag_history",
    { rules },
    "Auto-tag preview requires the desktop app",
  );
}
export async function applyAutoTagHistory(rules: AutoTagRule[]) {
  return invokeTauriRequired<AutoTagHistoryPreview>(
    "apply_auto_tag_history",
    { rules },
    "Auto-tag application requires the desktop app",
  );
}

export async function getAutoTagRules(): Promise<AutoTagRule[] | null> {
  return invokeTauri<AutoTagRule[]>("get_auto_tag_rules");
}

export async function setAutoTagRules(rules: AutoTagRule[]): Promise<AutoTagRule[] | null> {
  return invokeTauriRequired<AutoTagRule[]>(
    "set_auto_tag_rules",
    { rules },
    "Auto-tag rules are only available in the desktop app",
  );
}

export interface SourceMappingRule {
  domain: string;
  titleKeyword: string;
  name: string;
}

export async function getSourceMappingRules(): Promise<SourceMappingRule[] | null> {
  return invokeTauri<SourceMappingRule[]>("get_source_mapping_rules");
}

export async function setSourceMappingRules(
  rules: SourceMappingRule[],
): Promise<SourceMappingRule[] | null> {
  return invokeTauriRequired<SourceMappingRule[]>(
    "set_source_mapping_rules",
    { rules },
    "Source mapping rules are only available in the desktop app",
  );
}

export async function listSourceApplications(): Promise<string[] | null> {
  return invokeTauri<string[]>("list_source_applications");
}

export type QuickActionLabelKind =
  "email" | "phone" | "url" | "date" | "color" | "amount" | "ip" | "otp";

export interface QuickAction {
  label: string;
  actionType: "open" | "copy" | "viewDate";
  payload: string;
  kind?: "url" | "email" | "phone" | "date" | "color" | "otp" | "copy";
  labelKind?: QuickActionLabelKind;
  displayValue?: string;
}

export async function detectContentActions(text: string): Promise<QuickAction[] | null> {
  return invokeTauri<QuickAction[]>("detect_content_actions", { text });
}

export interface TextEditPatch {
  /** Text-like records carry a generated title, preview and size. */
  isText: boolean;
  /** Image/file records rename in place and keep their stored text. */
  isMedia: boolean;
  newTitle: string;
  newTextContent: string | null;
  newPreview: string;
  newSizeBytes: number;
  newSizeLabel: string;
}

/**
 * Derives the optimistic patch for an in-place text edit. Pure so the title /
 * preview / size rules can be unit-tested without the route's state; the
 * caller still owns persistence and the four-copy fan-out.
 */
export function deriveTextEditPatch(item: ClipboardItem, content: string): TextEditPatch {
  const isText = item.kind === "text" || item.kind === "link";
  const newTitle = isText
    ? item.customTitle
      ? item.title
      : generatedClipboardTitle(content)
    : content;
  // Mirror the load-time preview rule in buildPreview so the card never shows
  // a preview that silently changes or disappears on the next reload: for
  // text records the preview is the second line while the content differs
  // from the (generated) title, and empty otherwise. The previous in-place
  // rule (stale preview, or content.slice(200) for long content) disagreed
  // with that reload-time value.
  const contentLines = isText ? content.split("\n") : [];
  const newPreview = !isText
    ? (item.preview ?? "")
    : content && content !== newTitle && contentLines.length > 1
      ? contentLines[1]
      : "";
  return {
    isText,
    isMedia: item.kind === "image" || item.kind === "file",
    newTitle,
    newTextContent: isText ? content : (item.textContent ?? null),
    newPreview,
    newSizeBytes: new TextEncoder().encode(content).byteLength,
    newSizeLabel: formatTextLength(content.length),
  };
}

export interface CopyItemHooks {
  /** Reorder callback (the main list pins the copied entry to the top). */
  moveToTop?: (id: string) => void;
  /** Status-line callback; the float panel has no status line. */
  onstatus?: (message: string) => void;
}

async function recordSuccessfulUsage(
  item: ClipboardItem,
  hooks: { moveToTop?: (id: string) => void },
): Promise<void> {
  try {
    const updated = await persistLastUsed(item.id);
    if ((updated || !isTauriRuntime()) && get(generalSettings).pinCopiedToTop) {
      hooks.moveToTop?.(item.id);
    }
  } catch (error) {
    // The OS write succeeded. A metadata failure must not report copy failure
    // or move the UI ahead of the persisted order.
    console.error("Unable to persist last-used item", error);
  }
}

/**
 * Copies one history entry back to the system clipboard, shared by the main
 * list and the float panel. Materializes remote image/file records first,
 * registers self-trigger marks through the write helpers, and reports
 * through toasts (plus the optional status hook).
 */
export async function copyClipboardItem(
  item: ClipboardItem,
  hooks: CopyItemHooks = {},
): Promise<void> {
  const locale = getLocale();
  const messages = locales[locale] ?? locales.en;
  const t = (path: string, params?: Record<string, string | number>) =>
    resolvePath(messages, path, params);

  if (item.kind === "image" || item.kind === "file") {
    try {
      item = await materializeClipboardItem(item);
    } catch (error) {
      logFrontendError("materialize clipboard item for copy", error);
      showToast(
        t(isClipboardItemCleaned(error) ? "toast.itemCleaned" : "toast.copyFailed"),
        "error",
      );
      return;
    }
  }

  if (isTauriRuntime()) {
    try {
      const updated = await invoke<boolean>("copy_clipboard_item", { id: item.id });
      if (updated && get(generalSettings).pinCopiedToTop) hooks.moveToTop?.(item.id);
      hooks.onstatus?.(t("app.copiedItem", { title: getDisplayTitle(item.title) }));
      showToast(t("toast.copySuccess"), "success");
    } catch (error) {
      logFrontendMessage("error", `Unable to copy item: ${describeInvokeFailure(error)}`);
      showToast(
        t(
          isClipboardItemCleaned(error)
            ? "toast.itemCleaned"
            : isFilesCopySourceMissing(error)
              ? "toast.copySourceMissing"
              : "toast.copyFailed",
        ),
        "error",
      );
    }
    return;
  }

  try {
    item = await hydrateClipboardItem(item);
  } catch (error) {
    logFrontendError("hydrate clipboard item for copy", error);
    showToast(t(isClipboardItemCleaned(error) ? "toast.itemCleaned" : "toast.copyFailed"), "error");
    return;
  }

  if (item.kind === "image" && item.resourcePath) {
    try {
      const src = convertFileSrc(item.resourcePath.replace(/\\/g, "/"));
      const response = await fetch(src);
      const blob = await response.blob();
      await writeClipboardImage(blob, item.resourcePath, item.contentHash);
      await recordSuccessfulUsage(item, hooks);
      hooks.onstatus?.(t("app.copiedItem", { title: getDisplayTitle(item.title) }));
      showToast(t("toast.copySuccess"), "success");
    } catch (error) {
      logFrontendError("copy clipboard image", error);
      showToast(t("toast.copyFailed"), "error");
    }
    return;
  }

  if (item.kind === "file") {
    if (item.textContent && item.textContent.startsWith("[")) {
      try {
        const paths = JSON.parse(item.textContent) as string[];
        // Single-file records carry a one-element list; only a multi-file
        // check here would leave them to fall through silently below.
        if (Array.isArray(paths) && paths.length > 0) {
          const joined = paths.join("\n");
          if (joined.trim().length > 0) {
            await writeClipboardText(joined);
            await recordSuccessfulUsage(item, hooks);
            hooks.onstatus?.(t("app.copiedItem", { title: getDisplayTitle(item.title) }));
            showToast(t("toast.copySuccess"), "success");
            return;
          }
        }
      } catch {
        /* ignore */
      }
    }
    if (item.resourcePath) {
      try {
        await writeClipboardText(item.resourcePath);
        await recordSuccessfulUsage(item, hooks);
        hooks.onstatus?.(
          t("app.copiedItem", { title: item.fileName || getDisplayTitle(item.title) }),
        );
        showToast(t("toast.copySuccess"), "success");
      } catch (error) {
        logFrontendError("copy clipboard file path", error);
        showToast(t("toast.copyFailed"), "error");
      }
    } else {
      // Neither a path list nor a resource path: report instead of
      // returning silently so the click has visible feedback.
      showToast(t("toast.copyFailed"), "error");
    }
    return;
  }

  await writeClipboardText(item.textContent || item.title)
    .then(async () => {
      await recordSuccessfulUsage(item, hooks);
      hooks.onstatus?.(t("app.copiedItem", { title: getDisplayTitle(item.title) }));
      showToast(t("toast.copySuccess"), "success");
    })
    .catch((error) => {
      // The toast alone left "copy failed" undiagnosable: the most common cause
      // is Windows clipboard contention (another process holding it open), and
      // without this line there was no way to tell that from a missing resource.
      logFrontendError("copy clipboard text", error);
      showToast(t("toast.copyFailed"), "error");
    });
}

/**
 * Copies the local file paths behind an image/file record as text (joined by
 * newlines). Files prefer the recorded original path so the user pastes the
 * path they recognize; the managed storage path is the fallback.
 */
export async function copyClipboardPath(
  item: ClipboardItem,
  hooks: CopyItemHooks = {},
): Promise<void> {
  const locale = getLocale();
  const messages = locales[locale] ?? locales.en;
  const t = (path: string, params?: Record<string, string | number>) =>
    resolvePath(messages, path, params);

  let media = item;
  if (media.kind === "image" || media.kind === "file") {
    try {
      media = await materializeClipboardItem(media);
    } catch (error) {
      logFrontendError("materialize clipboard item for path copy", error);
      showToast(
        t(isClipboardItemCleaned(error) ? "toast.itemCleaned" : "toast.copyFailed"),
        "error",
      );
      return;
    }
  }

  const lines = clipboardPathLines(media);
  if (lines.length === 0) {
    showToast(t("toast.copyFailed"), "error");
    return;
  }

  try {
    await writeClipboardText(lines.join("\n"));
    hooks.onstatus?.(t("app.copiedItem", { title: getDisplayTitle(media.title) }));
    showToast(t("toast.copySuccess"), "success");
  } catch {
    showToast(t("toast.copyFailed"), "error");
  }
}

/**
 * The "copy path" text lines for an image/file record. Images use the recorded
 * file path; files prefer the per-file original path (the path the user
 * recognizes) and fall back to the recorded resource path. Always empty for
 * unsupported kinds or records without a resolvable file path.
 */
export function clipboardPathLines(media: ClipboardItem): string[] {
  const lines: string[] = [];
  if (media.kind === "image") {
    if (media.resourcePath) lines.push(media.resourcePath);
  } else if (media.kind === "file") {
    const files = media.fileMeta ?? [];
    if (files.length > 0) {
      for (const file of files) {
        const path = file.originalPath || file.storagePath;
        if (path) lines.push(path);
      }
    } else if (media.resourcePath) {
      lines.push(media.resourcePath);
    }
  }
  return lines;
}

export interface TextTransformResult {
  input: string;
  operation: string;
  result: string;
}

async function transformHydratedItemText(
  item: ClipboardItem,
  operation: TextTransformOperation,
): Promise<string> {
  const text = item.textContent || item.title;
  const transform = await invokeTauriRequired<TextTransformResult>(
    "transform_text",
    { operation, input: text },
    "Text transforms require the desktop backend",
  );
  if (typeof transform?.result !== "string") {
    throw new Error("Text transform returned no result");
  }
  return transform.result;
}

/**
 * Transforms one text/link record through the backend and copies the result to
 * the clipboard without pasting it into another application. Invalid input
 * (bad JSON/Base64/URL/timestamp) rejects from the backend and never writes the
 * clipboard.
 */
export async function transformClipboardItemText(
  item: ClipboardItem,
  operation: TextTransformOperation,
): Promise<boolean> {
  const locale = getLocale();
  const messages = locales[locale] ?? locales.en;
  const t = (path: string, params?: Record<string, string | number>) =>
    resolvePath(messages, path, params);

  try {
    const hydrated = await hydrateClipboardItem(item);
    const result = await transformHydratedItemText(hydrated, operation);
    await writeClipboardText(result);
    showToast(t("toast.transformSuccess"), "success");
    return true;
  } catch (error) {
    logFrontendError("transform clipboard item text", error);
    showToast(
      t(isClipboardItemCleaned(error) ? "toast.itemCleaned" : "toast.transformFailed"),
      "error",
    );
    return false;
  }
}

export type PasteMode = "plain" | "format" | "clean" | "auto";

/** Clipboard staging alone does not confirm delivery to the previous app. */
export type PasteOutcome = "pasted" | "copied" | "failed";

export interface PasteItemHooks {
  /** Opaque backend lease shared only by one bulk operation. */
  batchToken?: string;
  /** Reorder callback (the main list pins the pasted entry to the top). */
  moveToTop?: (id: string) => void;
}

interface PasteMessageKeys {
  paste: string;
  copy: string;
  failed: string;
}

async function cleanTextIfEnabled(text: string): Promise<string> {
  if (!get(generalSettings).pasteCleaningEnabled) return text;
  try {
    const transform = await invokeTauri<TextTransformResult>("transform_text", {
      operation: "cleanPaste",
      input: text,
    });
    return transform?.result ?? text;
  } catch (error) {
    console.error("Unable to clean text before paste", error);
    return text;
  }
}

function pasteFailureMessage(error: unknown): string {
  if (typeof error === "object" && error !== null && "message" in error) {
    const message = (error as { message?: unknown }).message;
    if (typeof message === "string") return message;
  }
  return error instanceof Error ? error.message : String(error);
}

function pasteFailureToastKey(error: unknown): string {
  // The backend returns { kind, message } so the localized explanation is
  // chosen without exposing diagnostic prose or the target application name.
  const kind =
    typeof error === "object" && error !== null && "kind" in error
      ? (error as { kind?: unknown }).kind
      : undefined;
  switch (kind) {
    case "elevated-target":
      return "toast.pasteElevatedTargetCopied";
    case "focus-lost":
      return "toast.pasteFocusLostCopied";
    case "modifier-held":
      return "toast.pasteModifierHeldCopied";
    case "accessibility-permission":
      return "toast.pasteAccessibilityPermissionCopied";
    case "unsupported":
      return "toast.pasteUnsupportedCopied";
  }

  // Legacy/adapter error strings keep their previous classification.
  const message = pasteFailureMessage(error).toLowerCase();
  if (message.includes("accessibility permission")) {
    return "toast.pasteAccessibilityPermissionCopied";
  }
  if (
    message.includes("wayland quick paste requires") ||
    message.includes("quick paste is only implemented on windows") ||
    message.includes("quick paste is not supported")
  ) {
    return "toast.pasteUnsupportedCopied";
  }
  if (
    message.includes("uipi") ||
    message.includes("running as administrator") ||
    message.includes("higher integrity") ||
    message.includes("higher-integrity") ||
    message.includes("windows error 5)")
  ) {
    return "toast.pasteElevatedTargetCopied";
  }
  if (message.includes("release keys") || message.includes("release modifier")) {
    return "toast.pasteModifierHeldCopied";
  }
  if (
    message.includes("foreground activation failed") ||
    message.includes("failed to restore the previous foreground window") ||
    message.includes("paste target lost focus") ||
    message.includes("owner changed") ||
    message.includes("no longer available") ||
    message.includes("no owning process") ||
    message.includes("did not regain focus")
  ) {
    return "toast.pasteFocusLostCopied";
  }
  return "toast.pasteRestoreFailedCopied";
}

/** True only when the backend explicitly reports no working quick-paste backend. */
export async function isQuickPasteUnsupported(): Promise<boolean> {
  const runtime = await getRuntimeInfo();
  return runtime?.capabilities?.quickPaste === false;
}

async function pasteToPreviousApp(
  item: ClipboardItem,
  keys: PasteMessageKeys,
  // The writer can return replacement keys when it produced a different
  // representation than the requested mode (e.g. a cleaned plain-text
  // downgrade of an explicit format paste), so the toast stays truthful.
  write: () => Promise<PasteMessageKeys | void>,
  hooks: PasteItemHooks = {},
): Promise<PasteOutcome> {
  const locale = getLocale();
  const messages = locales[locale] ?? locales.en;
  const t = (path: string, params?: Record<string, string | number>) =>
    resolvePath(messages, path, params);

  if (hooks.batchToken) {
    try {
      await invokeTauri<void>("validate_paste_batch", { token: hooks.batchToken });
    } catch (error) {
      // A rejected lease aborts the whole bulk run; without a trace here the
      // user only sees a generic failure toast while the real reason (expired
      // lease, lost focus, dead target) stays in the backend log.
      console.error("Paste batch validation failed", error);
      return "failed";
    }
  }
  let resolvedKeys = keys;
  try {
    resolvedKeys = (await write()) ?? keys;
  } catch (error) {
    // Same split as the copy path: a record whose file is gone must not read as
    // a transient paste failure, and one removed by cleanup gets its own hint.
    console.error("Unable to prepare clipboard content for paste", describeInvokeFailure(error));
    showToast(
      t(
        isClipboardItemCleaned(error)
          ? "toast.itemCleaned"
          : isFilesCopySourceMissing(error)
            ? "toast.copySourceMissing"
            : resolvedKeys.failed,
      ),
      "error",
    );
    return "failed";
  }
  await recordSuccessfulUsage(item, hooks);

  if (!isTauriRuntime()) {
    showToast(t(resolvedKeys.copy), "success");
    return "copied";
  }

  try {
    const pasted = await invokeTauri<boolean>(
      "paste_to_previous_application",
      hooks.batchToken ? { batchToken: hooks.batchToken } : undefined,
    );
    if (!pasted && (await isQuickPasteUnsupported())) {
      showToast(t("toast.pasteUnsupportedCopied"), "info");
      return "copied";
    }
    showToast(t(pasted ? resolvedKeys.paste : resolvedKeys.copy), pasted ? "success" : "info");
    return pasted ? "pasted" : "copied";
  } catch (error) {
    // The write already succeeded, so the content is sitting on the
    // clipboard; only restoring the previous application failed. Fall back
    // to the copy outcome instead of reporting a total failure, while naming
    // known platform blockers (Accessibility permission, unsupported desktop).
    console.error("Unable to restore the previous application and paste", error);
    showToast(t(pasteFailureToastKey(error)), "info");
    return "copied";
  }
}

/**
 * Transforms one text/link record and delivers the result to the previous
 * application through the shared paste pipeline (including self-trigger
 * protection, usage tracking, and copy-only fallback). A transform failure
 * stops before touching the clipboard or invoking native paste.
 */
export async function transformClipboardItemTextAndPaste(
  item: ClipboardItem,
  operation: TextTransformOperation,
  hooks: PasteItemHooks = {},
): Promise<PasteOutcome> {
  const locale = getLocale();
  const messages = locales[locale] ?? locales.en;
  const t = (path: string, params?: Record<string, string | number>) =>
    resolvePath(messages, path, params);

  let hydrated: ClipboardItem;
  let result: string;
  try {
    hydrated = await hydrateClipboardItem(item);
    result = await transformHydratedItemText(hydrated, operation);
  } catch (error) {
    logFrontendError("transform clipboard item text for paste", error);
    showToast(
      t(isClipboardItemCleaned(error) ? "toast.itemCleaned" : "toast.transformFailed"),
      "error",
    );
    return "failed";
  }

  return await pasteToPreviousApp(
    hydrated,
    {
      paste: "toast.transformPasteSuccess",
      copy: "toast.transformSuccess",
      failed: "toast.transformFailed",
    },
    async () => {
      await writeClipboardText(result);
    },
    hooks,
  );
}

/**
 * Pastes one history entry into the previous application (or copies it
 * outside Tauri), shared by the main list, the detail panel, and the float
 * panel. `auto` picks the richest available representation by kind.
 */
export async function pasteClipboardItem(
  item: ClipboardItem,
  mode: PasteMode = "auto",
  hooks: PasteItemHooks = {},
): Promise<PasteOutcome> {
  const locale = getLocale();
  const messages = locales[locale] ?? locales.en;
  const t = (path: string, params?: Record<string, string | number>) =>
    resolvePath(messages, path, params);

  try {
    item = await hydrateClipboardItem(item);
  } catch (error) {
    logFrontendError("hydrate clipboard item for paste", error);
    showToast(t(isClipboardItemCleaned(error) ? "toast.itemCleaned" : "toast.copyFailed"), "error");
    return "failed";
  }

  if (mode === "plain") {
    const text = item.textContent || item.title;
    return await pasteToPreviousApp(
      item,
      {
        paste: "toast.plainPasteSuccess",
        copy: "toast.plainCopySuccess",
        failed: "toast.plainPasteFailed",
      },
      async () => {
        const cleaned = await cleanTextIfEnabled(text);
        await writeClipboardText(cleaned);
      },
      hooks,
    );
  }

  if (mode === "clean") {
    const text = item.textContent || item.title;
    return await pasteToPreviousApp(
      item,
      {
        paste: "toast.cleanPasteSuccess",
        copy: "toast.cleanCopySuccess",
        failed: "toast.cleanPasteFailed",
      },
      async () => {
        const transform = await invokeTauri<TextTransformResult>("transform_text", {
          operation: "cleanPaste",
          input: text,
        });
        await writeClipboardText(transform?.result ?? text);
      },
      hooks,
    );
  }

  if (mode === "format") {
    if (!item.htmlContent) {
      // No rich content to paste as formatted; degrade to plain text so the
      // user's action still has a result instead of silently doing nothing.
      return await pasteClipboardItem(item, "plain", hooks);
    }
    const htmlContent = item.htmlContent;
    const plainText = item.textContent || undefined;
    return await pasteToPreviousApp(
      item,
      {
        paste: "toast.formatPasteSuccess",
        copy: "toast.formatCopySuccess",
        failed: "toast.formatPasteFailed",
      },
      async () => {
        if (plainText && get(generalSettings).pasteCleaningEnabled) {
          const cleaned = await cleanTextIfEnabled(plainText);
          if (cleaned !== plainText) {
            await writeClipboardText(cleaned);
            // Cleaning cannot be applied inside markup, so an explicit
            // format paste degrades to cleaned plain text here. Report the
            // real representation instead of claiming the format was kept.
            return {
              paste: "toast.formatPasteCleanedSuccess",
              copy: "toast.formatCopyCleanedSuccess",
              failed: "toast.formatPasteFailed",
            };
          }
        }
        await writeClipboardHtml(htmlContent, plainText, item.rtfContent);
      },
      hooks,
    );
  }

  // auto: richest representation by kind.
  if (item.kind === "text" || item.kind === "link") {
    if (item.htmlContent) {
      return await pasteClipboardItem(item, "format", hooks);
    } else {
      return await pasteClipboardItem(item, "plain", hooks);
    }
  }

  if (item.kind === "image" || item.kind === "file") {
    let media = item;
    try {
      media = await materializeClipboardItem(item);
    } catch (error) {
      console.error("Unable to materialize media for paste", error);
      showToast(
        t(
          isClipboardItemCleaned(error)
            ? "toast.itemCleaned"
            : item.kind === "image"
              ? "toast.imagePasteFailed"
              : "toast.filePasteFailed",
        ),
        "error",
      );
      return "failed";
    }
    if (item.kind === "image") {
      return await pasteToPreviousApp(
        media,
        {
          paste: "toast.imagePasteSuccess",
          copy: "toast.imageCopySuccess",
          failed: "toast.imagePasteFailed",
        },
        async () => {
          const src = convertFileSrc((media.resourcePath ?? "").replace(/\\/g, "/"));
          const response = await fetch(src);
          const blob = await response.blob();
          await writeClipboardImage(blob, media.resourcePath, media.contentHash);
        },
        hooks,
      );
    }
    return await pasteToPreviousApp(
      media,
      {
        paste: "toast.filePasteSuccess",
        copy: "toast.fileCopySuccess",
        failed: "toast.filePasteFailed",
      },
      async () => {
        // Files must reach the OS clipboard as file drops (CF_HDROP),
        // otherwise a later Ctrl+V only pastes a path string and the
        // target app cannot accept it as a file.
        if (isTauriRuntime()) {
          await copyClipboardItemFiles(media.id);
          return;
        }
        if (media.resourcePath) {
          await writeClipboardText(media.resourcePath);
        }
      },
      hooks,
    );
  }
  // Every paste branch must leave a trace: a silent "failed" here would make
  // bulk runs abort with no diagnosable reason at all.
  console.error("Unsupported clipboard item kind for paste", item.kind);
  return "failed";
}

/**
 * Delivers a pre-planned merged payload (see `planBulkPaste`) through ONE
 * clipboard write and ONE native delivery. This is what bulk paste uses
 * instead of looping `pasteClipboardItem`: sequential per-item writes raced
 * the target's asynchronous clipboard read (the previous paste lands 23–30 ms
 * before the next write, so the target read the wrong item). One write cannot
 * race itself, so no per-item delay is needed.
 * Returns `pasted` when the backend confirmed delivery to the leased target,
 * `copied` when only staging happened (browser preview), and `failed`
 * otherwise — including a refused native delivery (`false`), which kept
 * undelivered rows selected in the per-item bulk loop and still does here.
 * Toasts stay with the caller, which knows the row count.
 */
export async function pasteBulkPayload(
  payload: BulkPastePayload,
  hooks: PasteItemHooks = {},
): Promise<PasteOutcome> {
  if (hooks.batchToken) {
    try {
      await invokeTauri<void>("validate_paste_batch", { token: hooks.batchToken });
    } catch (error) {
      console.error("Paste batch validation failed", error);
      return "failed";
    }
  }
  try {
    if ("html" in payload) {
      await writeClipboardHtml(payload.html, payload.plainText);
    } else {
      await writeClipboardText(payload.text);
    }
  } catch (error) {
    console.error("Unable to stage merged bulk paste payload", describeInvokeFailure(error));
    return "failed";
  }
  if (!isTauriRuntime()) return "copied";
  try {
    const pasted = await invokeTauri<boolean>(
      "paste_to_previous_application",
      hooks.batchToken ? { batchToken: hooks.batchToken } : undefined,
    );
    return pasted ? "pasted" : "failed";
  } catch (error) {
    console.error("Unable to restore the previous application and paste", error);
    return "failed";
  }
}

/** Reserve the remembered native target once for all items; no target means no writes. */
export async function beginPasteBatch(): Promise<string | null> {
  return isTauriRuntime() ? invokeTauri<string | null>("begin_paste_batch") : null;
}
export async function endPasteBatch(token: string): Promise<void> {
  await invokeTauri<void>("end_paste_batch", { token });
}

/** Raster formats the backend thumbnail worker can decode into JPEG previews. */
const IMAGE_FILE_MIME_TYPES = new Set([
  "image/png",
  "image/jpeg",
  "image/gif",
  "image/webp",
  "image/bmp",
]);

const IMAGE_FILE_EXTENSIONS = new Set(["png", "jpg", "jpeg", "jpe", "gif", "webp", "bmp"]);

export interface ImageFilePreviewCandidate {
  kind: string;
  mimeType?: string | null;
  fileName?: string | null;
  title?: string | null;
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

function concreteMimeType(value: string | null | undefined): string | undefined {
  const mime = value?.split(";")[0]?.trim().toLocaleLowerCase();
  return mime && mime !== "application/octet-stream" ? mime : undefined;
}

function fileExtension(pathOrName: string | null | undefined): string | undefined {
  if (!pathOrName) return undefined;
  const leaf = pathOrName.split(/[\\/]/).pop() ?? "";
  const dot = leaf.lastIndexOf(".");
  if (dot <= 0 || dot === leaf.length - 1) return undefined;
  return leaf.slice(dot + 1).toLocaleLowerCase();
}

/**
 * True when a file entry points at a raster image the backend can thumbnail
 * and the webview can display. Mirrors `supports_thumbnail_mime` in Rust so
 * unsupported image formats (SVG, TIFF, ICO, HEIF, AVIF) keep their generic or
 * text file preview instead of rendering a broken image.
 */
export function isImageFilePreview(item: ImageFilePreviewCandidate): boolean {
  if (item.kind !== "file") return false;
  const primaryFile = item.fileMeta?.[0];
  const mime =
    concreteMimeType(primaryFile?.mimeType) ??
    concreteMimeType(item.resourceMetadata?.mimeType) ??
    concreteMimeType(item.mimeType);
  if (mime) return IMAGE_FILE_MIME_TYPES.has(mime);
  const extension =
    primaryFile?.extension?.toLocaleLowerCase() ??
    item.resourceMetadata?.extension?.toLocaleLowerCase() ??
    fileExtension(primaryFile?.name) ??
    fileExtension(item.fileName) ??
    fileExtension(item.resourcePath) ??
    fileExtension(item.previewPath) ??
    fileExtension(item.title);
  return extension !== undefined && IMAGE_FILE_EXTENSIONS.has(extension);
}

/** Asset path for an image file preview: generated thumbnail first, then source. */
export function imageFilePreviewSrc(item: ImageFilePreviewCandidate): string | undefined {
  if (!isImageFilePreview(item)) return undefined;
  return item.previewPath || item.resourcePath || item.resourceMetadata?.storagePath || undefined;
}

export const FILE_PREVIEW_LIMIT = 512 * 1024;

/** Request only a prefix and bound retained bytes even if Range is ignored. */
export async function loadFilePreview(url: string, signal: AbortSignal) {
  const response = await fetch(url, {
    headers: { Range: `bytes=0-${FILE_PREVIEW_LIMIT}` },
    signal,
  });
  signal.throwIfAborted();
  // Tauri's asset protocol returns 416 for a range against an empty file.
  if (response.status === 416 && response.headers.get("Content-Range") === "bytes */0") {
    return { text: "", truncated: false };
  }
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  if (!response.body) return { text: "", truncated: false };
  const reader = response.body.getReader();
  const bytes = new Uint8Array(FILE_PREVIEW_LIMIT + 1);
  let used = 0;
  const cancel = () => {
    void reader.cancel().catch(() => {});
  };
  signal.addEventListener("abort", cancel, { once: true });
  try {
    while (used < bytes.length) {
      signal.throwIfAborted();
      const { done, value } = await reader.read();
      signal.throwIfAborted();
      if (done) break;
      const count = Math.min(value.length, bytes.length - used);
      bytes.set(value.subarray(0, count), used);
      used += count;
    }
    return {
      text: new TextDecoder("utf-8").decode(bytes.subarray(0, Math.min(used, FILE_PREVIEW_LIMIT))),
      truncated: used > FILE_PREVIEW_LIMIT,
    };
  } finally {
    signal.removeEventListener("abort", cancel);
    await reader.cancel().catch(() => {});
    reader.releaseLock();
  }
}

import { describe, expect, it } from "vitest";
import { imageFilePreviewSrc, isImageFilePreview } from "./file-preview.ts";

describe("image file preview detection", () => {
  it("recognizes supported raster file entries by MIME or extension", () => {
    expect(
      isImageFilePreview({
        kind: "file",
        mimeType: "image/png",
        resourcePath: "/a/photo.png",
      }),
    ).toBe(true);
    expect(
      isImageFilePreview({
        kind: "file",
        title: "photo.JPG",
        resourcePath: "/a/photo.JPG",
      }),
    ).toBe(true);
    expect(
      isImageFilePreview({
        kind: "file",
        title: "scan",
        fileMeta: [{ name: "scan", mimeType: "image/webp" }],
      }),
    ).toBe(true);
    expect(
      isImageFilePreview({
        kind: "file",
        title: "photo",
        mimeType: "application/octet-stream",
        resourcePath: "/a/photo.bmp",
      }),
    ).toBe(true);
  });

  it("leaves non-image, unsupported image and non-file entries to other previews", () => {
    expect(isImageFilePreview({ kind: "file", title: "notes.txt", mimeType: "text/plain" })).toBe(
      false,
    );
    expect(
      isImageFilePreview({ kind: "file", title: "vector.svg", mimeType: "image/svg+xml" }),
    ).toBe(false);
    expect(isImageFilePreview({ kind: "file", title: "scan.tiff", mimeType: "image/tiff" })).toBe(
      false,
    );
    expect(
      isImageFilePreview({ kind: "image", mimeType: "image/png", resourcePath: "/a.png" }),
    ).toBe(false);
    expect(
      isImageFilePreview({ kind: "file", title: "README", resourcePath: "/docs/README" }),
    ).toBe(false);
  });

  it("prefers the generated thumbnail then the stored resource path", () => {
    const item = {
      kind: "file",
      mimeType: "image/png",
      previewPath: "/previews/a.jpg",
      resourcePath: "/files/a.png",
    };
    expect(imageFilePreviewSrc(item)).toBe("/previews/a.jpg");
    expect(imageFilePreviewSrc({ ...item, previewPath: null })).toBe("/files/a.png");
    expect(
      imageFilePreviewSrc({
        kind: "file",
        mimeType: "image/png",
        resourceMetadata: { storagePath: "/files/b.png" },
      }),
    ).toBe("/files/b.png");
    expect(
      imageFilePreviewSrc({
        kind: "file",
        mimeType: "text/plain",
        resourcePath: "/a.txt",
      }),
    ).toBeUndefined();
  });
});

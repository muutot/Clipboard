import { get } from "svelte/store";
import { afterEach, describe, expect, it } from "vitest";

import { locale, messages, resolvePath } from "./i18n/index.ts";
import {
  filterSettingsSearchItems,
  resolveSettingsSearchItems,
  SETTINGS_SEARCH_ITEM_TEMPLATES,
} from "./settings-search";

const translate = (key: string) => resolvePath(get(messages), key);
const searchIds = (query: string): string[] =>
  filterSettingsSearchItems(resolveSettingsSearchItems(translate), query).map((item) => item.id);

afterEach(() => {
  locale.set("en");
});

const sectionFor = (id: string): string | undefined =>
  SETTINGS_SEARCH_ITEM_TEMPLATES.find((item) => item.id === id)?.section;

const fontSectionFor = (id: string): string | undefined =>
  SETTINGS_SEARCH_ITEM_TEMPLATES.find((item) => item.id === id)?.fontSection;

const statisticsTabFor = (id: string): string | undefined =>
  SETTINGS_SEARCH_ITEM_TEMPLATES.find((item) => item.id === id)?.statisticsTab;

describe("settings search section targets", () => {
  // These ids are rendered by a panel that is lazily loaded for one section;
  // a stale `section` makes the settings search highlight nothing.
  it("points launch-at-startup at the general panel that renders it", () => {
    expect(sectionFor("general.launch-at-startup")).toBe("general_general");
  });

  it("points capture-size limits at the capture panel that renders them", () => {
    expect(sectionFor("general.max-text-capture-size")).toBe("capture");
    expect(sectionFor("storage.max-file-copy-size")).toBe("capture");
  });

  it("points the diagnostic bundle at the About panel", () => {
    expect(sectionFor("about.diagnostics")).toBe("about");
  });

  it("points local API entries at the general API panel", () => {
    expect(sectionFor("localApi.enabled")).toBe("general_api");
    expect(sectionFor("localApi.endpoint")).toBe("general_api");
    expect(sectionFor("localApi.token")).toBe("general_api");
  });

  // The font panel renders two sub-tabs; without the target sub-tab a search
  // jump opens the interface sliders even for a card-font match.
  it("routes font search hits to the matching sub-tab", () => {
    expect(fontSectionFor("font.base")).toBe("interface");
    expect(fontSectionFor("font.secondary")).toBe("interface");
    expect(fontSectionFor("font.tiny")).toBe("interface");
    expect(fontSectionFor("font.search")).toBe("interface");
    expect(fontSectionFor("font.card-title")).toBe("card");
    expect(fontSectionFor("font.card-preview")).toBe("card");
  });

  it("routes process-group memory metrics to the memory tab", () => {
    expect(statisticsTabFor("statistics.memory.process-group-private-working-set")).toBe("memory");
    expect(statisticsTabFor("statistics.memory.process-group-working-set")).toBe("memory");
    expect(statisticsTabFor("statistics.memory.process-details")).toBe("memory");
  });
});

describe("sync settings search entries", () => {
  it("routes every sync entry to the tab that renders it", () => {
    for (const id of [
      "sync.provider",
      "sync.encryption",
      "sync.plaintext-confirm",
      "sync.auto-sync",
      "sync.auto-interval",
      "sync.now",
    ]) {
      expect(sectionFor(id), id).toBe("sync_cloud");
    }
    for (const id of [
      "sync.resource-gc",
      "sync.segment-max-entries",
      "sync.max-image-bytes",
      "sync.max-file-bytes",
    ]) {
      expect(sectionFor(id), id).toBe("sync_advanced");
    }
    for (const id of [
      "sync.test-connection",
      "sync.endpoint",
      "sync.remote-path",
      "sync.s3-region",
      "sync.s3-bucket",
      "sync.s3-access-key",
      "sync.s3-secret-key",
      "sync.rotate",
    ]) {
      expect(sectionFor(id), id).toBe("sync_s3");
    }
  });

  it("finds sync fields by English title and aliases", () => {
    locale.set("en");
    expect(searchIds("bucket")).toContain("sync.s3-bucket");
    expect(searchIds("endpoint")).toContain("sync.endpoint");
    expect(searchIds("auto sync")).toContain("sync.auto-sync");
    expect(searchIds("interval")).toContain("sync.auto-interval");
    expect(searchIds("encryption")).toContain("sync.encryption");
    expect(searchIds("plaintext")).toContain("sync.plaintext-confirm");
    expect(searchIds("segment")).toContain("sync.segment-max-entries");
    expect(searchIds("rotate")).toContain("sync.rotate");
    expect(searchIds("image bytes")).toContain("sync.max-image-bytes");
  });

  it("finds sync fields by Chinese aliases", () => {
    locale.set("zh-CN");
    expect(searchIds("存储桶")).toContain("sync.s3-bucket");
    expect(searchIds("分段")).toContain("sync.segment-max-entries");
    expect(searchIds("加密")).toContain("sync.encryption");
    expect(searchIds("明文")).toContain("sync.plaintext-confirm");
    expect(searchIds("轮换")).toContain("sync.rotate");
  });
});

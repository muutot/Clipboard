import { flushSync, mount, unmount } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import Toolbar from "./Toolbar.svelte";
import { generalSettings, DEFAULT_GENERAL_SETTINGS } from "#lib/services/settings.ts";

vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ label: "main" }),
}));

const cleanups: (() => Promise<void>)[] = [];
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
  vi.restoreAllMocks();
});

interface ToolbarOverrides {
  sourceAppFilter?: string;
  onsourceapp?: (app: string) => void;
  dateFilter?: string;
  ondatefilter?: (id: string) => void;
  tags?: string[];
  tagFilter?: string | null;
  ontagfilter?: (tag: string | null) => void;
}

function mountToolbar(overrides: ToolbarOverrides = {}): HTMLElement {
  generalSettings.set({ ...DEFAULT_GENERAL_SETTINGS, language: "en" });
  const target = document.createElement("div");
  document.body.append(target);
  const app = mount(Toolbar, {
    target,
    props: {
      filters: [{ id: "all", label: "All", icon: "text" }],
      activeFilter: "all",
      filterShortcutBindings: {},
      onselectfilter: () => {},
      sourceApps: ["Browser"],
      sourceAppFilter: overrides.sourceAppFilter ?? "",
      onsourceapp: overrides.onsourceapp ?? (() => {}),
      dateFilter: overrides.dateFilter ?? "all",
      dateFilterOptions: [{ id: "today", label: "Today" }],
      ondatefilter: overrides.ondatefilter ?? (() => {}),
      tags: overrides.tags ?? ["urgent", "work"],
      tagFilter: overrides.tagFilter ?? null,
      ontagfilter: overrides.ontagfilter ?? (() => {}),
      onsettings: () => {},
    },
  });
  cleanups.push(async () => {
    await unmount(app);
    target.remove();
  });
  flushSync();
  return target;
}

function pressEscape(): void {
  document.body.dispatchEvent(
    new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }),
  );
  flushSync();
}

async function unmountCleanup(target: HTMLElement): Promise<void> {
  const cleanup = cleanups.pop();
  if (cleanup) await cleanup();
  target.remove();
}

describe("Toolbar dropdowns", () => {
  it("Escape closes the open source-app dropdown and refocuses the toggle", () => {
    const target = mountToolbar();
    const toggle = target.querySelector<HTMLButtonElement>(".filter-dropdown-btn")!;
    expect(toggle.getAttribute("aria-expanded")).toBe("false");

    toggle.click();
    flushSync();
    expect(toggle.getAttribute("aria-expanded")).toBe("true");

    pressEscape();
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(toggle);
  });

  it("Escape closes the open date dropdown and refocuses the toggle", () => {
    const target = mountToolbar();
    const toggles = target.querySelectorAll<HTMLButtonElement>(".filter-dropdown-btn");
    const dateToggle = toggles[1]!;
    expect(dateToggle.getAttribute("aria-expanded")).toBe("false");

    dateToggle.click();
    flushSync();
    expect(dateToggle.getAttribute("aria-expanded")).toBe("true");

    pressEscape();
    expect(dateToggle.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(dateToggle);
  });

  it("Escape closes the open tag dropdown and refocuses the toggle", () => {
    const target = mountToolbar();
    const toggles = target.querySelectorAll<HTMLButtonElement>(".filter-dropdown-btn");
    const tagToggle = toggles[2]!;
    expect(tagToggle.getAttribute("aria-expanded")).toBe("false");

    tagToggle.click();
    flushSync();
    expect(tagToggle.getAttribute("aria-expanded")).toBe("true");

    pressEscape();
    expect(tagToggle.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(tagToggle);
  });

  it("Escape with the dropdown closed is ignored", () => {
    const target = mountToolbar();
    const toggle = target.querySelector<HTMLButtonElement>(".filter-dropdown-btn")!;
    pressEscape();
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
  });
});

describe("Toolbar tag filter", () => {
  it("opens the tag menu, searches tags, and applies a selection", () => {
    const ontagfilter = vi.fn();
    const target = mountToolbar({ tags: ["urgent", "work"], ontagfilter });
    const tagToggle = target.querySelectorAll<HTMLButtonElement>(".filter-dropdown-btn")[2]!;
    expect(tagToggle.getAttribute("aria-label")).toBe("Tags");

    tagToggle.click();
    flushSync();
    const options = () =>
      [...target.querySelectorAll<HTMLButtonElement>(".dropdown-popover [role='menuitem']")].map(
        (item) => item.textContent?.trim(),
      );
    expect(options()).toEqual(["All tags", "urgent", "work"]);

    const search = target.querySelector<HTMLInputElement>(".dropdown-search input")!;
    search.value = "wo";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    expect(options()).toEqual(["All tags", "work"]);

    const work = [
      ...target.querySelectorAll<HTMLButtonElement>(".dropdown-popover [role='menuitem']"),
    ][1]!;
    work.click();
    flushSync();
    expect(ontagfilter).toHaveBeenCalledWith("work");
    expect(tagToggle.getAttribute("aria-expanded")).toBe("false");
  });

  it("shows the active tag and clears it with one click", () => {
    const ontagfilter = vi.fn();
    const target = mountToolbar({ tags: ["work"], tagFilter: "work", ontagfilter });
    const tagToggle = target.querySelectorAll<HTMLButtonElement>(".filter-dropdown-btn")[2]!;
    expect(tagToggle.textContent?.trim()).toBe("work");
    expect(tagToggle.getAttribute("aria-label")).toBe("Tag filter: work");
    expect(tagToggle.classList.contains("active")).toBe(true);

    const clear = target.querySelector<HTMLButtonElement>(".filter-clear-btn")!;
    expect(clear.getAttribute("aria-label")).toBe("Clear tag filter");
    clear.click();
    flushSync();
    expect(ontagfilter).toHaveBeenCalledWith(null);
    expect(document.activeElement).toBe(tagToggle);
  });

  it("keeps an active tag selectable when it is missing from the tag list", () => {
    const target = mountToolbar({ tags: ["work"], tagFilter: "legacy" });
    const tagToggle = target.querySelectorAll<HTMLButtonElement>(".filter-dropdown-btn")[2]!;
    tagToggle.click();
    flushSync();
    const labels = [
      ...target.querySelectorAll<HTMLButtonElement>(".dropdown-popover [role='menuitem']"),
    ].map((item) => item.textContent?.trim());
    expect(labels).toEqual(["All tags", "legacy", "work"]);
  });

  it("shows empty and no-match states in the tag menu", async () => {
    const target = mountToolbar({ tags: [] });
    const tagToggle = target.querySelectorAll<HTMLButtonElement>(".filter-dropdown-btn")[2]!;
    tagToggle.click();
    flushSync();
    expect(target.querySelector(".dropdown-empty")?.textContent?.trim()).toBe("No tags yet");

    await unmountCleanup(target);
    const searchTarget = mountToolbar({ tags: ["work"] });
    const searchToggle =
      searchTarget.querySelectorAll<HTMLButtonElement>(".filter-dropdown-btn")[2]!;
    searchToggle.click();
    flushSync();
    const search = searchTarget.querySelector<HTMLInputElement>(".dropdown-search input")!;
    search.value = "missing";
    search.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    expect(searchTarget.querySelector(".dropdown-empty")?.textContent?.trim()).toBe(
      "No matching tags",
    );
  });

  it("offers one-click clear for active source app and date filters", () => {
    const onsourceapp = vi.fn();
    const ondatefilter = vi.fn();
    const target = mountToolbar({
      sourceAppFilter: "Browser",
      onsourceapp,
      dateFilter: "today",
      ondatefilter,
    });
    const toggles = target.querySelectorAll<HTMLButtonElement>(".filter-dropdown-btn");
    expect(toggles[0]!.classList.contains("active")).toBe(true);
    expect(toggles[1]!.classList.contains("active")).toBe(true);
    const clears = target.querySelectorAll<HTMLButtonElement>(".filter-clear-btn");
    expect(clears.length).toBe(2);
    expect(clears[0]!.getAttribute("aria-label")).toBe("Clear source app filter");
    expect(clears[1]!.getAttribute("aria-label")).toBe("Clear time filter");

    clears[0]!.click();
    flushSync();
    expect(onsourceapp).toHaveBeenCalledWith("");
    expect(document.activeElement).toBe(toggles[0]);
    clears[1]!.click();
    flushSync();
    expect(ondatefilter).toHaveBeenCalledWith("all");
    expect(document.activeElement).toBe(toggles[1]);
  });
});

describe("Toolbar recording status", () => {
  it("renders a status chip only when recording is paused or skip-next is armed", async () => {
    const onrecordingstatus = vi.fn();
    generalSettings.set({ ...DEFAULT_GENERAL_SETTINGS, language: "en" });
    const target = document.createElement("div");
    document.body.append(target);
    const app = mount(Toolbar, {
      target,
      props: {
        filters: [{ id: "all", label: "All", icon: "text" }],
        activeFilter: "all",
        filterShortcutBindings: {},
        onselectfilter: () => {},
        sourceApps: [],
        sourceAppFilter: "",
        onsourceapp: () => {},
        dateFilter: "all",
        dateFilterOptions: [],
        ondatefilter: () => {},
        tags: [],
        tagFilter: null,
        ontagfilter: () => {},
        onsettings: () => {},
        recordingStatus: null,
        onrecordingstatus,
      },
    });
    cleanups.push(async () => {
      await unmount(app);
      target.remove();
    });
    flushSync();
    expect(target.querySelector(".recording-status")).toBeNull();

    await unmount(app);
    cleanups.pop();
    const paused = mount(Toolbar, {
      target,
      props: {
        filters: [{ id: "all", label: "All", icon: "text" }],
        activeFilter: "all",
        filterShortcutBindings: {},
        onselectfilter: () => {},
        sourceApps: [],
        sourceAppFilter: "",
        onsourceapp: () => {},
        dateFilter: "all",
        dateFilterOptions: [],
        ondatefilter: () => {},
        tags: [],
        tagFilter: null,
        ontagfilter: () => {},
        onsettings: () => {},
        recordingStatus: { tone: "paused", label: "Paused · 14:59", title: "Paused until 14:32" },
        onrecordingstatus,
      },
    });
    cleanups.push(async () => {
      await unmount(paused);
      target.remove();
    });
    flushSync();
    const chip = target.querySelector<HTMLButtonElement>(".recording-status")!;
    expect(chip.classList.contains("paused")).toBe(true);
    expect(chip.textContent?.trim()).toBe("Paused · 14:59");
    expect(chip.getAttribute("aria-label")).toBe("Paused until 14:32");
    chip.click();
    expect(onrecordingstatus).toHaveBeenCalledOnce();
  });
});

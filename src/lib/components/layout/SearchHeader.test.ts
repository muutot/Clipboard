import { flushSync, mount, unmount } from "svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import SearchHeader from "./SearchHeader.svelte";

// IME contract: intermediate composition text (pinyin, kana, …) must never
// reach the shared `query` binding or the route's oninput handler — otherwise
// every keystroke would search on the composing text and an Enter that
// confirms the composition would commit a partial query.

const cleanups: (() => Promise<void> | void)[] = [];
afterEach(() => {
  while (cleanups.length) cleanups.pop()?.();
});

function mountHeader() {
  const oninput = vi.fn();
  const target = document.createElement("div");
  document.body.append(target);
  const app = mount(SearchHeader, {
    target,
    props: {
      query: "",
      placeholder: "Search",
      autocomplete: "none",
      height: 44,
      fontSize: 16,
      showSuggestions: false,
      activeOptionIndex: -1,
      historyOptions: [],
      suggestionOptions: [],
      inlineSuggestionSuffix: null,
      onfocus: vi.fn(),
      oninput,
      onblur: vi.fn(),
      onkeydown: vi.fn(),
      onchoose: vi.fn(),
      onclear: vi.fn(),
    },
  });
  cleanups.push(() => {
    void unmount(app);
    target.remove();
  });
  flushSync();
  const input = target.querySelector<HTMLInputElement>("input")!;
  return { input, oninput };
}

describe("SearchHeader IME composition guard", () => {
  it("holds the bound query until compositionend, then publishes once", () => {
    const { input, oninput } = mountHeader();
    input.focus();

    input.dispatchEvent(new Event("compositionstart"));
    input.value = "nihao";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    expect(oninput).not.toHaveBeenCalled();

    input.value = "你好";
    input.dispatchEvent(new Event("compositionend"));
    flushSync();
    expect(oninput).toHaveBeenCalledTimes(1);

    // After composition ends, ordinary input keeps working.
    input.value = "你好!";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    expect(oninput).toHaveBeenCalledTimes(2);
  });

  it("publishes plain typing synchronously", () => {
    const { input, oninput } = mountHeader();
    input.value = "abc";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    flushSync();
    expect(oninput).toHaveBeenCalledTimes(1);
  });
});

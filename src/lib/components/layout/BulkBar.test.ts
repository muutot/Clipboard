import { flushSync, mount, unmount } from "svelte";
import { afterEach, expect, it, vi } from "vitest";
import { t } from "#lib/i18n/index.ts";
import BulkBar from "./BulkBar.svelte";

let target: HTMLDivElement;
let app: ReturnType<typeof mount> | undefined;
function render(props: Record<string, unknown>) {
  target = document.createElement("div");
  document.body.append(target);
  app = mount(BulkBar, {
    target,
    props: {
      selectedCount: 2,
      allSelectedFavorites: false,
      ondeselect: vi.fn(),
      oncopy: vi.fn(),
      onpasteall: vi.fn(),
      ondelete: vi.fn(),
      onfavorite: vi.fn(),
      ontags: vi.fn(),
      canTag: true,
      ...props,
    },
  });
  flushSync();
  return target;
}
const buttons = () => [...target.querySelectorAll<HTMLButtonElement>(".bulk-actions button")];
const labels = () => buttons().map((button) => button.textContent?.trim());
afterEach(async () => {
  if (app) await unmount(app);
  app = undefined;
  target?.remove();
});

it("keeps the active-selection actions unchanged", () => {
  render({});
  expect(target.querySelector(".bulk-count")?.textContent).toBe(t("bulk.selectedN", { count: 2 }));
  expect(labels()).toEqual([
    t("bulk.copy"),
    t("bulk.pasteAll"),
    t("bulk.delete"),
    t("bulk.favorite"),
    t("bulk.tag"),
  ]);
});

it("shows restore and permanent delete for a recycled selection", () => {
  const onrestore = vi.fn();
  const onpermanentdelete = vi.fn();
  const onpasteall = vi.fn();
  render({ allSelectedDeleted: true, onrestore, onpermanentdelete, onpasteall });
  const shown = labels();
  expect(shown).toEqual([t("bulk.copy"), t("bulk.restore"), t("bulk.permanentDelete")]);

  const restored = buttons()[1];
  restored.click();
  expect(onrestore).toHaveBeenCalledTimes(1);
  const permanent = buttons()[2];
  expect(permanent.classList.contains("danger")).toBe(true);
  permanent.click();
  expect(onpermanentdelete).toHaveBeenCalledTimes(1);
  expect(onpasteall).not.toHaveBeenCalled();
});

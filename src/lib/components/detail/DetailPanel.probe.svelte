<script module lang="ts">
  import type { ClipboardItem } from "#lib/types/clipboard.ts";
  export interface DetailProbeState {
    setItem?: (item: ClipboardItem | null) => void;
  }
</script>

<script lang="ts">
  import { untrack } from "svelte";
  import DetailPanel from "./DetailPanel.svelte";
  let {
    out,
    initial,
    save,
  }: {
    out: DetailProbeState;
    initial: ClipboardItem;
    save: (id: string, content: string) => Promise<boolean>;
  } = $props();
  // The initial item seeds the probe once; tests replace it through `setItem`,
  // so reading the prop untracked is intentional.
  let item = $state.raw<ClipboardItem | null>(untrack(() => initial));
  untrack(
    () =>
      (out.setItem = (next) => {
        item = next;
      }),
  );
</script>

<DetailPanel
  {item}
  mode="split"
  onclose={() => {}}
  oncopy={() => {}}
  onedit={() => {}}
  onsaveedit={save}
  onrenametitle={() => {}}
  onplainpaste={() => {}}
  onformatpaste={() => {}}
  oncleanpaste={() => {}}
  ontransform={() => {}}
  ontransformpaste={() => {}}
  onduplicate={() => {}}
  onsaveasnew={() => {}}
  oncopyfilename={() => {}}
  oncopyPath={() => {}}
  onsavetags={() => {}}
  onocrupdate={() => {}}
/>

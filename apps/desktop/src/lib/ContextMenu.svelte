<script lang="ts" module>
  /** 오른쪽 단추 메뉴의 한 줄 */
  export interface MenuItem {
    label: string;
    run?: () => void;
    disabled?: boolean;
    /** 되돌릴 수 없는 동작 (붉은 글자) */
    danger?: boolean;
    /** 이 줄 위에 구분선 */
    line?: boolean;
    /** 옆으로 펼쳐지는 메뉴 */
    items?: MenuItem[];
  }
</script>

<script lang="ts">
  // 오른쪽 단추 메뉴. 화면 밖으로 나가지 않게 자리를 잡고, Esc·바깥 누르기로 닫히며, 화살표 키로 움직인다.
  import { tick } from 'svelte';

  let { x, y, head = '', items, onclose }: {
    x: number;
    y: number;
    /** 맨 위 작은 글 (예: "3통 고름") */
    head?: string;
    items: MenuItem[];
    onclose: () => void;
  } = $props();

  const EDGE = 8;
  let root = $state<HTMLDivElement>();
  let side = $state<HTMLDivElement>();
  let at = $state({ left: 0, top: 0 });
  let sideAt = $state({ left: 0, top: 0 });
  /** 지금 가리키는 줄 (-1이면 없음) */
  let cur = $state(-1);
  /** 옆 메뉴가 펼쳐진 줄, 그 안에서 가리키는 줄 */
  let opened = $state(-1);
  let subCur = $state(-1);

  const sub = $derived(opened >= 0 ? (items[opened]?.items ?? []) : []);

  $effect(() => {
    at = { left: x, top: y };
    cur = -1;
    opened = -1;
    void tick().then(() => {
      if (!root) return;
      const box = root.getBoundingClientRect();
      at = {
        left: Math.max(EDGE, Math.min(x, window.innerWidth - box.width - EDGE)),
        top: Math.max(EDGE, Math.min(y, window.innerHeight - box.height - EDGE)),
      };
      root.focus();
    });
  });

  async function openSide(index: number, focusFirst = false) {
    if (!items[index]?.items?.length || items[index].disabled) {
      opened = -1;
      return;
    }
    opened = index;
    subCur = focusFirst ? step(items[index].items!, -1, 1) : -1;
    await tick();
    const row = root?.querySelectorAll<HTMLElement>('[data-row]')[index];
    if (!row || !side) return;
    const from = row.getBoundingClientRect();
    const box = side.getBoundingClientRect();
    const right = from.right - 4;
    sideAt = {
      left: right + box.width + EDGE <= window.innerWidth ? right : Math.max(EDGE, from.left - box.width + 4),
      top: Math.max(EDGE, Math.min(from.top - 6, window.innerHeight - box.height - EDGE)),
    };
  }

  /** 다음(또는 앞) 누를 수 있는 줄 */
  function step(list: MenuItem[], from: number, by: 1 | -1): number {
    for (let n = 1; n <= list.length; n += 1) {
      const i = (from + by * n + list.length * n) % list.length;
      if (!list[i].disabled) return i;
    }
    return -1;
  }

  function choose(item: MenuItem, index: number, inSide: boolean) {
    if (item.disabled) return;
    if (item.items?.length && !inSide) return void openSide(index, true);
    onclose();
    item.run?.();
  }

  function onkey(e: KeyboardEvent) {
    const inSide = opened >= 0 && subCur >= 0;
    if (e.key === 'Escape') {
      if (opened >= 0) opened = -1;
      else onclose();
    } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      const by = e.key === 'ArrowDown' ? 1 : -1;
      if (inSide) subCur = step(sub, subCur, by);
      else {
        cur = step(items, cur, by);
        opened = -1;
      }
    } else if (e.key === 'ArrowRight') {
      if (cur >= 0) void openSide(cur, true);
    } else if (e.key === 'ArrowLeft') {
      opened = -1;
    } else if (e.key === 'Enter' || e.key === ' ') {
      if (inSide) choose(sub[subCur], subCur, true);
      else if (cur >= 0) choose(items[cur], cur, false);
    } else return;
    e.preventDefault();
    e.stopPropagation();
  }

  $effect(() => {
    // 옆 메뉴에서 가리키는 줄이 보이게
    if (opened >= 0 && subCur >= 0) side?.querySelectorAll<HTMLElement>('[data-row]')[subCur]?.scrollIntoView({ block: 'nearest' });
  });
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="veil" onmousedown={onclose} oncontextmenu={(e) => { e.preventDefault(); onclose(); }}></div>
<div class="drop ctx" role="menu" tabindex="-1" bind:this={root} style="left:{at.left}px;top:{at.top}px" onkeydown={onkey} oncontextmenu={(e) => e.preventDefault()}>
  {#if head}<div class="sec">{head}</div>{/if}
  {#each items as item, i (i)}
    {#if item.line}<div class="rule"></div>{/if}
    <button
      type="button"
      role="menuitem"
      data-row
      class="ctx-row"
      class:cur={cur === i || opened === i}
      class:danger={item.danger}
      disabled={item.disabled}
      aria-haspopup={item.items?.length ? 'menu' : undefined}
      onmouseenter={() => { cur = i; void openSide(i); }}
      onclick={() => choose(item, i, false)}
    >
      <span>{item.label}</span>
      {#if item.items?.length}<span class="more" aria-hidden="true">›</span>{/if}
    </button>
  {/each}
</div>
{#if opened >= 0}
  <div class="drop ctx ctx-side" role="menu" tabindex="-1" bind:this={side} style="left:{sideAt.left}px;top:{sideAt.top}px" oncontextmenu={(e) => e.preventDefault()}>
    {#each sub as item, i (i)}
      {#if item.line}<div class="rule"></div>{/if}
      <button type="button" role="menuitem" data-row class="ctx-row" class:cur={subCur === i} class:danger={item.danger} disabled={item.disabled} onmouseenter={() => (subCur = i)} onclick={() => choose(item, i, true)}>
        <span>{item.label}</span>
      </button>
    {/each}
  </div>
{/if}

<style>
  .veil { position: fixed; inset: 0; z-index: 200; }
  .ctx { position: fixed; z-index: 201; max-width: 320px; outline: none; }
  .ctx { max-height: calc(100vh - 16px); overflow-y: auto; box-sizing: border-box; }
  .ctx-side { max-height: min(60vh, 440px); overflow-y: auto; }
  .ctx-row {
    display: flex; align-items: center; gap: 16px; width: 100%; padding: 6px 12px; border: 0; background: none;
    color: var(--ink); font: inherit; text-align: left; border-radius: var(--r-sm); cursor: pointer; white-space: nowrap;
  }
  .ctx-row span:first-child { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .ctx-row.cur { background: var(--hover); }
  .ctx-row:disabled { color: var(--faint); cursor: default; background: none; }
  .ctx-row.danger:not(:disabled) { color: var(--seal-deep); }
  .more { margin-left: auto; color: var(--faint); }
  .rule { height: 1px; margin: 5px 6px; background: var(--line-soft); }
</style>

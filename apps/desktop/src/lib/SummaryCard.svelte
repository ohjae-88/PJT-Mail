<script lang="ts">
  // 편지 목록에서 줄 위에 마우스를 올리면 뜨는 요약 카드. 누를 것이 없어 마우스를 가로채지 않는다.
  import { CATEGORY_NAME, SOURCE_NAME, type MessageSummary } from './api';

  let { mail, anchor }: {
    mail: MessageSummary;
    /** 마우스를 올린 줄의 자리 */
    anchor: DOMRect;
  } = $props();

  const WIDTH = 340;
  const c = $derived(mail.classification);
  /** 줄 오른쪽에 자리가 있으면 거기에, 없으면 줄 아래에 둔다. */
  const place = $derived.by(() => {
    const beside = anchor.right + 8 + WIDTH <= window.innerWidth;
    const left = beside ? anchor.right + 8 : Math.max(8, Math.min(anchor.left + 24, window.innerWidth - WIDTH - 8));
    const top = beside ? anchor.top : anchor.bottom + 4;
    // 화면 아래로 넘치지 않게 (카드 높이는 넉넉히 200으로 본다)
    return `left:${left}px; top:${Math.max(8, Math.min(top, window.innerHeight - 200))}px; width:${WIDTH}px`;
  });
</script>

{#if c}
  <div class="card" role="tooltip" style={place}>
    <div class="sec">AI 요약</div>
    <div class="sum">{c.summary}</div>
    <div class="why">{SOURCE_NAME[c.source]} 분류 · {CATEGORY_NAME[c.category]}{c.needsReply ? ' · 답장 필요' : ''}{c.reason ? ` · ${c.reason}` : ''}</div>
    {#if mail.snippet}
      <div class="sec gap">본문 첫머리</div>
      <div class="snip">{mail.snippet}</div>
    {/if}
  </div>
{/if}

<style>
  .card { position: fixed; z-index: 90; box-sizing: border-box; padding: 12px 14px; border: 1px solid var(--line); border-radius: var(--r); background: var(--raise); box-shadow: var(--pop-shadow); color: var(--ink); pointer-events: none; }
  .sec { font-size: 11px; font-weight: 700; letter-spacing: 0.06em; color: var(--ink-soft); margin-bottom: 4px; }
  .sec.gap { margin-top: 10px; }
  .sum { font-weight: 600; line-height: 1.5; word-break: break-word; }
  .why { margin-top: 4px; font-size: var(--fs-sm); color: var(--ink-soft); line-height: 1.5; }
  .snip { font-size: var(--fs-sm); color: var(--ink-soft); line-height: 1.5; display: -webkit-box; -webkit-line-clamp: 3; line-clamp: 3; -webkit-box-orient: vertical; overflow: hidden; word-break: break-word; }
</style>

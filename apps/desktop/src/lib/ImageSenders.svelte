<script lang="ts">
  // 바깥 그림을 항상 보는 발신자 목록을 고치는 팝업. 주소(a@b.c)와 도메인(@b.c)을 함께 둔다.
  import { api } from './api';

  let { list, onchange, onclose }: {
    list: string[];
    onchange: (list: string[]) => void;
    onclose: () => void;
  } = $props();

  let input = $state('');
  let error = $state('');

  const domains = $derived(list.filter((e) => e.startsWith('@')));
  const people = $derived(list.filter((e) => !e.startsWith('@')));

  async function set(entry: string, on: boolean) {
    error = '';
    try {
      onchange(await api.setImageSender(entry, on));
      if (on) input = '';
    } catch (e) {
      error = String(e);
    }
  }

  function add(e: SubmitEvent) {
    e.preventDefault();
    if (input.trim()) void set(input, true);
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && onclose()} />

<div class="modal-mask">
  <div class="modal" role="dialog" aria-modal="true" aria-labelledby="img-title">
    <h3 id="img-title">그림을 항상 보는 발신자</h3>
    <p>여기에 있는 발신자의 메일은 바깥 그림을 막지 않습니다. 도메인(@b.c)으로 넣으면 그 도메인에서 오는 메일을 모두 묶습니다.</p>

    <form class="add" onsubmit={add}>
      <input class="input" aria-label="더할 주소나 도메인" autocomplete="off" spellcheck="false" placeholder="kim@scourt.go.kr 또는 @scourt.go.kr" bind:value={input} />
      <button class="btn" type="submit" disabled={!input.trim()}>더하기</button>
    </form>
    {#if error}<div class="band fix">{error}</div>{/if}

    <div class="lists">
      <div class="sec">도메인 <span class="num">{domains.length}</span></div>
      {#if domains.length === 0}
        <div class="muted none">묶어 둔 도메인이 없습니다.</div>
      {:else}
        {#each domains as entry (entry)}
          <div class="item">
            <span class="name">{entry}</span>
            <button class="btn btn-text btn-sm" onclick={() => set(entry, false)}>다시 막기</button>
          </div>
        {/each}
        <div class="muted hint">보낸 곳 확인(SPF·DKIM)에 실패한 메일은 도메인이 같아도 그림을 막습니다.</div>
      {/if}

      <div class="sec">주소 <span class="num">{people.length}</span></div>
      {#if people.length === 0}
        <div class="muted none">고른 주소가 없습니다.</div>
      {:else}
        {#each people as entry (entry)}
          <div class="item">
            <span class="name">{entry}</span>
            <button class="btn btn-text btn-sm" onclick={() => set(entry, false)}>다시 막기</button>
          </div>
        {/each}
      {/if}
    </div>

    <div class="actions">
      <button class="btn btn-primary" onclick={onclose}>닫기</button>
    </div>
  </div>
</div>

<style>
  .modal { width: min(520px, 94vw); max-height: 88vh; display: flex; flex-direction: column; box-sizing: border-box; }
  .add { display: flex; gap: 8px; margin-bottom: 12px; }
  .add .input { flex: 1; min-width: 0; }
  .lists { flex: 1; min-height: 80px; overflow: auto; margin-bottom: 16px; }
  .sec { margin: 12px 0 4px; font-size: 11px; font-weight: 700; letter-spacing: 0.06em; color: var(--ink-soft); }
  .sec:first-child { margin-top: 0; }
  .item { display: flex; align-items: center; justify-content: space-between; gap: 12px; padding: 4px 0; border-top: 1px solid var(--line-soft); }
  .name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .none, .hint { font-size: var(--fs-sm); padding: 4px 0; }
  .band { margin-bottom: 12px; }
</style>

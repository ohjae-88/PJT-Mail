<script lang="ts">
  // AI 격리함: 스팸으로 보여 격리한 메일. 지우지 않고 여기 모아 두었다가 사용자가 복구하거나 휴지통으로 보낸다.
  import { onMount } from 'svelte';
  import { api, onMailChanged, type Account, type MessageSummary } from './api';
  import { fullTime } from './format';
  import { openMailWindow } from './popout';

  let { accounts, onchange }: {
    accounts: Account[];
    /** 목록이 바뀌었다 (건수 다시 읽기) */
    onchange: () => void;
  } = $props();

  let rows = $state<MessageSummary[]>([]);
  let loaded = $state(false);
  let error = $state('');
  let notice = $state('');
  let busy = $state(false);
  /** 고른 메일 */
  let picked = $state<number[]>([]);
  /** 복구할 때 그 보낸 곳을 허용 목록에 넣는다 */
  let allow = $state(true);

  const label = (id: number) => accounts.find((a) => a.id === id)?.label ?? '';
  const allPicked = $derived(rows.length > 0 && picked.length === rows.length);

  async function load() {
    try {
      rows = await api.listMessages({ role: 'quarantine', limit: 500 });
      picked = picked.filter((id) => rows.some((r) => r.id === id));
      error = '';
    } catch (e) {
      error = String(e);
    } finally {
      loaded = true;
    }
  }

  onMount(() => {
    void load();
    const stop = onMailChanged(() => void load());
    return () => void stop.then((f) => f());
  });

  function toggle(id: number, on: boolean) {
    picked = on ? [...picked, id] : picked.filter((p) => p !== id);
  }

  /** 고른 메일에 차례로 적용한다. 하나가 실패해도 나머지는 계속한다. */
  async function apply(job: (id: number) => Promise<boolean>, done: (n: number) => string) {
    busy = true;
    error = '';
    let ok = 0;
    let later = false;
    for (const id of picked) {
      try {
        later = (await job(id)) || later;
        ok += 1;
      } catch (e) {
        error = String(e);
      }
    }
    notice = ok ? done(ok) + (later ? ' 연결이 끊겨 있어, 다시 연결되면 서버에 반영합니다.' : '') : '';
    picked = [];
    busy = false;
    await load();
    onchange();
  }

  const restore = () => apply((id) => api.restoreMessage(id, allow), (n) => `${n}통을 받은편지함으로 되돌렸습니다.`);
  const trash = () => apply((id) => api.trashMessage(id), (n) => `${n}통을 휴지통으로 옮겼습니다.`);
</script>

<section class="view main">
  <div class="page-head">
    <h1>AI 격리함</h1>
    <span class="sub">스팸으로 보여 받은편지함에서 빼 둔 메일 {rows.length}통 · 자동으로 지우지 않습니다</span>
  </div>
  {#if error}<div class="band fix">{error}</div>{/if}
  {#if notice}<div class="band">{notice}</div>{/if}
  {#if !loaded}
    <div class="empty-note">불러오는 중…</div>
  {:else if rows.length === 0}
    <div class="empty-note">격리한 메일이 없습니다. 스팸으로 보이는 메일이 오면 메일 서버의 "AI-격리" 폴더로 옮겨 여기에 보여 줍니다.</div>
  {:else}
    <div class="bar">
      <button class="btn btn-primary" disabled={busy || picked.length === 0} onclick={restore}>받은편지함으로 복구{picked.length ? ` (${picked.length})` : ''}</button>
      <button class="btn" disabled={busy || picked.length === 0} onclick={trash}>휴지통으로</button>
      <label class="opt"><input type="checkbox" bind:checked={allow} /> 복구한 보낸 곳은 앞으로 격리하지 않기</label>
    </div>
    <div class="table-wrap">
      <table class="table">
        <thead>
          <tr>
            <th class="check"><input type="checkbox" aria-label="모두 고르기" checked={allPicked} onchange={(e) => (picked = e.currentTarget.checked ? rows.map((r) => r.id) : [])} /></th>
            <th>보낸 사람</th><th>제목</th><th>격리한 까닭</th><th class="num">스팸 점수</th><th>계정</th><th>받은 때</th>
          </tr>
        </thead>
        <tbody>
          {#each rows as m (m.id)}
            <tr class:picked={picked.includes(m.id)}>
              <td class="check"><input type="checkbox" aria-label="고르기" checked={picked.includes(m.id)} onchange={(e) => toggle(m.id, e.currentTarget.checked)} /></td>
              <td class="who" title={m.from?.email}>{m.from?.name || m.from?.email || '(보낸 사람 없음)'}</td>
              <td class="subj"><button class="btn btn-text open" title="별도 창으로 열어 보기" onclick={() => openMailWindow(m.id, m.subject)}>{m.subject || '(제목 없음)'}</button></td>
              <td class="muted why">{m.classification?.reason ?? '다른 곳에서 옮겨 둔 메일'}</td>
              <td class="num">{m.classification?.spamScore ?? ''}</td>
              <td><span class="tag">{label(m.accountId)}</span></td>
              <td class="num when">{fullTime(m.date)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style>
  .bar { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; margin-bottom: 12px; }
  .opt { display: inline-flex; align-items: center; gap: 6px; margin-left: 8px; font-size: var(--fs-sm); color: var(--ink-soft); cursor: pointer; }
  .opt input, .check input { accent-color: var(--gold-deep); }
  .check { width: 28px; }
  .who, .why { max-width: 200px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .subj { max-width: 320px; }
  .open { padding: 0; height: auto; max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; display: block; text-align: left; }
  .when { white-space: nowrap; }
</style>

<script lang="ts">
  // 보낼 편지함: 예약한 메일, 곧 나갈 메일, 보내지 못했거나 때를 놓친 메일. 여기서 지금 보내거나 취소한다.
  import { onMount } from 'svelte';
  import { api, onOutbox, type Account, type Draft, type OutboxItem } from './api';
  import { fullTime } from './format';

  let { accounts, onedit, onchange }: {
    accounts: Account[];
    /** 취소한 메일을 쓰기 창에 되살린다 */
    onedit: (draft: Draft) => void;
    onchange: () => void;
  } = $props();

  let items = $state<OutboxItem[]>([]);
  let loaded = $state(false);
  let error = $state('');

  const label = (id: number) => accounts.find((a) => a.id === id)?.label ?? '';
  const STATE: Record<OutboxItem['state'], { name: string; cls: string }> = {
    waiting: { name: '기다리는 중', cls: '' },
    sending: { name: '보내는 중', cls: 'run' },
    failed: { name: '보내지 못함', cls: 'bad' },
    held: { name: '때를 놓침', cls: 'bad' },
  };

  async function load() {
    try {
      items = await api.listOutbox();
    } catch (e) {
      error = String(e);
    } finally {
      loaded = true;
    }
  }

  onMount(() => {
    void load();
    const stop = onOutbox(() => void load());
    return () => void stop.then((f) => f());
  });

  async function run(job: () => Promise<unknown>) {
    error = '';
    try {
      await job();
    } catch (e) {
      error = String(e);
    }
    await load();
    onchange();
  }

  const sendNow = (id: number) => run(() => api.sendOutboxNow(id));
  const cancel = (id: number) =>
    run(async () => {
      const draft = await api.cancelOutbox(id);
      if (draft) onedit(draft);
    });
</script>

<section class="view main">
  <div class="page-head">
    <h1>보낼 편지함</h1>
    <span class="sub">예약한 메일과 아직 나가지 않은 메일 {items.length}통</span>
  </div>
  {#if error}<div class="band fix">{error}</div>{/if}
  {#if items.some((i) => i.state === 'held')}
    <div class="band warn">앱이 꺼져 있던 동안 보낼 시각이 지난 메일이 있습니다. 혼자 보내지 않고 기다렸습니다. 보낼지 취소할지 정해 주세요.</div>
  {/if}
  {#if !loaded}
    <div class="empty-note">불러오는 중…</div>
  {:else if items.length === 0}
    <div class="empty-note">보낼 메일이 없습니다. 쓰기 창의 "예약…"으로 보낼 시각을 정하면 여기에 모입니다.</div>
  {:else}
    <div class="table-wrap">
      <table class="table">
        <thead><tr><th>받는 사람</th><th>제목</th><th>보낼 때</th><th>상태</th><th>계정</th><th></th></tr></thead>
        <tbody>
          {#each items as m (m.id)}
            <tr>
              <td class="who" title={m.recipients}>{m.recipients}</td>
              <td class="subj" title={m.subject}>{m.subject || '(제목 없음)'}</td>
              <td class="num when">{fullTime(m.sendAt)}</td>
              <td>
                <span class="badge sm {STATE[m.state].cls}">{STATE[m.state].name}</span>
                {#if m.error}<div class="muted why" title={m.error}>{m.error}</div>{/if}
              </td>
              <td><span class="tag">{label(m.accountId)}</span></td>
              <td class="acts">
                {#if m.state !== 'sending'}
                  <button class="btn btn-sm" onclick={() => sendNow(m.id)}>지금 보내기</button>
                  <button class="btn btn-sm" onclick={() => cancel(m.id)}>취소하고 고치기</button>
                {/if}
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style>
  .who, .subj { max-width: 260px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .when { white-space: nowrap; text-align: left; }
  .why { max-width: 240px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: var(--fs-sm); margin-top: 2px; }
  .muted { color: var(--ink-soft); }
  .acts { white-space: nowrap; text-align: right; }
  .acts .btn + .btn { margin-left: 4px; }
</style>

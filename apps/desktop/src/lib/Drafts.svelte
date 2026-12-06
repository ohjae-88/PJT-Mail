<script lang="ts">
  // 임시 저장: 쓰다가 닫은 메일. 이 PC에만 저장되어 있다(서버의 임시보관함과는 별개).
  import { onMount } from 'svelte';
  import { api, type Account, type DraftInfo } from './api';
  import { fullTime } from './format';

  let { accounts, onopen, onchange }: {
    accounts: Account[];
    /** 고른 메일을 이어 쓴다 */
    onopen: (id: number) => void;
    /** 목록이 바뀌었다 (건수 다시 읽기) */
    onchange: () => void;
  } = $props();

  let rows = $state<DraftInfo[]>([]);
  let loaded = $state(false);
  let error = $state('');

  const label = (id: number | null) => accounts.find((a) => a.id === id)?.label ?? '';

  async function load() {
    try {
      rows = await api.listDrafts();
      error = '';
    } catch (e) {
      error = String(e);
    } finally {
      loaded = true;
    }
  }
  onMount(() => {
    void load();
    const again = () => void load();
    window.addEventListener('focus', again);
    return () => window.removeEventListener('focus', again);
  });

  async function remove(d: DraftInfo) {
    if (!confirm(`"${d.subject || '(제목 없음)'}" 쓰던 메일을 버릴까요?`)) return;
    await api.deleteDraft(d.id);
    await load();
    onchange();
  }
</script>

<section class="view main">
  <div class="page-head">
    <h1>임시 저장</h1>
    <span class="sub">쓰다가 닫은 메일 {rows.length}건 · 이 PC에만 저장됩니다</span>
  </div>
  {#if error}<div class="band fix">{error}</div>{/if}
  {#if !loaded}
    <div class="empty-note">불러오는 중…</div>
  {:else if rows.length === 0}
    <div class="empty-note">임시 저장한 메일이 없습니다. 메일을 쓰다가 닫으면 여기에 남습니다.</div>
  {:else}
    <div class="table-wrap">
      <table class="table">
        <thead><tr><th>제목</th><th>받는 사람</th><th>계정</th><th>저장한 때</th><th></th></tr></thead>
        <tbody>
          {#each rows as d (d.id)}
            <tr>
              <td><button class="btn btn-text open" onclick={() => onopen(d.id)}>{d.subject || '(제목 없음)'}</button></td>
              <td class="muted to">{d.recipients}</td>
              <td>{#if label(d.accountId)}<span class="tag">{label(d.accountId)}</span>{/if}</td>
              <td class="num">{fullTime(d.updated)}</td>
              <td class="acts">
                <button class="btn btn-sm" onclick={() => onopen(d.id)}>이어 쓰기</button>
                <button class="btn btn-text btn-sm del" onclick={() => remove(d)}>버리기</button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style>
  .open { padding: 0; height: auto; text-align: left; white-space: normal; }
  .to { max-width: 260px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .acts { text-align: right; white-space: nowrap; }
</style>

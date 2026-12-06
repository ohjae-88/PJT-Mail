<script lang="ts">
  // 승인 대기: 채팅 AI(MCP)가 올린 요청을 사용자가 보고 승인하거나 거절한다. 승인하기 전에는 아무것도 실행되지 않는다.
  import { onMount } from 'svelte';
  import { api, onMcp, type McpRequest } from './api';
  import { fullTime, listTime } from './format';

  let { onchange }: { onchange: () => void } = $props();

  let items = $state<McpRequest[]>([]);
  let loaded = $state(false);
  let error = $state('');
  let notice = $state('');
  /** 처리 중인 요청 */
  let busy = $state<number | null>(null);

  const waiting = $derived(items.filter((r) => r.state === 'pending'));
  const past = $derived(items.filter((r) => r.state !== 'pending'));

  const KIND: Record<McpRequest['kind'], string> = { trash: '휴지통으로', move: '폴더로 옮기기', mark: '읽음 표시', send: '메일 보내기' };
  const STATE: Record<McpRequest['state'], { name: string; cls: string }> = {
    pending: { name: '승인 대기', cls: 'run' },
    done: { name: '승인 · 실행함', cls: 'ok' },
    rejected: { name: '거절함', cls: '' },
    failed: { name: '실행 못 함', cls: 'bad' },
  };

  async function load() {
    try {
      items = await api.mcpRequests();
    } catch (e) {
      error = String(e);
    } finally {
      loaded = true;
    }
  }

  onMount(() => {
    void load();
    const stop = onMcp(() => void load());
    return () => void stop.then((f) => f());
  });

  async function decide(r: McpRequest, approve: boolean) {
    busy = r.id;
    error = '';
    notice = '';
    try {
      if (approve) notice = await api.mcpApprove(r.id);
      else await api.mcpReject(r.id);
    } catch (e) {
      error = String(e);
    }
    busy = null;
    await load();
    onchange();
  }
</script>

<section class="view main">
  <div class="page-head">
    <h1>승인 대기</h1>
    <span class="sub">채팅 AI가 올린 요청 {waiting.length}건</span>
  </div>
  <div class="band warn ap-wide">
    채팅 AI가 올린 요청입니다. <b>승인하기 전에는 아무것도 실행되지 않습니다.</b>
    AI가 메일 내용에 적힌 글에 속아 올린 요청일 수도 있으니, 대상과 내용을 확인한 뒤 승인해 주세요.
  </div>
  {#if error}<div class="band fix ap-wide">{error}</div>{/if}
  {#if notice}<div class="band ap-wide">{notice}</div>{/if}

  {#if !loaded}
    <div class="empty-note">불러오는 중…</div>
  {:else if waiting.length === 0}
    <div class="empty-note">승인을 기다리는 요청이 없습니다.</div>
  {:else}
    {#each waiting as r (r.id)}
      <div class="panel ap-card">
        <div class="ap-top">
          <b>{r.summary}</b>
          <span class="tag">{r.account}</span>
          <span class="ap-when num">{fullTime(r.created)}</span>
        </div>
        {#if r.reason}<p class="ap-reason"><span class="ap-key">AI가 적은 까닭</span>{r.reason}</p>{/if}

        {#if r.letter}
          <dl class="ap-letter">
            <dt>받는 사람</dt><dd>{r.letter.to.join(', ')}</dd>
            {#if r.letter.cc.length}<dt>참조</dt><dd>{r.letter.cc.join(', ')}</dd>{/if}
            <dt>제목</dt><dd>{r.letter.subject}</dd>
            {#if r.letter.replyTo}<dt>답장할 메일</dt><dd>{r.letter.replyTo}</dd>{/if}
          </dl>
          <div class="ap-body">{r.letter.body}</div>
          <p class="ap-hint">승인하면 보낼 편지함에 들어가 10초 뒤에 나갑니다. 그 사이 "보내기 취소"로 거둘 수 있습니다.</p>
        {:else}
          <div class="table-wrap ap-mails">
            <table class="table">
              <thead><tr><th>보낸 사람</th><th>제목</th><th>받은 때</th><th>지금 폴더</th></tr></thead>
              <tbody>
                {#each r.mails as m (m.id)}
                  <tr>
                    <td class="ap-cut">{m.sender || '(보낸 사람 없음)'}</td>
                    <td class="ap-cut" title={m.subject}>{m.subject || '(제목 없음)'}</td>
                    <td class="num ap-date">{listTime(m.date)}</td>
                    <td class="ap-cut">{m.folder}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
          {#if r.missing}<p class="ap-hint">요청에 든 메일 {r.missing}통은 이미 없어 빠집니다.</p>{/if}
          {#if r.kind === 'trash'}<p class="ap-hint">휴지통으로 옮깁니다. 완전히 지우지 않으므로 휴지통에서 되살릴 수 있습니다.</p>{/if}
        {/if}

        <div class="ap-acts">
          <button class="btn btn-text" disabled={busy !== null} onclick={() => decide(r, false)}>거절</button>
          <button class="btn" disabled={busy !== null || (!r.letter && r.mails.length === 0)} onclick={() => decide(r, true)}>
            {busy === r.id ? '실행하는 중…' : r.kind === 'send' ? '승인하고 보내기' : '승인하고 실행'}
          </button>
        </div>
      </div>
    {/each}
  {/if}

  {#if past.length}
    <div class="sec-name">지난 요청</div>
    <div class="table-wrap">
      <table class="table">
        <thead><tr><th>올린 때</th><th>종류</th><th>요청</th><th>계정</th><th>결과</th><th>남긴 글</th></tr></thead>
        <tbody>
          {#each past as r (r.id)}
            <tr>
              <td class="num ap-date">{fullTime(r.created)}</td>
              <td class="ap-date">{KIND[r.kind]}</td>
              <td class="ap-cut" title={r.summary}>{r.summary}</td>
              <td><span class="tag">{r.account}</span></td>
              <td><span class="badge sm {STATE[r.state].cls}">{STATE[r.state].name}</span></td>
              <td class="ap-cut ap-soft" title={r.note}>{r.note}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style>
  .ap-wide, .ap-card { max-width: 860px; box-sizing: border-box; }
  .ap-card { margin-bottom: 12px; }
  .ap-top { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; margin-bottom: 8px; }
  .ap-when { margin-left: auto; font-size: var(--fs-sm); color: var(--ink-soft); }
  .ap-reason { margin: 0 0 12px; font-size: var(--fs-sm); line-height: 1.6; color: var(--ink-soft); }
  .ap-key { margin-right: 8px; font-weight: 600; color: var(--ink); }
  .ap-letter { display: grid; grid-template-columns: max-content 1fr; gap: 4px 12px; margin: 0 0 8px; font-size: var(--fs-sm); }
  .ap-letter dt { color: var(--ink-soft); }
  .ap-letter dd { margin: 0; min-width: 0; word-break: break-word; }
  .ap-body { max-height: 260px; overflow: auto; padding: 12px; border: 1px solid var(--line); border-radius: var(--r); background: var(--tint); white-space: pre-wrap; word-break: break-word; line-height: 1.6; }
  .ap-mails { max-height: 260px; overflow: auto; }
  .ap-hint { margin: 8px 0 0; font-size: var(--fs-sm); color: var(--ink-soft); }
  .ap-acts { display: flex; justify-content: flex-end; gap: 8px; margin-top: 12px; }
  .ap-cut { max-width: 280px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ap-date { white-space: nowrap; text-align: left; }
  .ap-soft { color: var(--ink-soft); }
  .sec-name { margin: 24px 0 8px; font-size: 11px; font-weight: 700; letter-spacing: 0.06em; color: var(--ink-soft); }
</style>

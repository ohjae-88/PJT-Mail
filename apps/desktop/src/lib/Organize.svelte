<script lang="ts">
  // AI 폴더 정리: 제안 목록을 보여 주고, 사용자가 고른 줄만 옮긴다. 이 창을 닫으면 아무것도 옮기지 않는다.
  import { onMount } from 'svelte';
  import { api, folderName, type Folder, type OrganizePlan } from './api';
  import { listTime } from './format';

  let { ids, folders, onclose, ondone }: {
    /** 정리할 메일 */
    ids: number[];
    /** 계정별 폴더 */
    folders: Record<number, Folder[]>;
    onclose: () => void;
    /** 옮긴 뒤: 알림 글, 실패한 까닭 */
    ondone: (text: string, error: string) => void;
  } = $props();

  interface Line {
    id: number;
    sender: string;
    subject: string;
    date: number;
    folderId: number;
    reason: string;
    source: 'local' | 'ai' | '';
    on: boolean;
    /** '' 그대로 둠 / 'new' 새 폴더 / 폴더 번호 */
    choice: string;
    newName: string;
  }

  let plan = $state<OrganizePlan | null>(null);
  let lines = $state<Line[]>([]);
  let error = $state('');
  let busy = $state(false);

  const all = $derived(plan ? (folders[plan.accountId] ?? []) : []);
  /** 정리해 넣을 수 있는 폴더 (사용자가 만든 폴더·보관함·받은편지함) */
  const homes = $derived(all.filter((f) => f.role === 'other' || f.role === 'archive' || f.role === 'inbox'));
  const nameOf = (id: number) => {
    const f = all.find((x) => x.id === id);
    return f ? folderName(f) : '';
  };
  const ready = (l: Line) => l.on && (l.choice === 'new' ? l.newName.trim() !== '' : l.choice !== '');
  const count = $derived(lines.filter(ready).length);
  const suggested = $derived(lines.filter((l) => l.source).length);

  onMount(async () => {
    try {
      const got = await api.organizeSuggest(ids);
      lines = got.rows.map((r) => ({
        id: r.id,
        sender: r.sender,
        subject: r.subject,
        date: r.date,
        folderId: r.folderId,
        reason: r.reason,
        source: r.source,
        on: r.target !== null,
        choice: r.target === null ? '' : r.target.kind === 'new' ? 'new' : String(r.target.folderId),
        newName: r.target?.kind === 'new' ? r.target.name : '',
      }));
      // 제안이 있는 줄을 위로
      lines.sort((a, b) => Number(b.on) - Number(a.on));
      plan = got;
    } catch (e) {
      error = String(e);
    }
  });

  function pickFolder(l: Line, choice: string) {
    l.choice = choice;
    l.on = choice !== '';
  }

  async function move() {
    busy = true;
    error = '';
    try {
      const moves = lines.filter(ready).map((l) => ({
        id: l.id,
        folderId: l.choice === 'new' ? null : Number(l.choice),
        newName: l.choice === 'new' ? l.newName.trim() : null,
      }));
      const r = await api.organizeApply(moves);
      const n = r.done + r.later;
      ondone(
        n ? `${n}통을 폴더로 옮겼습니다.${r.later ? ' 연결이 끊겨 있어, 다시 연결되면 서버에 반영합니다.' : ''} 설정 > 활동 기록에서 되돌릴 수 있습니다.` : '',
        r.failed ? `${r.failed}통은 옮기지 못했습니다. ${r.error ?? ''}` : '',
      );
    } catch (e) {
      error = String(e);
      busy = false;
    }
  }
</script>

<div class="modal-mask">
  <div class="modal wide">
    <h3>AI로 폴더 정리</h3>
    {#if error}<div class="band fix">{error}</div>{/if}
    {#if !plan}
      {#if !error}<p>메일 {ids.length}통을 어느 폴더에 넣으면 좋을지 살펴보는 중…</p>{/if}
      <div class="actions"><button class="btn" onclick={onclose}>닫기</button></div>
    {:else}
      <p>
        메일 {lines.length}통 가운데 {suggested}통에 옮길 폴더를 제안합니다. 아래에서 고치거나 뺄 수 있고,
        <b>"옮기기"를 눌러야만</b> 옮깁니다. 휴지통·스팸으로는 옮기지 않습니다.
      </p>
      {#if plan.aiNote}
        <div class="band warn">AI에 묻지 않았습니다. {plan.aiNote} 이 컴퓨터 안에서 찾은 제안만 보여 줍니다.</div>
      {:else if plan.askedAi}
        <div class="band">{plan.askedAi}통은 AI에 물었습니다 (보낸 사람·제목·본문 첫 줄과 폴더 이름만 보냈습니다).</div>
      {/if}
      {#if plan.skipped}<div class="band">다른 계정의 메일 {plan.skipped}통은 뺐습니다. 계정 하나씩 정리합니다.</div>{/if}

      <div class="table-wrap scroll">
        <table class="table">
          <thead>
            <tr><th class="check"></th><th>메일</th><th>지금 폴더</th><th>옮길 폴더</th><th>까닭</th></tr>
          </thead>
          <tbody>
            {#each lines as l (l.id)}
              <tr class:picked={ready(l)}>
                <td class="check"><input type="checkbox" aria-label="이 메일 옮기기" disabled={l.choice === ''} bind:checked={l.on} /></td>
                <td class="o-mail">
                  <div class="o-who">{l.sender || '(보낸 사람 없음)'} <span class="muted num">{listTime(l.date)}</span></div>
                  <div class="o-subj" title={l.subject}>{l.subject || '(제목 없음)'}</div>
                </td>
                <td class="now">{nameOf(l.folderId)}</td>
                <td class="to">
                  <select class="select" aria-label="옮길 폴더" value={l.choice} onchange={(e) => pickFolder(l, e.currentTarget.value)}>
                    <option value="">그대로 둠</option>
                    {#each homes.filter((f) => f.id !== l.folderId) as f (f.id)}
                      <option value={String(f.id)}>{folderName(f)}</option>
                    {/each}
                    <option value="new">새 폴더 만들기…</option>
                  </select>
                  {#if l.choice === 'new'}
                    <input class="input" aria-label="새 폴더 이름" placeholder="새 폴더 이름" maxlength="40" bind:value={l.newName} />
                  {/if}
                </td>
                <td class="why">
                  {#if l.source === 'ai'}<span class="tag tag-c-blue">AI</span>{:else if l.source === 'local'}<span class="tag">이 PC</span>{/if}
                  <span class="muted">{l.reason}</span>
                </td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>

      <div class="actions">
        <button class="btn" disabled={busy} onclick={onclose}>그만두기</button>
        <button class="btn btn-primary" disabled={busy || count === 0} onclick={move}>{busy ? '옮기는 중…' : `고른 ${count}통 옮기기`}</button>
      </div>
    {/if}
  </div>
</div>

<style>
  .modal.wide { width: min(980px, 94vw); max-height: 90vh; display: flex; flex-direction: column; box-sizing: border-box; }
  .modal.wide > * { flex: none; }
  .scroll { flex: 1 1 auto; min-height: 120px; overflow: auto; margin-bottom: 16px; }
  .scroll th { position: sticky; top: 0; z-index: 1; }
  .check { width: 28px; }
  .check input { accent-color: var(--gold-deep); }
  .o-mail { max-width: 300px; }
  .o-who, .o-subj { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .o-who { font-size: var(--fs-sm); color: var(--ink-soft); }
  .now { white-space: nowrap; color: var(--ink-soft); max-width: 140px; overflow: hidden; text-overflow: ellipsis; }
  .to { min-width: 180px; }
  .to .select, .to .input { width: 100%; height: var(--h-control-sm); font-size: var(--fs-sm); box-sizing: border-box; }
  .to .input { margin-top: 4px; }
  .why { font-size: var(--fs-sm); min-width: 160px; }
  .muted { color: var(--ink-soft); }
</style>

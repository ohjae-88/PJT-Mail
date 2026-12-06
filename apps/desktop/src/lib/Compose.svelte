<script lang="ts">
  // 메일 쓰기 카드. 본 창의 팝업 카드와 별도 창이 함께 쓴다.
  import { onDestroy, onMount } from 'svelte';
  import AddressField from './AddressField.svelte';
  import { api, type Account, type Draft, type Signature, type Template } from './api';
  import { placeSignature, signatureHtml } from './signature';
  import { parseAddresses, readFile } from './compose';
  import { fileSize, fullTime, listTime, localInput } from './format';

  let { draft = $bindable(), accounts, title, onsent, onclose, onpopout }: {
    draft: Draft;
    accounts: Account[];
    title: string;
    onsent: () => void;
    /** 닫았다. 쓰던 내용을 임시 저장했으면 true */
    onclose: (saved: boolean) => void;
    /** 주면 오른쪽 위에 "별도 창으로 열기" 단추가 보인다 */
    onpopout?: () => void;
  } = $props();

  /** 이 크기를 넘으면 받는 서버가 거절할 수 있다고 알린다 (서비스마다 한도가 다르다) */
  const WARN_BYTES = 20 * 1024 * 1024;

  let editor: HTMLDivElement;
  let picker: HTMLInputElement;
  let busy = $state(false);
  let error = $state('');

  const total = $derived(draft.files.reduce((sum, f) => sum + f.size, 0));

  // 편집 칸은 처음 한 번만 채운다. 그 뒤로는 사용자가 쓴 내용이 원본이다.
  $effect(() => {
    if (editor && editor.innerHTML === '') editor.innerHTML = draft.html;
  });

  let templates = $state<Template[]>([]);
  /** 예약 발송: 시각을 고르는 중인가, 고른 시각(datetime-local 값) */
  let scheduling = $state(false);
  let when = $state('');
  const whenSec = $derived(when ? Math.floor(new Date(when).getTime() / 1000) : 0);

  function toggleSchedule() {
    scheduling = !scheduling;
    // 처음 열면 한 시간 뒤 정각을 채워 둔다.
    if (scheduling && !when) when = localInput((Math.floor(Date.now() / 3_600_000) + 2) * 3600);
  }

  /** 템플릿을 커서 자리에 넣는다 */
  function useTemplate(e: Event) {
    const select = e.currentTarget as HTMLSelectElement;
    const picked = templates.find((t) => t.id === Number(select.value));
    select.selectedIndex = 0;
    if (!picked) return;
    editor.focus();
    document.execCommand('insertHTML', false, picked.html);
    keep();
  }

  let signatures = $state<Signature[]>([]);
  /** 지금 본문에 넣은 서명 (0 = 없음) */
  let sigId = $state(0);

  function useSignature(id: number) {
    sigId = id;
    const sig = signatures.find((s) => s.id === id);
    placeSignature(editor, sig ? signatureHtml(sig.data) : '');
    keep();
  }

  onMount(async () => {
    try {
      api.listTemplates().then((got) => (templates = got)).catch(() => {});
      signatures = await api.listSignatures();
      // 이미 서명이 든 글(별도 창으로 옮겨 오거나 임시 저장에서 연 경우)은 건드리지 않는다.
      if (!editor.querySelector('[data-sig]')) {
        const mine = signatures.find((s) => draft.accountId !== null && s.data.defaultAccounts.includes(draft.accountId));
        if (mine) useSignature(mine.id);
      }
    } finally {
      // 여기까지가 "처음 내용"이다. 이 뒤로 달라지면 임시 저장한다.
      baseline = snapshot();
      if (draft.id !== null) savedSnap = baseline;
      ready = true;
    }
  });

  // ───────── 임시 저장 ─────────
  // 쓰는 동안 잠깐 멈출 때마다 이 PC에 저장한다. 보내면 지우고, 닫으면 남긴다.
  const SAVE_AFTER_MS = 2500;
  let ready = false;
  let finished = false;
  let baseline = '';
  let savedSnap = '';
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  let inflight: Promise<boolean> = Promise.resolve(false);
  /** 마지막으로 저장한 시각 (unix 초) */
  let savedAt = $state(0);

  function snapshot(): string {
    return JSON.stringify([draft.accountId, draft.to, draft.cc, draft.bcc, draft.subject, draft.html, draft.files.map((f) => [f.name, f.size])]);
  }

  /** 달라진 것이 있으면 저장한다. 돌려주는 값: 임시 저장에 이 메일이 남아 있는가 */
  function save(): Promise<boolean> {
    clearTimeout(saveTimer);
    inflight = inflight.then(async () => {
      if (finished) return false;
      const snap = snapshot();
      if (snap === savedSnap) return draft.id !== null;
      if (draft.id === null && snap === baseline) return false; // 손대지 않은 메일은 남기지 않는다
      try {
        draft.id = await api.saveDraft(draft);
        savedSnap = snap;
        savedAt = Math.floor(Date.now() / 1000);
        return true;
      } catch {
        return draft.id !== null;
      }
    });
    return inflight;
  }

  $effect(() => {
    const snap = snapshot();
    if (!ready || finished || snap === savedSnap) return;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => void save(), SAVE_AFTER_MS);
  });

  onDestroy(() => clearTimeout(saveTimer));

  async function close() {
    keep();
    onclose(await save());
  }

  async function discard() {
    keep();
    const touched = draft.id !== null || snapshot() !== baseline;
    if (touched && !confirm('쓰던 메일을 버릴까요? 임시 저장한 내용도 지웁니다.')) return;
    finished = true;
    clearTimeout(saveTimer);
    await inflight;
    if (draft.id !== null) await api.deleteDraft(draft.id).catch(() => {});
    onclose(false);
  }

  function keep() {
    draft.html = editor.innerHTML;
  }

  function format(command: string, value?: string) {
    editor.focus();
    document.execCommand('styleWithCSS', false, 'true');
    document.execCommand(command, false, value);
    keep();
  }

  function pickFormat(e: Event, command: string) {
    const select = e.currentTarget as HTMLSelectElement;
    if (select.value) format(command, select.value);
    select.selectedIndex = 0;
  }

  async function addFiles(list: FileList | null) {
    if (!list) return;
    try {
      draft.files = [...draft.files, ...(await Promise.all([...list].map(readFile)))];
    } catch {
      error = '파일을 읽지 못했습니다.';
    }
    if (picker) picker.value = '';
  }

  async function popOut() {
    keep();
    await save(); // 새 창이 같은 임시 저장 번호로 이어 쓰게 한다
    onpopout?.();
  }

  async function send() {
    keep();
    error = '';
    const to = parseAddresses(draft.to);
    const cc = parseAddresses(draft.cc);
    const bcc = parseAddresses(draft.bcc);
    const bad = [...to.bad, ...cc.bad, ...bcc.bad];
    if (draft.accountId === null) return void (error = '보내는 계정을 고르세요.');
    if (bad.length) return void (error = `주소를 확인하세요: ${bad.join(', ')}`);
    if (to.ok.length + cc.ok.length + bcc.ok.length === 0) return void (error = '받는 사람을 입력하세요.');
    if (scheduling && whenSec <= Date.now() / 1000 + 60) return void (error = '예약 시각은 지금보다 1분 이상 뒤로 정하세요.');
    if (!draft.subject.trim() && !confirm('제목 없이 보낼까요?')) return;
    busy = true;
    clearTimeout(saveTimer);
    await inflight;
    try {
      // 보낼 편지함에 넣는다. 바로 보내기도 10초 뒤에 나가고, 그 사이 본 창의 상태 줄에서 취소할 수 있다.
      const input = {
        accountId: draft.accountId,
        to: to.ok,
        cc: cc.ok,
        bcc: bcc.ok,
        subject: draft.subject,
        html: draft.html,
        text: editor.innerText,
        replyTo: draft.replyTo,
        forwardOf: draft.forwardOf,
        attachments: draft.files.map(({ name, mime, data }) => ({ name, mime, data })),
      };
      await api.queueMail(input, draft, scheduling ? whenSec : null);
      finished = true;
      if (draft.id !== null) await api.deleteDraft(draft.id).catch(() => {});
      onsent();
    } catch (e) {
      const kept = await save();
      error = kept ? `${e} — 쓰던 내용은 "임시 저장"에 남아 있습니다.` : String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="modal write">
  <div class="write-head">
    <h3>{title}</h3>
    <span class="spacer"></span>
    {#if onpopout}
      <button class="icon-btn" id="pop-out" title="별도 창으로 열기 (쓰던 내용 그대로)" aria-label="별도 창으로 열기" onclick={popOut}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6"/><path d="M20 4l-9 9"/><path d="M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/></svg>
      </button>
    {/if}
  </div>

  <div class="fields">
    <div class="field">
      <label for="w-from">보내는 계정</label>
      <select id="w-from" class="select" bind:value={draft.accountId}>
        {#each accounts as a (a.id)}<option value={a.id}>{a.label} — {a.email}</option>{/each}
      </select>
    </div>
    <AddressField id="w-to" label="받는 사람" bind:value={draft.to} />
    <AddressField id="w-cc" label="참조" bind:value={draft.cc} />
    <AddressField id="w-bcc" label="숨은 참조" bind:value={draft.bcc} />
    <div class="field wide"><label for="w-subject">제목</label><input id="w-subject" class="input" bind:value={draft.subject} /></div>
  </div>

  <div class="edit-wrap">
    <div class="edit-bar" role="toolbar" aria-label="서식">
      <select class="select" aria-label="글꼴" onchange={(e) => pickFormat(e, 'fontName')}>
        <option value="">글꼴</option>
        <option value="Pretendard, 'Malgun Gothic', sans-serif">기본(고딕)</option>
        <option value="'Malgun Gothic', '맑은 고딕', sans-serif">맑은 고딕</option>
        <option value="'Nanum Myeongjo', Batang, serif">명조</option>
        <option value="Arial, sans-serif">Arial</option>
        <option value="'Courier New', monospace">고정폭</option>
      </select>
      <select class="select size" aria-label="글자 크기" onchange={(e) => pickFormat(e, 'fontSize')}>
        <option value="">크기</option>
        <option value="2">작게</option><option value="3">보통</option><option value="4">크게</option><option value="5">더 크게</option><option value="6">제목</option>
      </select>
      <span class="sep"></span>
      <button class="tool" title="굵게" onclick={() => format('bold')}><b>가</b></button>
      <button class="tool" title="기울임" onclick={() => format('italic')}><i>가</i></button>
      <button class="tool" title="밑줄" onclick={() => format('underline')}><u>가</u></button>
      <span class="sep"></span>
      <select class="select size" aria-label="글자색" onchange={(e) => pickFormat(e, 'foreColor')}>
        <option value="">색</option>
        <option value="#1c1c1c">검정</option><option value="#c8372d">빨강</option><option value="#1a56a8">파랑</option><option value="#2e7d4f">초록</option><option value="#6b6660">회색</option>
      </select>
      <button class="tool wide" title="형광펜" onclick={() => format('hiliteColor', '#fff4cc')}>형광펜</button>
      <span class="sep"></span>
      <button class="tool wide" title="글머리 기호" onclick={() => format('insertUnorderedList')}>• 목록</button>
      <button class="tool wide" title="번호 목록" onclick={() => format('insertOrderedList')}>1. 목록</button>
      <button class="tool wide" title="서식 지우기" onclick={() => format('removeFormat')}>서식 지우기</button>
 {#if templates.length}
        <span class="sep"></span>
        <select class="select sig-pick" aria-label="템플릿 넣기" onchange={useTemplate}>
          <option value="">템플릿 넣기</option>
          {#each templates as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
        </select>
      {/if}
      {#if signatures.length}
        <span class="sep"></span>
        <select class="select sig-pick" aria-label="서명" value={sigId} onchange={(e) => useSignature(Number(e.currentTarget.value))}>
          <option value={0}>서명 없음</option>
          {#each signatures as s (s.id)}<option value={s.id}>서명: {s.name}</option>{/each}
        </select>
      {/if}
    </div>
    <div class="editor" contenteditable="true" role="textbox" aria-multiline="true" aria-label="본문" bind:this={editor} oninput={keep}></div>
    <div class="attach">
      <button class="btn btn-sm" onclick={() => picker.click()}>파일 첨부</button>
      <input type="file" multiple hidden bind:this={picker} onchange={(e) => addFiles(e.currentTarget.files)} />
      {#each draft.forwardFiles as name}
        <span class="file" title="전달하는 메일의 첨부">{name}<span>전달</span></span>
      {/each}
      {#each draft.files as f, i}
        <span class="file">{f.name}<span>{fileSize(f.size)}</span>
          <button class="btn btn-text btn-sm" aria-label="{f.name} 빼기" onclick={() => (draft.files = draft.files.filter((_, n) => n !== i))}>빼기</button>
        </span>
      {/each}
      {#if draft.files.length}<span class="sum muted">첨부 {fileSize(total)}</span>{/if}
    </div>
  </div>
  {#if total > WARN_BYTES}
    <div class="band warn top">첨부가 {fileSize(total)}입니다. 받는 쪽 서버가 큰 메일을 거절할 수 있습니다.</div>
  {/if}
  {#if error}<div class="band fix top">{error}</div>{/if}

  {#if scheduling}
    <div class="schedule top">
      <label for="w-when">보낼 시각</label>
      <input id="w-when" class="input" type="datetime-local" min={localInput(Date.now() / 1000)} bind:value={when} />
      <span class="muted">그 시각에 이 앱이 켜져 있어야 나갑니다. 꺼져 있었으면 다시 켤 때 "보낼 편지함"에서 물어봅니다.</span>
    </div>
  {/if}

  <div class="actions">
    <button class="btn btn-text del" onclick={discard} disabled={busy}>버리기</button>
    <span class="spacer"></span>
    {#if savedAt}<span class="muted saved">임시 저장됨 {listTime(savedAt)}</span>{/if}
    <button class="btn" onclick={close} disabled={busy} title="쓰던 내용은 임시 저장에 남습니다">닫기</button>
    <button class="btn" class:on={scheduling} onclick={toggleSchedule} disabled={busy}>{scheduling ? '예약 안 함' : '예약…'}</button>
    <button class="btn btn-primary" onclick={send} disabled={busy || (scheduling && !whenSec)}>{busy ? '넣는 중…' : scheduling && whenSec ? `${fullTime(whenSec)}에 보내기` : '보내기'}</button>
  </div>
</div>

<style>
  .top { margin-top: 12px; }
  .actions { margin-top: 16px; align-items: center; }
  .saved { font-size: var(--fs-sm); margin-right: 4px; }
  .schedule { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; font-size: var(--fs-sm); }
  .schedule .input { width: 220px; }
  .schedule .muted { flex: 1 1 240px; }
  .attach .file .btn { height: 20px; }
</style>

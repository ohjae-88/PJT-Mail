<script lang="ts">
  // 메일 한 통을 보여 준다. 본 창의 읽기 칸과 별도 창이 함께 쓴다.
  import AttachmentViewer from './AttachmentViewer.svelte';
  import { api, CATEGORY_NAME, CATEGORY_TAG, SOURCE_NAME, type Account, type Category, type MessageSummary, type MessageView } from './api';
  import type { ComposeKind } from './compose';
  import { fileSize, fullTime } from './format';

  let { mail, account, onshowimages, onpopout, onexpand, expanded = false, tools }: {
    mail: MessageView;
    account: Account | undefined;
    onshowimages: () => void;
    /** 주면 제목 오른쪽에 "별도 창으로 열기" 단추가 보인다 */
    onpopout?: () => void;
    /** 주면 그 왼쪽에 "프로그램 기본 창으로 열기" 단추가 보인다 (목록을 접고 창 가득 본다) */
    onexpand?: () => void;
    /** 지금 창 가득 보고 있다 (단추가 "목록과 함께 보기"로 바뀐다) */
    expanded?: boolean;
    /** 주면 답장·전달·지우기 등 단추가 보인다 (본 창) */
    tools?: {
      compose: (kind: ComposeKind) => void;
      flag: (on: boolean) => void;
      unread: () => void;
      trash: () => void;
      /** 옮길 수 있는 폴더 (지금 폴더는 빼고) */
      folders: { id: number; name: string }[];
      move: (folderId: number) => void;
      /** 주면 "지우기" 대신 "완전히 지우기"가 보인다 (휴지통·스팸에 있는 메일) */
      purge?: () => void;
      /** 분류를 직접 고친다 */
      label: (category: Category) => void;
      /** 격리함으로 보낸다. 격리함에 있는 메일이면 대신 `restore`를 준다 */
      spam?: () => void;
      /** 격리함에서 받은편지함으로 되돌린다 */
      restore?: () => void;
    };
  } = $props();

  /** 미리보기로 연 첨부의 순번 */
  let viewing = $state<number | null>(null);

  const s = $derived(mail.summary);

  /** 이 발신자의 바깥 그림을 앞으로 막지 않게 적어 두고, 지금 메일도 그림과 함께 다시 연다. */
  async function alwaysShow(entry: string | undefined = s.from?.email) {
    if (!entry) return;
    try {
      await api.setImageSender(entry, true);
    } catch {
      // 적어 두지 못해도 이번 메일의 그림은 보여 준다.
    }
    onshowimages();
  }
  /** 누구나 주소를 만들 수 있는 메일 서비스. 도메인으로 묶으면 안 된다. */
  const OPEN_DOMAINS = ['naver.com', 'gmail.com', 'daum.net', 'hanmail.net', 'kakao.com', 'nate.com', 'outlook.com', 'hotmail.com', 'live.com', 'yahoo.com', 'icloud.com', 'me.com'];
  /** 보낸 사람의 도메인 줄(@b.c). 묶을 만한 도메인이 아니면 없다. */
  const senderDomain = $derived.by(() => {
    const domain = s.from?.email.split('@')[1]?.toLowerCase();
    return domain && !OPEN_DOMAINS.includes(domain) ? `@${domain}` : '';
  });
  const c = $derived(mail.summary.classification);
  /** 직접 고를 수 있는 분류 (스팸은 "스팸으로" 단추로 한다) */
  const LABELS: Category[] = ['important', 'normal', 'bill', 'newsletter', 'notice'];

  function who(m: MessageSummary): string {
    return m.from?.name || m.from?.email || '(보낸 사람 없음)';
  }
  function addressLine(list: { email: string }[]): string {
    return list.map((a) => a.email).join(', ');
  }
</script>

{#if tools}
  <div class="read-tools">
    <button class="btn" onclick={() => tools.compose('reply')}>답장</button>
    <button class="btn" onclick={() => tools.compose('replyAll')}>전체 답장</button>
    <button class="btn" onclick={() => tools.compose('forward')}>전달</button>
    <button class="btn btn-text" onclick={() => tools.flag(!s.flags.flagged)}>{s.flags.flagged ? '별표 떼기' : '별표'}</button>
    <button class="btn btn-text" onclick={tools.unread}>안 읽음으로</button>
    {#if tools.folders.length}
      <select class="select move" aria-label="다른 폴더로 옮기기" onchange={(e) => { const to = Number(e.currentTarget.value); e.currentTarget.selectedIndex = 0; if (to) tools.move(to); }}>
        <option value="">옮기기…</option>
        {#each tools.folders as f (f.id)}<option value={f.id}>{f.name}</option>{/each}
      </select>
    {/if}
    <select class="select move" aria-label="분류 고치기" onchange={(e) => { const to = e.currentTarget.value as Category | ''; e.currentTarget.selectedIndex = 0; if (to) tools.label(to); }}>
      <option value="">분류…</option>
      {#each LABELS as key (key)}<option value={key}>{CATEGORY_NAME[key]}</option>{/each}
    </select>
    <span class="spacer"></span>
    {#if tools.restore}
      <button class="btn btn-text" onclick={tools.restore}>스팸 아님</button>
    {:else if tools.spam}
      <button class="btn btn-text" onclick={tools.spam}>스팸으로</button>
    {/if}
    {#if tools.purge}
      <button class="btn btn-text del" onclick={tools.purge}>완전히 지우기</button>
    {:else}
      <button class="btn btn-text del" onclick={tools.trash}>지우기</button>
    {/if}
  </div>
{/if}

<div class="head">
  <h2>{s.subject || '(제목 없음)'}</h2>
  {#if onexpand}
    {@const name = expanded ? '목록과 함께 보기' : '프로그램 기본 창으로 열기'}
    <button class="icon-btn expand-btn" title={name} aria-label={name} aria-pressed={expanded} onclick={onexpand}>
      {#if expanded}
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="5" width="16" height="14" rx="1"/><path d="M10 5v14"/></svg>
      {:else}
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="4" y="5" width="16" height="14" rx="1"/><path d="M4 9h16"/></svg>
      {/if}
    </button>
  {/if}
  {#if onpopout}
    <button class="icon-btn" title="별도 창으로 열기" aria-label="별도 창으로 열기" onclick={onpopout}>
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M14 4h6v6"/><path d="M20 4l-9 9"/><path d="M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/></svg>
    </button>
  {/if}
</div>
<div class="marks">
  <span class="tag" title={account?.email}>{account?.label ?? ''}</span>
  {#if s.flags.flagged}<span class="badge sm run">별표</span>{/if}
  {#if s.flags.answered}<span class="badge sm ok">답장함</span>{/if}
  {#if c}
    {#if c.category === 'spam'}
      <span class="badge sm bad">스팸 의심</span>
    {:else if c.category !== 'normal'}
      <span class="tag {CATEGORY_TAG[c.category]}">{CATEGORY_NAME[c.category]}</span>
    {/if}
    {#if c.needsReply}<span class="badge sm run">답장 필요</span>{/if}
  {/if}
</div>
{#if c}
  <div class="why">
    {#if c.summary}<b>{c.summary}</b>{/if}
    <span>{SOURCE_NAME[c.source]} 분류 · {CATEGORY_NAME[c.category]}{c.reason ? ` · ${c.reason}` : ''}{c.spamScore ? ` · 스팸 점수 ${c.spamScore}` : ''}</span>
  </div>
{/if}
<div class="sender">
  <span class="avatar">{who(s).slice(0, 1)}</span>
  <div class="who">
    <b>{who(s)}</b>
    <span>{s.from?.email ?? ''} → {addressLine(mail.to)}</span>
    {#if mail.cc.length}<span>참조 {addressLine(mail.cc)}</span>{/if}
  </div>
  <span class="when">{fullTime(s.date)}</span>
</div>

{#if mail.hasRemoteImages}
  <div class="band warn">
    바깥 그림을 막았습니다. 보낸 곳이 읽음 여부를 알 수 없게 하기 위함입니다.
    <button class="btn btn-text btn-sm" onclick={onshowimages}>그림 보기</button>
    {#if s.from?.email}
      <button class="btn btn-text btn-sm" title="{s.from.email}이(가) 보낸 메일은 앞으로 그림을 막지 않습니다. 설정에서 되돌릴 수 있습니다." onclick={() => alwaysShow()}>이 발신자 그림은 항상 보기</button>
      {#if senderDomain}
        <button class="btn btn-text btn-sm" title="{senderDomain}에서 오는 메일은 앞으로 그림을 막지 않습니다. 보낸 곳 확인에 실패한 메일은 그대로 막습니다. 설정에서 되돌릴 수 있습니다." onclick={() => alwaysShow(senderDomain)}>{senderDomain} 전체 항상 보기</button>
      {/if}
    {/if}
  </div>
{/if}

{#if mail.safeHtml}
  <!-- 스크립트가 꺼진 샌드박스. 메일 본문은 믿을 수 없는 내용이다. -->
  <iframe class="paper" title="메일 본문" sandbox="" srcdoc={mail.safeHtml}></iframe>
{:else if mail.bodyText}
  <div class="panel body-text plain">{mail.bodyText}</div>
{:else}
  <div class="empty-note">본문이 없습니다.</div>
{/if}

{#if mail.attachments.length}
  <div class="files">
    {#each mail.attachments as f, i}
      <button class="file" title="미리보기·저장" onclick={() => (viewing = i)}>{f.name}<span>{fileSize(f.size)}</span></button>
    {/each}
  </div>
{/if}

{#if viewing !== null}
  <AttachmentViewer sender={s.from?.email ?? null} messageId={s.id} index={viewing} file={mail.attachments[viewing]} onclose={() => (viewing = null)} />
{/if}

<style>
  .head { display: flex; align-items: flex-start; gap: 8px; }
  .head h2 { flex: 1; min-width: 0; }
  .head .icon-btn { flex: none; width: 30px; height: 30px; margin-top: -4px; display: inline-flex; align-items: center; justify-content: center; }
  .head .icon-btn:hover { background: var(--hover); }
  .head .icon-btn:focus-visible { outline: 2px solid var(--gold); outline-offset: -2px; }
  /* 부모의 ".read > * { flex: none }"보다 앞서도록 iframe을 붙여 쓴다. 남는 높이를 본문이 모두 차지한다. */
  iframe.paper { flex: 1 0 420px; min-height: 420px; width: 100%; box-sizing: border-box; border: 1px solid var(--line); border-radius: var(--r); background: var(--c-ivory, var(--sheet)); }
  .plain { white-space: pre-wrap; word-break: break-word; }
  .band .btn { vertical-align: baseline; }
  button.file { font: inherit; cursor: pointer; }
  .read-tools { display: flex; }
  .read-tools .move { width: 110px; }
  .why { display: flex; flex-direction: column; gap: 2px; margin: 0 0 12px; padding: 8px 12px; border: 1px solid var(--line); border-radius: var(--r); background: var(--tint); font-size: var(--fs-sm); color: var(--ink-soft); line-height: 1.5; }
  .why b { font-size: var(--fs); font-weight: 600; color: var(--ink); }
</style>

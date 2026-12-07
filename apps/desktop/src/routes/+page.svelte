<script lang="ts">
  import { onMount } from 'svelte';
  import AccountDialog from '$lib/AccountDialog.svelte';
  import AddressBook from '$lib/AddressBook.svelte';
  import Compose from '$lib/Compose.svelte';
  import Signatures from '$lib/Signatures.svelte';
  import Vault from '$lib/Vault.svelte';
  import Drafts from '$lib/Drafts.svelte';
  import Settings from '$lib/Settings.svelte';
  import Quarantine from '$lib/Quarantine.svelte';
  import MailReader from '$lib/MailReader.svelte';
  import ContextMenu, { type MenuItem } from '$lib/ContextMenu.svelte';
  import Organize from '$lib/Organize.svelte';
  import Outbox from '$lib/Outbox.svelte';
  import Approvals from '$lib/Approvals.svelte';
  import Templates from '$lib/Templates.svelte';
  import { draftFor, type ComposeKind } from '$lib/compose';
  import { openComposeWindow, openMailWindow } from '$lib/popout';
  import SummaryCard from '$lib/SummaryCard.svelte';
  import { api, CATEGORY_NAME, CATEGORY_TAG, folderName, onMailChanged, onMcp, onOutbox, onSyncState, type SearchFilters, type Account, type BulkAction, type Category, type Draft, type Folder, type ListQuery, type MessageSummary, type MessageView } from '$lib/api';
  import { dayName, dayStart, fullTime, listTime, localInput, today } from '$lib/format';
  import { getMode, modeFlip, subscribe } from '$lib/mode';

  const PAGE = 100;

  let accounts = $state<Account[]>([]);
  let loaded = $state(false);
  /** 고른 계정. null이면 통합 받은편지함 */
  let picked = $state<number | null>(null);
  /** 고른 폴더. null이면 받은편지함 */
  let folder = $state<Folder | null>(null);
  /** 계정별 폴더 (왼쪽 메뉴) */
  let folders = $state<Record<number, Folder[]>>({});
  /** 임시 저장한 메일 수, 서버 반영을 기다리는 작업 수 */
  let draftCount = $state(0);
  let pending = $state(0);
  /** 완전히 지울지 묻는 중인 메일 */
  let purging = $state<{ ids: number[]; subject: string } | null>(null);
  /** 고른 메일 (여러 통), Shift로 범위를 잡을 때의 기준 줄 */
  let chosen = $state<number[]>([]);
  let anchor: number | null = null;
  /** 떠 있는 오른쪽 단추 메뉴 */
  let menu = $state<{ x: number; y: number; head: string; items: MenuItem[] } | null>(null);
  /** 폴더 정리 창에 넘긴 메일 */
  let organizing = $state<number[] | null>(null);
  /** 폴더를 모두 펼쳐 둔 계정 */
  let expanded = $state<number[]>(readExpanded());
  /** 한 사람의 메일만 보는 중 (모든 폴더에서) */
  let person = $state<{ kind: 'sender' | 'party'; email: string; name: string } | null>(null);

  function readExpanded(): number[] {
    try {
      const got = JSON.parse(localStorage.getItem('folders.open') ?? '[]');
      return Array.isArray(got) ? got.filter((n) => typeof n === 'number') : [];
    } catch {
      return [];
    }
  }

  function toggleExpanded(accountId: number) {
    expanded = expanded.includes(accountId) ? expanded.filter((id) => id !== accountId) : [...expanded, accountId];
    localStorage.setItem('folders.open', JSON.stringify(expanded));
  }
  let unreadOnly = $state(false);
  /** 이 분류의 메일만 본다. null이면 전부 */
  let category = $state<Category | null>(null);
  /** 자동 분류가 켜져 있는가, 격리함에 있는 메일 수 */
  let aiOn = $state(false);
  let quarantined = $state(0);
  const FILTERS: Category[] = ['important', 'bill', 'newsletter', 'notice'];
  /** 전체 검색 (모든 계정·모든 폴더) */
  let search = $state('');
  /** 지금 보는 메일함 안에서 찾을 말 */
  let inSearch = $state('');
  let searchTimer: ReturnType<typeof setTimeout> | undefined;

  function onSearch() {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(() => void refresh(), 250);
  }
  let rows = $state<MessageSummary[]>([]);
  let hasMore = $state(false);
  let open = $state<MessageView | null>(null);
  /** 목록을 접고 메일을 프로그램 창 가득 본다 */
  let solo = $state(false);
  // 메일을 닫으면(폴더를 바꾸는 등) 다음 메일은 다시 목록과 함께 연다.
  $effect(() => {
    if (openId === null) solo = false;
  });
  let openId = $state<number | null>(null);
  let opening = $state(false);
  let openError = $state('');
  let adding = $state(false);
  let removing = $state<Account | null>(null);
  let error = $state('');
  let mode = $state(getMode());
  /** 가운데에 보이는 화면 */
  let view = $state<'mail' | 'book' | 'sign' | 'vault' | 'drafts' | 'settings' | 'quarantine' | 'outbox' | 'templates' | 'approvals'>('mail');
  /** 미뤄 둔 메일 수, 보낼 편지함의 메일 수 */
  let snoozedCount = $state(0);
  let outboxCount = $state(0);
  /** 채팅 AI가 올려 승인을 기다리는 요청 수, 채팅 AI 연결을 켰는가 */
  let approvals = $state(0);
  let mcpOn = $state(false);
  /** Google 로그인을 다시 하는 중인 계정 */
  let relogging = $state(false);
  /** "다시 볼 메일"(미뤄 둔 메일)을 보는 중 */
  let snoozedView = $state(false);
  /** 모아 보기 "청구·결재": 모든 계정에서 "청구"로 분류된 메일 */
  let billView = $state(false);
  /** 다시 볼 시각을 직접 정하는 중인 메일과 고른 시각 */
  let snoozing = $state<number[] | null>(null);
  let snoozeWhen = $state('');
  /** 방금 "보내기"를 눌러 곧 나갈 메일 (그 사이 취소할 수 있다) */
  let undo = $state<{ id: number; sendAt: number; subject: string } | null>(null);
  let clock = $state(Math.floor(Date.now() / 1000));
  /** AI가 검색 말을 바꾼 조건 (전체 검색) */
  let smart = $state<SearchFilters | null>(null);
  let asking = $state(false);
  let aiReady = $state(false);

  /** 목록에서의 차례를 정하는 시각: 다시 볼 때가 된 메일은 그 시각 */
  const shownAt = (m: MessageSummary) => (m.snoozeUntil !== null && m.snoozeUntil <= clock ? m.snoozeUntil : m.date);

  async function snoozeTo(ids: number[], until: number) {
    try {
      const n = await api.snooze(ids, until);
      if (openId !== null && ids.includes(openId)) closeMail();
      say(`${n}통을 ${fullTime(until)}에 다시 보여 드립니다.`);
      chosen = [];
      snoozing = null;
      await refresh();
    } catch (e) {
      error = String(e);
    }
  }

  async function unsnooze(ids: number[]) {
    try {
      await api.unsnooze(ids);
      say('미뤄 둔 것을 풀었습니다.');
      chosen = [];
      await refresh();
    } catch (e) {
      error = String(e);
    }
  }

  /** "나중에 다시 보기"에서 고를 시각 */
  function snoozeChoices(): { label: string; until: number }[] {
    const now = new Date();
    const at = (addDays: number, hour: number) => Math.floor(new Date(now.getFullYear(), now.getMonth(), now.getDate() + addDays, hour).getTime() / 1000);
    const toMonday = (8 - now.getDay()) % 7 || 7;
    return [
      ...(now.getHours() < 17 ? [{ label: '오늘 저녁 (18시)', until: at(0, 18) }] : []),
      { label: '내일 아침 (8시)', until: at(1, 8) },
      { label: '다음 주 월요일 (8시)', until: at(toMonday, 8) },
    ];
  }

  function showSnoozed() {
    pick(null);
    snoozedView = true;
    void refresh();
  }

  function showBills() {
    pick(null);
    billView = true;
    void refresh();
  }

  /** 보내기 취소: 아직 나가지 않았으면 쓰기 창에 되살린다 */
  async function cancelSend() {
    if (!undo) return;
    const id = undo.id;
    undo = null;
    try {
      const back = await api.cancelOutbox(id);
      if (back) reopen(back);
      say('보내기를 취소했습니다.');
    } catch (e) {
      error = String(e);
    }
    void loadAccounts();
  }

  /** 보낼 편지함에서 꺼낸 메일을 쓰기 창에 연다 */
  /** Google 로그인 계정: 브라우저에서 다시 로그인한다. */
  async function relogin(accountId: number) {
    relogging = true;
    try {
      await api.gmailRelogin(accountId);
      say('다시 로그인했습니다.');
      await refresh();
    } catch (e) {
      error = String(e);
    } finally {
      relogging = false;
    }
  }

  function reopen(back: Draft) {
    if (back.accountId !== null && !byId.has(back.accountId)) back.accountId = accounts[0]?.id ?? null;
    draft = { ...back, id: null };
    draftTitle = back.replyTo ? '답장' : back.forwardOf ? '전달' : '새 메일';
  }

  /** 검색 말을 AI가 검색 조건으로 바꾼다. AI로 가는 것은 검색 말 한 줄뿐이다. */
  async function askSearch() {
    const text = search.trim();
    if (!text || asking) return;
    asking = true;
    try {
      smart = await api.nlSearch(text, today());
      person = null;
      view = 'mail';
      await refresh();
    } catch (e) {
      say(`AI로 바꾸지 못해 낱말로 찾았습니다. ${e}`);
    } finally {
      asking = false;
    }
  }

  function dropFilter(change: Partial<SearchFilters>) {
    if (!smart) return;
    const next = { ...smart, ...change };
    const empty = !next.words && !next.sender && !next.category && !next.hasAttachments && !next.unreadOnly && !next.dateFrom && !next.dateTo;
    smart = empty ? null : next;
    if (empty) search = '';
    void refresh();
  }
  /** 쓰는 중인 메일 (팝업 카드) */
  let draft = $state<Draft | null>(null);
  let draftTitle = $state('새 메일');
  /** 상태 표시줄에 잠깐 보이는 알림 */
  let notice = $state('');
  let noticeTimer: ReturnType<typeof setTimeout> | undefined;

  function say(text: string) {
    notice = text;
    clearTimeout(noticeTimer);
    noticeTimer = setTimeout(() => (notice = ''), 5000);
  }

  function compose(kind: ComposeKind) {
    draft = draftFor(kind, kind === 'new' ? null : open, accounts, picked);
    draftTitle = { new: '새 메일', reply: '답장', replyAll: '전체 답장', forward: '전달' }[kind];
  }

  /** 주소록에서 고른 사람에게 새 메일 */
  function composeTo(to: string) {
    compose('new');
    if (draft) draft.to = `${to}, `;
  }

  /** 쓰던 내용을 그대로 들고 별도 창으로 옮긴다 */
  async function popOutDraft() {
    if (!draft) return;
    const key = `${Date.now()}`;
    await api.stashDraft(key, draft);
    openComposeWindow(key, draftTitle);
    draft = null;
  }

  /** 임시 저장한 메일을 이어 쓴다 */
  async function resumeDraft(id: number) {
    const saved = await api.getDraft(id);
    if (!saved) return void refresh();
    if (saved.accountId !== null && !byId.has(saved.accountId)) saved.accountId = accounts[0]?.id ?? null;
    draft = saved;
    draftTitle = saved.replyTo ? '답장' : saved.forwardOf ? '전달' : '새 메일';
  }

  /** 서버에 반영하는 동작. 실패하면 알리고 목록을 다시 읽어 화면을 실제 상태로 되돌린다. */
  async function act(job: () => Promise<boolean>, done?: string) {
    let failed = '';
    try {
      const later = await job();
      if (later) say('연결이 끊겨 있습니다. 다시 연결되면 서버에 반영합니다.');
      else if (done) say(done);
    } catch (e) {
      failed = String(e);
    }
    await refresh();
    if (failed) error = failed;
  }

  /** 여러 통에 한꺼번에 하는 동작. 폴더마다 접속 한 번으로 처리한다. */
  async function bulk(ids: number[], action: BulkAction, done: (n: number) => string) {
    if (!ids.length) return;
    const gone = action.kind !== 'seen' && action.kind !== 'flagged';
    if (openId !== null && ids.includes(openId) && (gone || (action.kind === 'seen' && !action.on))) closeMail();
    if (gone) rows = rows.filter((r) => !ids.includes(r.id));
    let failed = '';
    try {
      const r = await api.bulkAction(ids, action);
      const n = r.done + r.later;
      if (r.failed) failed = `${r.failed}통은 하지 못했습니다. ${r.error ?? ''}`;
      if (n) say(done(n) + (r.later ? ' 연결이 끊겨 있어, 다시 연결되면 서버에 반영합니다.' : ''));
    } catch (e) {
      failed = String(e);
    }
    chosen = [];
    await refresh();
    if (failed) error = failed;
  }

  const folderOf = (id: number, accountId: number) => (folders[accountId] ?? []).find((f) => f.id === id);
  /** 한 계정에서 메일을 옮겨 넣을 수 있는 폴더 */
  const destinations = (accountId: number, except: number | null) =>
    (folders[accountId] ?? []).filter((f) => f.id !== except && f.role !== 'drafts' && f.role !== 'quarantine');
  const chosenMails = $derived(rows.filter((r) => chosen.includes(r.id)));
  /** 고른 메일이 모두 한 계정의 것이면 그 계정 */
  const chosenAccount = $derived(chosenMails.length && chosenMails.every((m) => m.accountId === chosenMails[0].accountId) ? chosenMails[0].accountId : null);
  const allChosen = $derived(rows.length > 0 && chosen.length === rows.length);

  function toggleChosen(id: number, on: boolean) {
    chosen = on ? [...chosen.filter((c) => c !== id), id] : chosen.filter((c) => c !== id);
    anchor = id;
  }

  /** 목록 줄을 눌렀을 때: Shift는 범위, ⌘/Ctrl은 하나씩 더하기, 그냥 누르면 연다. */
  function clickRow(e: MouseEvent, m: MessageSummary) {
    if (e.shiftKey) {
      const order = rows.map((r) => r.id);
      const from = order.indexOf(anchor ?? openId ?? m.id);
      const to = order.indexOf(m.id);
      const range = order.slice(Math.min(from < 0 ? to : from, to), Math.max(from < 0 ? to : from, to) + 1);
      chosen = [...new Set([...chosen, ...range])];
    } else if (e.metaKey || e.ctrlKey) {
      toggleChosen(m.id, !chosen.includes(m.id));
    } else {
      anchor = m.id;
      void openMail(m.id);
    }
  }

  /** 줄을 두 번 누르면 그 메일을 별도 창으로 연다. 여러 통 고르기(Shift·⌘/Ctrl)와 체크 칸에서는 하지 않는다. */
  function dblClickRow(e: MouseEvent, m: MessageSummary) {
    if (e.shiftKey || e.metaKey || e.ctrlKey || e.target instanceof HTMLInputElement) return;
    leaveRow();
    openMailWindow(m.id, m.subject);
  }

  /** 답장·전달은 메일 본문이 있어야 하므로 먼저 연다 */
  async function composeFor(kind: ComposeKind, id: number) {
    try {
      const mail = open?.summary.id === id ? open : await api.openMessage(id, false);
      if (!mail) return;
      draft = draftFor(kind, mail, accounts, picked);
      draftTitle = { new: '새 메일', reply: '답장', replyAll: '전체 답장', forward: '전달' }[kind];
    } catch (e) {
      error = String(e);
    }
  }

  function showPerson(kind: 'sender' | 'party', email: string, name: string) {
    view = 'mail';
    snoozedView = false;
    billView = false;
    smart = null;
    person = { kind, email, name };
    search = '';
    inSearch = '';
    chosen = [];
    closeMail();
    void refresh();
  }

  async function addContact(name: string, email: string) {
    try {
      await api.saveContact({ id: 0, name: name || email, email, company: '', title: '', phone: '', memo: '', auto: false });
      say(`${name || email}을(를) 주소록에 더했습니다.`);
    } catch (e) {
      error = String(e);
    }
  }

  async function relabel(mails: MessageSummary[], to: Category) {
    const one = mails.length === 1 ? mails[0] : null;
    await act(async () => {
      // 한 통이면 그 보낸 곳의 다음 메일도 같은 분류로 둔다. 여러 통이면 그 메일들만 고친다.
      for (const m of mails) await api.setCategory(m.id, to, one !== null);
      if (openId !== null && mails.some((m) => m.id === openId)) void openMail(openId);
      return false;
    }, one?.from?.email ? `${one.from.email}의 메일은 앞으로 "${CATEGORY_NAME[to]}"(으)로 분류합니다.` : `${mails.length}통의 분류를 "${CATEGORY_NAME[to]}"(으)로 고쳤습니다.`);
    chosen = [];
  }

  /** 메일 줄의 오른쪽 단추 메뉴. 여러 통을 골랐고 그 안의 줄이면 고른 전체에 적용한다. */
  function mailMenu(e: MouseEvent, m: MessageSummary) {
    e.preventDefault();
    if (!chosen.includes(m.id)) chosen = [];
    const mails = chosen.length ? chosenMails : [m];
    const ids = mails.map((x) => x.id);
    const one = mails.length === 1;
    const n = mails.length;
    const sameAccount = mails.every((x) => x.accountId === m.accountId);
    const sameFolder = mails.every((x) => x.folderId === m.folderId);
    const roles = new Set(mails.map((x) => x.folderRole));
    const only = (role: string) => roles.size === 1 && roles.has(role as Folder['role']);
    const inBin = [...roles].every((r) => r === 'trash' || r === 'spam');
    const flagged = mails.every((x) => x.flags.flagged);
    const other = m.folderRole === 'sent' || m.folderRole === 'drafts' ? m.to[0] : m.from;
    const otherName = other?.name || other?.email || '';
    const items: MenuItem[] = [
      { label: '열기', disabled: !one, run: () => void openMail(m.id) },
      { label: '새 창으로 열기', disabled: !one, run: () => openMailWindow(m.id, m.subject) },
      { label: '답장', line: true, disabled: !one, run: () => void composeFor('reply', m.id) },
      { label: '전체 답장', disabled: !one, run: () => void composeFor('replyAll', m.id) },
      { label: '전달', disabled: !one, run: () => void composeFor('forward', m.id) },
      { label: '읽음으로', line: true, disabled: mails.every((x) => x.flags.seen), run: () => void bulk(ids, { kind: 'seen', on: true }, (k) => `${k}통을 읽음으로 바꿨습니다.`) },
      { label: '안 읽음으로', disabled: mails.every((x) => !x.flags.seen), run: () => void bulk(ids, { kind: 'seen', on: false }, (k) => `${k}통을 안 읽음으로 바꿨습니다.`) },
      { label: flagged ? '별표 떼기' : '별표 붙이기', run: () => void bulk(ids, { kind: 'flagged', on: !flagged }, (k) => (flagged ? `${k}통의 별표를 뗐습니다.` : `${k}통에 별표를 붙였습니다.`)) },
      {
        label: '폴더로 옮기기',
        line: true,
        disabled: !sameAccount,
        items: destinations(m.accountId, sameFolder ? m.folderId : null).map((f) => ({
          label: folderName(f),
          run: () => void bulk(ids, { kind: 'move', folderId: f.id }, (k) => `${k}통을 "${folderName(f)}"(으)로 옮겼습니다.`),
        })),
      },
      {
        label: '분류 고치기',
        items: (['important', 'normal', 'bill', 'newsletter', 'notice'] as Category[]).map((c) => ({ label: CATEGORY_NAME[c], run: () => void relabel(mails, c) })),
      },
    ];
    if (only('inbox')) {
      items.push({
        label: '스팸으로 (격리함으로)',
        run: () => void bulk(ids, { kind: 'quarantine', block: one }, (k) => (one && m.from?.email ? `격리함으로 옮겼습니다. ${m.from.email}의 메일은 앞으로도 격리합니다.` : `${k}통을 격리함으로 옮겼습니다.`)),
      });
    } else if (only('quarantine')) {
      items.push({ label: '스팸 아님 (받은편지함으로)', run: () => void bulk(ids, { kind: 'restore', allow: one }, (k) => `${k}통을 받은편지함으로 되돌렸습니다.`) });
    }
    items.push(
      { label: '이 보낸 사람의 메일만 보기', line: true, disabled: !one || !m.from?.email, run: () => showPerson('sender', m.from!.email, m.from!.name || m.from!.email) },
      { label: '이 사람과 주고받은 메일 보기', disabled: !one || !other?.email, run: () => showPerson('party', other!.email, otherName) },
      { label: '주소록에 더하기', disabled: !one || !other?.email, run: () => void addContact(other!.name ?? '', other!.email) },
      { label: 'AI로 폴더 정리', line: true, disabled: !sameAccount, run: () => (organizing = ids) },
      mails.some((x) => x.snoozeUntil !== null)
        ? { label: '미뤄 둔 것 풀기', run: () => void unsnooze(ids) }
        : {
            label: '나중에 다시 보기',
            items: [
              ...snoozeChoices().map((c) => ({ label: c.label, run: () => void snoozeTo(ids, c.until) })),
              { label: '직접 정하기…', line: true, run: () => { snoozeWhen = localInput(snoozeChoices().at(-2)!.until); snoozing = ids; } },
            ],
          },
    );
    if (!only('trash')) items.push({ label: '지우기 (휴지통으로)', line: true, run: () => void bulk(ids, { kind: 'trash' }, (k) => `${k}통을 휴지통으로 옮겼습니다.`) });
    if (inBin) items.push({ label: '완전히 지우기…', line: only('trash'), danger: true, run: () => (purging = { ids, subject: one ? m.subject : '' }) });
    menu = { x: e.clientX, y: e.clientY, head: one ? '' : `${n}통 고름`, items };
  }

  /** 폴더의 오른쪽 단추 메뉴 */
  /** 계정을 `to`번째 자리로 옮긴다 (왼쪽 메뉴와 "계정별로 보기"의 순서). */
  async function moveAccount(a: Account, to: number) {
    const ids = accounts.map((x) => x.id).filter((id) => id !== a.id);
    ids.splice(Math.max(0, Math.min(to, ids.length)), 0, a.id);
    try {
      await api.setAccountOrder(ids);
      await loadAccounts();
    } catch (err) {
      say(String(err));
    }
  }

  function accountMenu(e: MouseEvent, a: Account) {
    e.preventDefault();
    const at = accounts.findIndex((x) => x.id === a.id);
    const last = accounts.length - 1;
    const items: MenuItem[] = [
      { label: '위로 옮기기', disabled: at <= 0, run: () => void moveAccount(a, at - 1) },
      { label: '아래로 옮기기', disabled: at >= last, run: () => void moveAccount(a, at + 1) },
      { label: '맨 위로', line: true, disabled: at <= 0, run: () => void moveAccount(a, 0) },
      { label: '맨 아래로', disabled: at >= last, run: () => void moveAccount(a, last) },
    ];
    menu = { x: e.clientX, y: e.clientY, head: a.label, items };
  }

  function folderMenu(e: MouseEvent, f: Folder) {
    e.preventDefault();
    const items: MenuItem[] = [];
    if (f.role !== 'inbox') {
      items.push({
        label: f.pinned ? '접어 두기 ("폴더 더 보기" 안으로)' : '항상 보이기',
        run: () => void act(async () => {
          await api.setFolderPinned(f.id, !f.pinned);
          return false;
        }),
      });
    }
    items.push(
      {
        label: '모두 읽음으로',
        line: items.length > 0,
        run: () => void act(async () => {
          const r = await api.markFolderRead(f.id);
          if (r.failed) throw new Error(r.error ?? '읽음으로 바꾸지 못했습니다.');
          if (r.done + r.later) say(`${r.done + r.later}통을 읽음으로 바꿨습니다.`);
          return r.later > 0 && r.done === 0;
        }),
      },
      { label: '이 폴더 AI로 정리', disabled: !(f.role === 'inbox' || f.role === 'other' || f.role === 'archive'), run: () => void organizeFolder(f) },
    );
    menu = { x: e.clientX, y: e.clientY, head: folderName(f), items };
  }

  /** 폴더의 최근 100통으로 정리 제안을 연다 */
  async function organizeFolder(f: Folder) {
    try {
      const got = await api.listMessages({ accountId: f.accountId, folderId: f.id, limit: 100 });
      if (got.length) organizing = got.map((m) => m.id);
      else say('이 폴더에 정리할 메일이 없습니다.');
    } catch (e) {
      error = String(e);
    }
  }

  function moveChosen(folderId: number) {
    const f = chosenAccount === null ? undefined : folderOf(folderId, chosenAccount);
    if (f) void bulk(chosen, { kind: 'move', folderId }, (k) => `${k}통을 "${folderName(f)}"(으)로 옮겼습니다.`);
  }

  function flagOpen(on: boolean) {
    if (!open) return;
    const id = open.summary.id;
    open = { ...open, summary: { ...open.summary, flags: { ...open.summary.flags, flagged: on } } };
    void act(() => api.setFlagged(id, on));
  }

  function unreadOpen() {
    if (!open) return;
    const id = open.summary.id;
    closeMail();
    void act(() => api.setSeen(id, false));
  }

  function trashOpen() {
    if (!open) return;
    const id = open.summary.id;
    closeMail();
    rows = rows.filter((r) => r.id !== id);
    void act(() => api.trashMessage(id), '휴지통으로 옮겼습니다.');
  }

  function moveOpen(folderId: number) {
    if (!open) return;
    const id = open.summary.id;
    const name = movable.find((f) => f.id === folderId)?.name ?? '';
    closeMail();
    rows = rows.filter((r) => r.id !== id);
    void act(() => api.moveMessage(id, folderId), `"${name}"(으)로 옮겼습니다.`);
  }

  /** 연 메일의 분류를 직접 고친다. 같은 보낸 곳의 다음 메일도 그 분류로 둔다. */
  function labelOpen(to: Category) {
    if (!open) return;
    const { id, from } = open.summary;
    const done = from?.email ? `${from.email}의 메일은 앞으로 "${CATEGORY_NAME[to]}"(으)로 분류합니다.` : '분류를 고쳤습니다.';
    void act(async () => {
      await api.setCategory(id, to, true);
      if (openId === id) void openMail(id);
      return false;
    }, done);
  }

  function spamOpen() {
    if (!open) return;
    const { id, from } = open.summary;
    closeMail();
    rows = rows.filter((r) => r.id !== id);
    void act(() => api.quarantineMessage(id, true), from?.email ? `격리함으로 옮겼습니다. ${from.email}의 메일은 앞으로도 격리합니다.` : '격리함으로 옮겼습니다.');
  }

  function restoreOpen() {
    if (!open) return;
    const id = open.summary.id;
    closeMail();
    rows = rows.filter((r) => r.id !== id);
    void act(() => api.restoreMessage(id, true), '받은편지함으로 되돌렸습니다.');
  }

  function purgeOpen() {
    if (!purging) return;
    const ids = purging.ids;
    purging = null;
    void bulk(ids, { kind: 'deleteForever' }, (k) => (k === 1 ? '완전히 지웠습니다.' : `${k}통을 완전히 지웠습니다.`));
  }

  const flip = $derived(modeFlip(mode));
  const byId = $derived(new Map(accounts.map((a) => [a.id, a])));
  const pickedAccount = $derived(picked === null ? null : (byId.get(picked) ?? null));
  const unread = $derived(
    pickedAccount ? pickedAccount.unread : accounts.reduce((sum, a) => sum + a.unread, 0),
  );
  /** 전체 검색 중이거나 한 사람의 메일을 모아 보는 중 (폴더를 가리지 않는다) */
  const wide = $derived(person !== null || snoozedView || billView || smart !== null || search.trim() !== '');
  const title = $derived(
    person ? (person.kind === 'sender' ? `${person.name}의 메일` : `${person.name}와(과) 주고받은 메일`)
    : snoozedView ? '다시 볼 메일'
    : search.trim() || smart ? '전체 검색'
    : billView ? '청구·결재'
    : folder && pickedAccount ? `${pickedAccount.label} ${folderName(folder)}` : pickedAccount ? `${pickedAccount.label} 받은편지함` : '통합 받은편지함',
  );
  /** 지금 보는 메일함의 받은편지함 폴더 (계정을 골랐을 때) */
  const inboxOf = (accountId: number) => (folders[accountId] ?? []).find((f) => f.role === 'inbox');
  /** 지금 연 메일이 든 폴더와, 옮길 수 있는 다른 폴더 */
  const openFolder = $derived(open ? (folders[open.summary.accountId] ?? []).find((f) => f.id === open?.summary.folderId) : undefined);
  const movable = $derived(
    open ? (folders[open.summary.accountId] ?? []).filter((f) => f.id !== open?.summary.folderId && f.role !== 'drafts' && f.role !== 'quarantine').map((f) => ({ id: f.id, name: folderName(f) })) : [],
  );
  const canPurge = $derived(openFolder?.role === 'trash' || openFolder?.role === 'spam');

  /** 목록을 날짜별로 묶는다 */
  const days = $derived.by(() => {
    const out: { name: string; items: MessageSummary[] }[] = [];
    for (const m of rows) {
      const name = dayName(shownAt(m));
      if (out.at(-1)?.name === name) out.at(-1)!.items.push(m);
      else out.push({ name, items: [m] });
    }
    return out;
  });

  const status = $derived.by(() => {
    if (accounts.length === 0) return { text: '계정 없음', cls: '' };
    const failed = accounts.filter((a) => a.sync?.state === 'error');
    if (failed.length) return { text: `● 연결 안 됨: ${failed.map((a) => a.label).join(', ')}`, cls: 'neg' };
    if (accounts.some((a) => a.sync?.state === 'connecting' || a.sync?.state === 'syncing'))
      return { text: '● 받는 중…', cls: '' };
    return { text: '● 동기화됨', cls: 'pos' };
  });

  async function loadAccounts() {
    accounts = await api.listAccounts();
    if (picked !== null && !accounts.some((a) => a.id === picked)) {
      picked = null;
      folder = null;
    }
    const lists = await Promise.all(accounts.map((a) => api.listFolders(a.id)));
    folders = Object.fromEntries(accounts.map((a, i) => [a.id, lists[i]]));
    const [drafts, waiting, ai, side] = await Promise.all([api.listDrafts(), api.pendingCount(), api.aiStatus(), api.sideCounts()]);
    snoozedCount = side.snoozed;
    outboxCount = side.outbox;
    approvals = side.approvals;
    mcpOn = side.mcpOn;
    aiReady = ai.hasKey;
    clock = Math.floor(Date.now() / 1000);
    draftCount = drafts.length;
    pending = waiting;
    aiOn = ai.enabled;
    quarantined = ai.quarantined;
  }

  /** 지금 화면에 맞는 목록 조건 */
  function query(): ListQuery {
    const all = search.trim();
    if (person) return { allFolders: true, [person.kind]: person.email, unreadOnly, search: inSearch.trim(), limit: PAGE };
    if (snoozedView) return { allFolders: true, snoozed: true, search: inSearch.trim(), limit: PAGE };
    if (smart) {
      return {
        allFolders: true,
        search: smart.words,
        sender: smart.sender,
        category: smart.category,
        hasAttachments: smart.hasAttachments,
        unreadOnly: unreadOnly || smart.unreadOnly,
        dateFrom: smart.dateFrom ? dayStart(smart.dateFrom) : null,
        dateTo: smart.dateTo ? dayStart(smart.dateTo, 1) : null,
        limit: PAGE,
      };
    }
    if (all) return { allFolders: true, unreadOnly, search: all, limit: PAGE };
    if (billView) return { allFolders: true, category: 'bill', unreadOnly, search: inSearch.trim(), limit: PAGE };
    return { accountId: picked, folderId: folder?.id ?? null, unreadOnly, search: inSearch.trim(), category: folder ? null : category, limit: PAGE };
  }

  async function loadRows() {
    const got = await api.listMessages(query());
    rows = got;
    hasMore = got.length === PAGE;
    chosen = chosen.filter((id) => got.some((r) => r.id === id));
  }

  async function loadMore() {
    const last = rows.at(-1);
    if (!last) return;
    const got = await api.listMessages({ ...query(), before: shownAt(last) });
    rows = [...rows, ...got];
    hasMore = got.length === PAGE;
  }

  async function refresh() {
    try {
      await Promise.all([loadAccounts(), loadRows()]);
      error = '';
    } catch (e) {
      error = String(e);
    } finally {
      loaded = true;
    }
  }

  function pick(id: number | null, inFolder: Folder | null = null) {
    view = 'mail';
    picked = id;
    folder = inFolder;
    person = null;
    snoozedView = false;
    billView = false;
    smart = null;
    search = '';
    inSearch = '';
    chosen = [];
    closeMail();
    void refresh();
  }

  function toggleCategory(key: Category) {
    category = category === key ? null : key;
    void refresh();
  }

  function toggleUnread() {
    unreadOnly = !unreadOnly;
    void refresh();
  }

  /** 마우스를 올려 요약 카드를 띄운 줄 */
  let hovered = $state<{ mail: MessageSummary; anchor: DOMRect } | null>(null);
  let hoverTimer: ReturnType<typeof setTimeout> | undefined;
  /** 요약이 있는 줄에 마우스가 잠깐 머물면 카드를 띄운다. */
  function hoverRow(e: MouseEvent, m: MessageSummary) {
    clearTimeout(hoverTimer);
    if (!m.classification?.summary) {
      hovered = null;
      return;
    }
    const row = e.currentTarget as HTMLElement;
    hoverTimer = setTimeout(() => (hovered = { mail: m, anchor: row.getBoundingClientRect() }), hovered ? 80 : 450);
  }
  function leaveRow() {
    clearTimeout(hoverTimer);
    hovered = null;
  }

  async function openMail(id: number, allowRemoteImages = false) {
    openId = id;
    opening = true;
    openError = '';
    if (!allowRemoteImages) open = null;
    try {
      const got = await api.openMessage(id, allowRemoteImages);
      if (openId !== id) return; // 그 사이 다른 메일을 골랐다
      open = got;
      // 읽음으로 바뀐 것을 목록과 건수에 바로 반영한다.
      rows = rows.map((r) => (r.id === id ? { ...r, flags: { ...r.flags, seen: true } } : r));
      void loadAccounts();
    } catch (e) {
      if (openId === id) openError = String(e);
    } finally {
      if (openId === id) opening = false;
    }
  }

  function closeMail() {
    solo = false;
    open = null;
    openId = null;
    openError = '';
  }

  async function removeAccount() {
    if (!removing) return;
    try {
      await api.removeAccount(removing.id);
      removing = null;
      pick(null);
    } catch (e) {
      error = String(e);
      removing = null;
    }
  }

  function who(m: MessageSummary): string {
    // 보낸메일함·임시보관함의 메일은 보낸 사람 대신 받는 사람을 보여 준다
    if (m.folderRole === 'sent' || m.folderRole === 'drafts') {
      const names = m.to.map((a) => a.name || a.email);
      return names.length ? `받는 사람: ${names.slice(0, 2).join(', ')}${names.length > 2 ? ` 외 ${names.length - 2}명` : ''}` : '(받는 사람 없음)';
    }
    return m.from?.name || m.from?.email || '(보낸 사람 없음)';
  }


  onMount(() => {
    void refresh();
    // 방해 금지 시간과 날짜 검색이 이 컴퓨터의 시각으로 맞도록 시간대를 알려 둔다.
    void api.setZone(-new Date().getTimezoneOffset()).catch(() => {});
    const stopMode = subscribe((m) => (mode = m));
    const stops = [
      onMailChanged(() => void refresh()),
      onMcp((count) => {
        if (count > approvals) say('채팅 AI가 메일 작업을 요청했습니다. "승인 대기"에서 확인해 주세요.');
        approvals = count;
      }),
      onOutbox((e) => {
        if (e.queued) {
          if (e.queued.scheduled) say(`${fullTime(e.queued.sendAt)}에 보내도록 예약했습니다.`);
          else undo = { id: e.queued.id, sendAt: e.queued.sendAt, subject: e.queued.subject };
        }
        if (e.sent !== null) {
          undo = null;
          say(`메일을 보냈습니다: ${e.sent || '(제목 없음)'}`);
        }
        if (e.failed) {
          undo = null;
          error = `메일을 보내지 못했습니다. ${e.failed} "보낼 편지함"에 남아 있습니다.`;
        }
        void refresh();
      }),
      onSyncState((e) => {
        const { accountId, ...sync } = e;
        accounts = accounts.map((a) => (a.id === accountId ? { ...a, sync: sync as Account['sync'] } : a));
      }),
    ];
    // 별도 창에서 쓰던 메일을 저장했을 수 있다. 본 창으로 돌아오면 건수를 다시 읽는다.
    const onFocus = () => void loadAccounts();
    window.addEventListener('focus', onFocus);
    // 보내기 취소의 남은 시간을 보여 주는 시계
    const ticker = setInterval(() => {
      if (undo) clock = Math.floor(Date.now() / 1000);
    }, 500);
    return () => {
      clearInterval(ticker);
      window.removeEventListener('focus', onFocus);
      stopMode();
      stops.forEach((p) => p.then((stop) => stop()));
    };
  });
</script>

<header class="topbar">
  <span class="brand">PJT Email</span>
  {#if accounts.length}
    <input class="input search" type="search" placeholder="전체 검색 (모든 계정·모든 폴더)" aria-label="전체 검색" bind:value={search} oninput={() => { person = null; snoozedView = false; billView = false; smart = null; view = 'mail'; onSearch(); }} onkeydown={(e) => e.key === 'Enter' && aiReady && void askSearch()} />
    {#if aiReady && search.trim() && !smart}
      <button class="btn btn-text" disabled={asking} title="검색 말을 AI가 기간·분류·첨부 같은 조건으로 바꿉니다. AI로 가는 것은 이 한 줄뿐이고 메일은 가지 않습니다. (Enter)" onclick={askSearch}>{asking ? '바꾸는 중…' : 'AI로 찾기'}</button>
    {/if}
  {/if}
  <span class="spacer"></span>
  {#if accounts.length}
    <button class="btn btn-text" onclick={() => api.syncNow()}>지금 받기</button>
  {/if}
  <button class="btn btn-text" onclick={flip.flip}>{flip.label}</button>
</header>

<div class="app">
  <nav class="side">
    {#if accounts.length}
      <button class="btn btn-primary compose" onclick={() => compose('new')}>새 메일 쓰기</button>
    {/if}
    <div class="sec">모아 보기</div>
    <!-- svelte-ignore a11y_missing_attribute -->
    <a class:on={view === 'mail' && !wide && picked === null} role="button" tabindex="0" onclick={() => pick(null)} onkeydown={(e) => e.key === 'Enter' && pick(null)}>
      통합 받은편지함{#if accounts.length}<span class="n">{accounts.reduce((s, a) => s + a.unread, 0) || ''}</span>{/if}
    </a>
    {#if accounts.length}
      <!-- svelte-ignore a11y_missing_attribute -->
      <a class:on={view === 'drafts'} role="button" tabindex="0" onclick={() => (view = 'drafts')} onkeydown={(e) => e.key === 'Enter' && (view = 'drafts')}>
        임시 저장<span class="n">{draftCount || ''}</span>
      </a>
    {/if}

    {#if snoozedCount || snoozedView}
      <!-- svelte-ignore a11y_missing_attribute -->
      <a class:on={view === 'mail' && snoozedView} role="button" tabindex="0" onclick={showSnoozed} onkeydown={(e) => e.key === 'Enter' && showSnoozed()}>
        다시 볼 메일<span class="n">{snoozedCount || ''}</span>
      </a>
    {/if}
    {#if accounts.length}
      <!-- svelte-ignore a11y_missing_attribute -->
      <a class:on={view === 'mail' && billView && !search.trim() && !smart && !person} role="button" tabindex="0" title="세금계산서·청구서·결제 안내처럼 지출에 관한 메일" onclick={showBills} onkeydown={(e) => e.key === 'Enter' && showBills()}>
        청구·결재
      </a>
    {/if}
    {#if outboxCount || view === 'outbox'}
      <!-- svelte-ignore a11y_missing_attribute -->
      <a class:on={view === 'outbox'} role="button" tabindex="0" onclick={() => (view = 'outbox')} onkeydown={(e) => e.key === 'Enter' && (view = 'outbox')}>
        보낼 편지함<span class="n">{outboxCount || ''}</span>
      </a>
    {/if}

    {#if mcpOn || approvals || view === 'approvals'}
      <!-- svelte-ignore a11y_missing_attribute -->
      <a class:on={view === 'approvals'} role="button" tabindex="0" onclick={() => (view = 'approvals')} onkeydown={(e) => e.key === 'Enter' && (view = 'approvals')}>
        승인 대기<span class="n">{approvals || ''}</span>
      </a>
    {/if}

    {#if accounts.length && (aiOn || quarantined)}
      <!-- svelte-ignore a11y_missing_attribute -->
      <a class:on={view === 'quarantine'} role="button" tabindex="0" onclick={() => (view = 'quarantine')} onkeydown={(e) => e.key === 'Enter' && (view = 'quarantine')}>
        AI 격리함<span class="n">{quarantined || ''}</span>
      </a>
    {/if}

    {#if accounts.length}
      <div class="sec">계정</div>
      {#each accounts as a (a.id)}
        <div class="acct" role="group" aria-label={a.label} title="오른쪽 단추: 계정 순서 바꾸기" oncontextmenu={(e) => accountMenu(e, a)}><b>{a.label}</b><span title={a.email}>{a.email}</span></div>
        {@const rest = (folders[a.id] ?? []).filter((f) => f.role !== 'inbox' && f.role !== 'quarantine')}
        {@const tucked = rest.filter((f) => !f.pinned).length}
        {@const wideOpen = expanded.includes(a.id)}
        {@const inbox = inboxOf(a.id)}
        <!-- svelte-ignore a11y_missing_attribute -->
        <a class="sub" class:on={view === 'mail' && !wide && picked === a.id && !folder} role="button" tabindex="0" onclick={() => pick(a.id)} onkeydown={(e) => e.key === 'Enter' && pick(a.id)} oncontextmenu={(e) => inbox && folderMenu(e, inbox)}>
          받은편지함
          {#if a.sync?.state === 'error'}
            <span class="n alert" title={a.sync.message}>연결 안 됨</span>
          {:else}
            <span class="n">{a.unread || ''}</span>
          {/if}
        </a>
        {#each rest.filter((f) => wideOpen || f.pinned || folder?.id === f.id) as f (f.id)}
          <!-- svelte-ignore a11y_missing_attribute -->
          <a class="sub" class:on={view === 'mail' && !wide && folder?.id === f.id} title={f.path} role="button" tabindex="0" onclick={() => pick(a.id, f)} onkeydown={(e) => e.key === 'Enter' && pick(a.id, f)} oncontextmenu={(e) => folderMenu(e, f)}>
            <span class="fname">{folderName(f)}</span>
          </a>
        {/each}
        {#if tucked}
          <button class="fold" aria-expanded={wideOpen} onclick={() => toggleExpanded(a.id)}>{wideOpen ? '폴더 접기' : `폴더 더 보기 (${tucked})`}</button>
        {/if}
      {/each}
    {/if}

    <div class="foot">
      {#if accounts.length}
        {#each [['book', '주소록'], ['sign', '서명'], ['templates', '템플릿'], ['vault', '비밀번호 보관함'], ['settings', '설정']] as const as [key, name]}
          <!-- svelte-ignore a11y_missing_attribute -->
          <a class:on={view === key} role="button" tabindex="0" onclick={() => (view = key)} onkeydown={(e) => e.key === 'Enter' && (view = key)}>{name}</a>
        {/each}
      {/if}
      <!-- svelte-ignore a11y_missing_attribute -->
      <a role="button" tabindex="0" onclick={() => (adding = true)} onkeydown={(e) => e.key === 'Enter' && (adding = true)}>계정 추가</a>
    </div>
  </nav>

  {#if view === 'book'}
    <AddressBook oncompose={composeTo} />
  {:else if view === 'sign'}
    <Signatures {accounts} />
  {:else if view === 'vault'}
    <Vault />
  {:else if view === 'drafts'}
    <Drafts {accounts} onopen={resumeDraft} onchange={() => void loadAccounts()} />
  {:else if view === 'settings'}
    <Settings {accounts} onchange={() => void refresh()} />
  {:else if view === 'quarantine'}
    <Quarantine {accounts} onchange={() => void loadAccounts()} />
  {:else if view === 'outbox'}
    <Outbox {accounts} onedit={reopen} onchange={() => void loadAccounts()} />
  {:else if view === 'templates'}
    <Templates />
  {:else if view === 'approvals'}
    <Approvals onchange={() => void refresh()} />
  {/if}
  <section class="view mail" class:reading={openId !== null} class:solo={solo && openId !== null} hidden={view !== 'mail'}>
    <div class="list">
      <div class="list-head">
        <div class="page-head">
          <h1>{title}</h1>
          {#if snoozedView}
            <span class="sub">정한 시각이 되면 받은편지함 맨 위에 다시 보입니다</span>
          {:else if billView && !search.trim() && !smart && !person}
            <span class="sub">세금계산서·청구서·결제 안내 등 지출에 관한 메일 · 모든 계정 · 모든 폴더</span>
          {:else if wide}
            <span class="sub">모든 계정 · 모든 폴더</span>
          {:else if accounts.length && !folder}
            <span class="sub">안 읽음 {unread}건</span>
          {/if}
        </div>
        {#if person}
          <div class="band who-band">
            <span>{person.email}{person.kind === 'sender' ? '이(가) 보낸 메일만' : '와(과) 주고받은 메일을'} 모든 폴더에서 모아 봅니다.</span>
            <button class="btn btn-sm" onclick={() => pick(picked, folder)}>돌아가기</button>
          </div>
        {/if}
        {#if smart}
          <div class="chips">
            <span class="muted">AI가 바꾼 조건</span>
            {#if smart.words}<button class="chip on" title="이 조건 빼기" onclick={() => dropFilter({ words: '' })}>낱말: {smart.words} ×</button>{/if}
            {#if smart.sender}<button class="chip on" title="이 조건 빼기" onclick={() => dropFilter({ sender: null })}>보낸 사람: {smart.sender} ×</button>{/if}
            {#if smart.category}<button class="chip on" title="이 조건 빼기" onclick={() => dropFilter({ category: null })}>분류: {CATEGORY_NAME[smart.category]} ×</button>{/if}
            {#if smart.dateFrom || smart.dateTo}<button class="chip on" title="이 조건 빼기" onclick={() => dropFilter({ dateFrom: null, dateTo: null })}>기간: {smart.dateFrom ?? ''} ~ {smart.dateTo ?? ''} ×</button>{/if}
            {#if smart.hasAttachments}<button class="chip on" title="이 조건 빼기" onclick={() => dropFilter({ hasAttachments: false })}>첨부 있음 ×</button>{/if}
            {#if smart.unreadOnly}<button class="chip on" title="이 조건 빼기" onclick={() => dropFilter({ unreadOnly: false })}>안 읽음 ×</button>{/if}
          </div>
        {/if}
        {#if accounts.length && !search.trim() && !smart}
          <input class="input in-search" type="search" placeholder={person ? '이 목록에서 찾기' : '이 메일함에서 찾기 (제목·보낸 사람·받는 사람·본문)'} aria-label="이 메일함에서 찾기" bind:value={inSearch} oninput={onSearch} />
        {/if}
        {#if accounts.length > 1 && !folder && !wide}
          <div class="seg accts" title="계정별로 보기">
            <button class:on={picked === null} onclick={() => pick(null)}>전체</button>
            {#each accounts as a (a.id)}
              <button class:on={picked === a.id} title={a.email} onclick={() => pick(a.id)}>{a.label}</button>
            {/each}
          </div>
        {/if}
        {#if accounts.length}
          <div class="chips">
            <label class="all" title="보이는 메일을 모두 고르기"><input type="checkbox" checked={allChosen} disabled={rows.length === 0} onchange={(e) => (chosen = e.currentTarget.checked ? rows.map((r) => r.id) : [])} /> 모두</label>
            <button class="chip" class:on={unreadOnly} onclick={toggleUnread}>안 읽음</button>
            {#if aiOn && !folder && !wide}
              {#each FILTERS as key (key)}
                <button class="chip" class:on={category === key} onclick={() => toggleCategory(key)}>{CATEGORY_NAME[key]}</button>
              {/each}
            {/if}
            {#if pickedAccount && !wide}
              <span class="spacer"></span>
              {#if pickedAccount.oauth}
                <button class="btn btn-text btn-sm" disabled={relogging} title="Google 로그인이 만료됐을 때 브라우저에서 다시 로그인합니다" onclick={() => relogin(pickedAccount.id)}>{relogging ? '브라우저에서 로그인 중…' : 'Google 다시 로그인'}</button>
              {/if}
              <button class="btn btn-text btn-sm del" onclick={() => (removing = pickedAccount)}>이 계정 지우기</button>
            {/if}
          </div>
        {/if}
        {#if chosen.length}
          <div class="pick-bar">
            <b>{chosen.length}통 고름</b>
            <button class="btn btn-sm" onclick={() => bulk(chosen, { kind: 'seen', on: true }, (k) => `${k}통을 읽음으로 바꿨습니다.`)}>읽음</button>
            <button class="btn btn-sm" onclick={() => bulk(chosen, { kind: 'seen', on: false }, (k) => `${k}통을 안 읽음으로 바꿨습니다.`)}>안 읽음</button>
            <select class="select move" aria-label="고른 메일 옮기기" disabled={chosenAccount === null} title={chosenAccount === null ? '여러 계정의 메일은 한꺼번에 옮길 수 없습니다' : ''} value="" onchange={(e) => { const to = Number(e.currentTarget.value); e.currentTarget.value = ''; if (to) moveChosen(to); }}>
              <option value="">옮기기…</option>
              {#if chosenAccount !== null}
                {#each destinations(chosenAccount, null) as f (f.id)}
                  <option value={f.id}>{folderName(f)}</option>
                {/each}
              {/if}
            </select>
            <button class="btn btn-sm" onclick={() => bulk(chosen, { kind: 'trash' }, (k) => `${k}통을 휴지통으로 옮겼습니다.`)}>지우기</button>
            <span class="spacer"></span>
            <button class="btn btn-text btn-sm" onclick={() => (chosen = [])}>고르기 풀기</button>
          </div>
        {/if}
        {#if error}<div class="band fix">{error}</div>{/if}
        {#if pickedAccount?.sync?.state === 'error' && !wide}
          <div class="band fix">{pickedAccount.sync.message}</div>
        {/if}
      </div>

      <div class="rows" onscroll={leaveRow}>
        {#if !loaded}
          <div class="empty-note">불러오는 중…</div>
        {:else if accounts.length === 0}
          <div class="empty-note">
            아직 등록한 메일 계정이 없습니다.<br />
            네이버·Gmail·다음·회사 메일을 추가하면 한 목록에서 볼 수 있습니다.<br /><br />
            <button class="btn btn-primary" onclick={() => (adding = true)}>계정 추가</button>
          </div>
        {:else if rows.length === 0}
          <div class="empty-note">
            {smart ? '이 조건에 맞는 메일이 없습니다. 조건을 눌러 빼 보세요.' : snoozedView ? '미뤄 둔 메일이 없습니다.' : billView && !search.trim() && !inSearch.trim() ? '"청구"로 분류된 메일이 없습니다. AI 분류를 켜 두면 세금계산서·청구서 메일이 여기에 모입니다.' : search.trim() || inSearch.trim() ? `"${search.trim() || inSearch.trim()}"(으)로 찾은 메일이 없습니다.` : person ? '이 사람의 메일이 없습니다.' : category && !folder ? `"${CATEGORY_NAME[category]}"(으)로 분류된 메일이 없습니다.` : unreadOnly ? '안 읽은 메일이 없습니다.' : folder ? '이 폴더에 메일이 없습니다. 처음에는 받아 오는 데 잠시 걸립니다.' : '메일이 없습니다. 처음에는 받아 오는 데 잠시 걸립니다.'}
          </div>
        {:else}
          {#each days as day (day.items[0].id)}
            <div class="day">{day.name}</div>
            {#each day.items as m (m.id)}
              <div
                class="mrow"
                class:unread={!m.flags.seen}
                class:on={openId === m.id}
                class:chosen={chosen.includes(m.id)}
                role="button"
                tabindex="0"
                onclick={(e) => clickRow(e, m)}
                ondblclick={(e) => dblClickRow(e, m)}
                onmousedown={(e) => e.shiftKey && e.preventDefault()}
                onkeydown={(e) => e.key === 'Enter' && openMail(m.id)}
                oncontextmenu={(e) => { leaveRow(); mailMenu(e, m); }}
                onmouseenter={(e) => hoverRow(e, m)}
                onmouseleave={leaveRow}
              >
                <input type="checkbox" aria-label="이 메일 고르기" checked={chosen.includes(m.id)} onclick={(e) => e.stopPropagation()} onchange={(e) => toggleChosen(m.id, e.currentTarget.checked)} />
                <div class="cell">
                  <div class="l1">
                    {#if !m.flags.seen}<span class="dot"></span>{/if}
                    <span class="from">{who(m)}</span>
                    <span class="when">{listTime(m.date)}</span>
                  </div>
                  <div class="subj">{m.subject || '(제목 없음)'}</div>
                  {#if m.classification?.summary}
                    <div class="snip sum"><span class="tag">요약</span>{m.classification.summary}</div>
                  {:else}
                    <div class="snip">{m.snippet}</div>
                  {/if}
                  <div class="marks">
                    <span class="tag" title={byId.get(m.accountId)?.email}>{byId.get(m.accountId)?.label ?? ''}</span>
                    {#if wide}<span class="tag tag-c-blue" title={m.folderPath}>{folderName({ path: m.folderPath, role: m.folderRole } as Folder)}</span>{/if}
                    {#if m.classification}
                      {#if m.classification.category === 'spam'}
                        <span class="badge sm bad" title={m.classification.reason}>스팸 의심</span>
                      {:else if m.classification.category !== 'normal'}
                        <span class="tag {CATEGORY_TAG[m.classification.category]}" title={m.classification.reason}>{CATEGORY_NAME[m.classification.category]}</span>
                      {/if}
                      {#if m.classification.needsReply && !m.flags.answered}<span class="badge sm run">답장 필요</span>{/if}
                    {/if}
                    {#if m.snoozeUntil !== null}
                      {#if m.snoozeUntil <= clock}<span class="badge sm run" title="미뤄 두었던 메일입니다">다시 보기</span>{:else}<span class="badge sm" title="이 시각에 받은편지함 맨 위에 다시 보입니다">{fullTime(m.snoozeUntil)}에 다시</span>{/if}
                    {/if}
                    {#if m.flags.flagged}<span class="badge sm run">별표</span>{/if}
                    {#if m.flags.answered}<span class="badge sm ok">답장함</span>{/if}
                    {#if m.hasAttachments}<span class="clip">첨부</span>{/if}
                  </div>
                </div>
              </div>
            {/each}
          {/each}
          {#if hasMore}
            <div class="more"><button class="btn btn-sm" onclick={loadMore}>이전 메일 더 보기</button></div>
          {/if}
        {/if}
      </div>
    </div>

    <article class="read">
      {#if openId === null}
        <div class="empty-note">왼쪽 목록에서 메일을 고르면 여기에 보입니다.</div>
      {:else}
        <div class="back-row">
          <button class="btn btn-sm back" onclick={closeMail}>목록으로</button>
        </div>
        {#if openError}
          <div class="band fix">메일을 열지 못했습니다. {openError}</div>
        {:else if !open}
          <div class="empty-note">{opening ? '메일을 받아 오는 중…' : ''}</div>
        {:else}
          {@const m = open}
          <MailReader
            mail={m}
            account={byId.get(m.summary.accountId)}
            onshowimages={() => openMail(m.summary.id, true)}
            onpopout={() => openMailWindow(m.summary.id, m.summary.subject)}
            onexpand={() => (solo = !solo)}
            expanded={solo}
            tools={{
              compose,
              flag: flagOpen,
              unread: unreadOpen,
              trash: trashOpen,
              folders: movable,
              move: moveOpen,
              purge: canPurge ? () => (purging = { ids: [m.summary.id], subject: m.summary.subject }) : undefined,
              label: labelOpen,
              spam: openFolder?.role === 'inbox' ? spamOpen : undefined,
              restore: openFolder?.role === 'quarantine' ? restoreOpen : undefined,
            }}
          />
        {/if}
      {/if}
    </article>
  </section>
</div>

<footer class="statusbar">
  <span class={status.cls}>{status.text}</span>
  {#if accounts.length}<span>계정 {accounts.length}개</span>{/if}
  {#if pending}<span title="연결이 끊긴 동안 한 읽음·이동·삭제입니다. 다시 연결되면 서버에 반영합니다.">서버 반영 대기 {pending}건</span>{/if}
  {#if undo}
    <span class="undo">"{undo.subject || '(제목 없음)'}" {Math.max(0, undo.sendAt - clock)}초 뒤에 보냅니다 <button class="btn btn-sm" onclick={cancelSend}>보내기 취소</button></span>
  {/if}
  {#if notice}<span class="pos">{notice}</span>{/if}
  <span class="spacer"></span>
  {#if rows.length}<span class="num">마지막 받은 메일 {listTime(rows[0].date)}</span>{/if}
</footer>

{#if adding}
  <AccountDialog
    taken={accounts}
    onclose={() => (adding = false)}
    onadded={(account) => {
      adding = false;
      pick(account.id);
    }}
  />
{/if}

{#if draft}
  <div class="modal-mask">
    <Compose
      bind:draft
      {accounts}
      title={draftTitle}
      onpopout={popOutDraft}
      onclose={(saved) => {
        draft = null;
        if (saved) say('쓰던 메일을 임시 저장했습니다.');
        void loadAccounts();
      }}
      onsent={() => {
        // 보낼 편지함에 들어갔다. 나가면(또는 실패하면) 알림이 온다.
        draft = null;
        void loadAccounts();
      }}
    />
  </div>
{/if}

{#if purging}
  <div class="modal-mask">
    <div class="modal">
      <h3>{purging.ids.length === 1 ? '이 메일을' : `메일 ${purging.ids.length}통을`} 완전히 지울까요?</h3>
      <p>
        {purging.ids.length === 1 ? `"${purging.subject || '(제목 없음)'}" 메일을` : `고른 메일 ${purging.ids.length}통을`} 메일 서버에서도 지웁니다.
        되돌릴 수 없습니다.
      </p>
      <div class="actions">
        <button class="btn" onclick={() => (purging = null)}>그만두기</button>
        <button class="btn btn-danger" onclick={purgeOpen}>완전히 지우기</button>
      </div>
    </div>
  </div>
{/if}

{#if snoozing}
  <div class="modal-mask">
    <div class="modal">
      <h3>언제 다시 볼까요?</h3>
      <p>그때까지 목록에서 숨겼다가, 시각이 되면 받은편지함 맨 위에 다시 보여 주고 알립니다. 메일 서버의 메일은 그대로 둡니다.</p>
      <div class="field">
        <label for="snooze-when">다시 볼 시각</label>
        <input id="snooze-when" class="input" type="datetime-local" min={localInput(Date.now() / 1000)} bind:value={snoozeWhen} />
      </div>
      <div class="actions">
        <button class="btn" onclick={() => (snoozing = null)}>그만두기</button>
        <button class="btn btn-primary" disabled={!snoozeWhen} onclick={() => snoozing && snoozeTo(snoozing, Math.floor(new Date(snoozeWhen).getTime() / 1000))}>미뤄 두기</button>
      </div>
    </div>
  </div>
{/if}

{#if organizing}
  <Organize
    ids={organizing}
    {folders}
    onclose={() => (organizing = null)}
    ondone={(text, failed) => {
      organizing = null;
      chosen = [];
      if (text) say(text);
      void refresh().then(() => {
        if (failed) error = failed;
      });
    }}
  />
{/if}

{#if hovered}<SummaryCard mail={hovered.mail} anchor={hovered.anchor} />{/if}

{#if menu}
  <ContextMenu x={menu.x} y={menu.y} head={menu.head} items={menu.items} onclose={() => (menu = null)} />
{/if}

{#if removing}
  <div class="modal-mask">
    <div class="modal">
      <h3>"{removing.label}" 계정을 지울까요?</h3>
      <p>
        이 PC에 받아 둔 {removing.email}의 메일과 저장된 비밀번호를 지웁니다.
        메일 서버에 있는 메일은 그대로 남습니다.
      </p>
      <div class="actions">
        <button class="btn" onclick={() => (removing = null)}>그만두기</button>
        <button class="btn btn-danger" onclick={removeAccount}>계정 지우기</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .mrow { grid-template-columns: 18px minmax(0, 1fr); }
  .mrow.chosen { background: var(--pick-row); }
  .mrow input { cursor: pointer; }
  .side .fold {
    display: block; width: 100%; padding: 5px 10px 5px 24px; border: 0; background: none; text-align: left;
    font: inherit; font-size: var(--fs-sm); color: var(--faint); cursor: pointer; border-radius: var(--r-sm);
  }
  .side .fold:hover { background: var(--hover); color: var(--ink); }
  .side .fold:focus-visible { outline: 2px solid var(--gold); outline-offset: -2px; }
  .in-search { width: 100%; box-sizing: border-box; margin-bottom: 8px; }
  .who-band { display: flex; align-items: center; gap: 8px; margin-bottom: 8px; }
  .who-band span { flex: 1; min-width: 0; }
  .all { display: inline-flex; align-items: center; gap: 4px; margin-right: 4px; font-size: var(--fs-sm); color: var(--ink-soft); cursor: pointer; }
  .all input { accent-color: var(--gold-deep); }
  .pick-bar { gap: 6px; margin-bottom: 10px; }
  .pick-bar b { margin-right: 4px; }
  .chips .muted { font-size: var(--fs-sm); color: var(--ink-soft); }
  .undo { display: inline-flex; align-items: center; gap: 8px; color: var(--ink); }
  .undo .btn { height: 20px; }
  .pick-bar .move { width: 104px; height: var(--h-control-sm); padding: 0 6px; font-size: var(--fs-sm); }
  .mrow .cell { min-width: 0; }
  .mrow:focus-visible { outline: 2px solid var(--gold); outline-offset: -2px; }
  .chips { align-items: center; }
  .side .fname { min-width: 0; overflow: hidden; text-overflow: ellipsis; }
  .more { padding: 12px; text-align: center; }
  .read { display: flex; flex-direction: column; }
  .read > :global(*) { flex: none; }
  .read .back { display: none; }

  /* 좁은 창: 메일을 고르면 목록 대신 읽기 화면을 보여 준다 */
  .back-row { margin-bottom: 12px; }
  @media (min-width: 1081px) {
    .back-row { display: none; }
    /* 프로그램 기본 창으로 열기: 목록을 접고 메일만 창 가득 */
    .mail.solo { grid-template-columns: 1fr; }
    .mail.solo .list { display: none; }
  }
  @media (max-width: 1080px) {
    .mail.reading .list { display: none; }
    .mail.reading .read { display: flex; }
    .read .back { display: inline-flex; }
    .read :global(.expand-btn) { display: none; } /* 좁은 창은 이미 메일만 보인다 */
  }
</style>

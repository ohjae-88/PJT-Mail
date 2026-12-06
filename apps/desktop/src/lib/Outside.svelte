<script lang="ts">
  // 설정의 바깥 서비스 연결: 원격 알림(Slack·Telegram), Google 로그인(Gmail), 채팅 AI 연결(MCP).
  // 주소·토큰·보안 비밀은 넣는 칸만 있고 다시 보여 주지 않는다(Keychain에만 둔다).
  import { onMount } from 'svelte';
  import { api, type Account, type GoogleClient, type McpStatus, type RemoteChannel, type RemoteStatus } from './api';
  import { SECURE_STORE } from './os';

  let { accounts, onchange }: { accounts: Account[]; onchange: () => void } = $props();

  let remote = $state<RemoteStatus | null>(null);
  let google = $state<GoogleClient | null>(null);
  let mcp = $state<McpStatus | null>(null);
  let error = $state('');
  let notice = $state('');
  let busy = $state(false);

  /** 넣는 중인 값 (저장하면 비운다) */
  let slackUrl = $state('');
  let telegramToken = $state('');
  let clientId = $state('');
  let clientSecret = $state('');

  async function load() {
    [remote, google, mcp] = await Promise.all([api.remoteStatus(), api.googleClient(), api.mcpStatus()]);
    clientId = google.clientId;
  }

  onMount(() => {
    load().catch((e) => (error = String(e)));
  });

  async function run(job: () => Promise<string | void>) {
    busy = true;
    error = '';
    notice = '';
    try {
      notice = (await job()) ?? '';
      await load();
      onchange();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  /** 켜기·계정·시간 같은 설정을 바꾸는 대로 저장한다 */
  function saveRemote(change: Partial<RemoteStatus>) {
    if (!remote) return;
    const { slackSet: _s, telegramSet: _t, ...settings } = { ...remote, ...change };
    void run(() => api.remoteSave(settings));
  }

  function toggleAccount(id: number, on: boolean) {
    if (!remote) return;
    saveRemote({ accounts: on ? [...remote.accounts, id] : remote.accounts.filter((a) => a !== id) });
  }

  const saveSecret = (channel: RemoteChannel, value: string) =>
    run(async () => {
      await api.remoteSetSecret(channel, value);
      if (channel === 'slack') slackUrl = '';
      else telegramToken = '';
      return value ? '넣어 두었습니다. "시험 보내기"로 확인해 보세요.' : '지웠습니다.';
    });

  const saveGoogle = () =>
    run(async () => {
      await api.googleSaveClient(clientId, clientSecret);
      clientSecret = '';
      return clientId.trim() ? '저장했습니다. 이제 계정 추가에서 "Google 로그인으로 잇기"를 쓸 수 있습니다.' : '지웠습니다.';
    });

  const desktopConfig = $derived(mcp ? JSON.stringify({ mcpServers: { 'pjt-email': { command: mcp.program, args: ['--mcp'] } } }, null, 2) : '');
  const codeCommand = $derived(mcp ? `claude mcp add pjt-email -- "${mcp.program}" --mcp` : '');

  async function copy(text: string) {
    try {
      await navigator.clipboard.writeText(text);
      notice = '복사했습니다.';
    } catch {
      error = '복사하지 못했습니다. 글을 끌어서 직접 복사해 주세요.';
    }
  }
</script>

{#if error}<div class="band fix os-wide">{error}</div>{/if}
{#if notice}<div class="band os-wide">{notice}</div>{/if}

{#if remote}
  <div class="sec-name">원격 알림</div>
  <div class="panel">
    <b class="head">중요한 메일을 Slack·Telegram으로 알리기</b>
    <p class="muted note">
      "중요"로 분류된 새 메일이 오면 <b>계정 이름 · 보낸 사람 · 제목</b> 한 줄만 보냅니다. 본문과 첨부는 보내지 않습니다.
      AI 분류를 켜 둔 상태에서 동작하고, 주소와 토큰은 {SECURE_STORE}에만 둡니다.
    </p>

    <label class="row">
      <input type="checkbox" checked={remote.slack} disabled={busy} onchange={(e) => saveRemote({ slack: e.currentTarget.checked })} />
      <span><b>Slack</b> <span class="muted inline">{remote.slackSet ? '웹훅 주소를 넣어 두었습니다' : '웹훅 주소가 없습니다'}</span></span>
    </label>
    <div class="line os-in">
      <input class="input os-grow" type="password" autocomplete="off" placeholder="https://hooks.slack.com/services/…" aria-label="Slack 웹훅 주소" bind:value={slackUrl} />
      <button class="btn btn-sm" disabled={busy || !slackUrl.trim()} onclick={() => saveSecret('slack', slackUrl)}>주소 넣기</button>
      {#if remote.slackSet}
        <button class="btn btn-sm" disabled={busy} onclick={() => run(() => api.remoteTest('slack'))}>시험 보내기</button>
        <button class="btn btn-text btn-sm" disabled={busy} onclick={() => saveSecret('slack', '')}>지우기</button>
      {/if}
    </div>

    <label class="row os-gap">
      <input type="checkbox" checked={remote.telegram} disabled={busy} onchange={(e) => saveRemote({ telegram: e.currentTarget.checked })} />
      <span><b>Telegram</b> <span class="muted inline">{remote.telegramSet ? '봇 토큰을 넣어 두었습니다' : '봇 토큰이 없습니다'}</span></span>
    </label>
    <div class="line os-in">
      <input class="input os-grow" type="password" autocomplete="off" placeholder="봇 토큰 (BotFather가 준 값)" aria-label="Telegram 봇 토큰" bind:value={telegramToken} />
      <button class="btn btn-sm" disabled={busy || !telegramToken.trim()} onclick={() => saveSecret('telegram', telegramToken)}>토큰 넣기</button>
      {#if remote.telegramSet}
        <button class="btn btn-text btn-sm" disabled={busy} onclick={() => saveSecret('telegram', '')}>지우기</button>
      {/if}
    </div>
    <div class="line os-in">
      <input class="input os-chat" placeholder="대화방 번호 (chat id)" aria-label="Telegram 대화방 번호" value={remote.chatId} onchange={(e) => saveRemote({ chatId: e.currentTarget.value })} />
      {#if remote.telegramSet && remote.chatId}
        <button class="btn btn-sm" disabled={busy} onclick={() => run(() => api.remoteTest('telegram'))}>시험 보내기</button>
      {/if}
    </div>

    <div class="os-sub">알릴 계정</div>
    {#if accounts.length === 0}
      <div class="muted">계정이 없습니다.</div>
    {:else}
      <div class="line">
        {#each accounts as a (a.id)}
          <label class="os-check"><input type="checkbox" checked={remote.accounts.includes(a.id)} disabled={busy} onchange={(e) => toggleAccount(a.id, e.currentTarget.checked)} /> {a.label}</label>
        {/each}
      </div>
    {/if}

    <div class="os-sub">방해 금지 시간</div>
    <div class="line">
      <label class="os-check"><input type="checkbox" checked={remote.quiet} disabled={busy} onchange={(e) => saveRemote({ quiet: e.currentTarget.checked })} /> 이 시간에는 보내지 않기</label>
      <input class="input os-time" type="time" aria-label="시작" value={remote.quietFrom} disabled={!remote.quiet} onchange={(e) => saveRemote({ quietFrom: e.currentTarget.value })} />
      <span class="muted">부터</span>
      <input class="input os-time" type="time" aria-label="끝" value={remote.quietTo} disabled={!remote.quiet} onchange={(e) => saveRemote({ quietTo: e.currentTarget.value })} />
      <span class="muted">까지</span>
    </div>
  </div>
{/if}

{#if google}
  <div class="sec-name">Google 로그인 (Gmail)</div>
  <div class="panel">
    <b class="head">앱 비밀번호 대신 Google 로그인으로 Gmail 잇기</b>
    <p class="muted note">
      로그인과 동의는 브라우저에서 직접 하고, 이 앱은 Google 비밀번호를 보지 않습니다. 먼저 Google Cloud에서 이 앱용 "OAuth 클라이언트"를 한 번 만들어야 합니다.
    </p>
    <ol class="os-steps">
      <li>Google Cloud Console에서 프로젝트를 만들고 Gmail API를 사용 설정합니다.</li>
      <li>OAuth 동의 화면을 "외부"로 만들고, 내 Gmail 주소를 테스트 사용자로 더합니다.</li>
      <li>사용자 인증 정보에서 OAuth 클라이언트 ID를 "데스크톱 앱" 유형으로 만듭니다.</li>
      <li>나온 클라이언트 ID와 보안 비밀을 아래에 넣습니다.</li>
    </ol>
    <p class="muted note">동의 화면을 "테스트" 상태로 두면 Google이 7일마다 다시 로그인하게 합니다. 오래 쓰려면 "프로덕션으로 게시"해 두세요.</p>
    <div class="line">
      <input class="input os-grow" autocomplete="off" placeholder="클라이언트 ID (….apps.googleusercontent.com)" aria-label="클라이언트 ID" bind:value={clientId} />
    </div>
    <div class="line os-row">
      <input class="input os-grow" type="password" autocomplete="off" placeholder={google.secretSet ? '보안 비밀을 넣어 두었습니다 (바꿀 때만 다시 넣기)' : '클라이언트 보안 비밀'} aria-label="클라이언트 보안 비밀" bind:value={clientSecret} />
      <button class="btn btn-sm" disabled={busy || (clientId.trim() === google.clientId && !clientSecret.trim())} onclick={saveGoogle}>저장</button>
    </div>
  </div>
{/if}

{#if mcp}
  <div class="sec-name">채팅 AI 연결 (MCP)</div>
  <div class="panel">
    <label class="row">
      <input type="checkbox" checked={mcp.enabled} disabled={busy} onchange={(e) => run(() => api.mcpSetEnabled(e.currentTarget.checked))} />
      <span>
        <b>Claude 같은 채팅 AI가 내 메일을 찾고 읽게 하기</b>
        <span class="muted">
          채팅 AI는 메일을 찾고 읽을 수만 있습니다. 지우기·옮기기·읽음 표시·보내기는 요청만 올릴 수 있고,
          <b>이 앱의 "승인 대기"에서 내가 승인해야 실행됩니다.</b> 지우기는 휴지통으로 옮기는 것까지입니다.
          첨부 내용, 비밀번호, 보관함 값은 보이지 않습니다.
        </span>
      </span>
    </label>

    <div class="os-sub">채팅 AI에 보이는 계정</div>
    <p class="muted note os-tight">
      {#if mcp.openAccounts.length}{mcp.openAccounts.join(', ')}{:else}없습니다.{/if}
      {#if mcp.closedAccounts.length}
        · 보이지 않는 계정: {mcp.closedAccounts.join(', ')} (위 AI 설정에서 "외부 AI로 보내기"를 켠 계정만 보입니다)
      {/if}
    </p>

    {#if mcp.enabled}
      <div class="os-sub">Claude 데스크톱 앱에 잇기</div>
      <p class="muted note os-tight">Claude 설정 &gt; 개발자 &gt; 구성 편집으로 여는 파일에 아래 내용을 넣고 Claude를 다시 켭니다.</p>
      <pre class="os-code">{desktopConfig}</pre>
      <div class="line os-row"><button class="btn btn-sm" onclick={() => copy(desktopConfig)}>복사</button></div>

      <div class="os-sub">Claude Code에 잇기</div>
      <pre class="os-code">{codeCommand}</pre>
      <div class="line os-row"><button class="btn btn-sm" onclick={() => copy(codeCommand)}>복사</button></div>
    {/if}
  </div>
{/if}

<style>
  .panel, .os-wide { max-width: 720px; box-sizing: border-box; }
  .panel { margin-bottom: 12px; }
  .sec-name { margin: 20px 0 8px; font-size: 11px; font-weight: 700; letter-spacing: 0.06em; color: var(--ink-soft); }
  .head { display: block; margin-bottom: 4px; }
  .note { margin: 0 0 12px; font-size: var(--fs-sm); line-height: 1.6; }
  .os-tight { margin-bottom: 4px; }
  .line { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .os-in { margin: 6px 0 0 24px; }
  .os-row { margin-top: 6px; }
  .os-gap { margin-top: 14px; }
  .os-grow { flex: 1 1 260px; min-width: 0; }
  .os-chat { flex: 0 1 220px; }
  .os-time { width: 120px; }
  .os-sub { margin: 16px 0 6px; font-size: var(--fs-sm); font-weight: 600; }
  .os-check { display: inline-flex; align-items: center; gap: 6px; }
  .os-check input, .row input { accent-color: var(--gold-deep); }
  .os-steps { margin: 0 0 12px; padding-left: 20px; font-size: var(--fs-sm); line-height: 1.7; }
  .os-code { margin: 0; padding: 10px 12px; border: 1px solid var(--line); border-radius: var(--r); background: var(--tint); font-size: var(--fs-sm); line-height: 1.5; white-space: pre-wrap; word-break: break-all; user-select: text; }
  .row { display: flex; gap: 10px; align-items: flex-start; }
  .row input { margin-top: 3px; }
  .row .muted { display: block; font-size: var(--fs-sm); line-height: 1.6; margin-top: 2px; }
  .row .muted.inline { display: inline; margin: 0 0 0 6px; }
  .muted { color: var(--ink-soft); }
</style>

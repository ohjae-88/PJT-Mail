<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type Account, type Endpoint, type Preset } from './api';
  import { SECURE_STORE } from './os';

  let { taken, onadded, onclose }: {
    taken: Account[];
    onadded: (account: Account) => void;
    onclose: () => void;
  } = $props();

  let label = $state('');
  let email = $state('');
  let displayName = $state('');
  let password = $state('');
  let username = $state('');
  let imap = $state<Endpoint>({ host: '', port: 993, security: 'tls' });
  let smtp = $state<Endpoint>({ host: '', port: 465, security: 'tls' });
  let preset = $state<Preset | null>(null);
  let manual = $state(false);
  let busy = $state(false);
  let error = $state('');
  /** 설정에 Google 로그인용 클라이언트를 넣어 두었는가 */
  let googleReady = $state(false);
  /** 비밀번호 대신 Google 로그인으로 잇는다 */
  let useGoogle = $state(false);

  onMount(() => {
    api.googleClient().then((c) => (googleReady = c.clientId !== '' && c.secretSet)).catch(() => {});
  });

  const isGmail = $derived(/@(gmail|googlemail)\.com$/i.test(email.trim()));

  const labelTaken = $derived(
    taken.some((a) => a.label.toLowerCase() === label.trim().toLowerCase()),
  );
  /** 메일 주소가 아닌 아이디로 로그인하는 서비스(네이버) */
  const needsLoginId = $derived(preset?.needsLoginId ?? false);
  const ready = $derived(
    label.trim() !== '' && !labelTaken && email.includes('@')
      && (useGoogle || (password !== '' && imap.host.trim() !== '' && (!needsLoginId || username.trim() !== ''))),
  );

  // 메일 주소를 다 적으면 알려진 서비스(네이버·Gmail·다음 등)의 서버 설정을 채운다.
  async function lookUp() {
    if (!email.includes('@')) return;
    preset = await api.presetFor(email);
    // Gmail 주소이고 준비가 되어 있으면 Google 로그인을 먼저 권한다.
    useGoogle = googleReady && isGmail;
    if (preset) {
      imap = { ...preset.imap };
      smtp = { ...preset.smtp };
      manual = false;
    } else {
      manual = true;
    }
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!ready || busy) return;
    busy = true;
    error = '';
    try {
      // 붙여 넣을 때 딸려 온 앞뒤 공백·줄바꿈은 뺀다(앱 비밀번호에는 공백이 없다).
      onadded(
        useGoogle
          ? await api.addGmailAccount({ label, email, displayName })
          : await api.addAccount({ label, email, displayName, username: username.trim(), password: password.trim(), imap, smtp }),
      );
    } catch (err) {
      error = String(err);
    } finally {
      busy = false;
    }
  }
</script>

<div class="modal-mask">
  <form class="modal" onsubmit={submit}>
    <h3>계정 추가</h3>
    <p>로그인을 확인한 뒤 저장합니다. 비밀번호는 이 PC의 {SECURE_STORE}에만 보관합니다.</p>

    <div class="field" class:error={labelTaken}>
      <label for="acc-label">계정 이름</label>
      <!-- svelte-ignore a11y_autofocus -->
      <input id="acc-label" class="input" bind:value={label} placeholder="예: 회사, 네이버 현장" autofocus />
      <span class="help">
        {labelTaken ? '이미 쓰는 이름입니다. 다른 이름을 지어 주세요.' : '목록에서 계정을 구분하는 이름입니다. 같은 서비스의 계정이 여럿이면 다르게 지어 주세요.'}
      </span>
    </div>
    <div class="field">
      <label for="acc-email">메일 주소</label>
      <input id="acc-email" class="input" type="email" bind:value={email} onblur={lookUp} placeholder="name@example.com" autocomplete="off" />
    </div>
    {#if isGmail || useGoogle}
      <label class="google">
        <input type="checkbox" bind:checked={useGoogle} disabled={!googleReady || busy} />
        <span>
          <b>Google 로그인으로 잇기</b>
          <span class="help">
            {googleReady
              ? '비밀번호를 넣지 않고, 브라우저에서 Google에 직접 로그인합니다.'
              : '쓰려면 먼저 설정 > Google 로그인에 클라이언트 ID와 보안 비밀을 넣어야 합니다. 지금은 앱 비밀번호로 이을 수 있습니다.'}
          </span>
        </span>
      </label>
    {/if}
    {#if !useGoogle}
      {#if needsLoginId}
        <div class="field">
          <label for="acc-login">로그인 아이디</label>
          <input id="acc-login" class="input" bind:value={username} placeholder="로그인 전용 아이디" autocomplete="off" />
          <span class="help">메일 주소가 아니라 {preset?.name} 로그인 전용 아이디를 넣습니다.</span>
        </div>
      {/if}
      <div class="field">
        <label for="acc-pass">비밀번호</label>
        <input id="acc-pass" class="input" type="password" bind:value={password} autocomplete="off" />
        <span class="help">2단계 인증을 쓰면 앱 비밀번호(애플리케이션 비밀번호)를 넣습니다.</span>
      </div>
    {/if}
    <div class="field">
      <label for="acc-name">보내는 사람 이름 (선택)</label>
      <input id="acc-name" class="input" bind:value={displayName} placeholder="받는 사람에게 보이는 이름" />
    </div>

    {#if useGoogle}
      <div class="band">"계정 추가"를 누르면 브라우저가 열립니다. {email || '이 주소'}로 로그인하고 허용을 누르면 이 창으로 돌아옵니다. 5분 안에 마쳐 주세요.</div>
    {:else}
      {#if preset}
        <div class="band">
          <b>{preset.name}</b> 서버 설정을 자동으로 넣었습니다. {preset.setupHint}
        </div>
      {/if}

      {#if manual}
        <div class="fields">
          {#if !needsLoginId}
            <div class="field wide">
              <label for="acc-user">로그인 아이디 (메일 주소와 다를 때만)</label>
              <input id="acc-user" class="input" bind:value={username} placeholder={email} autocomplete="off" />
            </div>
          {/if}
          <div class="field">
            <label for="imap-host">받는 서버 (IMAP)</label>
            <input id="imap-host" class="input" bind:value={imap.host} placeholder="imap.example.com" />
          </div>
          <div class="field">
            <label for="imap-port">포트 · 보안</label>
            <div class="pair">
              <input id="imap-port" class="input num" type="number" bind:value={imap.port} />
              <select class="select" bind:value={imap.security} aria-label="IMAP 보안">
                <option value="tls">SSL/TLS</option><option value="starttls">STARTTLS</option>
              </select>
            </div>
          </div>
          <div class="field">
            <label for="smtp-host">보내는 서버 (SMTP)</label>
            <input id="smtp-host" class="input" bind:value={smtp.host} placeholder="smtp.example.com" />
          </div>
          <div class="field">
            <label for="smtp-port">포트 · 보안</label>
            <div class="pair">
              <input id="smtp-port" class="input num" type="number" bind:value={smtp.port} />
              <select class="select" bind:value={smtp.security} aria-label="SMTP 보안">
                <option value="tls">SSL/TLS</option><option value="starttls">STARTTLS</option>
              </select>
            </div>
          </div>
        </div>
      {:else}
        <button type="button" class="btn btn-text btn-sm manual" onclick={() => (manual = true)}>서버 직접 입력</button>
      {/if}
    {/if}

    {#if error}<div class="band fix">{error}</div>{/if}

    <div class="actions">
      <button type="button" class="btn" onclick={onclose} disabled={busy}>그만두기</button>
      <button type="submit" class="btn btn-primary" disabled={!ready || busy}>
        {busy ? (useGoogle ? '브라우저에서 로그인을 기다리는 중…' : '로그인 확인 중…') : '계정 추가'}
      </button>
    </div>
  </form>
</div>

<style>
  .modal { width: min(520px, 94vw); max-height: 92vh; overflow: auto; box-sizing: border-box; }
  .pair { display: grid; grid-template-columns: 84px 1fr; gap: 6px; }
  .manual { margin-bottom: 12px; }
  .google { display: flex; gap: 10px; align-items: flex-start; margin-bottom: 14px; cursor: pointer; }
  .google input { margin-top: 4px; accent-color: var(--gold-deep); }
  .google b { display: block; }
</style>

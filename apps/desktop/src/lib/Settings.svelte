<script lang="ts">
  // 설정: 로그인할 때 자동 실행, AI 분류·격리.
  import { onMount } from 'svelte';
  import { api, CATEGORY_NAME, type Account, type AgentAction, type AgentRule, type AiStatus, type Provider } from './api';
  import { fullTime } from './format';
  import { AUTOSTART_HELP, SECURE_STORE } from './os';
  import Backup from './Backup.svelte';
  import ImageSenders from './ImageSenders.svelte';
  import Important from './Important.svelte';
  import Outside from './Outside.svelte';

  let { accounts, onchange }: {
    accounts: Account[];
    /** 계정 설정이나 분류가 바뀌었다 (본 창이 다시 읽는다) */
    onchange: () => void;
  } = $props();

  let autostart = $state(false);
  let ready = $state(false);
  let busy = $state(false);
  let error = $state('');

  let ai = $state<AiStatus | null>(null);
  let rules = $state<AgentRule[]>([]);
  let importantWords = $state<string[]>([]);
  /** 허용·차단 목록에 보일 규칙 (중요한 사람은 "중요하게 볼 것"에서 보여 준다) */
  const listRules = $derived(rules.filter((r) => !(r.kind === 'category' && r.category === 'important')));
  let actions = $state<AgentAction[]>([]);
  /** 바깥 그림을 항상 보여 주는 발신자 */
  let imageSenders = $state<string[]>([]);
  let imageDialog = $state(false);
  const imageDomains = $derived(imageSenders.filter((e) => e.startsWith('@')).length);
  let aiError = $state('');
  let aiNotice = $state('');
  /** 입력 중인 API 키. 저장하면 지우고, 저장된 키는 다시 보여 주지 않는다 */
  let keyInput = $state('');
  let capInput = $state('');
  /** 고른 서비스의 모델 이름·주소·값 (고치는 중인 값) */
  let modelInput = $state('');
  let baseInput = $state('');
  let priceInInput = $state('');
  let priceOutInput = $state('');
  let testing = $state(false);
  /** 고른 서비스에서 받아 온 모델 이름 */
  let models = $state<string[]>([]);
  /** 그 목록을 받아 온 서비스 (서비스를 바꾸면 다시 받는다) */
  let modelsFor = '';
  let modelsBusy = $state(false);
  let modelsError = $state('');
  /** 모델 이름을 목록에서 고르지 않고 직접 적는 중 */
  let customModel = $state(false);
  let ruleInput = $state('');
  let ruleKind = $state<'allow' | 'block'>('block');
  let classifying = $state(false);

  const ACTION_NAME: Record<AgentAction['kind'], string> = { quarantine: '격리', restore: '복구', relabel: '분류 고침', organize: '폴더 정리' };
  /** 지금 고른 서비스 */
  const service = $derived(ai?.providers.find((p) => p.id === ai?.provider) ?? null);
  const usedPercent = $derived(ai && ai.capUsd > 0 ? Math.min(100, Math.round((ai.usedUsd / ai.capUsd) * 100)) : 0);
  const sendingAccounts = $derived(accounts.filter((a) => !a.aiExternalDisabled).length);

  async function loadAi() {
    [ai, rules, actions, importantWords] = await Promise.all([api.aiStatus(), api.aiRules(), api.aiActions(), api.aiImportantWords()]);
    capInput = String(ai.capUsd);
    const now = ai.providers.find((p) => p.id === ai?.provider);
    if (now) {
      // 기본 모델은 빈 값으로 둔다 (목록의 "(추천)" 줄).
      modelInput = now.model === now.defaultModel ? '' : now.model;
      if (modelsFor !== now.id) {
        modelsFor = now.id;
        models = [];
        modelsError = '';
        customModel = false;
        if (now.hasKey) void loadModels(now.id);
      }
      baseInput = now.baseUrl;
      priceInInput = String(now.priceIn);
      priceOutInput = String(now.priceOut);
    }
  }

  /** 고를 수 있는 모델 이름을 서비스에서 받아 온다 (메일은 보내지 않는다). */
  async function loadModels(provider: Provider) {
    modelsBusy = true;
    modelsError = '';
    try {
      const got = await api.aiModels(provider);
      if (modelsFor === provider) models = got;
    } catch (e) {
      if (modelsFor === provider) modelsError = String(e);
    } finally {
      modelsBusy = false;
    }
  }

  function pickModel(value: string) {
    customModel = value === '__custom';
    if (!customModel) modelInput = value;
  }

  onMount(async () => {
    try {
      autostart = await api.autostartGet();
      imageSenders = await api.listImageSenders();
      await loadAi();
    } catch (e) {
      error = String(e);
    } finally {
      ready = true;
    }
  });

  async function toggle(on: boolean) {
    busy = true;
    error = '';
    try {
      autostart = await api.autostartSet(on);
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  /** AI 설정을 바꾸고 화면을 다시 읽는다 */
  async function change(job: () => Promise<unknown>, done = '') {
    aiError = '';
    aiNotice = '';
    try {
      await job();
      if (done) aiNotice = done;
    } catch (e) {
      aiError = String(e);
    }
    try {
      await loadAi();
    } catch (e) {
      aiError = String(e);
    }
    onchange();
  }

  function saveKey() {
    if (!ai) return;
    const key = keyInput;
    const provider = ai.provider;
    keyInput = '';
    void change(() => api.aiSetKey(provider, key), `API 키를 ${SECURE_STORE}에 저장했습니다.`);
  }

  function pickService(provider: Provider) {
    keyInput = '';
    void change(() => api.aiSetProvider(provider));
  }

  function saveService() {
    if (!ai) return;
    const cli = service?.cli ?? false;
    const [priceIn, priceOut] = cli ? [0, 0] : [Number(priceInInput), Number(priceOutInput)];
    if (!Number.isFinite(priceIn) || !Number.isFinite(priceOut)) {
      aiError = '값은 숫자로 넣어 주세요.';
      return;
    }
    const provider = ai.provider;
    void change(() => api.aiSaveProvider(provider, modelInput, baseInput, cli ? null : priceIn, cli ? null : priceOut), cli ? '저장했습니다.' : '모델과 값을 저장했습니다.');
  }

  /** 기본값으로 되돌린다 (빈 칸으로 저장하면 기본값이 된다) */
  function resetService() {
    if (!ai) return;
    const provider = ai.provider;
    void change(() => api.aiSaveProvider(provider, '', '', null, null), '기본값으로 되돌렸습니다.');
  }

  async function testService() {
    if (!ai) return;
    const provider = ai.provider;
    testing = true;
    await change(async () => {
      aiNotice = await api.aiTest(provider);
    });
    testing = false;
  }

  function saveCap() {
    const usd = Number(capInput);
    if (!Number.isFinite(usd)) {
      aiError = '월 한도는 숫자로 넣어 주세요.';
      return;
    }
    void change(() => api.aiSetCap(usd), '월 한도를 바꿨습니다.');
  }

  function addRule() {
    const pattern = ruleInput.trim();
    if (!pattern) return;
    ruleInput = '';
    void change(() => api.aiAddRule(pattern, ruleKind));
  }

  async function classifyInbox() {
    classifying = true;
    await change(async () => {
      const r = await api.aiClassifyInbox();
      aiNotice = r.classified
        ? `받은편지함 메일 ${r.classified}통에 딱지를 붙였습니다${r.byAi ? ` (그중 ${r.byAi}통은 AI에 물음)` : ''}.${r.more ? ' 아직 남은 메일이 있습니다. 한 번 더 누르세요.' : ''}`
        : '분류할 메일이 없습니다. 모두 분류되어 있습니다.';
    });
    classifying = false;
  }

  function ruleText(r: AgentRule): string {
    if (r.kind === 'allow') return '격리 안 함';
    if (r.kind === 'block') return '늘 격리';
    return `"${r.category ? CATEGORY_NAME[r.category] : ''}"(으)로 분류`;
  }

  function actionDetail(a: AgentAction): string {
    if (a.kind === 'organize') return `"${a.detail}" 폴더로`;
    return a.kind === 'relabel' ? `"${CATEGORY_NAME[a.detail as keyof typeof CATEGORY_NAME] ?? a.detail}"(으)로` : a.detail;
  }
</script>

{#snippet modelField(p: NonNullable<typeof service>)}
  <div class="field">
    <label for="ai-model">모델</label>
    <select id="ai-model" class="select" value={customModel ? '__custom' : modelInput} onchange={(e) => pickModel(e.currentTarget.value)}>
      <option value="">{p.defaultModel || '프로그램 기본값'} (추천)</option>
      {#each models.filter((m) => m !== p.defaultModel) as m (m)}<option value={m}>{m}</option>{/each}
      {#if !customModel && modelInput && !models.includes(modelInput)}<option value={modelInput}>{modelInput}</option>{/if}
      <option value="__custom">직접 입력…</option>
    </select>
    {#if customModel}
      <input class="input top-sm" aria-label="모델 이름 직접 입력" autocomplete="off" spellcheck="false" placeholder={p.defaultModel || '모델 이름'} bind:value={modelInput} />
    {/if}
    <span class="help">
      {#if modelsBusy}모델 목록을 받는 중…
      {:else if modelsError}목록을 받지 못했습니다. {modelsError}
      {:else if p.cli}{models.length ? '프로그램이 받는 모델 별칭입니다.' : '목록이 없는 프로그램입니다. 다른 모델은 직접 입력해 주세요.'}
      {:else if !p.hasKey}키를 저장하면 고를 수 있는 모델이 여기에 뜹니다.
      {:else}이 키로 쓸 수 있는 모델 {models.length}개.{/if}
      {#if p.hasKey && !p.cli && !modelsBusy}<button class="btn btn-text btn-sm" onclick={() => loadModels(p.id)}>목록 새로 받기</button>{/if}
    </span>
  </div>
{/snippet}

<section class="view main">
  <div class="page-head">
    <h1>설정</h1>
  </div>

  <div class="sec-name">시작</div>
  <div class="panel">
    <label class="row">
      <input type="checkbox" checked={autostart} disabled={!ready || busy} onchange={(e) => toggle(e.currentTarget.checked)} />
      <span>
        <b>로그인할 때 자동으로 실행</b>
        <span class="muted">{AUTOSTART_HELP}</span>
      </span>
    </label>
    {#if error}<div class="band fix top">{error}</div>{/if}
  </div>

  <div class="sec-name">메일 속 바깥 그림</div>
  <div class="panel">
    <b class="head">그림을 항상 보는 발신자</b>
    <p class="muted note">바깥 그림은 보낸 곳이 읽음 여부를 알 수 없도록 막아 둡니다. 메일 위 안내에서 고르거나 아래 목록에 넣은 발신자만 막지 않습니다.</p>
    <div class="line">
      <button class="btn" disabled={!ready} onclick={() => (imageDialog = true)}>목록 관리</button>
      <span class="muted">{imageSenders.length === 0 ? '고른 발신자가 없습니다.' : `주소 ${imageSenders.length - imageDomains}개 · 도메인 ${imageDomains}개`}</span>
    </div>
  </div>
  {#if imageDialog}
    <ImageSenders list={imageSenders} onchange={(l) => (imageSenders = l)} onclose={() => (imageDialog = false)} />
  {/if}

  <Backup {accounts} />

  {#if ai}
    <div class="sec-name">AI 분류 · 스팸 격리</div>
    {#if aiError}<div class="band fix">{aiError}</div>{/if}
    {#if aiNotice}<div class="band">{aiNotice}</div>{/if}

    <div class="panel">
      <label class="row">
        <input type="checkbox" checked={ai.enabled} onchange={(e) => { const on = e.currentTarget.checked; void change(() => api.aiSetEnabled(on)); }} />
        <span>
          <b>새 메일 자동 분류</b>
          <span class="muted">
            새로 온 메일에 중요·청구·뉴스레터·알림 딱지를 붙이고, 스팸으로 보이는 메일은 메일 서버의 "AI-격리" 폴더로 옮깁니다.
            메일을 지우거나 보내는 일은 하지 않습니다. 켜 두면 알림은 중요한 메일과 답장이 필요한 메일에만 뜹니다.
          </span>
        </span>
      </label>
      <div class="line">
        <button class="btn" disabled={classifying} onclick={classifyInbox}>{classifying ? '분류하는 중…' : '받은편지함 분류하기'}</button>
        <span class="muted">이미 받아 둔 메일에 딱지만 붙입니다. 격리하지 않습니다.</span>
      </div>
    </div>

    <div class="panel">
      <b class="head">외부 AI 서비스</b>
      <p class="muted note">
        규칙만으로 가리기 어려운 메일과 폴더 정리 제안만 아래에서 고른 서비스 <b>한 곳</b>에 묻습니다. 보내는 것은 보낸 사람·제목·본문 글 앞부분이며,
        첨부 파일과 비밀번호 보관함의 값은 보내지 않습니다. 아래에서 켠 계정의 메일만 보냅니다.
      </p>

      <div class="field">
        <label for="ai-service">쓸 AI 서비스</label>
        <div class="line">
          <select id="ai-service" class="select service" value={ai.provider} onchange={(e) => pickService(e.currentTarget.value as Provider)}>
            {#each ai.providers as p (p.id)}
              <option value={p.id}>{p.name}{p.hasKey ? (p.cli ? ' · 설치됨' : ' · 키 저장됨') : ''}</option>
            {/each}
          </select>
          <button class="btn" disabled={!ai.hasKey || testing} onclick={testService}>{testing ? '확인하는 중…' : '연결 시험'}</button>
        </div>
        <span class="help">다른 서비스로 바꿔도 넣어 둔 키는 남습니다. "연결 시험"은 짧은 물음 한 번으로 키(구독 방식은 로그인)와 모델을 확인합니다(메일은 보내지 않습니다).</span>
      </div>

      {#if service?.cli}
        <div class="field">
          <span class="lab">{service.name} {#if service.hasKey}<span class="badge sm ok">프로그램 설치됨</span>{:else}<span class="badge sm bad">프로그램 없음</span>{/if}</span>
          <span class="help">
            API 키를 쓰지 않고, 이 컴퓨터에 설치한 공식 프로그램에 로그인해 둔 구독으로 묻습니다. 이 앱은 로그인 정보를 읽거나 저장하지 않습니다.
            {#if !service.hasKey}프로그램을 설치하고 터미널에서 로그인한 뒤 이 화면을 다시 열어 주세요.{/if}
          </span>
        </div>
        <div class="fields">
          {@render modelField(service)}
          <div class="field">
            <label for="ai-base">프로그램 자리</label>
            <input id="ai-base" class="input" autocomplete="off" spellcheck="false" placeholder="비워 두면 찾아서 씁니다" bind:value={baseInput} />
          </div>
        </div>
        <div class="line">
          <button class="btn" onclick={saveService}>저장</button>
          <button class="btn btn-text" onclick={resetService}>기본값으로</button>
        </div>
        {#if service.note}<div class="band top">{service.note}</div>{/if}
      {:else if service}
        <div class="field">
          <label for="ai-key">{service.name} API 키 {#if service.hasKey}<span class="badge sm ok">저장됨</span>{:else}<span class="badge sm">없음</span>{/if}</label>
          <div class="line">
            <input id="ai-key" class="input" type="password" autocomplete="off" placeholder={service.hasKey ? '새 키로 바꾸려면 여기에 입력' : '이 서비스에서 받은 API 키'} bind:value={keyInput} />
            <button class="btn" disabled={!keyInput.trim()} onclick={saveKey}>저장</button>
            {#if service.hasKey}<button class="btn btn-text del" onclick={() => change(() => api.aiClearKey(service.id), 'API 키를 지웠습니다.')}>키 지우기</button>{/if}
          </div>
          <span class="help">키는 이 컴퓨터의 {SECURE_STORE}에만 저장하고, 저장한 뒤에는 화면에 다시 보여 주지 않습니다.</span>
        </div>

        <div class="fields">
          {@render modelField(service)}
          <div class="field">
            <label for="ai-base">주소</label>
            <input id="ai-base" class="input" autocomplete="off" spellcheck="false" placeholder={service.defaultBaseUrl} bind:value={baseInput} />
          </div>
          <div class="field">
            <label for="ai-price-in">입력 값 (100만 토큰당 달러)</label>
            <input id="ai-price-in" class="input num" inputmode="decimal" bind:value={priceInInput} />
          </div>
          <div class="field">
            <label for="ai-price-out">출력 값 (100만 토큰당 달러)</label>
            <input id="ai-price-out" class="input num" inputmode="decimal" bind:value={priceOutInput} />
          </div>
        </div>
        <div class="line">
          <button class="btn" onclick={saveService}>모델·값 저장</button>
          <button class="btn btn-text" onclick={resetService}>기본값으로</button>
          <span class="muted">모델을 고른 뒤 저장해야 바뀝니다. 추천 모델이 아니면 값(100만 토큰당 달러)도 그 모델에 맞게 고쳐 주세요.</span>
        </div>
        {#if service.note}<div class="band top">{service.note}</div>{/if}
        {#if service.priceIn === 0 && service.priceOut === 0}
          <div class="band warn top">값이 0이라 이 서비스의 사용 금액을 셀 수 없습니다. 월 한도도 이 서비스에는 걸리지 않습니다.</div>
        {/if}
      {/if}

      <div class="field top">
        <span class="lab">외부 AI로 보낼 계정 <span class="muted">({sendingAccounts}개 켜짐)</span></span>
        {#each accounts as a (a.id)}
          <label class="row tight">
            <input type="checkbox" checked={!a.aiExternalDisabled} onchange={(e) => { const on = e.currentTarget.checked; void change(() => api.aiSetAccount(a.id, on)); }} />
            <span><b>{a.label}</b> <span class="muted inline">{a.email}</span></span>
          </label>
        {/each}
        <span class="help">꺼 둔 계정의 메일은 이 컴퓨터 안의 규칙으로만 분류하고, 어느 서비스로도 보내지 않습니다.</span>
      </div>

      <div class="field">
        <label for="ai-cap">월 한도 (달러)</label>
        <div class="line">
          <input id="ai-cap" class="input num cap" inputmode="decimal" bind:value={capInput} />
          <button class="btn" onclick={saveCap}>바꾸기</button>
          <span class="muted">이번 달({ai.month}) 사용 <b class="num">${ai.usedUsd.toFixed(4)}</b> · {ai.requests}번 물음 · 한도의 {usedPercent}%</span>
        </div>
        <span class="help">한도에 닿으면 그달은 외부 AI에 묻지 않고 규칙만 씁니다. 금액은 사용한 토큰과 위에 적은 값으로 어림한 것입니다.</span>
      </div>
      {#if ai.providers.some((p) => p.requests > 0)}
        <div class="table-wrap">
          <table class="table">
            <thead><tr><th>이번 달 서비스별</th><th class="num">물음</th><th class="num">입력 토큰</th><th class="num">출력 토큰</th><th class="num">금액($)</th></tr></thead>
            <tbody>
              {#each ai.providers.filter((p) => p.requests > 0) as p (p.id)}
                <tr>
                  <td>{p.name}</td>
                  <td class="num">{p.requests.toLocaleString()}</td>
                  <td class="num">{p.inputTokens.toLocaleString()}</td>
                  <td class="num">{p.outputTokens.toLocaleString()}</td>
                  <td class="num">{p.usedUsd.toFixed(4)}</td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
      {#if ai.lastError}<div class="band warn top">최근에 AI에 묻지 못했습니다. {ai.lastError}</div>{/if}
    </div>

    <Important {rules} words={importantWords} onrun={change} onwords={(w) => (importantWords = w)} />

    <div class="panel">
      <b class="head">허용 · 차단 목록</b>
      <p class="muted note">주소(a@b.c)나 도메인(@b.c)으로 넣습니다. 주소록에 있는 사람과 내가 답장한 상대는 넣지 않아도 격리하지 않습니다.</p>
      <div class="line">
        <input class="input" placeholder="ad@shop.example 또는 @shop.example" bind:value={ruleInput} onkeydown={(e) => e.key === 'Enter' && addRule()} />
        <select class="select kind" bind:value={ruleKind}>
          <option value="block">늘 격리</option>
          <option value="allow">격리 안 함</option>
        </select>
        <button class="btn" disabled={!ruleInput.trim()} onclick={addRule}>더하기</button>
      </div>
      {#if listRules.length}
        <div class="table-wrap top">
          <table class="table">
            <thead><tr><th>보낸 곳</th><th>처리</th><th></th></tr></thead>
            <tbody>
              {#each listRules as r (r.id)}
                <tr>
                  <td>{r.pattern}</td>
                  <td>{ruleText(r)}</td>
                  <td class="acts"><button class="btn btn-text btn-sm del" onclick={() => change(() => api.aiDeleteRule(r.id))}>빼기</button></td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </div>

    <div class="panel wide">
      <b class="head">활동 기록</b>
      <p class="muted note">에이전트와 내가 한 격리·복구·분류 고침·폴더 정리를 남깁니다. 격리와 폴더 정리는 여기서 되돌릴 수 있습니다.</p>
      {#if actions.length === 0}
        <div class="muted">아직 기록이 없습니다.</div>
      {:else}
        <div class="table-wrap">
          <table class="table">
            <thead><tr><th>때</th><th>누가</th><th>한 일</th><th>보낸 사람</th><th>제목</th><th>까닭</th><th></th></tr></thead>
            <tbody>
              {#each actions as a (a.id)}
                <tr>
                  <td class="num when">{fullTime(a.created)}</td>
                  <td>{a.actor === 'agent' ? '에이전트' : '나'}</td>
                  <td class="did">{ACTION_NAME[a.kind]}{#if a.undone} <span class="badge sm">되돌림</span>{/if}</td>
                  <td class="cut">{a.sender}</td>
                  <td class="cut">{a.subject || '(제목 없음)'}</td>
                  <td class="cut muted">{actionDetail(a)}</td>
                  <td class="acts">
                    {#if (a.kind === 'quarantine' || a.kind === 'organize') && !a.undone}
                      <button class="btn btn-sm" onclick={() => change(() => api.aiUndo(a.id), a.kind === 'organize' ? '원래 폴더로 되돌렸습니다.' : '받은편지함으로 되돌렸습니다.')}>되돌리기</button>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </div>
  {/if}
  <Outside {accounts} {onchange} />
</section>

<style>
  .panel { max-width: 720px; margin-bottom: 12px; }
  .panel.wide { max-width: 1040px; }
  .sec-name { margin: 20px 0 8px; font-size: 11px; font-weight: 700; letter-spacing: 0.06em; color: var(--ink-soft); }
  .sec-name:first-of-type { margin-top: 0; }
  .row { display: flex; align-items: flex-start; gap: 10px; cursor: pointer; }
  .row.tight { margin: 2px 0; }
  .row input { margin-top: 4px; accent-color: var(--gold-deep); }
  .row span > b { display: block; }
  .row.tight span > b { display: inline; font-weight: 600; }
  .row .muted { display: block; font-size: var(--fs-sm); line-height: 1.6; margin-top: 2px; }
  .row .muted.inline { display: inline; margin: 0; }
  .head { display: block; margin-bottom: 4px; }
  .note { margin: 0 0 12px; font-size: var(--fs-sm); line-height: 1.6; }
  .line { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .line .input { flex: 1 1 220px; min-width: 0; }
  .line .cap { flex: 0 0 90px; }
  .line .kind { flex: 0 0 120px; }
  .line .service { flex: 1 1 220px; min-width: 0; }
  .fields .field { min-width: 0; }
  .field.top { margin-top: 16px; }
  .top-sm { margin-top: 6px; }
  .help .btn { vertical-align: baseline; }
  .line .muted { font-size: var(--fs-sm); }
  .panel > .line { margin-top: 12px; }
  .field .lab, .field label { display: flex; align-items: center; justify-content: flex-start; gap: 6px; font-size: var(--fs); color: var(--ink-soft); }
  .did { white-space: nowrap; }
  .field:last-child { margin-bottom: 0; }
  .top { margin-top: 12px; }
  .acts { text-align: right; white-space: nowrap; }
  .when { white-space: nowrap; }
  .cut { max-width: 220px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>

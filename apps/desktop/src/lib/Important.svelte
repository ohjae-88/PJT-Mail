<script lang="ts">
  // 중요하게 볼 것: 사람(주소·도메인)과 내용(낱말). 둘 중 하나만 맞아도 "중요" 딱지가 붙는다.
  import { onMount } from 'svelte';
  import { api, type AgentRule } from './api';

  let { rules, words, onrun, onwords }: {
    /** 모든 보낸 곳 규칙 (이 가운데 "중요"로 정한 것만 보여 준다) */
    rules: AgentRule[];
    words: string[];
    /** 설정을 바꾸는 일을 맡긴다 (끝나면 부모가 화면을 다시 읽는다) */
    onrun: (job: () => Promise<unknown>, done?: string) => Promise<void>;
    onwords: (words: string[]) => void;
  } = $props();

  let personInput = $state('');
  let wordInput = $state('');
  let applying = $state(false);
  /** AI에게 전하는 분류 기준 (저장해 둔 글과 고치는 중인 글) */
  let savedGuide = $state('');
  let guide = $state('');
  const GUIDE_MAX = 1000;

  onMount(async () => {
    try {
      savedGuide = guide = await api.aiGuidance();
    } catch {
      // 읽지 못하면 빈 칸으로 둔다
    }
  });

  function saveGuide() {
    void onrun(async () => {
      savedGuide = guide = await api.aiSetGuidance(guide);
    }, '분류 기준을 저장했습니다. 새로 AI에 묻는 메일부터 적용됩니다.');
  }

  const people = $derived(rules.filter((r) => r.kind === 'category' && r.category === 'important'));

  function addPerson(e: SubmitEvent) {
    e.preventDefault();
    const pattern = personInput.trim();
    if (!pattern) return;
    personInput = '';
    void onrun(() => api.aiAddImportant(pattern));
  }

  function setWords(next: string[]) {
    void onrun(async () => onwords(await api.aiSetImportantWords(next)));
  }

  function addWord(e: SubmitEvent) {
    e.preventDefault();
    // 쉼표로 여러 낱말을 한 번에 넣을 수 있다.
    const added = wordInput.split(',').map((w) => w.trim()).filter(Boolean);
    if (!added.length) return;
    wordInput = '';
    setWords([...words, ...added]);
  }

  async function apply() {
    applying = true;
    let count = 0;
    await onrun(async () => {
      count = await api.aiApplyImportant();
    });
    await onrun(async () => {}, count ? `받아 둔 메일 ${count}통에 "중요" 딱지를 붙였습니다.` : '새로 중요해진 메일이 없습니다.');
    applying = false;
  }
</script>

<div class="panel">
  <b class="head">중요하게 볼 것</b>
  <p class="muted note">
    아래 사람과 주고받는 메일, 아래 낱말이 제목이나 본문에 들어 있는 메일은 "중요" 딱지를 붙이고 알립니다. 둘 중 하나만 맞아도 됩니다.
    차단 목록에 있는 보낸 곳과 스팸으로 격리한 메일은 빼고, 이 판단은 이 컴퓨터 안에서만 합니다.
  </p>

  <div class="field">
    <label for="imp-person">사람 <span class="muted">({people.length})</span></label>
    <form class="line" onsubmit={addPerson}>
      <input id="imp-person" class="input" autocomplete="off" spellcheck="false" placeholder="kim@court.example 또는 @court.example" bind:value={personInput} />
      <button class="btn" type="submit" disabled={!personInput.trim()}>더하기</button>
    </form>
    <span class="help">주소(a@b.c)나 도메인(@b.c)으로 넣습니다. 이 사람이 보낸 메일과 내가 이 사람에게 보낸 메일이 중요해집니다.</span>
    {#if people.length}
      <div class="chips">
        {#each people as r (r.id)}
          <span class="chip">{r.pattern}<button class="x" aria-label="{r.pattern} 빼기" title="빼기" onclick={() => onrun(() => api.aiDeleteRule(r.id))}>×</button></span>
        {/each}
      </div>
    {/if}
  </div>

  <div class="field">
    <label for="imp-word">내용 (낱말) <span class="muted">({words.length})</span></label>
    <form class="line" onsubmit={addWord}>
      <input id="imp-word" class="input" autocomplete="off" placeholder="예: 소장, 변론기일, 계약 해지" bind:value={wordInput} />
      <button class="btn" type="submit" disabled={!wordInput.trim()}>더하기</button>
    </form>
    <span class="help">쉼표로 여러 개를 한 번에 넣을 수 있습니다. 대소문자는 가리지 않고, 두 글자 이상이어야 합니다.</span>
    {#if words.length}
      <div class="chips">
        {#each words as w (w)}
          <span class="chip">{w}<button class="x" aria-label="{w} 빼기" title="빼기" onclick={() => setWords(words.filter((x) => x !== w))}>×</button></span>
        {/each}
      </div>
    {/if}
  </div>

  <div class="line">
    <button class="btn" disabled={applying || (!people.length && !words.length)} onclick={apply}>{applying ? '적용하는 중…' : '받아 둔 메일에 적용'}</button>
    <span class="muted">새로 오는 메일에는 바로 적용됩니다. 이 단추는 이미 받은 최근 메일에 딱지를 붙입니다(외부 AI에 묻지 않습니다).</span>
  </div>
</div>

<div class="panel">
  <b class="head">AI에게 전할 분류 기준</b>
  <p class="muted note">
    AI가 메일을 분류할 때 지킬 요청·주의 사항을 평소 말로 적어 둡니다. 예: "법원·소송 관련 메일은 청구가 아니라 중요로 분류한다", "○○건설에서 온 견적 메일은 청구로 본다".
    이 글은 AI에 묻는 메일마다 함께 고른 AI 서비스로 나갑니다. 비밀번호나 개인 정보는 적지 마세요.
  </p>
  <div class="field">
    <label for="imp-guide">분류 기준 <span class="muted">({guide.length}/{GUIDE_MAX})</span></label>
    <textarea id="imp-guide" class="input guide" rows="5" maxlength={GUIDE_MAX} placeholder="한 줄에 하나씩 적으면 읽기 쉽습니다." bind:value={guide}></textarea>
    <span class="help">
      AI에 묻는 메일에만 적용됩니다. 차단·허용 목록, 위의 "중요하게 볼 것", 제목만으로 분명한 광고·청구서·자동 알림은 이 컴퓨터의 규칙이 먼저 정하고 AI에 묻지 않습니다.
      이미 분류된 메일은 바뀌지 않습니다.
    </span>
  </div>
  <div class="line">
    <button class="btn" disabled={guide.trim() === savedGuide} onclick={saveGuide}>기준 저장</button>
  </div>
</div>

<style>
  .guide { width: 100%; height: auto; padding: 8px 10px; line-height: 1.6; resize: vertical; font: inherit; }
  .panel { max-width: 720px; margin-bottom: 12px; }
  .head { display: block; margin-bottom: 4px; }
  .note { margin: 0 0 12px; font-size: var(--fs-sm); line-height: 1.6; }
  .line { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .line .input { flex: 1 1 220px; min-width: 0; }
  .line .muted { flex: 1 1 260px; font-size: var(--fs-sm); line-height: 1.5; }
  .field label { display: flex; align-items: center; gap: 6px; font-size: var(--fs); color: var(--ink-soft); }
  .chips { display: flex; flex-wrap: wrap; gap: 6px; margin-top: 8px; }
  .chip { display: inline-flex; align-items: center; gap: 2px; height: 26px; padding: 0 2px 0 8px; border: 1px solid var(--line); border-radius: var(--r-xs); background: var(--tint); font-size: var(--fs-sm); color: var(--ink); }
  .x { width: 22px; height: 22px; border: 0; border-radius: var(--r-xs); background: none; color: var(--ink-soft); font: inherit; font-size: var(--fs); line-height: 1; cursor: pointer; }
  .x:hover { background: var(--hover); color: var(--ink); }
  .x:focus-visible { outline: 2px solid var(--gold); outline-offset: -2px; }
</style>

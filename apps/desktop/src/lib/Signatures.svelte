<script lang="ts">
  // 서명 관리: 회사명·직급·성함·연락처·주소와 그림 서명. 계정마다 기본 서명을 정한다.
  import { onMount } from 'svelte';
  import { api, emptySignature, type Account, type Signature } from './api';
  import { signatureHtml } from './signature';

  let { accounts }: { accounts: Account[] } = $props();

  /** 그림 서명 최대 크기. 메일마다 실려 가므로 작게 유지한다. */
  const MAX_IMAGE = 500 * 1024;

  let list = $state<Signature[]>([]);
  let editing = $state<Signature | null>(null);
  let error = $state('');
  let saved = $state(false);

  async function load(selectId?: number) {
    list = await api.listSignatures();
    editing = list.find((s) => s.id === (selectId ?? editing?.id)) ?? list[0] ?? null;
    if (editing) editing = structuredClone($state.snapshot(editing));
  }
  onMount(() => void load());

  function pick(s: Signature) {
    editing = structuredClone($state.snapshot(s));
    error = '';
    saved = false;
  }

  function addNew() {
    editing = { id: 0, name: '', data: emptySignature() };
    error = '';
    saved = false;
  }

  function pickImage(e: Event) {
    const file = (e.currentTarget as HTMLInputElement).files?.[0];
    if (!file || !editing) return;
    if (file.size > MAX_IMAGE) return void (error = '그림이 너무 큽니다. 500 KB 아래의 그림을 고르세요.');
    const reader = new FileReader();
    reader.onload = () => {
      if (editing) editing.data.image = String(reader.result);
      error = '';
    };
    reader.readAsDataURL(file);
  }

  function toggleDefault(accountId: number, on: boolean) {
    if (!editing) return;
    const rest = editing.data.defaultAccounts.filter((id) => id !== accountId);
    editing.data.defaultAccounts = on ? [...rest, accountId] : rest;
  }

  async function save() {
    if (!editing) return;
    try {
      const { id } = await api.saveSignature($state.snapshot(editing));
      // 한 계정의 기본 서명은 하나다. 다른 서명에서 같은 계정을 뺀다.
      for (const other of list) {
        if (other.id === id) continue;
        const kept = other.data.defaultAccounts.filter((a) => !editing!.data.defaultAccounts.includes(a));
        if (kept.length !== other.data.defaultAccounts.length) {
          await api.saveSignature({ ...$state.snapshot(other), data: { ...$state.snapshot(other.data), defaultAccounts: kept } });
        }
      }
      error = '';
      saved = true;
      await load(id);
    } catch (e) {
      error = String(e);
    }
  }

  async function remove() {
    if (!editing?.id || !confirm(`"${editing.name}" 서명을 지울까요?`)) return;
    await api.deleteSignature(editing.id);
    editing = null;
    await load();
  }
</script>

<section class="view main">
  <div class="page-head">
    <h1>서명</h1>
    <span class="sub">메일 끝에 붙는 보내는 이 정보</span>
  </div>

  <div class="sign-grid">
    <div class="sign-list">
      {#each list as s (s.id)}
        <button class="card-pick" class:on={editing?.id === s.id} onclick={() => pick(s)}>
          <b>{s.name}</b>
          <span class="muted">{s.data.defaultAccounts.map((id) => accounts.find((a) => a.id === id)?.label).filter(Boolean).join(', ') || '기본 계정 없음'}</span>
        </button>
      {/each}
      <button class="btn" onclick={addNew}>새 서명</button>
    </div>

    {#if editing}
      <div class="panel">
        <div class="fields">
          <div class="field wide"><label for="s-name">서명 이름</label><input id="s-name" class="input" bind:value={editing.name} placeholder="예: 회사 정식, 현장용" /></div>
          <div class="field"><label for="s-company">회사명</label><input id="s-company" class="input" bind:value={editing.data.company} /></div>
          <div class="field"><label for="s-title">직급</label><input id="s-title" class="input" bind:value={editing.data.title} /></div>
          <div class="field"><label for="s-person">성함</label><input id="s-person" class="input" bind:value={editing.data.person} /></div>
          <div class="field"><label for="s-phone">연락처</label><input id="s-phone" class="input" bind:value={editing.data.phone} /></div>
          <div class="field wide"><label for="s-address">주소</label><input id="s-address" class="input" bind:value={editing.data.address} /></div>
          <div class="field wide"><label for="s-extra">추가 문구 (선택)</label><textarea id="s-extra" class="input" rows="2" bind:value={editing.data.extra}></textarea></div>
        </div>

        <div class="sec-title">그림 서명 (로고·명함 그림)</div>
        <div class="sign-img">
          <input type="file" accept="image/png,image/jpeg,image/gif" onchange={pickImage} />
          {#if editing.data.image}
            <label class="w">너비 <input class="input num" type="number" min="24" max="400" bind:value={editing.data.imageWidth} /></label>
            <button class="btn btn-text btn-sm del" onclick={() => editing && (editing.data.image = '')}>그림 빼기</button>
          {/if}
        </div>

        {#if accounts.length}
          <div class="sec-title">이 서명을 기본으로 쓸 계정</div>
          <div class="defaults">
            {#each accounts as a (a.id)}
              <label><input type="checkbox" checked={editing.data.defaultAccounts.includes(a.id)} onchange={(e) => toggleDefault(a.id, e.currentTarget.checked)} /> {a.label}</label>
            {/each}
          </div>
        {/if}

        <div class="sec-title">미리 보기</div>
        <div class="editor preview">{@html signatureHtml(editing.data)}</div>

        {#if error}<div class="band fix top">{error}</div>{/if}
        {#if saved}<div class="band top">저장했습니다.</div>{/if}
        <div class="acts">
          {#if editing.id}<button class="btn btn-text del" onclick={remove}>서명 지우기</button>{/if}
          <span class="spacer"></span>
          <button class="btn btn-primary" onclick={save} disabled={!editing.name.trim()}>저장</button>
        </div>
      </div>
    {:else}
      <div class="empty-note">저장한 서명이 없습니다. "새 서명"을 눌러 만드세요.</div>
    {/if}
  </div>
</section>

<style>
  .sign-list .card-pick { display: flex; flex-direction: column; gap: 2px; text-align: left; font: inherit; cursor: pointer; }
  .sign-img { align-items: center; flex-wrap: wrap; }
  .sign-img .w { display: inline-flex; align-items: center; gap: 6px; font-size: var(--fs-sm); color: var(--ink-soft); }
  .sign-img .w .input { width: 72px; }
  .defaults { display: flex; gap: 16px; flex-wrap: wrap; }
  .preview { padding: 12px 14px; }
  :global(:root[data-theme='dark']) .preview { background: var(--c-ivory); color: var(--c-charcoal); }
  .acts { display: flex; align-items: center; gap: 8px; margin-top: 16px; }
  .top { margin-top: 12px; }
</style>

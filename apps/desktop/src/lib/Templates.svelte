<script lang="ts">
  // 템플릿: 자주 쓰는 글에 이름을 붙여 두고 쓰기 창에서 골라 넣는다.
  import { onMount } from 'svelte';
  import { api, type Template } from './api';

  let items = $state<Template[]>([]);
  let loaded = $state(false);
  let error = $state('');
  let editing = $state<Template | null>(null);
  let removing = $state<Template | null>(null);
  let editor = $state<HTMLDivElement>();

  const load = async () => {
    try {
      items = await api.listTemplates();
    } catch (e) {
      error = String(e);
    } finally {
      loaded = true;
    }
  };
  onMount(() => void load());

  // 편집 칸은 열 때 한 번만 채운다.
  $effect(() => {
    if (editor && editing && editor.innerHTML === '') editor.innerHTML = editing.html;
  });

  /** 목록에 보여 줄 글 첫머리 */
  function preview(html: string): string {
    const box = document.createElement('div');
    box.innerHTML = html;
    return (box.textContent ?? '').replace(/\s+/g, ' ').trim().slice(0, 80);
  }

  async function save() {
    if (!editing || !editor) return;
    error = '';
    try {
      await api.saveTemplate({ ...editing, html: editor.innerHTML });
      editing = null;
      await load();
    } catch (e) {
      error = String(e);
    }
  }

  async function remove() {
    if (!removing) return;
    await api.deleteTemplate(removing.id).catch((e) => (error = String(e)));
    removing = null;
    await load();
  }
</script>

<section class="view main">
  <div class="page-head">
    <h1>템플릿</h1>
    <span class="sub">자주 쓰는 글 {items.length}개 · 쓰기 창의 "템플릿 넣기"에서 골라 넣습니다</span>
    <span class="spacer"></span>
    <button class="btn btn-primary" onclick={() => (editing = { id: 0, name: '', html: '' })}>새 템플릿</button>
  </div>
  {#if error && !editing}<div class="band fix">{error}</div>{/if}
  {#if !loaded}
    <div class="empty-note">불러오는 중…</div>
  {:else if items.length === 0}
    <div class="empty-note">아직 템플릿이 없습니다. 견적 회신, 회의 안내처럼 되풀이해 쓰는 글을 만들어 두세요.</div>
  {:else}
    <div class="table-wrap">
      <table class="table">
        <thead><tr><th>이름</th><th>내용</th><th></th></tr></thead>
        <tbody>
          {#each items as t (t.id)}
            <tr>
              <td class="name">{t.name}</td>
              <td class="muted body">{preview(t.html)}</td>
              <td class="acts">
                <button class="btn btn-sm" onclick={() => (editing = { ...t })}>고치기</button>
                <button class="btn btn-text btn-sm del" onclick={() => (removing = t)}>지우기</button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

{#if editing}
  <div class="modal-mask">
    <div class="modal write">
      <h3>{editing.id ? '템플릿 고치기' : '새 템플릿'}</h3>
      <div class="field">
        <label for="t-name">이름</label>
        <input id="t-name" class="input" maxlength="60" placeholder="예: 견적 회신" bind:value={editing.name} />
      </div>
      <div class="field">
        <span class="lab">내용</span>
        <div class="editor" contenteditable="true" role="textbox" aria-multiline="true" aria-label="템플릿 내용" bind:this={editor}></div>
      </div>
      {#if error}<div class="band fix">{error}</div>{/if}
      <div class="actions">
        <button class="btn" onclick={() => { editing = null; error = ''; }}>그만두기</button>
        <button class="btn btn-primary" disabled={!editing.name.trim()} onclick={save}>저장</button>
      </div>
    </div>
  </div>
{/if}

{#if removing}
  <div class="modal-mask">
    <div class="modal">
      <h3>"{removing.name}" 템플릿을 지울까요?</h3>
      <p>이미 보낸 메일이나 쓰는 중인 메일에는 영향이 없습니다.</p>
      <div class="actions">
        <button class="btn" onclick={() => (removing = null)}>그만두기</button>
        <button class="btn btn-danger" onclick={remove}>지우기</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .page-head .spacer { flex: 1; }
  .name { white-space: nowrap; font-weight: 600; }
  .body { max-width: 520px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .muted { color: var(--ink-soft); }
  .acts { white-space: nowrap; text-align: right; }
  .editor { min-height: 180px; border: 1px solid var(--control-line); border-radius: var(--r-sm); }
  .lab { font-size: var(--fs-sm); }
</style>

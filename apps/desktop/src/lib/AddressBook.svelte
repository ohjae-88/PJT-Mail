<script lang="ts">
  // 주소록 화면.
  import { onMount } from 'svelte';
  import { api, type Contact } from './api';

  let { oncompose }: { oncompose: (to: string) => void } = $props();

  const blank = (): Contact => ({ id: 0, name: '', email: '', company: '', title: '', phone: '', memo: '', auto: false });
  let people = $state<Contact[]>([]);
  let filter = $state('');
  let editing = $state<Contact | null>(null);
  let removing = $state<Contact | null>(null);
  let error = $state('');

  const shown = $derived(
    people.filter((c) => [c.name, c.email, c.company, c.title, c.phone].join(' ').toLowerCase().includes(filter.trim().toLowerCase())),
  );

  const load = async () => (people = await api.listContacts());
  onMount(() => void load());

  async function save(e: SubmitEvent) {
    e.preventDefault();
    if (!editing) return;
    try {
      await api.saveContact(editing);
      editing = null;
      error = '';
      await load();
    } catch (err) {
      error = String(err);
    }
  }

  async function remove() {
    if (!removing) return;
    await api.deleteContact(removing.id);
    removing = null;
    await load();
  }
</script>

<section class="view main">
  <div class="page-head">
    <h1>주소록</h1>
    <span class="sub">{people.length}명</span>
    <span class="spacer"></span>
    <input class="input find" type="search" placeholder="이름·회사·주소로 찾기" bind:value={filter} />
    <button class="btn btn-primary" onclick={() => { editing = blank(); error = ''; }}>사람 추가</button>
  </div>

  {#if people.length === 0}
    <div class="empty-note">아직 주소록이 비어 있습니다.<br />"사람 추가"로 넣거나, 메일을 보내면 받는 사람이 자동으로 들어옵니다.</div>
  {:else}
    <div class="table-wrap">
      <table class="table">
        <thead><tr><th>이름</th><th>직급</th><th>회사</th><th>메일 주소</th><th>연락처</th><th></th></tr></thead>
        <tbody>
          {#each shown as c (c.id)}
            <tr>
              <td>{c.name || '—'} {#if c.auto}<span class="tag" title="메일을 보내면서 자동으로 들어온 주소">자동</span>{/if}</td>
              <td>{c.title}</td>
              <td>{c.company}</td>
              <td>{c.email}</td>
              <td class="num">{c.phone}</td>
              <td class="acts">
                <button class="btn btn-text btn-sm" onclick={() => oncompose(c.name ? `${c.name} <${c.email}>` : c.email)}>메일 쓰기</button>
                <button class="btn btn-text btn-sm" onclick={() => { editing = { ...c }; error = ''; }}>고치기</button>
                <button class="btn btn-text btn-sm del" onclick={() => (removing = c)}>지우기</button>
              </td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
    {#if shown.length === 0}<div class="empty-note">"{filter}"(으)로 찾은 사람이 없습니다.</div>{/if}
  {/if}
</section>

{#if editing}
  <div class="modal-mask">
    <form class="modal wide" onsubmit={save}>
      <h3>{editing.id ? '사람 고치기' : '사람 추가'}</h3>
      <div class="fields">
        <div class="field"><label for="c-name">이름</label><input id="c-name" class="input" bind:value={editing.name} /></div>
        <div class="field"><label for="c-title">직급</label><input id="c-title" class="input" bind:value={editing.title} /></div>
        <div class="field wide"><label for="c-email">메일 주소</label><input id="c-email" class="input" type="email" bind:value={editing.email} /></div>
        <div class="field"><label for="c-company">회사</label><input id="c-company" class="input" bind:value={editing.company} /></div>
        <div class="field"><label for="c-phone">연락처</label><input id="c-phone" class="input" bind:value={editing.phone} /></div>
        <div class="field wide"><label for="c-memo">메모</label><input id="c-memo" class="input" bind:value={editing.memo} /></div>
      </div>
      {#if error}<div class="band fix">{error}</div>{/if}
      <div class="actions">
        <button type="button" class="btn" onclick={() => (editing = null)}>그만두기</button>
        <button type="submit" class="btn btn-primary" disabled={!editing.email.includes('@')}>저장</button>
      </div>
    </form>
  </div>
{/if}

{#if removing}
  <div class="modal-mask">
    <div class="modal">
      <h3>주소록에서 지울까요?</h3>
      <p>{removing.name || removing.email} ({removing.email})을(를) 주소록에서 지웁니다. 주고받은 메일은 그대로입니다.</p>
      <div class="actions">
        <button class="btn" onclick={() => (removing = null)}>그만두기</button>
        <button class="btn btn-danger" onclick={remove}>지우기</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .find { width: min(260px, 30vw); }
  .acts { text-align: right; white-space: nowrap; }
  .modal.wide { width: min(560px, 94vw); }
</style>

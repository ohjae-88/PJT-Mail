<script lang="ts">
  // 받는 사람·참조 칸: 치는 대로 주소록에서 찾아 주고, "주소록" 단추로 골라 넣는다.
  import { api, type Contact } from './api';

  let { value = $bindable(), label, id }: { value: string; label: string; id: string } = $props();

  let found = $state<Contact[]>([]);
  let open = $state(false);
  /** 주소록 전체에서 고르는 중 */
  let browsing = $state(false);
  let active = $state(0);
  let input: HTMLInputElement;

  const lastPiece = (text: string) => text.slice(Math.max(text.lastIndexOf(','), text.lastIndexOf(';')) + 1).trim();
  const shown = (c: Contact) => (c.name ? `${c.name} <${c.email}>` : c.email);

  async function onInput() {
    browsing = false;
    const term = lastPiece(value);
    found = term.length >= 1 ? await api.suggestAddresses(term) : [];
    active = 0;
    open = found.length > 0;
  }

  async function browse() {
    browsing = true;
    found = (await api.listContacts()).filter((c) => !value.toLowerCase().includes(c.email.toLowerCase()));
    active = 0;
    open = true;
    input.focus();
  }

  function choose(c: Contact) {
    if (browsing) {
      // 여러 명을 이어서 고를 수 있게 목록을 닫지 않는다.
      value = [value.trim().replace(/[,;]\s*$/, ''), shown(c)].filter(Boolean).join(', ') + ', ';
      found = found.filter((x) => x.email !== c.email);
      open = found.length > 0;
    } else {
      const cut = Math.max(value.lastIndexOf(','), value.lastIndexOf(';')) + 1;
      value = `${value.slice(0, cut)}${cut ? ' ' : ''}${shown(c)}, `;
      open = false;
    }
    input.focus();
  }

  function onKey(e: KeyboardEvent) {
    if (!open) return;
    if (e.key === 'ArrowDown') active = (active + 1) % found.length;
    else if (e.key === 'ArrowUp') active = (active - 1 + found.length) % found.length;
    else if (e.key === 'Enter' || e.key === 'Tab') choose(found[active]);
    else if (e.key === 'Escape') open = false;
    else return;
    e.preventDefault();
  }
</script>

<div class="field suggest-on" onfocusout={(e) => !e.currentTarget.contains(e.relatedTarget as Node) && (open = false)}>
  <div class="lab">
    <label for={id}>{label}</label>
    <button type="button" class="btn btn-text btn-sm" onclick={browse}>주소록</button>
  </div>
  <input {id} class="input" bind:this={input} bind:value oninput={onInput} onkeydown={onKey}
    placeholder="이름이나 주소로 찾기 · 여러 명은 쉼표로 구분" autocomplete="off" />
  {#if open}
    <div class="drop suggest show">
      <div class="sec">{browsing ? '주소록 · 누르면 넣습니다' : '주소록·받은 메일에서 찾음'}</div>
      {#each found as c, i (c.email)}
        <!-- svelte-ignore a11y_missing_attribute -->
        <a role="option" aria-selected={i === active} tabindex="-1" class:on={i === active}
          onmousedown={(e) => { e.preventDefault(); choose(c); }}>
          <b>{c.name || c.email}</b>{[c.title, c.company].filter(Boolean).join(' · ')}<span>{c.email}</span>
        </a>
      {/each}
    </div>
  {/if}
</div>

<style>
  .suggest.show { display: block; max-height: 260px; overflow: auto; }
  .suggest a { cursor: pointer; }
</style>

<script lang="ts">
  // 별도 창으로 연 메일 쓰기. 본 창에서 쓰던 내용을 이어받는다.
  import { onMount } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import Compose from '$lib/Compose.svelte';
  import { api, type Account, type Draft } from '$lib/api';
  import { emptyDraft } from '$lib/compose';

  const key = new URLSearchParams(location.search).get('draft') ?? '';
  let draft = $state<Draft | null>(null);
  let accounts = $state<Account[]>([]);

  onMount(async () => {
    document.body.classList.add('write-window');
    accounts = await api.listAccounts();
    draft = (await api.takeDraft(key)) ?? emptyDraft(accounts[0]?.id ?? null);
  });

  const close = () => getCurrentWindow().close();
</script>

{#if draft}
  <Compose bind:draft {accounts} title={draft.replyTo ? '답장' : draft.forwardOf ? '전달' : '새 메일'} onsent={close} onclose={close} />
{/if}

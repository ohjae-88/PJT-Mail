<script lang="ts">
  // 메일 한 통만 보여 주는 별도 창.
  import { onMount } from 'svelte';
  import MailReader from '$lib/MailReader.svelte';
  import { api, type Account, type MessageView } from '$lib/api';

  const id = Number(new URLSearchParams(location.search).get('id'));
  let mail = $state<MessageView | null>(null);
  let accounts = $state<Account[]>([]);
  let error = $state('');
  let loading = $state(true);

  async function load(allowRemoteImages = false) {
    try {
      const [got, list] = await Promise.all([api.openMessage(id, allowRemoteImages), api.listAccounts()]);
      mail = got;
      accounts = list;
      if (!got) error = '메일을 찾을 수 없습니다. 서버에서 지워졌을 수 있습니다.';
    } catch (e) {
      error = String(e);
    } finally {
      loading = false;
    }
  }

  onMount(() => void load());
</script>

<article class="read">
  {#if mail}
    <MailReader
      {mail}
      account={accounts.find((a) => a.id === mail?.summary.accountId)}
      onshowimages={() => load(true)}
    />
  {:else if error}
    <div class="band fix">메일을 열지 못했습니다. {error}</div>
  {:else if loading}
    <div class="empty-note">메일을 받아 오는 중…</div>
  {/if}
</article>

<style>
  .read { flex: 1; display: flex; flex-direction: column; background: var(--raise); }
  .read > :global(*) { flex: none; }
</style>

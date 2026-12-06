<script lang="ts">
  // 설정 > 백업 · 내보내기: 앱 자료의 사본 만들기·되돌리기, 폴더의 메일을 파일로 내보내기.
  import { onMount } from 'svelte';
  import { api, folderName, onExportProgress, type Account, type BackupFile, type Folder } from './api';
  import { fileSize, fullTime } from './format';
  import { REVEAL_LABEL, SECURE_STORE } from './os';

  let { accounts }: { accounts: Account[] } = $props();

  let backups = $state<BackupFile[]>([]);
  let error = $state('');
  let notice = $state('');
  /** 방금 만든 파일·폴더 (Finder에서 보기) */
  let made = $state('');
  let busy = $state(false);
  /** 되돌릴지 묻는 중인 사본, 되돌릴 준비가 끝났는가 */
  let restoring = $state<BackupFile | null>(null);
  let prepared = $state(false);

  let accountId = $state<number | null>(null);
  let folders = $state<Folder[]>([]);
  let folderId = $state<number | null>(null);
  let format = $state<'eml' | 'mbox'>('eml');
  let progress = $state<{ done: number; total: number } | null>(null);

  async function loadBackups() {
    try {
      backups = await api.listBackups();
    } catch (e) {
      error = String(e);
    }
  }

  async function pickAccount(id: number | null) {
    accountId = id;
    folders = id === null ? [] : (await api.listFolders(id)).filter((f) => f.role !== 'quarantine' && f.role !== 'drafts');
    folderId = folders.find((f) => f.role === 'inbox')?.id ?? folders[0]?.id ?? null;
  }

  onMount(() => {
    void loadBackups();
    void pickAccount(accounts[0]?.id ?? null);
    const stop = onExportProgress((e) => (progress = e));
    return () => void stop.then((f) => f());
  });

  async function run(job: () => Promise<void>) {
    busy = true;
    error = '';
    notice = '';
    made = '';
    try {
      await job();
    } catch (e) {
      error = String(e);
    }
    busy = false;
    progress = null;
  }

  const backup = () =>
    run(async () => {
      made = await api.backupNow();
      notice = '사본을 만들었습니다.';
      await loadBackups();
    });

  const exportMail = () =>
    run(async () => {
      if (folderId === null) return;
      const r = await api.exportFolder(folderId, format);
      made = r.path;
      notice = `메일 ${r.count}통을 내보냈습니다.${r.missing ? ` 서버에서 받지 못한 ${r.missing}통은 빠졌습니다.` : ''}`;
    });

  async function prepareRestore() {
    if (!restoring) return;
    try {
      await api.restoreBackup(restoring.name);
      prepared = true;
    } catch (e) {
      error = String(e);
      restoring = null;
    }
  }
</script>

<div class="sec-name">백업 · 내보내기</div>
{#if error}<div class="band fix">{error}</div>{/if}
{#if notice}
  <div class="band done">
    <span>{notice} <span class="path">{made}</span></span>
    {#if made}<button class="btn btn-sm" onclick={() => api.revealFile(made)}>{REVEAL_LABEL}</button>{/if}
  </div>
{/if}

<div class="panel">
  <b class="head">앱 자료 사본</b>
  <p class="muted note">
    받아 둔 메일·주소록·서명·템플릿·설정을 파일 하나로 문서 폴더의 "PJT-Email 백업"에 저장합니다.
    메일 비밀번호와 API 키는 {SECURE_STORE}에만 있어 사본에 들어가지 않습니다.
  </p>
  <div class="line">
    <button class="btn" disabled={busy} onclick={backup}>지금 사본 만들기</button>
  </div>
  {#if backups.length}
    <div class="table-wrap top">
      <table class="table">
        <thead><tr><th>사본</th><th>만든 때</th><th class="num">크기</th><th></th></tr></thead>
        <tbody>
          {#each backups.slice(0, 8) as b (b.name)}
            <tr>
              <td>{b.name}</td>
              <td class="when">{fullTime(b.modified)}</td>
              <td class="num">{fileSize(b.size)}</td>
              <td class="acts"><button class="btn btn-sm" disabled={busy} onclick={() => { prepared = false; restoring = b; }}>이 사본으로 되돌리기</button></td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</div>

<div class="panel">
  <b class="head">메일 내보내기</b>
  <p class="muted note">폴더의 메일을 원문 그대로(첨부 포함) 메일 서버에서 받아 문서 폴더의 "PJT-Email 내보내기"에 저장합니다. 다른 메일 프로그램에서 열 수 있습니다.</p>
  <div class="line">
    <select class="select pick" aria-label="계정" value={accountId} onchange={(e) => pickAccount(Number(e.currentTarget.value))}>
      {#each accounts as a (a.id)}<option value={a.id}>{a.label}</option>{/each}
    </select>
    <select class="select pick" aria-label="폴더" bind:value={folderId}>
      {#each folders as f (f.id)}<option value={f.id}>{f.role === 'inbox' ? '받은편지함' : folderName(f)}</option>{/each}
    </select>
    <div class="seg" title="내보낼 모양">
      <button class:on={format === 'eml'} onclick={() => (format = 'eml')}>메일마다 파일 (.eml)</button>
      <button class:on={format === 'mbox'} onclick={() => (format = 'mbox')}>파일 하나 (mbox)</button>
    </div>
    <button class="btn" disabled={busy || folderId === null} onclick={exportMail}>{busy && progress ? `${progress.done} / ${progress.total}` : '내보내기'}</button>
  </div>
</div>

{#if restoring}
  <div class="modal-mask">
    <div class="modal">
      {#if prepared}
        <h3>되돌릴 준비가 끝났습니다</h3>
        <p>앱을 다시 켜면 "{restoring.name}"의 자료로 바뀝니다. 지금 자료는 지우지 않고 따로 남겨 둡니다.</p>
        <div class="actions">
          <button class="btn" onclick={() => (restoring = null)}>나중에 다시 켜기</button>
          <button class="btn btn-primary" onclick={() => api.restartApp()}>지금 다시 켜기</button>
        </div>
      {:else}
        <h3>이 사본으로 되돌릴까요?</h3>
        <p>
          {fullTime(restoring.modified)}에 만든 사본의 자료로 바꿉니다. 그 뒤에 바뀐 설정·주소록·서명·템플릿·분류는 사라집니다.
          메일 서버의 메일은 그대로이고, 메일은 다시 받아 옵니다.
        </p>
        <div class="actions">
          <button class="btn" onclick={() => (restoring = null)}>그만두기</button>
          <button class="btn btn-danger" onclick={prepareRestore}>되돌리기</button>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .panel { max-width: 720px; margin-bottom: 12px; }
  .sec-name { margin: 20px 0 8px; font-size: 11px; font-weight: 700; letter-spacing: 0.06em; color: var(--ink-soft); }
  .head { display: block; margin-bottom: 4px; }
  .note { margin: 0 0 12px; font-size: var(--fs-sm); line-height: 1.6; }
  .line { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .pick { flex: 0 1 160px; min-width: 0; }
  .top { margin-top: 12px; }
  .acts { text-align: right; white-space: nowrap; }
  .when { white-space: nowrap; }
  .band { max-width: 720px; box-sizing: border-box; }
  .band.done { display: flex; align-items: center; gap: 8px; }
  .band.done > span { flex: 1; min-width: 0; }
  .path { display: block; font-size: var(--fs-sm); color: var(--ink-soft); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .muted { color: var(--ink-soft); }
</style>

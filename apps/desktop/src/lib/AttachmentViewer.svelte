<script lang="ts">
  // 받은 첨부 미리보기: 그림·PDF·HTML·글·한글 문서(글자만). 그 밖의 형식은 저장하거나 기본 프로그램으로 연다.
  import { onMount } from 'svelte';
  import { api, type Attachment, type VaultView } from './api';
  import { fileSize } from './format';

  let { messageId, index, file, sender, onclose }: {
    /** 보낸 곳 주소 — 지난번에 쓴 열쇠를 기억하는 데 쓴다 */
    sender: string | null;
    messageId: number;
    index: number;
    file: Attachment;
    onclose: () => void;
  } = $props();

  // 이 창은 첨부 하나마다 새로 만들어지므로 처음 값만 보면 된다.
  // svelte-ignore state_referenced_locally
  const ext = file.name.split('.').pop()?.toLowerCase() ?? '';
  // svelte-ignore state_referenced_locally
  const kind: 'image' | 'pdf' | 'html' | 'none' =
    file.mime.startsWith('image/') || ['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp'].includes(ext) ? 'image'
    : file.mime === 'application/pdf' || ext === 'pdf' ? 'pdf'
    : ['html', 'htm', 'txt', 'csv', 'hwp', 'hwpx'].includes(ext) || file.mime.startsWith('text/') ? 'html'
    : 'none';
  const imageMime: Record<string, string> = { jpg: 'image/jpeg', jpeg: 'image/jpeg', png: 'image/png', gif: 'image/gif', webp: 'image/webp', bmp: 'image/bmp' };

  let url = $state('');
  let doc = $state('');
  let loading = $state(kind !== 'none');
  let error = $state('');
  let saved = $state('');
  let working = $state(false);

  onMount(() => {
    void (async () => {
      try {
        if (kind === 'image' || kind === 'pdf') {
          const bytes = await api.attachmentBytes(messageId, index);
          const type = kind === 'pdf' ? 'application/pdf' : (imageMime[ext] ?? file.mime);
          url = URL.createObjectURL(new Blob([bytes], { type }));
        } else if (kind === 'html') {
          doc = await api.attachmentHtml(messageId, index);
        }
      } catch (e) {
        error = String(e);
      } finally {
        loading = false;
      }
    })();
    if (isHtml) void api.vaultList(sender).then((v) => (vault = v));
    return () => url && URL.revokeObjectURL(url);
  });

  async function run(job: () => Promise<void>) {
    working = true;
    error = '';
    try {
      await job();
    } catch (e) {
      error = String(e);
    } finally {
      working = false;
    }
  }
  const isHtml = ext === 'html' || ext === 'htm';
  let vault = $state<VaultView | null>(null);
  let copied = $state('');

  async function copyKey(id: number, label: string) {
    await run(async () => {
      await navigator.clipboard.writeText(await api.vaultValue(id, sender));
      copied = label;
      if (vault) vault.lastUsed = id;
    });
  }

  /** 전용 창으로 연 잠긴 문서의 창 이름 */
  let lockedWindow = $state('');
  const openLocked = () => run(async () => void (lockedWindow = await api.openLocked(messageId, index)));
  const printLocked = () => run(() => api.printLocked(lockedWindow));

  const save = () => run(async () => void (saved = await api.saveAttachment(messageId, index)));
  const openOutside = () => run(() => api.openAttachment(messageId, index));
</script>

<div class="modal-mask">
  <div class="modal viewer">
    <div class="write-head">
      <h3>{file.name}</h3>
      <span class="muted">{fileSize(file.size)}</span>
      <span class="spacer"></span>
      <button class="btn btn-sm" onclick={openOutside} disabled={working}>기본 앱으로 열기</button>
      <button class="btn btn-sm" onclick={save} disabled={working}>저장</button>
      <button class="btn btn-sm btn-primary" onclick={onclose}>닫기</button>
    </div>
    {#if saved}
      <div class="band">다운로드 폴더에 저장했습니다. <button class="btn btn-text btn-sm" onclick={() => api.revealFile(saved)}>폴더에서 보기</button></div>
    {/if}
    {#if error}<div class="band fix">{error}</div>{/if}

    <div class="stage">
      {#if loading}
        <div class="empty-note">받아 오는 중…</div>
      {:else if kind === 'image' && url}
        <img src={url} alt={file.name} />
      {:else if kind === 'pdf' && url}
        <iframe title={file.name} src={url}></iframe>
      {:else if kind === 'html' && doc}
        <iframe title={file.name} sandbox="" srcdoc={doc}></iframe>
      {:else if !error}
        <div class="empty-note">
          이 형식({ext || file.mime})은 앱 안에서 미리 볼 수 없습니다.<br />
          "기본 앱으로 열기"나 "저장"을 누르세요.
        </div>
      {/if}
    </div>
    {#if isHtml}
      <div class="keys">
        <div class="row">
          <button class="btn btn-sm" onclick={openLocked} disabled={working}>잠긴 문서로 열기 (전용 창)</button>
          {#if lockedWindow}<button class="btn btn-sm" onclick={printLocked} disabled={working}>인쇄 · PDF로 저장</button>{/if}
          <span class="muted">비밀번호를 묻는 보안메일은 전용 창에서 열고, 아래 열쇠를 눌러 복사한 값을 붙여 넣으세요. 풀린 뒤 "인쇄 · PDF로 저장"으로 남길 수 있습니다.</span>
        </div>
        {#if vault?.keys.length}
          <div class="row">
            {#each [...vault.keys].sort((a, b) => Number(b.id === vault?.lastUsed) - Number(a.id === vault?.lastUsed)) as k (k.id)}
              <button class="btn btn-sm" class:last={k.id === vault.lastUsed} title={k.note} onclick={() => copyKey(k.id, k.label)}>
                {k.label}{k.id === vault.lastUsed ? ' · 지난번에 씀' : ''}
              </button>
            {/each}
            {#if copied}<span class="pos">"{copied}" 값을 복사했습니다.</span>{/if}
          </div>
        {:else if vault}
          <span class="muted">저장한 열쇠가 없습니다. 왼쪽 메뉴의 "비밀번호 보관함"에서 넣을 수 있습니다.</span>
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .viewer { width: min(1000px, 94vw); height: 90vh; display: flex; flex-direction: column; box-sizing: border-box; }
  .write-head { gap: 8px; margin: 0 0 12px; }
  .write-head h3 { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .stage { flex: 1; min-height: 0; display: flex; align-items: center; justify-content: center; overflow: auto; border: 1px solid var(--line); border-radius: var(--r); background: var(--sheet); }
  .stage img { max-width: 100%; max-height: 100%; object-fit: contain; }
  .stage iframe { width: 100%; height: 100%; border: 0; background: var(--c-ivory, var(--sheet)); }
  .keys { margin-top: 10px; font-size: var(--fs-sm); display: flex; flex-direction: column; gap: 6px; }
  .keys .row { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; }
  .keys .last { border-color: var(--gold); }
</style>

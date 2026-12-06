<script lang="ts">
  // 비밀번호 보관함: 잠긴 문서(세금계산서·청구서 HTML)를 여는 값. 값은 Keychain에만 둔다.
  import { onMount } from 'svelte';
  import { api, type VaultKey } from './api';
  import { SECURE_STORE } from './os';

  let keys = $state<VaultKey[]>([]);
  let label = $state('');
  let note = $state('');
  let value = $state('');
  let error = $state('');

  const load = async () => (keys = (await api.vaultList()).keys);
  onMount(() => void load());

  async function add(e: SubmitEvent) {
    e.preventDefault();
    try {
      await api.vaultAdd(label, note, value.trim());
      label = note = value = '';
      error = '';
      await load();
    } catch (err) {
      error = String(err);
    }
  }

  async function remove(k: VaultKey) {
    if (!confirm(`"${k.label}" 열쇠를 지울까요? ${SECURE_STORE}에 저장된 값도 함께 지웁니다.`)) return;
    await api.vaultDelete(k.id);
    await load();
  }
</script>

<section class="view main">
  <div class="page-head">
    <h1>비밀번호 보관함</h1>
    <span class="sub">잠긴 세금계산서·청구서를 여는 값</span>
  </div>
  <div class="band">
    값은 이 PC의 {SECURE_STORE}에만 저장하고 AI나 외부로 보내지 않습니다. 문서가 요구하는 자리만 넣으세요
    (예: "사업자번호 뒤 5자리", "생년월일 6자리"). 주민등록번호 전체는 넣지 않는 것을 권합니다.
  </div>

  <div class="cols">
    <div>
      {#if keys.length === 0}
        <div class="empty-note">저장한 열쇠가 없습니다.</div>
      {:else}
        <div class="table-wrap">
          <table class="table">
            <thead><tr><th>이름</th><th>메모</th><th></th></tr></thead>
            <tbody>
              {#each keys as k (k.id)}
                <tr><td>{k.label}</td><td class="muted">{k.note}</td>
                  <td class="acts"><button class="btn btn-text btn-sm del" onclick={() => remove(k)}>지우기</button></td></tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
      <p class="muted how">쓰는 법: 메일의 잠긴 HTML 첨부를 누르면 미리보기 창 위쪽에 열쇠 단추가 나옵니다. 누르면 값이 복사되고, 그 보낸 곳에는 다음부터 같은 열쇠를 먼저 보여 줍니다.</p>
    </div>

    <form class="panel" onsubmit={add}>
      <div class="field"><label for="v-label">이름</label><input id="v-label" class="input" bind:value={label} placeholder="예: 사업자번호 뒤 5자리" /></div>
      <div class="field"><label for="v-value">값</label><input id="v-value" class="input" type="password" bind:value autocomplete="off" /></div>
      <div class="field"><label for="v-note">메모 (선택)</label><input id="v-note" class="input" bind:value={note} placeholder="예: 세금계산서, ○○카드 명세서" /></div>
      {#if error}<div class="band fix">{error}</div>{/if}
      <button type="submit" class="btn btn-primary" disabled={!label.trim() || !value}>열쇠 추가</button>
    </form>
  </div>
</section>

<style>
  .cols { display: grid; grid-template-columns: minmax(0, 1fr) 320px; gap: 20px; align-items: start; }
  .acts { text-align: right; }
  .how { margin-top: 12px; font-size: var(--fs-sm); line-height: 1.6; }
  @media (max-width: 900px) { .cols { grid-template-columns: 1fr; } }
</style>

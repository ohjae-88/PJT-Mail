// 메일을 별도 창으로 연다. 같은 메일의 창이 이미 있으면 그 창을 앞으로 가져온다.
import { WebviewWindow } from '@tauri-apps/api/webviewWindow';

/** 쓰기 화면을 별도 창으로 연다. 쓰던 내용은 `key`로 맡겨 둔 것을 새 창이 가져간다. */
export function openComposeWindow(key: string, title: string): void {
  new WebviewWindow(`compose-${key}`, {
    url: `/compose?draft=${key}`,
    title,
    width: 860,
    height: 780,
    minWidth: 520,
    minHeight: 480,
  });
}

export async function openMailWindow(id: number, subject: string): Promise<void> {
  const label = `read-${id}`;
  const existing = await WebviewWindow.getByLabel(label);
  if (existing) {
    await existing.setFocus();
    return;
  }
  new WebviewWindow(label, {
    url: `/read?id=${id}`,
    title: subject || 'PJT Email',
    width: 900,
    height: 760,
    minWidth: 480,
    minHeight: 360,
  });
}

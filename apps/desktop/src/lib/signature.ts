// 서명을 메일 본문에 넣는 HTML로 만든다. 받는 사람의 메일 프로그램에서도 같은 모양이 되도록
// 표와 인라인 스타일만 쓴다(색은 글 내용이라 고정 값).
import type { SignatureData } from './api';

const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

export function signatureHtml(d: SignatureData): string {
  const lines = [
    [d.person && `<b style="color:#1f1f1f;font-size:13px">${esc(d.person)}</b>`, d.title && esc(d.title)].filter(Boolean).join(' '),
    esc(d.company),
    esc(d.phone),
    esc(d.address),
    esc(d.extra).replace(/\n/g, '<br>'),
  ].filter(Boolean);
  const image = d.image
    ? `<td style="padding-right:12px;vertical-align:top"><img src="${d.image}" width="${d.imageWidth || 96}" alt=""></td>`
    : '';
  return (
    `<div data-sig="1" style="margin-top:16px;padding-top:10px;border-top:1px solid #ddd6cb;font-size:12px;line-height:1.6;color:#6b6660">` +
    `<table cellpadding="0" cellspacing="0" border="0"><tr>${image}<td style="vertical-align:top">${lines.join('<br>')}</td></tr></table></div>`
  );
}

/** 편집 칸의 서명을 바꾼다. 답장이면 인용한 원본 위에, 새 메일이면 맨 아래에 넣는다. html이 빈 글이면 서명을 뺀다. */
export function placeSignature(editor: HTMLElement, html: string): void {
  editor.querySelectorAll('[data-sig]').forEach((el) => el.remove());
  if (!html) return;
  const holder = document.createElement('div');
  holder.innerHTML = html;
  const sig = holder.firstElementChild;
  if (!sig) return;
  const quote = [...editor.children].find((el) => el.textContent?.trimStart().startsWith('-----'));
  if (quote) editor.insertBefore(sig, quote);
  else editor.appendChild(sig);
}

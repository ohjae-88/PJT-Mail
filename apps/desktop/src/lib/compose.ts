// 메일 쓰기에 쓰는 값 만들기: 새 메일·답장·전달의 처음 내용, 주소 읽기.
import type { Account, Address, Draft, MessageView } from './api';
import { fullTime } from './format';

export type ComposeKind = 'new' | 'reply' | 'replyAll' | 'forward';

const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const show = (a: Address) => (a.name ? `${a.name} <${a.email}>` : a.email);
const list = (items: Address[]) => items.map(show).join(', ');

/** "이름 <a@b.c>, d@e.f" 같은 글을 주소 목록으로 읽는다. 읽을 수 없는 조각은 bad에 담는다. */
export function parseAddresses(text: string): { ok: Address[]; bad: string[] } {
  const ok: Address[] = [];
  const bad: string[] = [];
  for (const piece of text.split(/[,;\n]/).map((p) => p.trim()).filter(Boolean)) {
    const named = piece.match(/^(.*)<([^<>\s]+@[^<>\s]+)>$/);
    if (named) ok.push({ name: named[1].trim().replace(/^"|"$/g, '') || null, email: named[2] });
    else if (/^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(piece)) ok.push({ name: null, email: piece });
    else bad.push(piece);
  }
  return { ok, bad };
}

function prefixed(subject: string, prefix: string): string {
  return subject.toLowerCase().startsWith(prefix.toLowerCase()) ? subject : `${prefix} ${subject}`;
}

/** 원래 메일을 인용한 본문 */
function quoted(mail: MessageView, heading: string): string {
  const s = mail.summary;
  const body = esc(mail.bodyText ?? s.snippet ?? '').replace(/\r?\n/g, '<br>');
  const head = [
    `보낸 사람: ${esc(s.from ? show(s.from) : '')}`,
    `날짜: ${fullTime(s.date)}`,
    `받는 사람: ${esc(list(mail.to))}`,
    ...(mail.cc.length ? [`참조: ${esc(list(mail.cc))}`] : []),
    `제목: ${esc(s.subject)}`,
  ].join('<br>');
  return `<p><br></p><p><br></p><p>----- ${heading} -----<br>${head}</p>` +
    `<blockquote style="margin:0 0 0 4px;padding-left:10px;border-left:2px solid #cfc8bd;color:#555">${body}</blockquote>`;
}

export function emptyDraft(accountId: number | null): Draft {
  return { id: null, accountId, to: '', cc: '', bcc: '', subject: '', html: '<p><br></p>', replyTo: null, forwardOf: null, forwardFiles: [], files: [] };
}

export function draftFor(kind: ComposeKind, mail: MessageView | null, accounts: Account[], fallbackAccount: number | null): Draft {
  if (kind === 'new' || !mail) return emptyDraft(fallbackAccount ?? accounts[0]?.id ?? null);
  const s = mail.summary;
  const mine = accounts.find((a) => a.id === s.accountId);
  const draft = emptyDraft(s.accountId);
  if (kind === 'forward') {
    draft.subject = prefixed(s.subject, 'Fwd:');
    draft.html = quoted(mail, '전달한 메일');
    draft.forwardOf = s.id;
    draft.forwardFiles = mail.attachments.map((f) => f.name);
    return draft;
  }
  draft.subject = prefixed(s.subject, 'Re:');
  draft.html = quoted(mail, '원본 메일');
  draft.replyTo = s.id;
  draft.to = s.from ? show(s.from) : '';
  if (kind === 'replyAll') {
    const skip = new Set([mine?.email.toLowerCase(), s.from?.email.toLowerCase()]);
    draft.cc = list([...mail.to, ...mail.cc].filter((a) => !skip.has(a.email.toLowerCase())));
  }
  return draft;
}

export function readFile(file: File): Promise<{ name: string; mime: string; size: number; data: string }> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(reader.error);
    reader.onload = () => {
      const url = String(reader.result);
      resolve({ name: file.name, mime: file.type || 'application/octet-stream', size: file.size, data: url.slice(url.indexOf(',') + 1) });
    };
    reader.readAsDataURL(file);
  });
}

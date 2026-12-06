// Keystone 디자인 — 밝게/어둡게 전환. PJT Block의 ui/src/mode.ts에서 뽑았다(Tauri 창 연결 부분은 뺐다).
// 하는 일: <html data-theme="light|dark">를 붙이고, 고른 모드를 이 PC(localStorage)에 기억하고, 열린 다른 창도 따라가게 한다.
// 색은 theme.css가 data-theme를 보고 바꾼다. 여기서는 표시만 붙인다.
//
// 쓰는 법:
//   1) 앱 시작 파일 맨 위에서 이 파일을 가장 먼저 불러온다:  import './mode';
//      (불러오는 순간 모드를 붙이므로 첫 화면을 그리기 전이다 → 깜빡임 없음)
//   2) 바꾸는 자리(사용자 메뉴·로그인 화면):  const { label, flip } = modeFlip();  →  "화면: 어둡게 보기" / "화면: 밝게 보기"
//   3) React면 맨 아래 useMode 예시를 쓴다.
//
// 번들보다 먼저 붙이고 싶으면(일반 HTML 등) <head>에 이 한 줄을 넣어도 된다:
//   <script>try{document.documentElement.dataset.theme=localStorage.getItem('pjtemail.mode')==='dark'?'dark':'light'}catch(e){}</script>

export type Mode = 'light' | 'dark';

/** 기억하는 자리 이름. 프로그램마다 바꿔도 된다(같은 주소에서 여러 프로그램이 돌면 겹치지 않게). */
const MODE_KEY = 'pjtemail.mode';
const CHANNEL = 'pjtemail.mode';

/** 기억해 둔 모드. 없거나 읽을 수 없으면 밝은 화면이다(처음은 밝게). */
function readSaved(): Mode {
  try {
    return localStorage.getItem(MODE_KEY) === 'dark' ? 'dark' : 'light';
  } catch {
    return 'light';
  }
}

let current: Mode = readSaved();
const subs = new Set<(mode: Mode) => void>();

/** <html data-theme="…">를 붙인다. */
function mark(mode: Mode) {
  document.documentElement.dataset.theme = mode;
}

// 이 파일을 읽는 순간에 붙인다.
mark(current);

function adopt(mode: Mode) {
  if (mode === current) return;
  current = mode;
  mark(mode);
  subs.forEach((fn) => fn(mode));
}

// 같은 브라우저(같은 프로그램)의 다른 창에 알리는 길. 못 쓰는 환경이면 storage 이벤트만으로 따라간다.
let bc: BroadcastChannel | null = null;
try {
  bc = new BroadcastChannel(CHANNEL);
  bc.onmessage = (e) => adopt(e.data === 'dark' ? 'dark' : 'light');
} catch {
  bc = null;
}

// 다른 창에서 기억해 둔 값이 바뀌면 따라간다.
window.addEventListener('storage', (e) => {
  if (e.key === null || e.key === MODE_KEY) adopt(readSaved());
});

/** 지금 모드. */
export function getMode(): Mode {
  return current;
}

/** 모드를 바꾸고 이 PC에 기억한다. 열린 다른 창에도 알린다. */
export function setMode(mode: Mode) {
  adopt(mode);
  try {
    localStorage.setItem(MODE_KEY, mode);
  } catch {
    // 저장이 막혀도 켜 둔 동안은 바꾼 모드로 보인다.
  }
  bc?.postMessage(mode);
}

/** 모드가 바뀔 때 부를 함수를 건다. 돌려준 함수를 부르면 뗀다. */
export function subscribe(fn: (mode: Mode) => void): () => void {
  subs.add(fn);
  return () => {
    subs.delete(fn);
  };
}

/** 지금 모드의 반대로 바꾸는 한 줄(사용자 메뉴와 로그인 화면이 함께 쓴다). */
export function modeFlip(mode: Mode = current): { label: string; flip: () => void } {
  return mode === 'dark'
    ? { label: '화면: 밝게 보기', flip: () => setMode('light') }
    : { label: '화면: 어둡게 보기', flip: () => setMode('dark') };
}

/*
  ── React에서 쓸 때(원래 프로그램과 같은 모양) ──
  import { useSyncExternalStore } from 'react';
  import { getMode, subscribe, modeFlip, type Mode } from './mode';

  export function useMode(): Mode {
    return useSyncExternalStore((fn) => subscribe(() => fn()), getMode);
  }
  export function useModeFlip() {
    return modeFlip(useMode());
  }

  ── Tauri 창 제목 막대까지 같은 모드로 하려면 ──
  import { getCurrentWindow } from '@tauri-apps/api/window';
  subscribe((m) => getCurrentWindow().setTheme(m).catch(() => undefined));
*/

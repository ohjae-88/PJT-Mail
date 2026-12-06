// OS마다 부르는 이름이 다른 것들. 화면 글에서만 쓴다.
const windows = typeof navigator !== 'undefined' && /Windows/i.test(navigator.userAgent);

/** 비밀번호·키를 두는 OS 보안 저장소 */
export const SECURE_STORE = windows ? 'Windows 자격 증명 관리자' : 'Keychain';
/** 저장한 파일을 보여 주는 단추 */
export const REVEAL_LABEL = windows ? '탐색기에서 보기' : 'Finder에서 보기';
/** 자동 실행 설명 */
export const AUTOSTART_HELP = windows
  ? '컴퓨터를 켜면 창 없이 알림 영역(작업 표시줄 오른쪽 끝)에서 시작해 메일을 계속 받습니다. 창은 알림 영역의 아이콘을 눌러 엽니다.'
  : '컴퓨터를 켜면 창 없이 메뉴 막대에서 시작해 메일을 계속 받습니다. 창은 메뉴 막대 아이콘이나 Dock에서 엽니다.';

const pad = (n: number) => String(n).padStart(2, '0');
const ymd = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const hm = (d: Date) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;

/** 목록의 시각: 오늘이면 시:분, 올해면 월-일, 그 밖은 연-월-일 */
export function listTime(sec: number, now = new Date()): string {
  const d = new Date(sec * 1000);
  if (ymd(d) === ymd(now)) return hm(d);
  return d.getFullYear() === now.getFullYear() ? `${pad(d.getMonth() + 1)}-${pad(d.getDate())}` : ymd(d);
}

/** 오늘 날짜 (이 컴퓨터의 시간대), "2026-12-07" */
export function today(now = new Date()): string {
  return ymd(now);
}

/** "2026-12-07"의 그날 0시 (이 컴퓨터의 시간대, unix 초). addDays로 며칠 뒤를 얻는다 */
export function dayStart(date: string, addDays = 0): number {
  const [y, m, d] = date.split('-').map(Number);
  return Math.floor(new Date(y, m - 1, d + addDays).getTime() / 1000);
}

/** datetime-local 입력 칸의 값("2026-12-07T18:00")으로 */
export function localInput(sec: number): string {
  const d = new Date(sec * 1000);
  return `${ymd(d)}T${hm(d)}`;
}

export function fullTime(sec: number): string {
  const d = new Date(sec * 1000);
  return `${ymd(d)} ${hm(d)}`;
}

/** 날짜 구획 이름: 오늘 / 어제 / 연-월-일 */
export function dayName(sec: number, now = new Date()): string {
  const d = new Date(sec * 1000);
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  if (ymd(d) === ymd(now)) return '오늘';
  if (ymd(d) === ymd(yesterday)) return '어제';
  return ymd(d);
}

export function fileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

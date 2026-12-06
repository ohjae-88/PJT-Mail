// 설치 없이 쓰는 단독 실행 파일을 만든다 (Windows).
// 설치 파일 묶음 없이 빌드한 뒤, 실행 파일을 저장소의 portable/ 폴더에 "PJT Email.exe"로 복사한다.
// 쓰는 법: apps/desktop 에서  npm run build:portable
import { execFileSync, execSync } from 'node:child_process';
import { copyFileSync, mkdirSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

if (process.platform !== 'win32') {
  console.error('단독 실행 파일(.exe)은 Windows에서만 만듭니다.');
  process.exit(1);
}

const desktop = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const root = resolve(desktop, '..', '..');

// 화면을 빌드해 실행 파일 안에 넣는다. 설치 파일은 만들지 않는다.
try {
  execSync('npm run tauri build -- --no-bundle', { cwd: desktop, stdio: 'inherit' });
} catch {
  console.error('\n빌드하지 못했습니다. "액세스가 거부되었습니다"가 보이면 PJT Email이 켜져 있는 것입니다.');
  console.error('알림 영역 아이콘의 "끝내기"로 앱을 끝낸 뒤 다시 실행하세요.');
  process.exit(1);
}

// 빌드 결과가 놓이는 자리는 PC마다 다를 수 있어(CARGO_TARGET_DIR) cargo에 묻는다.
const meta = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], { cwd: root, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }));
const built = join(meta.target_directory, 'release', 'desktop.exe');

const outDir = join(root, 'portable');
mkdirSync(outDir, { recursive: true });
const out = join(outDir, 'PJT Email.exe');
copyFileSync(built, out);
console.log(`\n단독 실행 파일: ${out} (${(statSync(out).size / 1024 / 1024).toFixed(1)} MB)`);

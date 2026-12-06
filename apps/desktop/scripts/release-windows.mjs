// Windows 새 판을 만든다: 설치 파일(setup.exe) + 업데이트 서명 + latest.json.
//
// 쓰는 법 (apps/desktop 에서):
//   npm run release:windows -- 0.2.0            판 번호를 바꾸고 release/ 폴더에 올릴 파일을 만든다
//   npm run release:windows -- 0.2.0 --publish  만든 뒤 GitHub 릴리스(v0.2.0)로 올린다 (gh 로그인 필요)
//   npm run release:windows                     판 번호는 그대로 두고 만든다
//
// 설치된 앱은 https://github.com/<REPO>/releases/latest/download/latest.json 을 보고 스스로 새 판을 받는다.
// 서명에 쓰는 비밀 열쇠는 저장소 밖(사용자 폴더의 .tauri)에 있고, 이 PC를 떠나지 않는다.
import { execFileSync, execSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO = 'ohjae-88/PJT-Mail';
const KEY_FILE = process.env.PJT_EMAIL_UPDATER_KEY || join(homedir(), '.tauri', 'pjt-email-updater.key');

function fail(message) {
  console.error(`\n${message}`);
  process.exit(1);
}

if (process.platform !== 'win32') fail('Windows 설치 파일은 Windows에서만 만듭니다.');

const desktop = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const root = resolve(desktop, '..', '..');
const args = process.argv.slice(2);
const publish = args.includes('--publish');
const wanted = args.find((arg) => !arg.startsWith('--'));

if (!existsSync(KEY_FILE)) fail(`업데이트 서명 열쇠가 없습니다: ${KEY_FILE}\n(다른 PC라면 백업해 둔 열쇠 파일을 그 자리에 복사하세요. 새로 만들면 이미 설치된 앱이 업데이트를 받지 못합니다.)`);

// 판 번호. 주면 tauri.conf.json 과 package.json 에 적는다.
const confPath = join(desktop, 'src-tauri', 'tauri.conf.json');
const conf = JSON.parse(readFileSync(confPath, 'utf8'));
if (wanted) {
  if (!/^\d+\.\d+\.\d+$/.test(wanted)) fail(`판 번호는 0.2.0 같은 모양이어야 합니다: ${wanted}`);
  for (const path of [confPath, join(desktop, 'package.json')]) {
    const text = readFileSync(path, 'utf8');
    const next = text.replace(/("version"\s*:\s*")[^"]+(")/, `$1${wanted}$2`);
    if (next !== text) writeFileSync(path, next);
  }
}
const version = wanted || conf.version;
const tag = `v${version}`;

// 설치 파일을 만들고 서명한다.
const env = { ...process.env, TAURI_SIGNING_PRIVATE_KEY: readFileSync(KEY_FILE, 'utf8').trim(), TAURI_SIGNING_PRIVATE_KEY_PASSWORD: process.env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? '' };
try {
  execSync('npm run tauri build -- --config src-tauri/tauri.release.conf.json', { cwd: desktop, stdio: 'inherit', env });
} catch {
  fail('빌드하지 못했습니다. "액세스가 거부되었습니다"가 보이면 PJT Email이 켜져 있는 것입니다. 알림 영역 아이콘의 "끝내기"로 끝낸 뒤 다시 실행하세요.');
}

const meta = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps'], { cwd: root, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }));
const built = join(meta.target_directory, 'release', 'bundle', 'nsis', `${conf.productName}_${version}_x64-setup.exe`);
if (!existsSync(built) || !existsSync(`${built}.sig`)) fail(`설치 파일이나 서명 파일을 찾지 못했습니다: ${built}`);

// GitHub는 올린 파일 이름의 빈칸을 바꾸므로, 빈칸 없는 이름으로 내놓는다.
const outDir = join(root, 'release');
rmSync(outDir, { recursive: true, force: true });
mkdirSync(outDir, { recursive: true });
const asset = `PJT-Email_${version}_x64-setup.exe`;
copyFileSync(built, join(outDir, asset));
const latest = {
  version,
  notes: `PJT Email ${version}`,
  pub_date: new Date().toISOString(),
  platforms: {
    'windows-x86_64': {
      signature: readFileSync(`${built}.sig`, 'utf8').trim(),
      url: `https://github.com/${REPO}/releases/download/${tag}/${asset}`,
    },
  },
};
writeFileSync(join(outDir, 'latest.json'), `${JSON.stringify(latest, null, 2)}\n`);

console.log(`\n올릴 파일을 만들었습니다: ${outDir}`);
console.log(`  ${asset}\n  latest.json`);

const upload = ['release', 'create', tag, join(outDir, asset), join(outDir, 'latest.json'), '--repo', REPO, '--title', `PJT Email ${version}`, '--notes', `PJT Email ${version}`];
if (publish) {
  // 릴리스는 기본 가지의 지금 커밋에 꼬리표(tag)를 붙여 만든다. 판 번호를 바꾼 커밋을 먼저 푸시해 둔다.
  execFileSync('gh', upload, { stdio: 'inherit' });
  console.log(`\n릴리스 ${tag}를 올렸습니다. 설치된 앱은 다음에 살필 때(켠 직후 또는 6시간마다) 스스로 받아 설치합니다.`);
} else {
  console.log('\n아직 올리지 않았습니다. 올리려면 --publish 를 붙여 다시 실행하거나, 아래 명령을 실행하세요:');
  console.log(`  gh ${upload.map((part) => (/\s/.test(part) ? `"${part}"` : part)).join(' ')}`);
}

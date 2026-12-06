-- 스키마 v2: 주소록, 서명, 잠긴 문서용 비밀번호 보관함.

CREATE TABLE contacts (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL DEFAULT '',
    email      TEXT NOT NULL UNIQUE COLLATE NOCASE,
    company    TEXT NOT NULL DEFAULT '',
    title      TEXT NOT NULL DEFAULT '',
    phone      TEXT NOT NULL DEFAULT '',
    memo       TEXT NOT NULL DEFAULT '',
    auto       INTEGER NOT NULL DEFAULT 0,   -- 1: 메일을 보내면서 자동으로 들어온 주소
    use_count  INTEGER NOT NULL DEFAULT 0,
    last_used  INTEGER NOT NULL DEFAULT 0
);

-- 서명의 내용(회사명·직급·그림 등)은 화면이 정한 모양의 JSON으로 둔다.
CREATE TABLE signatures (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    data_json  TEXT NOT NULL
);

-- 보관함에는 이름과 메모만 둔다. 값(사업자등록번호 등)은 Keychain에만 있다.
CREATE TABLE vault_keys (
    id     INTEGER PRIMARY KEY,
    label  TEXT NOT NULL UNIQUE COLLATE NOCASE,
    note   TEXT NOT NULL DEFAULT ''
);

-- 보낸 곳마다 지난번에 맞았던 열쇠.
CREATE TABLE vault_rules (
    sender  TEXT PRIMARY KEY COLLATE NOCASE,
    key_id  INTEGER NOT NULL REFERENCES vault_keys(id) ON DELETE CASCADE
);

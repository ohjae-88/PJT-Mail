-- 스키마 v4: AI 분류(딱지), 허용·차단 목록, 조치 기록, 사용량, 앱 설정.

-- 메일 헤더에서 뽑은 신호(발신 인증 결과, 수신거부 헤더 등). 분류 규칙이 쓴다.
ALTER TABLE messages ADD COLUMN signals_json TEXT NOT NULL DEFAULT '{}';

-- 메일 한 통의 분류. 메일이 폴더를 옮겨도 따라가도록 (계정, Message-ID)로 묶는다.
CREATE TABLE classifications (
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    msg_key     TEXT NOT NULL,
    category    TEXT NOT NULL,                -- important / normal / newsletter / notice / bill / spam
    importance  INTEGER NOT NULL DEFAULT 0,   -- 0~100
    spam_score  INTEGER NOT NULL DEFAULT 0,   -- 0~100
    needs_reply INTEGER NOT NULL DEFAULT 0,
    summary     TEXT NOT NULL DEFAULT '',
    reason      TEXT NOT NULL DEFAULT '',
    source      TEXT NOT NULL CHECK (source IN ('rule', 'ai', 'user')),
    created     INTEGER NOT NULL,
    PRIMARY KEY (account_id, msg_key)
) WITHOUT ROWID;

-- 보낸 곳 규칙. pattern은 주소(a@b.c) 또는 도메인(@b.c).
--   allow: 절대 격리하지 않는다 / block: 늘 격리한다 / category: 이 분류로 둔다(사용자가 고친 것)
CREATE TABLE agent_rules (
    id        INTEGER PRIMARY KEY,
    pattern   TEXT NOT NULL UNIQUE COLLATE NOCASE,
    kind      TEXT NOT NULL CHECK (kind IN ('allow', 'block', 'category')),
    category  TEXT,
    created   INTEGER NOT NULL
);

-- 에이전트와 사용자가 한 조치의 기록(감사 로그). 지우지 않는다.
CREATE TABLE agent_actions (
    id          INTEGER PRIMARY KEY,
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    msg_key     TEXT NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('quarantine', 'restore', 'relabel')),
    actor       TEXT NOT NULL CHECK (actor IN ('agent', 'user')),
    sender      TEXT NOT NULL DEFAULT '',
    subject     TEXT NOT NULL DEFAULT '',
    detail      TEXT NOT NULL DEFAULT '',
    created     INTEGER NOT NULL,
    undone      INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX idx_agent_actions_created ON agent_actions (created DESC);

-- 외부 AI 사용량(달마다). month는 "2026-12" 모양.
CREATE TABLE ai_usage (
    month          TEXT PRIMARY KEY,
    requests       INTEGER NOT NULL DEFAULT 0,
    input_tokens   INTEGER NOT NULL DEFAULT 0,
    output_tokens  INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

-- 앱 설정(비밀 값은 넣지 않는다 — Keychain에 둔다).
CREATE TABLE app_settings (
    key    TEXT PRIMARY KEY,
    value  TEXT NOT NULL
) WITHOUT ROWID;

-- 외부 AI로 보내기는 계정마다 직접 켜야 한다. 있던 계정도 꺼 둔다.
UPDATE accounts SET ai_external_disabled = 1;

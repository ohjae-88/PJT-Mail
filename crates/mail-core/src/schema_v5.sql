-- 스키마 v5: 폴더 "항상 보이기", AI 서비스별 사용량, 폴더 정리 기록.

-- 왼쪽 메뉴에 늘 보일 폴더인가. NULL이면 역할에 따른 기본값(보낸·임시·스팸·휴지통은 보임).
ALTER TABLE folders ADD COLUMN pinned INTEGER;

-- 외부 AI 사용량을 서비스별로 센다. 있던 기록은 Claude 것이다.
ALTER TABLE ai_usage RENAME TO ai_usage_v4;
CREATE TABLE ai_usage (
    month          TEXT NOT NULL,              -- "2026-12"
    provider       TEXT NOT NULL,              -- claude / openai / gemini / grok / kimi
    requests       INTEGER NOT NULL DEFAULT 0,
    input_tokens   INTEGER NOT NULL DEFAULT 0,
    output_tokens  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (month, provider)
) WITHOUT ROWID;
INSERT INTO ai_usage (month, provider, requests, input_tokens, output_tokens)
    SELECT month, 'claude', requests, input_tokens, output_tokens FROM ai_usage_v4;
DROP TABLE ai_usage_v4;

-- 조치 기록에 "폴더 정리(organize)"를 더하고, 되돌릴 수 있도록 원래 폴더(서버 이름)를 적는다.
DROP INDEX idx_agent_actions_created;
ALTER TABLE agent_actions RENAME TO agent_actions_v4;
CREATE TABLE agent_actions (
    id          INTEGER PRIMARY KEY,
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    msg_key     TEXT NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('quarantine', 'restore', 'relabel', 'organize')),
    actor       TEXT NOT NULL CHECK (actor IN ('agent', 'user')),
    sender      TEXT NOT NULL DEFAULT '',
    subject     TEXT NOT NULL DEFAULT '',
    detail      TEXT NOT NULL DEFAULT '',
    created     INTEGER NOT NULL,
    undone      INTEGER NOT NULL DEFAULT 0,
    origin      TEXT NOT NULL DEFAULT ''       -- 옮기기 전 폴더의 서버 이름 (organize만)
);
INSERT INTO agent_actions (id, account_id, msg_key, kind, actor, sender, subject, detail, created, undone)
    SELECT id, account_id, msg_key, kind, actor, sender, subject, detail, created, undone FROM agent_actions_v4;
DROP TABLE agent_actions_v4;
CREATE INDEX idx_agent_actions_created ON agent_actions (created DESC);

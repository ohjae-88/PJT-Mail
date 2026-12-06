-- PJT Email 로컬 저장소 스키마 v1 (SQLite)
-- 검색(FTS), 서버 반영 작업 큐, AI 조치 기록 표는 해당 단계(M2·M3)에서 더한다.

CREATE TABLE accounts (
    id            INTEGER PRIMARY KEY,
    label         TEXT NOT NULL UNIQUE,   -- 사용자가 지은 계정 이름. 겹치지 않는다.
    email         TEXT NOT NULL UNIQUE,
    display_name  TEXT NOT NULL DEFAULT '',
    username      TEXT NOT NULL,
    imap_host     TEXT NOT NULL,
    imap_port     INTEGER NOT NULL,
    imap_security TEXT NOT NULL CHECK (imap_security IN ('tls', 'starttls')),
    smtp_host     TEXT NOT NULL,
    smtp_port     INTEGER NOT NULL,
    smtp_security TEXT NOT NULL CHECK (smtp_security IN ('tls', 'starttls')),
    ai_external_disabled INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE folders (
    id           INTEGER PRIMARY KEY,
    account_id   INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    path         TEXT NOT NULL,           -- 화면에 보이는 이름 (UTF-8)
    raw_path     TEXT NOT NULL,           -- 서버에 보내는 이름 (modified UTF-7)
    role         TEXT NOT NULL DEFAULT 'other',
    uid_validity INTEGER,
    uid_next     INTEGER,
    UNIQUE (account_id, raw_path)
);

CREATE TABLE messages (
    id                INTEGER PRIMARY KEY,
    account_id        INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    folder_id         INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    uid               INTEGER NOT NULL,
    message_id_header TEXT,
    thread_key        TEXT NOT NULL,
    from_name         TEXT,
    from_email        TEXT,
    to_json           TEXT NOT NULL DEFAULT '[]',
    cc_json           TEXT NOT NULL DEFAULT '[]',
    subject           TEXT NOT NULL DEFAULT '',
    snippet           TEXT NOT NULL DEFAULT '',
    date              INTEGER NOT NULL,
    size              INTEGER NOT NULL DEFAULT 0,
    seen              INTEGER NOT NULL DEFAULT 0,
    flagged           INTEGER NOT NULL DEFAULT 0,
    answered          INTEGER NOT NULL DEFAULT 0,
    draft             INTEGER NOT NULL DEFAULT 0,
    deleted           INTEGER NOT NULL DEFAULT 0,
    has_attachments   INTEGER NOT NULL DEFAULT 0,
    category          TEXT,
    -- 본문은 열람하거나 미리 받아 둘 때 채운다.
    body_fetched      INTEGER NOT NULL DEFAULT 0,
    body_text         TEXT,
    body_html         TEXT,
    attachments_json  TEXT NOT NULL DEFAULT '[]',
    UNIQUE (folder_id, uid)
);

CREATE INDEX idx_messages_date   ON messages (date DESC);
CREATE INDEX idx_messages_folder ON messages (folder_id, date DESC);
CREATE INDEX idx_messages_thread ON messages (thread_key);

-- 스키마 v6: 나중에 다시 보기(스누즈), 템플릿, 보낼 편지함(예약 발송·발송 취소).

-- 나중에 다시 볼 메일. 이 PC에만 적고 서버의 메일은 그대로 둔다.
-- 메일은 폴더를 옮겨도 변하지 않는 이름(msg_key)으로 가리킨다.
CREATE TABLE snoozes (
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    msg_key     TEXT NOT NULL,
    until       INTEGER NOT NULL,              -- 이 시각(unix 초)에 다시 보인다
    notified    INTEGER NOT NULL DEFAULT 0,    -- 다시 보일 때 알렸는가
    PRIMARY KEY (account_id, msg_key)
) WITHOUT ROWID;

-- 자주 쓰는 글.
CREATE TABLE templates (
    id       INTEGER PRIMARY KEY,
    name     TEXT NOT NULL,
    html     TEXT NOT NULL,
    updated  INTEGER NOT NULL
);

-- 보낼 편지함. "보내기"를 누른 메일이 여기 있다가 정한 시각에 나간다.
CREATE TABLE outbox (
    id          INTEGER PRIMARY KEY,
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    send_at     INTEGER NOT NULL,
    -- waiting: 시각을 기다림 / sending: 보내는 중 / failed: 보내지 못함 / held: 앱이 꺼져 있어 때를 놓침(물어보고 보낸다)
    state       TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting', 'sending', 'failed', 'held')),
    error       TEXT NOT NULL DEFAULT '',
    subject     TEXT NOT NULL DEFAULT '',
    recipients  TEXT NOT NULL DEFAULT '',
    input_json  TEXT NOT NULL,                 -- 보낼 내용
    draft_json  TEXT NOT NULL DEFAULT '',      -- 취소했을 때 쓰기 창에 되살릴 내용
    created     INTEGER NOT NULL
);

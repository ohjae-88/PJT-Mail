-- 스키마 v3: 이 PC에 두는 쓰던 메일(임시 저장), 서버에 아직 반영하지 못한 작업(대기열).

-- 쓰던 메일. 내용(받는 사람·본문·첨부)은 화면이 정한 모양의 JSON으로 둔다.
CREATE TABLE drafts (
    id          INTEGER PRIMARY KEY,
    account_id  INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    subject     TEXT NOT NULL DEFAULT '',
    recipients  TEXT NOT NULL DEFAULT '',
    updated     INTEGER NOT NULL,
    data_json   TEXT NOT NULL
);

-- 연결이 끊긴 동안 한 읽음·별표·이동·삭제. 다시 연결되면 차례로 서버에 반영하고 지운다.
CREATE TABLE pending_ops (
    id          INTEGER PRIMARY KEY,
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    folder_id   INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    uid         INTEGER NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('flag', 'move', 'delete')),
    arg         TEXT NOT NULL DEFAULT '',     -- flag: "\Seen" 등 / move: 옮길 폴더의 raw_path
    value       INTEGER NOT NULL DEFAULT 0    -- flag: 켜기(1)·끄기(0)
);

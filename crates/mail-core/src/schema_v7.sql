-- 스키마 v7: 채팅 AI(MCP)가 올린 요청. 사용자가 앱에서 승인해야만 실행된다.

CREATE TABLE mcp_requests (
    id          INTEGER PRIMARY KEY,
    -- trash: 휴지통으로 / move: 폴더로 옮기기 / mark: 읽음·안 읽음 표시 / send: 메일 보내기
    kind        TEXT NOT NULL CHECK (kind IN ('trash', 'move', 'mark', 'send')),
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    summary     TEXT NOT NULL,                 -- 사람이 읽는 한 줄
    reason      TEXT NOT NULL DEFAULT '',      -- AI가 적은 까닭 (믿을 수 없는 글로 다룬다)
    payload     TEXT NOT NULL,                 -- 요청 내용 (JSON)
    -- pending: 승인 대기 / done: 승인해 실행함 / rejected: 거절함 / failed: 승인했지만 실행하지 못함
    state       TEXT NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'done', 'rejected', 'failed')),
    note        TEXT NOT NULL DEFAULT '',      -- 결과나 실패한 까닭
    created     INTEGER NOT NULL,
    decided     INTEGER
);
CREATE INDEX mcp_requests_state ON mcp_requests(state, id);

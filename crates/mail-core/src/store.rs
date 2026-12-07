//! SQLite 로컬 저장소.
//!
//! 연결 하나를 뮤텍스로 감싼다. 호출은 모두 짧게 끝나므로 비동기 코드에서 그대로 불러도 된다.

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::model::*;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("저장소 오류: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("같은 {0}의 계정이 이미 있습니다")]
    Duplicate(&'static str),
    #[error("저장된 값을 읽을 수 없습니다: {0}")]
    Corrupt(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

const SCHEMA_VERSION: i64 = 7;

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(StoreError::Corrupt(format!(
                "저장소 판 {version}은(는) 이 프로그램(판 {SCHEMA_VERSION})보다 새것이라 열 수 없습니다"
            )));
        }
        // 낮은 판에서 차례로 올린다. 한 판은 통째로 되거나 안 된다.
        let steps: [(i64, &str); 7] = [
            (1, crate::SCHEMA_SQL),
            (2, crate::SCHEMA_V2_SQL),
            (3, crate::SCHEMA_V3_SQL),
            (4, crate::SCHEMA_V4_SQL),
            (5, crate::SCHEMA_V5_SQL),
            (6, crate::SCHEMA_V6_SQL),
            (7, crate::SCHEMA_V7_SQL),
        ];
        for (target, sql) in steps {
            if version < target {
                conn.execute_batch(&format!("BEGIN;\n{sql}\nPRAGMA user_version = {target};\nCOMMIT;"))?;
            }
        }
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            return Err(StoreError::Corrupt(format!(
                "저장소 판 {version}은(는) 이 프로그램(판 {SCHEMA_VERSION})에서 열 수 없습니다"
            )));
        }
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        // 다른 스레드가 저장소 작업 중 패닉했더라도 연결 자체는 쓸 수 있다.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ───────── 계정 ─────────

    pub fn insert_account(&self, a: &NewAccount) -> Result<Account> {
        let conn = self.conn();
        let exists = |column: &str, value: &str| -> Result<bool> {
            let sql = format!("SELECT 1 FROM accounts WHERE {column} = ?1 COLLATE NOCASE");
            Ok(conn.query_row(&sql, [value], |_| Ok(())).optional()?.is_some())
        };
        if exists("label", &a.label)? {
            return Err(StoreError::Duplicate("이름"));
        }
        if exists("email", &a.email)? {
            return Err(StoreError::Duplicate("메일 주소"));
        }
        conn.execute(
            "INSERT INTO accounts (label, email, display_name, username,
                imap_host, imap_port, imap_security, smtp_host, smtp_port, smtp_security, ai_external_disabled)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 1)",
            params![
                a.label,
                a.email,
                a.display_name,
                a.username,
                a.imap.host,
                a.imap.port,
                a.imap.security.as_str(),
                a.smtp.host,
                a.smtp.port,
                a.smtp.security.as_str(),
            ],
        )?;
        Ok(Account {
            id: conn.last_insert_rowid(),
            label: a.label.clone(),
            email: a.email.clone(),
            display_name: a.display_name.clone(),
            username: a.username.clone(),
            imap: a.imap.clone(),
            smtp: a.smtp.clone(),
            // 외부 AI로 보내기는 사용자가 계정마다 직접 켠다.
            ai_external_disabled: true,
        })
    }

    pub fn list_accounts(&self) -> Result<Vec<Account>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT {ACCOUNT_COLS} FROM accounts ORDER BY id"))?;
        let rows = stmt.query_map([], account_from_row)?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().collect()
    }

    pub fn get_account(&self, id: AccountId) -> Result<Option<Account>> {
        let conn = self.conn();
        conn.query_row(
            &format!("SELECT {ACCOUNT_COLS} FROM accounts WHERE id = ?1"),
            [id],
            account_from_row,
        )
        .optional()?
        .transpose()
    }

    /// 계정과 그 계정의 폴더·메일을 모두 지운다.
    pub fn delete_account(&self, id: AccountId) -> Result<()> {
        self.conn().execute("DELETE FROM accounts WHERE id = ?1", [id])?;
        Ok(())
    }

    // ───────── 폴더 ─────────

    /// 폴더를 더하거나, 이미 있으면 이름과 역할만 고친다.
    pub fn upsert_folder(
        &self,
        account_id: AccountId,
        path: &str,
        raw_path: &str,
        role: FolderRole,
    ) -> Result<Folder> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO folders (account_id, path, raw_path, role) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (account_id, raw_path) DO UPDATE SET path = excluded.path, role = excluded.role",
            params![account_id, path, raw_path, role.as_str()],
        )?;
        Ok(conn.query_row(
            &format!("SELECT {FOLDER_COLS} FROM folders WHERE account_id = ?1 AND raw_path = ?2"),
            params![account_id, raw_path],
            folder_from_row,
        )?)
    }

    pub fn list_folders(&self, account_id: AccountId) -> Result<Vec<Folder>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {FOLDER_COLS} FROM folders WHERE account_id = ?1 ORDER BY id"
        ))?;
        let rows = stmt.query_map([account_id], folder_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_folder(&self, id: FolderId) -> Result<Option<Folder>> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                &format!("SELECT {FOLDER_COLS} FROM folders WHERE id = ?1"),
                [id],
                folder_from_row,
            )
            .optional()?)
    }

    /// 이 폴더를 왼쪽 메뉴에 늘 보일지 정한다.
    pub fn set_folder_pinned(&self, folder_id: FolderId, pinned: bool) -> Result<()> {
        self.conn().execute("UPDATE folders SET pinned = ?2 WHERE id = ?1", params![folder_id, pinned])?;
        Ok(())
    }

    /// 서버에서 사라진 폴더를 지운다. `keep_raw_paths`에 없는 폴더가 대상이다.
    pub fn retain_folders(&self, account_id: AccountId, keep_raw_paths: &[String]) -> Result<()> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, raw_path FROM folders WHERE account_id = ?1")?;
        let all = stmt
            .query_map([account_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, raw) in all {
            if !keep_raw_paths.contains(&raw) {
                conn.execute("DELETE FROM folders WHERE id = ?1", [id])?;
            }
        }
        Ok(())
    }

    pub fn set_folder_uid_state(
        &self,
        folder_id: FolderId,
        uid_validity: Option<u32>,
        uid_next: Option<u32>,
    ) -> Result<()> {
        self.conn().execute(
            "UPDATE folders SET uid_validity = ?2, uid_next = ?3 WHERE id = ?1",
            params![folder_id, uid_validity, uid_next],
        )?;
        Ok(())
    }

    /// UIDVALIDITY가 바뀌었을 때: 이 폴더에 캐시한 메일을 모두 버린다.
    pub fn clear_folder_messages(&self, folder_id: FolderId) -> Result<()> {
        self.conn().execute("DELETE FROM messages WHERE folder_id = ?1", [folder_id])?;
        Ok(())
    }

    // ───────── 메일 ─────────

    /// 헤더를 저장한다. 같은 (폴더, UID)가 이미 있으면 건드리지 않고 `None`을 돌려준다.
    pub fn insert_message(&self, m: &NewMessage) -> Result<Option<MessageId>> {
        let conn = self.conn();
        let (from_name, from_email) = match &m.from {
            Some(a) => (a.name.as_deref(), Some(a.email.as_str())),
            None => (None, None),
        };
        let changed = conn.execute(
            "INSERT OR IGNORE INTO messages (account_id, folder_id, uid, message_id_header, thread_key,
                from_name, from_email, to_json, cc_json, subject, date, size,
                seen, flagged, answered, draft, deleted, has_attachments, signals_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
            params![
                m.account_id,
                m.folder_id,
                m.uid,
                m.message_id_header,
                m.thread_key,
                from_name,
                from_email,
                to_json(&m.to),
                to_json(&m.cc),
                m.subject,
                m.date,
                m.size,
                m.flags.seen,
                m.flags.flagged,
                m.flags.answered,
                m.flags.draft,
                m.flags.deleted,
                m.has_attachments,
                serde_json::to_string(&m.signals).unwrap_or_else(|_| "{}".into()),
            ],
        )?;
        Ok((changed == 1).then(|| conn.last_insert_rowid()))
    }

    pub fn max_uid(&self, folder_id: FolderId) -> Result<Option<u32>> {
        Ok(self.conn().query_row(
            "SELECT MAX(uid) FROM messages WHERE folder_id = ?1",
            [folder_id],
            |r| r.get(0),
        )?)
    }

    pub fn min_uid(&self, folder_id: FolderId) -> Result<Option<u32>> {
        Ok(self.conn().query_row(
            "SELECT MIN(uid) FROM messages WHERE folder_id = ?1",
            [folder_id],
            |r| r.get(0),
        )?)
    }

    /// 폴더에 캐시한 모든 메일의 (UID, 플래그).
    pub fn uid_flags(&self, folder_id: FolderId) -> Result<Vec<(u32, Flags)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT uid, seen, flagged, answered, draft, deleted FROM messages WHERE folder_id = ?1",
        )?;
        let rows = stmt.query_map([folder_id], |r| {
            Ok((
                r.get(0)?,
                Flags {
                    seen: r.get(1)?,
                    flagged: r.get(2)?,
                    answered: r.get(3)?,
                    draft: r.get(4)?,
                    deleted: r.get(5)?,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn update_flags(&self, folder_id: FolderId, uid: u32, f: Flags) -> Result<()> {
        self.conn().execute(
            "UPDATE messages SET seen = ?3, flagged = ?4, answered = ?5, draft = ?6, deleted = ?7
             WHERE folder_id = ?1 AND uid = ?2",
            params![folder_id, uid, f.seen, f.flagged, f.answered, f.draft, f.deleted],
        )?;
        Ok(())
    }

    pub fn set_seen(&self, id: MessageId, seen: bool) -> Result<()> {
        self.conn().execute("UPDATE messages SET seen = ?2 WHERE id = ?1", params![id, seen])?;
        Ok(())
    }

    pub fn set_flagged(&self, id: MessageId, flagged: bool) -> Result<()> {
        self.conn().execute("UPDATE messages SET flagged = ?2 WHERE id = ?1", params![id, flagged])?;
        Ok(())
    }

    pub fn set_answered(&self, id: MessageId) -> Result<()> {
        self.conn().execute("UPDATE messages SET answered = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 이 PC에 받아 둔 메일 한 통을 지운다(다른 폴더로 옮겼을 때).
    pub fn remove_message(&self, id: MessageId) -> Result<()> {
        self.conn().execute("DELETE FROM messages WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 계정에서 그 역할을 맡은 폴더 (예: 휴지통, 보낸메일함).
    pub fn folder_by_role(&self, account_id: AccountId, role: FolderRole) -> Result<Option<Folder>> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                &format!("SELECT {FOLDER_COLS} FROM folders WHERE account_id = ?1 AND role = ?2 ORDER BY id LIMIT 1"),
                params![account_id, role.as_str()],
                folder_from_row,
            )
            .optional()?)
    }

    pub fn delete_uids(&self, folder_id: FolderId, uids: &[u32]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare("DELETE FROM messages WHERE folder_id = ?1 AND uid = ?2")?;
            for uid in uids {
                stmt.execute(params![folder_id, uid])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// 받은 본문을 저장한다.
    pub fn set_body(&self, id: MessageId, body: &MessageBody) -> Result<()> {
        let attachments = serde_json::to_string(&body.attachments)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?;
        self.conn().execute(
            "UPDATE messages SET body_fetched = 1, body_text = ?2, body_html = ?3, snippet = ?4,
                attachments_json = ?5, has_attachments = ?6 WHERE id = ?1",
            params![id, body.text, body.html, body.snippet, attachments, !body.attachments.is_empty()],
        )?;
        Ok(())
    }

    /// 아직 본문을 받지 않은 메일 중 최근 것부터 (id, uid). `max_size`보다 큰 메일은 건너뛴다.
    pub fn messages_missing_body(
        &self,
        folder_id: FolderId,
        limit: u32,
        max_size: u32,
    ) -> Result<Vec<(MessageId, u32)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, uid FROM messages
             WHERE folder_id = ?1 AND body_fetched = 0 AND size <= ?3
             ORDER BY date DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![folder_id, limit, max_size], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 메일 목록 (최근 것부터). 폴더·역할·계정·분류·찾을 말·상대 주소로 거른다.
    pub fn list_messages(&self, q: &ListQuery) -> Result<Vec<MessageSummary>> {
        let conn = self.conn();
        let limit = if q.limit == 0 { 100 } else { q.limit.min(500) };
        // 받는 사람·참조는 JSON 목록이라 한 사람씩 풀어서 본다(JSON의 열쇠 이름이 걸리지 않도록).
        let mut stmt = conn.prepare(&format!(
            "SELECT {SUMMARY_COLS} FROM {SUMMARY_FROM}
             WHERE m.deleted = 0 AND (?8 IS NULL OR c.category = ?8)
               AND (?9 = 1 OR (?6 IS NOT NULL AND m.folder_id = ?6) OR (?6 IS NULL AND f.role = ?7))
               AND (?1 IS NULL OR m.account_id = ?1)
               AND (?2 = 0 OR m.seen = 0)
               AND (?3 IS NULL OR {SHOWN_AT} < ?3)
               AND (CASE WHEN ?12 = 1 THEN z.until > ?13 ELSE (?9 = 1 OR z.until IS NULL OR z.until <= ?13) END)
               AND (?14 IS NULL OR m.date >= ?14) AND (?15 IS NULL OR m.date < ?15)
               AND (?16 = 0 OR m.has_attachments = 1)
               AND (?5 IS NULL OR m.subject LIKE ?5 ESCAPE '\\' OR m.from_name LIKE ?5 ESCAPE '\\'
                    OR m.from_email LIKE ?5 ESCAPE '\\' OR m.snippet LIKE ?5 ESCAPE '\\'
                    OR m.body_text LIKE ?5 ESCAPE '\\'
                    OR EXISTS (SELECT 1 FROM json_each(m.to_json) j
                               WHERE json_extract(j.value, '$.email') LIKE ?5 ESCAPE '\\'
                                  OR json_extract(j.value, '$.name') LIKE ?5 ESCAPE '\\'))
               AND (?10 IS NULL OR m.from_email = ?10 COLLATE NOCASE)
               AND (?11 IS NULL OR m.from_email = ?11 COLLATE NOCASE
                    OR EXISTS (SELECT 1 FROM json_each(m.to_json) j
                               WHERE json_extract(j.value, '$.email') = ?11 COLLATE NOCASE)
                    OR EXISTS (SELECT 1 FROM json_each(m.cc_json) j
                               WHERE json_extract(j.value, '$.email') = ?11 COLLATE NOCASE))
             ORDER BY {SHOWN_AT} DESC, m.id DESC LIMIT ?4"
        ))?;
        // 찾을 말 안의 %와 _는 글자 그대로 찾는다.
        let pattern = q.search.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(|s| {
            format!("%{}%", s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
        });
        let address = |a: &Option<String>| a.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let rows = stmt.query_map(
            params![
                q.account_id,
                q.unread_only,
                q.before,
                limit,
                pattern,
                q.folder_id,
                q.role.unwrap_or(FolderRole::Inbox).as_str(),
                q.category.map(Category::as_str),
                q.all_folders,
                address(&q.sender),
                address(&q.party),
                q.snoozed,
                // 지금 시각을 모르면 숨기지 않는다(미뤄 둔 메일도 모두 때가 된 것으로 본다).
                if q.now == 0 { i64::MAX } else { q.now },
                q.date_from,
                q.date_to,
                q.has_attachments,
            ],
            summary_from_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 폴더의 안 읽은 메일 ("모두 읽음으로").
    pub fn unread_in_folder(&self, folder_id: FolderId) -> Result<Vec<MessageId>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id FROM messages WHERE folder_id = ?1 AND seen = 0 AND deleted = 0")?;
        let rows = stmt.query_map([folder_id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 이 보낸 곳의 메일이 사용자가 만든 폴더(보관함 포함)마다 몇 통씩 들어 있는가. 많은 순.
    pub fn sender_folders(&self, account_id: AccountId, email: &str) -> Result<Vec<(FolderId, u32)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT m.folder_id, COUNT(*) FROM messages m JOIN folders f ON f.id = m.folder_id
             WHERE m.account_id = ?1 AND m.from_email = ?2 COLLATE NOCASE AND m.deleted = 0
               AND f.role IN ('other', 'archive')
             GROUP BY m.folder_id ORDER BY COUNT(*) DESC, m.folder_id",
        )?;
        let rows = stmt.query_map(params![account_id, email.trim()], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_message(&self, id: MessageId) -> Result<Option<MessageFull>> {
        let conn = self.conn();
        let row = conn
            .query_row(
                &format!(
                    "SELECT {SUMMARY_COLS}, m.cc_json, m.size, m.body_fetched, m.body_text,
                            m.body_html, m.attachments_json
                     FROM {SUMMARY_FROM} WHERE m.id = ?1"
                ),
                [id],
                |r| {
                    Ok((
                        summary_from_row(r)?,
                        r.get::<_, String>(11)?,
                        r.get::<_, String>(22)?,
                        r.get::<_, u32>(23)?,
                        r.get::<_, bool>(24)?,
                        r.get::<_, Option<String>>(25)?,
                        r.get::<_, Option<String>>(26)?,
                        r.get::<_, String>(27)?,
                    ))
                },
            )
            .optional()?;
        let Some((summary, to, cc, size, body_fetched, body_text, body_html, attachments)) = row else {
            return Ok(None);
        };
        Ok(Some(MessageFull {
            summary,
            to: from_json(&to)?,
            cc: from_json(&cc)?,
            size,
            body_fetched,
            body_text,
            body_html,
            attachments: from_json(&attachments)?,
        }))
    }

    // ───────── 주소록 ─────────

    pub fn list_contacts(&self) -> Result<Vec<Contact>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {CONTACT_COLS} FROM contacts ORDER BY auto, name COLLATE NOCASE, email COLLATE NOCASE"
        ))?;
        let rows = stmt.query_map([], contact_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 사람을 더하거나(id 0) 고친다. 같은 주소가 이미 있으면 `Duplicate`.
    pub fn save_contact(&self, c: &Contact) -> Result<Contact> {
        let conn = self.conn();
        let email = c.email.trim();
        let taken: Option<i64> = conn
            .query_row("SELECT id FROM contacts WHERE email = ?1", [email], |r| r.get(0))
            .optional()?;
        let id = match (c.id, taken) {
            (0, Some(existing)) => {
                // 자동으로 들어와 있던 주소를 직접 더하면 그 항목을 채운다.
                let auto: bool = conn.query_row("SELECT auto FROM contacts WHERE id = ?1", [existing], |r| r.get(0))?;
                if !auto {
                    return Err(StoreError::Duplicate("메일 주소"));
                }
                existing
            }
            (id, Some(existing)) if id != existing => return Err(StoreError::Duplicate("메일 주소")),
            (0, None) => {
                conn.execute("INSERT INTO contacts (email) VALUES (?1)", [email])?;
                conn.last_insert_rowid()
            }
            (id, _) => id,
        };
        conn.execute(
            "UPDATE contacts SET name = ?2, email = ?3, company = ?4, title = ?5, phone = ?6, memo = ?7, auto = 0
             WHERE id = ?1",
            params![id, c.name.trim(), email, c.company.trim(), c.title.trim(), c.phone.trim(), c.memo.trim()],
        )?;
        Ok(conn.query_row(&format!("SELECT {CONTACT_COLS} FROM contacts WHERE id = ?1"), [id], contact_from_row)?)
    }

    pub fn delete_contact(&self, id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM contacts WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 메일을 보낸 주소를 기억한다(자동 완성 순서용). 주소록에 없으면 "자동" 항목으로 더한다.
    pub fn touch_contacts(&self, people: &[Address], now: i64) -> Result<()> {
        let conn = self.conn();
        for p in people {
            conn.execute(
                "INSERT INTO contacts (name, email, auto, use_count, last_used) VALUES (?1, ?2, 1, 1, ?3)
                 ON CONFLICT (email) DO UPDATE SET use_count = use_count + 1, last_used = ?3,
                    name = CASE WHEN name = '' THEN excluded.name ELSE name END",
                params![p.name.as_deref().unwrap_or("").trim(), p.email.trim(), now],
            )?;
        }
        Ok(())
    }

    /// 자동 완성 후보: 주소록(자주 쓴 순) 다음에 받은 메일의 보낸 사람.
    pub fn suggest_addresses(&self, term: &str, limit: u32) -> Result<Vec<Contact>> {
        let term = term.trim();
        if term.is_empty() {
            return Ok(Vec::new());
        }
        let pattern = format!("%{}%", term.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let conn = self.conn();
        let mut out: Vec<Contact> = {
            let mut stmt = conn.prepare(&format!(
                "SELECT {CONTACT_COLS} FROM contacts
                 WHERE name LIKE ?1 ESCAPE '\\' OR email LIKE ?1 ESCAPE '\\' OR company LIKE ?1 ESCAPE '\\'
                 ORDER BY auto, use_count DESC, last_used DESC, name COLLATE NOCASE LIMIT ?2"
            ))?;
            let rows = stmt.query_map(params![pattern, limit], contact_from_row)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if (out.len() as u32) < limit {
            let mut stmt = conn.prepare(
                "SELECT COALESCE(MAX(from_name), ''), from_email FROM messages
                 WHERE from_email IS NOT NULL AND (from_name LIKE ?1 ESCAPE '\\' OR from_email LIKE ?1 ESCAPE '\\')
                 GROUP BY from_email COLLATE NOCASE ORDER BY MAX(date) DESC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![pattern, limit], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            for row in rows {
                let (name, email) = row?;
                if out.len() as u32 >= limit {
                    break;
                }
                if !out.iter().any(|c| c.email.eq_ignore_ascii_case(&email)) {
                    out.push(Contact { id: 0, name, email, company: String::new(), title: String::new(), phone: String::new(), memo: String::new(), auto: true });
                }
            }
        }
        Ok(out)
    }

    // ───────── 서명 ─────────

    pub fn list_signatures(&self) -> Result<Vec<Signature>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, name, data_json FROM signatures ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok(Signature { id: r.get(0)?, name: r.get(1)?, data_json: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn save_signature(&self, s: &Signature) -> Result<Signature> {
        let conn = self.conn();
        let id = if s.id == 0 {
            conn.execute("INSERT INTO signatures (name, data_json) VALUES (?1, ?2)", params![s.name.trim(), s.data_json])?;
            conn.last_insert_rowid()
        } else {
            conn.execute("UPDATE signatures SET name = ?2, data_json = ?3 WHERE id = ?1", params![s.id, s.name.trim(), s.data_json])?;
            s.id
        };
        Ok(Signature { id, name: s.name.trim().to_string(), data_json: s.data_json.clone() })
    }

    pub fn delete_signature(&self, id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM signatures WHERE id = ?1", [id])?;
        Ok(())
    }

    // ───────── 백업 ─────────

    /// 저장소 전체의 사본을 `path`에 만든다(쓰는 중에도 온전한 사본이 된다). 비밀번호·키는 들어 있지 않다.
    pub fn backup_to(&self, path: &Path) -> Result<()> {
        let target = path.to_str().ok_or_else(|| StoreError::Corrupt("사본을 둘 자리의 이름을 읽을 수 없습니다".into()))?;
        self.conn().execute("VACUUM INTO ?1", [target])?;
        Ok(())
    }

    /// 파일이 이 프로그램의 저장소 사본이고 지금 판으로 열 수 있는지 본다.
    pub fn check_backup(path: &Path) -> Result<()> {
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let tables: i64 = conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('accounts', 'messages', 'folders')", [], |r| r.get(0))?;
        if tables != 3 || !(1..=SCHEMA_VERSION).contains(&version) {
            return Err(StoreError::Corrupt("이 프로그램의 백업 파일이 아니거나 더 새 판의 파일입니다".into()));
        }
        Ok(())
    }

    // ───────── 나중에 다시 보기 ─────────

    /// 이 메일을 `until`까지 목록에서 숨긴다.
    pub fn set_snooze(&self, account_id: AccountId, msg_key: &str, until: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO snoozes (account_id, msg_key, until, notified) VALUES (?1, ?2, ?3, 0)
             ON CONFLICT (account_id, msg_key) DO UPDATE SET until = ?3, notified = 0",
            params![account_id, msg_key, until],
        )?;
        Ok(())
    }

    pub fn clear_snooze(&self, account_id: AccountId, msg_key: &str) -> Result<()> {
        self.conn().execute("DELETE FROM snoozes WHERE account_id = ?1 AND msg_key = ?2", params![account_id, msg_key])?;
        Ok(())
    }

    /// 다시 볼 때가 되었고 아직 알리지 않은 메일을 꺼내며 알린 것으로 적는다. (계정, 보낸 사람, 제목)
    pub fn take_due_snoozes(&self, now: i64) -> Result<Vec<(AccountId, String, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT z.account_id, COALESCE(MAX(NULLIF(m.from_name, '')), MAX(m.from_email), ''), COALESCE(MAX(m.subject), '')
             FROM snoozes z LEFT JOIN messages m ON m.account_id = z.account_id AND {MSG_KEY} = z.msg_key AND m.deleted = 0
             WHERE z.until <= ?1 AND z.notified = 0 GROUP BY z.account_id, z.msg_key"
        ))?;
        let rows = stmt.query_map([now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        conn.execute("UPDATE snoozes SET notified = 1 WHERE until <= ?1 AND notified = 0", [now])?;
        Ok(rows)
    }

    /// 미뤄 둔(아직 때가 안 된) 메일 수.
    pub fn snoozed_count(&self, now: i64) -> Result<u32> {
        Ok(self.conn().query_row(
            &format!(
                "SELECT COUNT(*) FROM snoozes z WHERE z.until > ?1 AND EXISTS
                 (SELECT 1 FROM messages m WHERE m.account_id = z.account_id AND {MSG_KEY} = z.msg_key AND m.deleted = 0)"
            ),
            [now],
            |r| r.get(0),
        )?)
    }

    // ───────── 템플릿 ─────────

    pub fn list_templates(&self) -> Result<Vec<Template>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, name, html FROM templates ORDER BY name COLLATE NOCASE, id")?;
        let rows = stmt.query_map([], |r| Ok(Template { id: r.get(0)?, name: r.get(1)?, html: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn save_template(&self, t: &Template, now: i64) -> Result<Template> {
        let conn = self.conn();
        let id = if t.id == 0 {
            conn.execute("INSERT INTO templates (name, html, updated) VALUES (?1, ?2, ?3)", params![t.name.trim(), t.html, now])?;
            conn.last_insert_rowid()
        } else {
            conn.execute("UPDATE templates SET name = ?2, html = ?3, updated = ?4 WHERE id = ?1", params![t.id, t.name.trim(), t.html, now])?;
            t.id
        };
        Ok(Template { id, name: t.name.trim().to_string(), html: t.html.clone() })
    }

    pub fn delete_template(&self, id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM templates WHERE id = ?1", [id])?;
        Ok(())
    }

    // ───────── 보낼 편지함 ─────────

    // ───────── 채팅 AI(MCP)가 올린 요청 ─────────

    /// 요청을 승인 대기로 넣는다.
    pub fn push_mcp_request(&self, kind: &str, account_id: AccountId, summary: &str, reason: &str, payload: &str, now: i64) -> Result<i64> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO mcp_requests (kind, account_id, summary, reason, payload, created) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![kind, account_id, summary, reason, payload, now],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn get_mcp_request(&self, id: i64) -> Result<Option<McpRequest>> {
        Ok(self.conn().query_row(&format!("SELECT {MCP_COLS} FROM mcp_requests WHERE id = ?1"), [id], mcp_from_row).optional()?)
    }

    /// 승인 대기 중인 것을 먼저, 그 뒤로 최근에 끝난 것을 `limit`건까지.
    pub fn list_mcp_requests(&self, limit: u32) -> Result<Vec<McpRequest>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT {MCP_COLS} FROM mcp_requests ORDER BY (state = 'pending') DESC, id DESC LIMIT ?1"))?;
        let rows = stmt.query_map([limit], mcp_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn pending_mcp_count(&self) -> Result<u32> {
        Ok(self.conn().query_row("SELECT COUNT(*) FROM mcp_requests WHERE state = 'pending'", [], |r| r.get(0))?)
    }

    /// 승인 대기 중인 요청을 집는다(한 번만 집힌다): 대기 중이었으면 `state`로 바꾸고 true.
    pub fn decide_mcp_request(&self, id: i64, state: &str, note: &str, now: i64) -> Result<bool> {
        let changed = self.conn().execute(
            "UPDATE mcp_requests SET state = ?2, note = ?3, decided = ?4 WHERE id = ?1 AND state = 'pending'",
            params![id, state, note, now],
        )?;
        Ok(changed == 1)
    }

    /// 승인해 실행한 결과를 적는다.
    pub fn finish_mcp_request(&self, id: i64, state: &str, note: &str) -> Result<()> {
        self.conn().execute("UPDATE mcp_requests SET state = ?2, note = ?3 WHERE id = ?1", params![id, state, note])?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_outbox(&self, account_id: AccountId, send_at: i64, subject: &str, recipients: &str, input_json: &str, draft_json: &str, now: i64) -> Result<i64> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO outbox (account_id, send_at, subject, recipients, input_json, draft_json, created) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![account_id, send_at, subject, recipients, input_json, draft_json, now],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn list_outbox(&self) -> Result<Vec<OutboxItem>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, account_id, send_at, state, error, subject, recipients FROM outbox ORDER BY send_at, id")?;
        let rows = stmt.query_map([], |r| {
            Ok(OutboxItem { id: r.get(0)?, account_id: r.get(1)?, send_at: r.get(2)?, state: r.get(3)?, error: r.get(4)?, subject: r.get(5)?, recipients: r.get(6)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 보낼 때가 된 메일을 꺼내며 "보내는 중"으로 적는다(두 번 나가지 않게). (번호, 보낼 내용)
    pub fn take_due_outbox(&self, now: i64) -> Result<Vec<(i64, String)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, input_json FROM outbox WHERE state = 'waiting' AND send_at <= ?1 ORDER BY send_at, id")?;
        let rows = stmt.query_map([now], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
        drop(stmt);
        for (id, _) in &rows {
            conn.execute("UPDATE outbox SET state = 'sending' WHERE id = ?1", [id])?;
        }
        Ok(rows)
    }

    /// 지금 바로 보내도록 내놓는다(실패했거나 때를 놓친 메일을 사용자가 "지금 보내기").
    pub fn release_outbox(&self, id: i64, now: i64) -> Result<()> {
        self.conn().execute("UPDATE outbox SET state = 'waiting', error = '', send_at = ?2 WHERE id = ?1 AND state IN ('failed', 'held', 'waiting')", params![id, now])?;
        Ok(())
    }

    pub fn fail_outbox(&self, id: i64, error: &str) -> Result<()> {
        self.conn().execute("UPDATE outbox SET state = 'failed', error = ?2 WHERE id = ?1", params![id, error])?;
        Ok(())
    }

    /// 보낼 편지함에서 뺀다. 아직 나가지 않은(보내는 중이 아닌) 메일만 뺄 수 있고, 뺐으면 쓰던 내용을 돌려준다.
    pub fn remove_outbox(&self, id: i64) -> Result<Option<String>> {
        let conn = self.conn();
        let draft: Option<String> =
            conn.query_row("SELECT draft_json FROM outbox WHERE id = ?1 AND state != 'sending'", [id], |r| r.get(0)).optional()?;
        if draft.is_some() {
            conn.execute("DELETE FROM outbox WHERE id = ?1 AND state != 'sending'", [id])?;
        }
        Ok(draft)
    }

    /// 보낸 메일을 지운다.
    pub fn finish_outbox(&self, id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM outbox WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 앱이 꺼져 있던 동안 때를 놓친 메일은 혼자 보내지 않고 붙들어 둔다(다시 켰을 때 물어본다).
    pub fn hold_overdue_outbox(&self, now: i64) -> Result<u32> {
        let n = self.conn().execute("UPDATE outbox SET state = 'held' WHERE state = 'sending' OR (state = 'waiting' AND send_at <= ?1)", [now])?;
        Ok(n as u32)
    }

    // ───────── 비밀번호 보관함 (값은 Keychain에 있다) ─────────

    pub fn list_vault_keys(&self) -> Result<Vec<VaultKey>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, label, note FROM vault_keys ORDER BY label COLLATE NOCASE")?;
        let rows = stmt.query_map([], |r| Ok(VaultKey { id: r.get(0)?, label: r.get(1)?, note: r.get(2)? }))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn add_vault_key(&self, label: &str, note: &str) -> Result<VaultKey> {
        let conn = self.conn();
        let label = label.trim();
        let taken: Option<i64> =
            conn.query_row("SELECT id FROM vault_keys WHERE label = ?1", [label], |r| r.get(0)).optional()?;
        if taken.is_some() {
            return Err(StoreError::Duplicate("이름"));
        }
        conn.execute("INSERT INTO vault_keys (label, note) VALUES (?1, ?2)", params![label, note.trim()])?;
        Ok(VaultKey { id: conn.last_insert_rowid(), label: label.to_string(), note: note.trim().to_string() })
    }

    pub fn delete_vault_key(&self, id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM vault_keys WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 이 보낸 곳의 문서를 지난번에 연 열쇠.
    pub fn vault_rule(&self, sender: &str) -> Result<Option<i64>> {
        let conn = self.conn();
        Ok(conn.query_row("SELECT key_id FROM vault_rules WHERE sender = ?1", [sender.trim()], |r| r.get(0)).optional()?)
    }

    pub fn set_vault_rule(&self, sender: &str, key_id: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO vault_rules (sender, key_id) VALUES (?1, ?2)
             ON CONFLICT (sender) DO UPDATE SET key_id = excluded.key_id",
            params![sender.trim(), key_id],
        )?;
        Ok(())
    }

    /// 답장에 필요한 값: (이 메일의 Message-ID, 대화 묶음 키).
    pub fn message_ids(&self, id: MessageId) -> Result<Option<(Option<String>, String)>> {
        let conn = self.conn();
        Ok(conn
            .query_row("SELECT message_id_header, thread_key FROM messages WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }

    // ───────── 임시 저장 ─────────

    /// 쓰던 메일을 저장한다. `id`가 없거나 그 사이 지워졌으면 새로 만든다. 돌려주는 값은 저장된 번호.
    pub fn save_draft(
        &self,
        id: Option<i64>,
        account_id: Option<AccountId>,
        subject: &str,
        recipients: &str,
        data_json: &str,
        now: i64,
    ) -> Result<i64> {
        let conn = self.conn();
        if let Some(id) = id {
            let changed = conn.execute(
                "UPDATE drafts SET account_id = ?2, subject = ?3, recipients = ?4, data_json = ?5, updated = ?6 WHERE id = ?1",
                params![id, account_id, subject, recipients, data_json, now],
            )?;
            if changed > 0 {
                return Ok(id);
            }
        }
        conn.execute(
            "INSERT INTO drafts (account_id, subject, recipients, data_json, updated) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![account_id, subject, recipients, data_json, now],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn list_drafts(&self) -> Result<Vec<DraftInfo>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare("SELECT id, account_id, subject, recipients, updated FROM drafts ORDER BY updated DESC, id DESC")?;
        let rows = stmt.query_map([], |r| {
            Ok(DraftInfo { id: r.get(0)?, account_id: r.get(1)?, subject: r.get(2)?, recipients: r.get(3)?, updated: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_draft(&self, id: i64) -> Result<Option<String>> {
        Ok(self.conn().query_row("SELECT data_json FROM drafts WHERE id = ?1", [id], |r| r.get(0)).optional()?)
    }

    pub fn delete_draft(&self, id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM drafts WHERE id = ?1", [id])?;
        Ok(())
    }

    // ───────── 대기열 ─────────

    /// 서버에 반영하지 못한 작업을 적어 둔다.
    pub fn push_pending(&self, account_id: AccountId, folder_id: FolderId, uid: u32, action: &PendingAction) -> Result<()> {
        let (kind, arg, value) = match action {
            PendingAction::Flag { name, on } => ("flag", name.as_str(), *on),
            PendingAction::Move { dest_raw } => ("move", dest_raw.as_str(), false),
            PendingAction::Delete => ("delete", "", false),
        };
        self.conn().execute(
            "INSERT INTO pending_ops (account_id, folder_id, uid, kind, arg, value) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![account_id, folder_id, uid, kind, arg, value],
        )?;
        Ok(())
    }

    /// 계정의 밀린 작업 (적어 둔 차례대로).
    pub fn list_pending(&self, account_id: AccountId) -> Result<Vec<PendingOp>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare("SELECT id, folder_id, uid, kind, arg, value FROM pending_ops WHERE account_id = ?1 ORDER BY id")?;
        let rows = stmt.query_map([account_id], |r| {
            let kind: String = r.get(3)?;
            let arg: String = r.get(4)?;
            let action = match kind.as_str() {
                "flag" => PendingAction::Flag { name: arg, on: r.get(5)? },
                "move" => PendingAction::Move { dest_raw: arg },
                _ => PendingAction::Delete,
            };
            Ok(PendingOp { id: r.get(0)?, folder_id: r.get(1)?, uid: r.get(2)?, action })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn delete_pending(&self, id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM pending_ops WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 아직 서버에 반영하지 못한 작업 수 (모든 계정).
    pub fn pending_count(&self) -> Result<u32> {
        Ok(self.conn().query_row("SELECT COUNT(*) FROM pending_ops", [], |r| r.get(0))?)
    }

    // ───────── AI 분류 ─────────

    /// 분류에 쓸 메일 내용.
    pub fn mail_facts(&self, id: MessageId) -> Result<Option<MailFacts>> {
        let conn = self.conn();
        let row = conn
            .query_row(
                &format!(
                    "SELECT m.account_id, {MSG_KEY}, m.thread_key, m.from_name, m.from_email, m.subject,
                            COALESCE(m.body_text, m.snippet), m.date, m.seen, m.has_attachments, m.signals_json
                     FROM messages m WHERE m.id = ?1"
                ),
                [id],
                |r| {
                    let email: Option<String> = r.get(4)?;
                    Ok(MailFacts {
                        id,
                        account_id: r.get(0)?,
                        msg_key: r.get(1)?,
                        thread_key: r.get(2)?,
                        from: email.map(|email| Ok::<_, rusqlite::Error>(Address { name: r.get(3)?, email })).transpose()?,
                        subject: r.get(5)?,
                        body: r.get(6)?,
                        date: r.get(7)?,
                        seen: r.get(8)?,
                        has_attachments: r.get(9)?,
                        signals: serde_json::from_str(&r.get::<_, String>(10)?).unwrap_or_default(),
                    })
                },
            )
            .optional()?;
        Ok(row)
    }

    /// 아는 상대인가: 주소록에 있거나(내가 메일을 보낸 적 있는 주소 포함) 내가 답장한 대화다.
    pub fn is_known_sender(&self, account_id: AccountId, email: &str, thread_key: &str) -> Result<bool> {
        let conn = self.conn();
        let in_contacts: bool =
            conn.query_row("SELECT EXISTS (SELECT 1 FROM contacts WHERE email = ?1)", [email.trim()], |r| r.get(0))?;
        if in_contacts {
            return Ok(true);
        }
        Ok(conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM messages m JOIN folders f ON f.id = m.folder_id
                            WHERE m.account_id = ?1 AND f.role = 'sent' AND m.thread_key = ?2)",
            params![account_id, thread_key],
            |r| r.get(0),
        )?)
    }

    /// 분류를 저장한다. 사용자가 직접 고친 분류는 규칙·AI가 덮어쓰지 않는다.
    pub fn save_classification(&self, account_id: AccountId, msg_key: &str, c: &Classification, now: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO classifications (account_id, msg_key, category, importance, spam_score, needs_reply,
                                          summary, reason, source, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (account_id, msg_key) DO UPDATE SET
                category = excluded.category, importance = excluded.importance, spam_score = excluded.spam_score,
                needs_reply = excluded.needs_reply, summary = excluded.summary, reason = excluded.reason,
                source = excluded.source, created = excluded.created
             WHERE classifications.source <> 'user' OR excluded.source = 'user'",
            params![
                account_id,
                msg_key,
                c.category.as_str(),
                c.importance,
                c.spam_score,
                c.needs_reply,
                c.summary,
                c.reason,
                c.source.as_str(),
                now
            ],
        )?;
        Ok(())
    }

    /// 받은편지함에서 아직 분류하지 않은 메일 (최근 것부터).
    pub fn unclassified_inbox(&self, limit: u32) -> Result<Vec<MessageId>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT m.id FROM {SUMMARY_FROM}
             WHERE f.role = 'inbox' AND m.deleted = 0 AND c.category IS NULL
             ORDER BY m.date DESC LIMIT ?1"
        ))?;
        let rows = stmt.query_map([limit], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 받은편지함·보낸메일함의 최근 메일 (최근 것부터). 바뀐 중요 설정을 받아 둔 메일에 적용할 때 쓴다.
    pub fn recent_mail(&self, limit: u32) -> Result<Vec<MessageId>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT m.id FROM {SUMMARY_FROM}
             WHERE f.role IN ('inbox', 'sent') AND m.deleted = 0
             ORDER BY m.date DESC LIMIT ?1"
        ))?;
        let rows = stmt.query_map([limit], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 격리함에 있는 메일 수 (모든 계정).
    pub fn quarantine_count(&self) -> Result<u32> {
        Ok(self.conn().query_row(
            "SELECT COUNT(*) FROM messages m JOIN folders f ON f.id = m.folder_id
             WHERE f.role = 'quarantine' AND m.deleted = 0",
            [],
            |r| r.get(0),
        )?)
    }

    /// 그 역할의 폴더에서 이 메일을 찾는다 (격리한 메일을 되돌릴 때).
    pub fn find_by_key(&self, account_id: AccountId, msg_key: &str, role: FolderRole) -> Result<Option<MessageId>> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                &format!(
                    "SELECT m.id FROM messages m JOIN folders f ON f.id = m.folder_id
                     WHERE m.account_id = ?1 AND f.role = ?3 AND {MSG_KEY} = ?2 ORDER BY m.id DESC LIMIT 1"
                ),
                params![account_id, msg_key, role.as_str()],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn list_rules(&self) -> Result<Vec<AgentRule>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, pattern, kind, category FROM agent_rules ORDER BY kind, pattern COLLATE NOCASE")?;
        let rows = stmt.query_map([], |r| {
            let kind = match r.get::<_, String>(2)?.as_str() {
                "allow" => RuleKind::Allow,
                "block" => RuleKind::Block,
                _ => RuleKind::Category,
            };
            Ok(AgentRule {
                id: r.get(0)?,
                pattern: r.get(1)?,
                kind,
                category: r.get::<_, Option<String>>(3)?.and_then(|c| Category::parse(&c)),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 보낸 곳 규칙을 정한다. 같은 보낸 곳의 옛 규칙은 새것으로 바뀐다.
    pub fn save_rule(&self, pattern: &str, kind: RuleKind, category: Option<Category>, now: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO agent_rules (pattern, kind, category, created) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (pattern) DO UPDATE SET kind = excluded.kind, category = excluded.category, created = excluded.created",
            params![pattern.trim().to_lowercase(), kind.as_str(), category.map(Category::as_str), now],
        )?;
        Ok(())
    }

    pub fn delete_rule(&self, id: i64) -> Result<()> {
        self.conn().execute("DELETE FROM agent_rules WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 조치를 기록한다. `kind`는 quarantine·restore·relabel, `actor`는 agent·user.
    #[allow(clippy::too_many_arguments)]
    pub fn log_action(
        &self,
        account_id: AccountId,
        msg_key: &str,
        kind: &str,
        actor: &str,
        sender: &str,
        subject: &str,
        detail: &str,
        now: i64,
    ) -> Result<i64> {
        self.log_move(account_id, msg_key, kind, actor, sender, subject, detail, "", now)
    }

    /// 조치를 기록한다. `origin`은 옮기기 전 폴더의 서버 이름(폴더 정리를 되돌릴 때 쓴다).
    #[allow(clippy::too_many_arguments)]
    pub fn log_move(
        &self,
        account_id: AccountId,
        msg_key: &str,
        kind: &str,
        actor: &str,
        sender: &str,
        subject: &str,
        detail: &str,
        origin: &str,
        now: i64,
    ) -> Result<i64> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO agent_actions (account_id, msg_key, kind, actor, sender, subject, detail, origin, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![account_id, msg_key, kind, actor, sender, subject, detail, origin, now],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn mark_action_undone(&self, id: i64) -> Result<()> {
        self.conn().execute("UPDATE agent_actions SET undone = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    /// 이 계정의 어느 폴더에서든 이 메일을 찾는다 (폴더 정리를 되돌릴 때).
    pub fn find_anywhere(&self, account_id: AccountId, msg_key: &str) -> Result<Option<MessageId>> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                &format!("SELECT m.id FROM messages m WHERE m.account_id = ?1 AND {MSG_KEY} = ?2 ORDER BY m.id DESC LIMIT 1"),
                params![account_id, msg_key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// 서버 이름으로 폴더를 찾는다.
    pub fn folder_by_raw(&self, account_id: AccountId, raw_path: &str) -> Result<Option<Folder>> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                &format!("SELECT {FOLDER_COLS} FROM folders WHERE account_id = ?1 AND raw_path = ?2"),
                params![account_id, raw_path],
                folder_from_row,
            )
            .optional()?)
    }

    /// 조치 기록 (최근 것부터).
    pub fn list_actions(&self, limit: u32) -> Result<Vec<AgentAction>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!("SELECT {ACTION_COLS} FROM agent_actions ORDER BY id DESC LIMIT ?1"))?;
        let rows = stmt.query_map([limit], action_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_action(&self, id: i64) -> Result<Option<AgentAction>> {
        let conn = self.conn();
        Ok(conn
            .query_row(&format!("SELECT {ACTION_COLS} FROM agent_actions WHERE id = ?1"), [id], action_from_row)
            .optional()?)
    }

    /// 이 메일을 격리했던 기록을 "되돌림"으로 표시한다.
    pub fn mark_quarantine_undone(&self, account_id: AccountId, msg_key: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE agent_actions SET undone = 1 WHERE account_id = ?1 AND msg_key = ?2 AND kind = 'quarantine'",
            params![account_id, msg_key],
        )?;
        Ok(())
    }

    /// 외부 AI 사용량을 더한다. `month`는 "2026-12" 모양, `provider`는 서비스 이름(claude 등).
    pub fn add_usage(&self, month: &str, provider: &str, input_tokens: u64, output_tokens: u64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO ai_usage (month, provider, requests, input_tokens, output_tokens) VALUES (?1, ?2, 1, ?3, ?4)
             ON CONFLICT (month, provider) DO UPDATE SET requests = requests + 1,
                input_tokens = input_tokens + excluded.input_tokens,
                output_tokens = output_tokens + excluded.output_tokens",
            params![month, provider, input_tokens as i64, output_tokens as i64],
        )?;
        Ok(())
    }

    /// 그 달의 서비스별 사용량.
    pub fn usage(&self, month: &str) -> Result<Vec<(String, AiUsage)>> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT provider, requests, input_tokens, output_tokens FROM ai_usage WHERE month = ?1 ORDER BY provider")?;
        let rows = stmt.query_map([month], |r| {
            Ok((
                r.get(0)?,
                AiUsage {
                    requests: r.get::<_, i64>(1)? as u64,
                    input_tokens: r.get::<_, i64>(2)? as u64,
                    output_tokens: r.get::<_, i64>(3)? as u64,
                },
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self.conn().query_row("SELECT value FROM app_settings WHERE key = ?1", [key], |r| r.get(0)).optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// 이 계정의 메일을 외부 AI로 보내도 되는지 정한다.
    pub fn set_ai_external(&self, account_id: AccountId, allowed: bool) -> Result<()> {
        self.conn()
            .execute("UPDATE accounts SET ai_external_disabled = ?2 WHERE id = ?1", params![account_id, !allowed])?;
        Ok(())
    }

    /// 계정별 받은편지함의 안 읽은 메일 수.
    pub fn unread_counts(&self) -> Result<Vec<(AccountId, u32)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT m.account_id, COUNT(*) FROM messages m JOIN folders f ON f.id = m.folder_id
             WHERE f.role = 'inbox' AND m.seen = 0 AND m.deleted = 0 GROUP BY m.account_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

const ACCOUNT_COLS: &str = "id, label, email, display_name, username, imap_host, imap_port, \
    imap_security, smtp_host, smtp_port, smtp_security, ai_external_disabled";

fn account_from_row(r: &Row<'_>) -> rusqlite::Result<Result<Account>> {
    let security = |s: String| {
        Security::parse(&s).ok_or_else(|| StoreError::Corrupt(format!("암호화 방식 '{s}'")))
    };
    let imap_security = security(r.get(7)?);
    let smtp_security = security(r.get(10)?);
    let (imap_security, smtp_security) = match (imap_security, smtp_security) {
        (Ok(i), Ok(s)) => (i, s),
        (Err(e), _) | (_, Err(e)) => return Ok(Err(e)),
    };
    Ok(Ok(Account {
        id: r.get(0)?,
        label: r.get(1)?,
        email: r.get(2)?,
        display_name: r.get(3)?,
        username: r.get(4)?,
        imap: ServerEndpoint { host: r.get(5)?, port: r.get(6)?, security: imap_security },
        smtp: ServerEndpoint { host: r.get(8)?, port: r.get(9)?, security: smtp_security },
        ai_external_disabled: r.get(11)?,
    }))
}

const MCP_COLS: &str = "id, kind, account_id, summary, reason, payload, state, note, created, decided";

fn mcp_from_row(r: &Row<'_>) -> rusqlite::Result<McpRequest> {
    Ok(McpRequest {
        id: r.get(0)?,
        kind: r.get(1)?,
        account_id: r.get(2)?,
        summary: r.get(3)?,
        reason: r.get(4)?,
        payload: r.get(5)?,
        state: r.get(6)?,
        note: r.get(7)?,
        created: r.get(8)?,
        decided: r.get(9)?,
    })
}

const ACTION_COLS: &str = "id, account_id, msg_key, kind, actor, sender, subject, detail, created, undone, origin";

fn action_from_row(r: &Row<'_>) -> rusqlite::Result<AgentAction> {
    Ok(AgentAction {
        id: r.get(0)?,
        account_id: r.get(1)?,
        msg_key: r.get(2)?,
        kind: r.get(3)?,
        actor: r.get(4)?,
        sender: r.get(5)?,
        subject: r.get(6)?,
        detail: r.get(7)?,
        created: r.get(8)?,
        undone: r.get(9)?,
        origin: r.get(10)?,
    })
}

const FOLDER_COLS: &str = "id, account_id, path, raw_path, role, uid_validity, uid_next, pinned";

fn folder_from_row(r: &Row<'_>) -> rusqlite::Result<Folder> {
    let role = FolderRole::parse(&r.get::<_, String>(4)?);
    // 따로 정하지 않았으면 자주 쓰는 기본 폴더만 늘 보인다.
    let by_role = matches!(role, FolderRole::Inbox | FolderRole::Sent | FolderRole::Drafts | FolderRole::Spam | FolderRole::Trash);
    Ok(Folder {
        id: r.get(0)?,
        account_id: r.get(1)?,
        path: r.get(2)?,
        raw_path: r.get(3)?,
        role,
        uid_validity: r.get(5)?,
        uid_next: r.get(6)?,
        pinned: r.get::<_, Option<bool>>(7)?.unwrap_or(by_role),
    })
}

const CONTACT_COLS: &str = "id, name, email, company, title, phone, memo, auto";

fn contact_from_row(r: &Row<'_>) -> rusqlite::Result<Contact> {
    Ok(Contact {
        id: r.get(0)?,
        name: r.get(1)?,
        email: r.get(2)?,
        company: r.get(3)?,
        title: r.get(4)?,
        phone: r.get(5)?,
        memo: r.get(6)?,
        auto: r.get(7)?,
    })
}

const SUMMARY_COLS: &str = "m.id, m.account_id, m.folder_id, m.uid, m.from_name, m.from_email, \
    m.subject, m.snippet, m.date, m.has_attachments, \
    (m.seen | (m.flagged << 1) | (m.answered << 2) | (m.draft << 3) | (m.deleted << 4)), m.to_json, \
    c.category, c.importance, c.spam_score, c.needs_reply, c.summary, c.reason, c.source, f.path, f.role, z.until";

/// 폴더를 옮겨도 변하지 않는 메일의 이름: Message-ID, 없으면 받은 시각·보낸 사람·제목.
const MSG_KEY: &str = "COALESCE(m.message_id_header, m.date || '|' || COALESCE(m.from_email, '') || '|' || m.subject)";

/// [`SUMMARY_COLS`]를 읽을 때의 FROM 절 (폴더와 분류를 붙인다).
const SUMMARY_FROM: &str = "messages m JOIN folders f ON f.id = m.folder_id \
    LEFT JOIN classifications c ON c.account_id = m.account_id \
    AND c.msg_key = COALESCE(m.message_id_header, m.date || '|' || COALESCE(m.from_email, '') || '|' || m.subject) \
    LEFT JOIN snoozes z ON z.account_id = m.account_id \
    AND z.msg_key = COALESCE(m.message_id_header, m.date || '|' || COALESCE(m.from_email, '') || '|' || m.subject)";

/// 목록에서의 차례를 정하는 시각: 다시 볼 때가 된 메일은 그 시각, 나머지는 받은 시각. (?13 = 지금)
const SHOWN_AT: &str = "(CASE WHEN z.until IS NOT NULL AND z.until <= ?13 THEN z.until ELSE m.date END)";

fn classification_at(r: &Row<'_>, at: usize) -> rusqlite::Result<Option<Classification>> {
    let Some(category) = r.get::<_, Option<String>>(at)?.and_then(|c| Category::parse(&c)) else {
        return Ok(None);
    };
    Ok(Some(Classification {
        category,
        importance: r.get(at + 1)?,
        spam_score: r.get(at + 2)?,
        needs_reply: r.get(at + 3)?,
        summary: r.get(at + 4)?,
        reason: r.get(at + 5)?,
        source: ClassSource::parse(&r.get::<_, String>(at + 6)?),
    }))
}

fn summary_from_row(r: &Row<'_>) -> rusqlite::Result<MessageSummary> {
    let from_email: Option<String> = r.get(5)?;
    let bits: u8 = r.get(10)?;
    Ok(MessageSummary {
        id: r.get(0)?,
        account_id: r.get(1)?,
        folder_id: r.get(2)?,
        uid: r.get(3)?,
        from: from_email.map(|email| Ok::<_, rusqlite::Error>(Address { name: r.get(4)?, email })).transpose()?,
        to: serde_json::from_str(&r.get::<_, String>(11)?).unwrap_or_default(),
        subject: r.get(6)?,
        snippet: r.get(7)?,
        date: r.get(8)?,
        has_attachments: r.get(9)?,
        flags: Flags {
            seen: bits & 1 != 0,
            flagged: bits & 2 != 0,
            answered: bits & 4 != 0,
            draft: bits & 8 != 0,
            deleted: bits & 16 != 0,
        },
        classification: classification_at(r, 12)?,
        folder_path: r.get(19)?,
        folder_role: FolderRole::parse(&r.get::<_, String>(20)?),
        snooze_until: r.get(21)?,
    })
}

fn to_json(list: &[Address]) -> String {
    serde_json::to_string(list).unwrap_or_else(|_| "[]".into())
}

fn from_json<T: serde::de::DeserializeOwned>(s: &str) -> Result<T> {
    serde_json::from_str(s).map_err(|e| StoreError::Corrupt(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_account(label: &str, email: &str) -> NewAccount {
        NewAccount {
            label: label.into(),
            email: email.into(),
            display_name: "김한결".into(),
            username: email.into(),
            imap: ServerEndpoint { host: "imap.example".into(), port: 993, security: Security::Tls },
            smtp: ServerEndpoint { host: "smtp.example".into(), port: 587, security: Security::StartTls },
        }
    }

    fn new_message(account_id: i64, folder_id: i64, uid: u32, date: i64) -> NewMessage {
        NewMessage {
            account_id,
            folder_id,
            uid,
            message_id_header: Some(format!("<{uid}@example>")),
            thread_key: format!("<{uid}@example>"),
            from: Some(Address { name: Some("박서연".into()), email: "park@example".into() }),
            to: vec![Address { name: None, email: "me@example".into() }],
            cc: vec![],
            subject: format!("제목 {uid}"),
            date,
            size: 1000,
            flags: Flags::default(),
            has_attachments: false,
            signals: Signals::default(),
        }
    }

    #[test]
    fn account_round_trip_and_duplicate_names_are_refused() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("네이버 개인", "a@naver.example")).unwrap();
        assert_eq!(store.get_account(a.id).unwrap().unwrap(), a);
        assert_eq!(a.smtp.security, Security::StartTls);

        let same_label = store.insert_account(&new_account("네이버 개인", "b@naver.example"));
        assert!(matches!(same_label, Err(StoreError::Duplicate("이름"))));
        let same_email = store.insert_account(&new_account("네이버 현장", "A@NAVER.example"));
        assert!(matches!(same_email, Err(StoreError::Duplicate("메일 주소"))));

        store.insert_account(&new_account("네이버 현장", "b@naver.example")).unwrap();
        assert_eq!(store.list_accounts().unwrap().len(), 2);
    }

    #[test]
    fn unified_inbox_lists_newest_first_across_accounts() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let b = store.insert_account(&new_account("개인", "b@example")).unwrap();
        let fa = store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        let fb = store.upsert_folder(b.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        let sent = store.upsert_folder(a.id, "보낸메일함", "Sent", FolderRole::Sent).unwrap();

        store.insert_message(&new_message(a.id, fa.id, 1, 100)).unwrap();
        store.insert_message(&new_message(b.id, fb.id, 1, 300)).unwrap();
        store.insert_message(&new_message(a.id, fa.id, 2, 200)).unwrap();
        store.insert_message(&new_message(a.id, sent.id, 1, 400)).unwrap();

        let all = store.list_messages(&ListQuery::default()).unwrap();
        assert_eq!(all.iter().map(|m| m.date).collect::<Vec<_>>(), vec![300, 200, 100]);

        let only_a = store.list_messages(&ListQuery { account_id: Some(a.id), ..Default::default() }).unwrap();
        assert_eq!(only_a.len(), 2);

        let older = store.list_messages(&ListQuery { before: Some(200), ..Default::default() }).unwrap();
        assert_eq!(older.len(), 1);
    }

    #[test]
    fn same_uid_is_not_inserted_twice() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let f = store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        assert!(store.insert_message(&new_message(a.id, f.id, 7, 1)).unwrap().is_some());
        assert!(store.insert_message(&new_message(a.id, f.id, 7, 1)).unwrap().is_none());
        assert_eq!(store.max_uid(f.id).unwrap(), Some(7));
    }

    #[test]
    fn flags_body_and_unread_counts() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let f = store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        let id1 = store.insert_message(&new_message(a.id, f.id, 1, 10)).unwrap().unwrap();
        store.insert_message(&new_message(a.id, f.id, 2, 20)).unwrap();
        assert_eq!(store.unread_counts().unwrap(), vec![(a.id, 2)]);

        store.update_flags(f.id, 1, Flags { seen: true, flagged: true, ..Default::default() }).unwrap();
        assert_eq!(store.unread_counts().unwrap(), vec![(a.id, 1)]);
        let unread = store.list_messages(&ListQuery { unread_only: true, ..Default::default() }).unwrap();
        assert_eq!(unread.len(), 1);
        assert_eq!(unread[0].uid, 2);

        assert_eq!(store.messages_missing_body(f.id, 10, 5000).unwrap().len(), 2);
        assert_eq!(store.messages_missing_body(f.id, 10, 500).unwrap().len(), 0);
        store
            .set_body(
                id1,
                &MessageBody {
                    text: Some("본문".into()),
                    html: None,
                    snippet: "본문".into(),
                    attachments: vec![AttachmentMeta { name: "청구서.pdf".into(), mime: "application/pdf".into(), size: 10 }],
                },
            )
            .unwrap();
        let full = store.get_message(id1).unwrap().unwrap();
        assert!(full.body_fetched);
        assert!(full.summary.flags.seen && full.summary.flags.flagged);
        assert!(full.summary.has_attachments);
        assert_eq!(full.attachments[0].name, "청구서.pdf");
        assert_eq!(full.to[0].email, "me@example");
        assert_eq!(store.messages_missing_body(f.id, 10, 5000).unwrap().len(), 1);
    }

    #[test]
    fn deleting_an_account_removes_its_mail() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let f = store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        store.insert_message(&new_message(a.id, f.id, 1, 10)).unwrap();
        store.delete_account(a.id).unwrap();
        assert!(store.list_messages(&ListQuery::default()).unwrap().is_empty());
        assert!(store.list_folders(a.id).unwrap().is_empty());
    }

    #[test]
    fn retain_folders_drops_folders_gone_from_server() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        store.upsert_folder(a.id, "옛 폴더", "Old", FolderRole::Other).unwrap();
        store.retain_folders(a.id, &["INBOX".to_string()]).unwrap();
        let left = store.list_folders(a.id).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].role, FolderRole::Inbox);
    }

    #[test]
    fn search_matches_subject_sender_and_body_and_treats_wildcards_literally() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let inbox = store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        let first = store.insert_message(&new_message(a.id, inbox.id, 1, 100)).unwrap().unwrap();
        store.insert_message(&new_message(a.id, inbox.id, 2, 200)).unwrap();
        store
            .set_body(first, &MessageBody { text: Some("12월 청구서 100% 확인".into()), snippet: "12월 청구서".into(), ..Default::default() })
            .unwrap();
        let find = |term: &str| {
            let q = ListQuery { search: Some(term.into()), ..Default::default() };
            store.list_messages(&q).unwrap().into_iter().map(|m| m.uid).collect::<Vec<_>>()
        };
        assert_eq!(find("제목 2"), [2]);
        assert_eq!(find("박서"), [2, 1]);
        assert_eq!(find("청구서"), [1]);
        assert_eq!(find("100%"), [1]);
        assert_eq!(find("%"), [1], "%는 아무 글자가 아니라 % 글자를 찾아야 한다");
        assert_eq!(find("  "), [2, 1], "빈 검색어는 전체");
    }

    fn contact(name: &str, email: &str) -> Contact {
        Contact { id: 0, name: name.into(), email: email.into(), company: "한빛건설".into(), title: String::new(), phone: String::new(), memo: String::new(), auto: false }
    }

    #[test]
    fn contacts_are_saved_suggested_and_learned_from_sent_mail() {
        let store = Store::open_in_memory().unwrap();
        let park = store.save_contact(&contact("박서연", "park@example")).unwrap();
        assert!(matches!(store.save_contact(&contact("다른 사람", "PARK@example")), Err(StoreError::Duplicate(_))));

        // 보낸 주소는 자동으로 기억하고, 자주 쓴 순으로 먼저 나온다.
        let lee = Address { name: Some("이도윤".into()), email: "lee@example".into() };
        store.touch_contacts(&[lee.clone(), Address { name: None, email: "park@example".into() }], 10).unwrap();
        store.touch_contacts(&[lee], 20).unwrap();
        let all = store.list_contacts().unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|c| c.email == "lee@example" && c.auto && c.name == "이도윤"));
        assert_eq!(store.suggest_addresses("example", 10).unwrap()[0].id, park.id, "직접 넣은 사람이 자동 항목보다 먼저");
        assert_eq!(store.suggest_addresses("이도", 10).unwrap()[0].email, "lee@example");
        assert_eq!(store.suggest_addresses("한빛", 10).unwrap().len(), 1);
        assert!(store.suggest_addresses(" ", 10).unwrap().is_empty());

        // 자동 항목을 직접 더하면 정식 항목이 된다.
        let promoted = store.save_contact(&contact("이도윤 과장", "lee@example")).unwrap();
        assert!(!promoted.auto);
        assert_eq!(store.list_contacts().unwrap().len(), 2);

        // 받은 메일의 보낸 사람도 후보가 된다.
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let inbox = store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        let mut m = new_message(a.id, inbox.id, 1, 100);
        m.from = Some(Address { name: Some("최가온".into()), email: "choi@example".into() });
        store.insert_message(&m).unwrap();
        assert_eq!(store.suggest_addresses("최가", 10).unwrap()[0].email, "choi@example");

        store.delete_contact(park.id).unwrap();
        assert_eq!(store.list_contacts().unwrap().len(), 1);
    }

    #[test]
    fn signatures_and_vault_keys_round_trip() {
        let store = Store::open_in_memory().unwrap();
        let s = store.save_signature(&Signature { id: 0, name: "회사".into(), data_json: "{}".into() }).unwrap();
        store.save_signature(&Signature { id: s.id, name: "회사 정식".into(), data_json: "{\"a\":1}".into() }).unwrap();
        assert_eq!(store.list_signatures().unwrap()[0].name, "회사 정식");
        store.delete_signature(s.id).unwrap();
        assert!(store.list_signatures().unwrap().is_empty());

        let key = store.add_vault_key("사업자번호 뒤 5자리", "세금계산서").unwrap();
        assert!(matches!(store.add_vault_key("사업자번호 뒤 5자리", ""), Err(StoreError::Duplicate(_))));
        store.set_vault_rule("Bill@Example", key.id).unwrap();
        assert_eq!(store.vault_rule("bill@example").unwrap(), Some(key.id));
        store.delete_vault_key(key.id).unwrap();
        assert_eq!(store.vault_rule("bill@example").unwrap(), None, "열쇠를 지우면 규칙도 지워진다");
    }

    #[test]
    fn other_folders_are_listed_by_folder_or_role() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let inbox = store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        let sent = store.upsert_folder(a.id, "보낸메일함", "Sent", FolderRole::Sent).unwrap();
        store.insert_message(&new_message(a.id, inbox.id, 1, 100)).unwrap();
        store.insert_message(&new_message(a.id, sent.id, 1, 400)).unwrap();

        let by_folder = store.list_messages(&ListQuery { folder_id: Some(sent.id), ..Default::default() }).unwrap();
        assert_eq!(by_folder.iter().map(|m| m.date).collect::<Vec<_>>(), vec![400]);
        assert_eq!(by_folder[0].to[0].email, "me@example", "보낸메일함 목록은 받는 사람을 보여 준다");
        let by_role = store.list_messages(&ListQuery { role: Some(FolderRole::Sent), ..Default::default() }).unwrap();
        assert_eq!(by_role, by_folder);
    }

    #[test]
    fn drafts_are_saved_updated_and_survive_a_removed_account() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let id = store.save_draft(None, Some(a.id), "견적", "kim@example", "{\"v\":1}", 10).unwrap();
        assert_eq!(store.save_draft(Some(id), Some(a.id), "견적 수정", "kim@example", "{\"v\":2}", 20).unwrap(), id);
        assert_eq!(store.get_draft(id).unwrap().as_deref(), Some("{\"v\":2}"));
        let list = store.list_drafts().unwrap();
        assert_eq!((list.len(), list[0].subject.as_str(), list[0].updated), (1, "견적 수정", 20));

        store.delete_account(a.id).unwrap();
        assert_eq!(store.list_drafts().unwrap()[0].account_id, None, "계정을 지워도 쓰던 메일은 남는다");

        store.delete_draft(id).unwrap();
        let again = store.save_draft(Some(id), None, "", "", "{}", 30).unwrap();
        assert_eq!(store.list_drafts().unwrap().len(), 1, "지워진 번호로 저장하면 새로 만든다 ({again})");
    }

    #[test]
    fn pending_ops_keep_their_order_and_go_with_the_folder() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let inbox = store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        store.push_pending(a.id, inbox.id, 7, &PendingAction::Flag { name: "\\Seen".into(), on: true }).unwrap();
        store.push_pending(a.id, inbox.id, 7, &PendingAction::Move { dest_raw: "Trash".into() }).unwrap();
        store.push_pending(a.id, inbox.id, 8, &PendingAction::Delete).unwrap();
        let ops = store.list_pending(a.id).unwrap();
        assert_eq!(
            ops.iter().map(|o| o.action.clone()).collect::<Vec<_>>(),
            vec![
                PendingAction::Flag { name: "\\Seen".into(), on: true },
                PendingAction::Move { dest_raw: "Trash".into() },
                PendingAction::Delete
            ]
        );
        store.delete_pending(ops[0].id).unwrap();
        assert_eq!(store.pending_count().unwrap(), 2);
        store.retain_folders(a.id, &[]).unwrap();
        assert_eq!(store.pending_count().unwrap(), 0, "폴더가 없어지면 그 폴더의 밀린 작업도 버린다");
    }

    fn label(category: Category, source: ClassSource) -> Classification {
        Classification {
            category,
            importance: 50,
            spam_score: 0,
            needs_reply: false,
            summary: String::new(),
            reason: "까닭".into(),
            source,
        }
    }

    #[test]
    fn classification_follows_the_mail_across_folders_and_user_labels_stick() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        assert!(a.ai_external_disabled, "새 계정도 외부 AI는 꺼진 채로 시작한다");
        let inbox = store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        let jail = store.upsert_folder(a.id, "AI-격리", "AI-&rKmsLA-", FolderRole::Quarantine).unwrap();
        let mut m = new_message(a.id, inbox.id, 1, 100);
        m.signals = Signals { dmarc: Some(false), list: true, ..Default::default() };
        let id = store.insert_message(&m).unwrap().unwrap();
        store.insert_message(&new_message(a.id, inbox.id, 2, 200)).unwrap();

        let facts = store.mail_facts(id).unwrap().unwrap();
        assert_eq!(facts.msg_key, "<1@example>");
        assert_eq!(facts.signals, m.signals);
        assert_eq!(store.unclassified_inbox(10).unwrap().len(), 2);

        store.save_classification(a.id, &facts.msg_key, &label(Category::Spam, ClassSource::Ai), 1).unwrap();
        assert_eq!(store.unclassified_inbox(10).unwrap().len(), 1);
        let spam = ListQuery { category: Some(Category::Spam), ..Default::default() };
        assert_eq!(store.list_messages(&spam).unwrap().len(), 1);
        assert_eq!(store.get_message(id).unwrap().unwrap().summary.classification.unwrap().category, Category::Spam);

        // 격리함으로 옮겨져 새 번호로 다시 받아져도 분류는 따라간다.
        store.remove_message(id).unwrap();
        let mut moved = new_message(a.id, jail.id, 9, 100);
        moved.message_id_header = Some("<1@example>".into());
        let moved_id = store.insert_message(&moved).unwrap().unwrap();
        assert_eq!(store.quarantine_count().unwrap(), 1);
        assert_eq!(store.find_by_key(a.id, "<1@example>", FolderRole::Quarantine).unwrap(), Some(moved_id));
        let listed = store.list_messages(&ListQuery { role: Some(FolderRole::Quarantine), ..Default::default() }).unwrap();
        assert_eq!(listed[0].classification.as_ref().unwrap().reason, "까닭");

        // 사용자가 고친 분류는 규칙·AI가 덮어쓰지 못한다.
        store.save_classification(a.id, "<1@example>", &label(Category::Normal, ClassSource::User), 2).unwrap();
        store.save_classification(a.id, "<1@example>", &label(Category::Spam, ClassSource::Ai), 3).unwrap();
        let after = store.get_message(moved_id).unwrap().unwrap().summary.classification.unwrap();
        assert_eq!((after.category, after.source), (Category::Normal, ClassSource::User));
    }

    #[test]
    fn rules_actions_usage_and_settings_round_trip() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        store.save_rule("Ad@Shop.example", RuleKind::Block, None, 1).unwrap();
        store.save_rule("@hanbit.example", RuleKind::Allow, None, 1).unwrap();
        store.save_rule("ad@shop.example", RuleKind::Category, Some(Category::Newsletter), 2).unwrap();
        let rules = store.list_rules().unwrap();
        assert_eq!(rules.len(), 2, "같은 보낸 곳의 규칙은 하나만 남는다");
        let shop = rules.iter().find(|r| r.pattern == "ad@shop.example").unwrap();
        assert_eq!((shop.kind, shop.category), (RuleKind::Category, Some(Category::Newsletter)));
        let domain = rules.iter().find(|r| r.kind == RuleKind::Allow).unwrap();
        assert!(domain.matches("Park@hanbit.example") && domain.matches("x@mail.hanbit.example"));
        assert!(!domain.matches("x@nothanbit.example"));
        store.delete_rule(shop.id).unwrap();
        assert_eq!(store.list_rules().unwrap().len(), 1);

        let action = store.log_action(a.id, "<1@example>", "quarantine", "agent", "ad@x", "제목", "까닭", 5).unwrap();
        assert!(!store.get_action(action).unwrap().unwrap().undone);
        store.mark_quarantine_undone(a.id, "<1@example>").unwrap();
        assert!(store.list_actions(10).unwrap()[0].undone);

        store.add_usage("2026-12", "claude", 1000, 200).unwrap();
        store.add_usage("2026-12", "claude", 500, 100).unwrap();
        store.add_usage("2026-12", "gemini", 7, 3).unwrap();
        assert_eq!(
            store.usage("2026-12").unwrap(),
            vec![
                ("claude".to_string(), AiUsage { requests: 2, input_tokens: 1500, output_tokens: 300 }),
                ("gemini".to_string(), AiUsage { requests: 1, input_tokens: 7, output_tokens: 3 }),
            ]
        );
        assert!(store.usage("2026-11").unwrap().is_empty());

        assert_eq!(store.setting("ai.enabled").unwrap(), None);
        store.set_setting("ai.enabled", "1").unwrap();
        store.set_setting("ai.enabled", "0").unwrap();
        assert_eq!(store.setting("ai.enabled").unwrap().as_deref(), Some("0"));

        store.set_ai_external(a.id, true).unwrap();
        assert!(!store.get_account(a.id).unwrap().unwrap().ai_external_disabled);

        // 아는 상대: 주소록에 있거나, 내가 답장한 대화.
        assert!(!store.is_known_sender(a.id, "park@example", "t1").unwrap());
        store.touch_contacts(&[Address { name: None, email: "park@example".into() }], 1).unwrap();
        assert!(store.is_known_sender(a.id, "PARK@example", "t1").unwrap());
        let sent = store.upsert_folder(a.id, "보낸메일함", "Sent", FolderRole::Sent).unwrap();
        let mut reply = new_message(a.id, sent.id, 1, 10);
        reply.thread_key = "t9".into();
        store.insert_message(&reply).unwrap();
        assert!(store.is_known_sender(a.id, "stranger@example", "t9").unwrap());
    }

    #[test]
    fn pinned_folders_survive_a_folder_refresh() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let sent = store.upsert_folder(a.id, "보낸메일함", "Sent", FolderRole::Sent).unwrap();
        let site = store.upsert_folder(a.id, "현장A", "SiteA", FolderRole::Other).unwrap();
        assert!(sent.pinned && !site.pinned, "기본 폴더만 늘 보인다");

        store.set_folder_pinned(site.id, true).unwrap();
        store.set_folder_pinned(sent.id, false).unwrap();
        // 동기화가 폴더 목록을 다시 맞춰도 고른 것은 남는다.
        let site = store.upsert_folder(a.id, "현장A", "SiteA", FolderRole::Other).unwrap();
        let sent = store.upsert_folder(a.id, "보낸메일함", "Sent", FolderRole::Sent).unwrap();
        assert!(site.pinned && !sent.pinned);
        assert_eq!(store.folder_by_raw(a.id, "SiteA").unwrap().unwrap().id, site.id);
    }

    #[test]
    fn mail_with_one_person_is_found_across_folders() {
        let store = Store::open_in_memory().unwrap();
        let a = store.insert_account(&new_account("회사", "a@example")).unwrap();
        let inbox = store.upsert_folder(a.id, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        let sent = store.upsert_folder(a.id, "보낸메일함", "Sent", FolderRole::Sent).unwrap();
        let site = store.upsert_folder(a.id, "현장A", "SiteA", FolderRole::Other).unwrap();
        let from = |email: &str| Some(Address { name: None, email: email.into() });

        store.insert_message(&new_message(a.id, inbox.id, 1, 100)).unwrap(); // park → me
        let mut other = new_message(a.id, inbox.id, 2, 200);
        other.from = from("lee@example");
        store.insert_message(&other).unwrap();
        let mut reply = new_message(a.id, sent.id, 1, 300); // me → park
        reply.from = from("me@example");
        reply.to = vec![Address { name: Some("박서연".into()), email: "Park@Example".into() }];
        store.insert_message(&reply).unwrap();
        let mut filed = new_message(a.id, site.id, 1, 400); // park, 참조로 lee
        filed.cc = vec![Address { name: None, email: "lee@example".into() }];
        store.insert_message(&filed).unwrap();

        let dates = |q: ListQuery| store.list_messages(&q).unwrap().into_iter().map(|m| m.date).collect::<Vec<_>>();
        let with = |email: &str| ListQuery { party: Some(email.into()), all_folders: true, ..Default::default() };
        assert_eq!(dates(with("park@example")), [400, 300, 100]);
        assert_eq!(dates(with("lee@example")), [400, 200]);
        assert_eq!(dates(ListQuery { sender: Some("PARK@example".into()), ..Default::default() }), [100], "보낸 사람으로만, 지금 메일함에서");

        // 전체 검색은 모든 폴더에서 찾고, 어느 폴더의 메일인지 알려 준다.
        let everywhere = store.list_messages(&ListQuery { search: Some("박서연".into()), all_folders: true, ..Default::default() }).unwrap();
        assert_eq!(everywhere.iter().map(|m| m.folder_path.as_str()).collect::<Vec<_>>(), ["현장A", "보낸메일함", "INBOX"]);
        assert_eq!(everywhere[1].folder_role, FolderRole::Sent);
        // 받는 사람 이름·주소로도 찾지만, 저장 모양(JSON)의 낱말이 걸리지는 않는다.
        assert_eq!(dates(ListQuery { search: Some("me@exam".into()), folder_id: Some(inbox.id), ..Default::default() }), [200, 100]);
        assert!(dates(ListQuery { search: Some("email".into()), all_folders: true, ..Default::default() }).is_empty());

        assert_eq!(store.sender_folders(a.id, "park@example").unwrap(), vec![(site.id, 1)]);
        assert_eq!(store.unread_in_folder(inbox.id).unwrap().len(), 2);
    }

    #[test]
    fn a_v4_store_keeps_its_usage_and_action_log() {
        let dir = std::env::temp_dir().join(format!("pjt-email-store-v4-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mail.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            for (version, sql) in [(1, crate::SCHEMA_SQL), (2, crate::SCHEMA_V2_SQL), (3, crate::SCHEMA_V3_SQL), (4, crate::SCHEMA_V4_SQL)] {
                conn.execute_batch(sql).unwrap();
                conn.pragma_update(None, "user_version", version).unwrap();
            }
            conn.execute_batch(
                "INSERT INTO accounts (label, email, username, imap_host, imap_port, imap_security, smtp_host, smtp_port, smtp_security)
                     VALUES ('회사', 'a@example', 'a', 'h', 993, 'tls', 'h', 465, 'tls');
                 INSERT INTO folders (account_id, path, raw_path, role) VALUES (1, '현장A', 'SiteA', 'other');
                 INSERT INTO ai_usage (month, requests, input_tokens, output_tokens) VALUES ('2026-12', 3, 900, 90);
                 INSERT INTO agent_actions (account_id, msg_key, kind, actor, created) VALUES (1, '<1@example>', 'quarantine', 'agent', 5);",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.usage("2026-12").unwrap(), vec![("claude".to_string(), AiUsage { requests: 3, input_tokens: 900, output_tokens: 90 })]);
        let actions = store.list_actions(10).unwrap();
        assert_eq!((actions.len(), actions[0].kind.as_str(), actions[0].origin.as_str()), (1, "quarantine", ""));
        store.log_move(1, "<2@example>", "organize", "user", "", "", "현장A", "INBOX", 6).unwrap();
        assert_eq!(store.list_actions(10).unwrap()[0].origin, "INBOX");
        assert!(!store.list_folders(1).unwrap()[0].pinned);
        drop(store); // Windows에서는 열려 있는 파일을 지울 수 없다.
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_request_from_chat_waits_and_is_decided_only_once() {
        let store = Store::open_in_memory().unwrap();
        let account = store.insert_account(&new_account("회사", "a@example.com")).unwrap();
        let id = store.push_mcp_request("trash", account.id, "메일 2통을 휴지통으로", "광고", "{\"ids\":[1,2]}", 100).unwrap();
        assert_eq!(store.pending_mcp_count().unwrap(), 1);
        let got = store.get_mcp_request(id).unwrap().unwrap();
        assert_eq!((got.state.as_str(), got.kind.as_str(), got.decided), ("pending", "trash", None));
        // 승인은 한 번만 집힌다(두 번 실행되지 않는다).
        assert!(store.decide_mcp_request(id, "done", "", 200).unwrap());
        assert!(!store.decide_mcp_request(id, "rejected", "", 300).unwrap());
        store.finish_mcp_request(id, "failed", "연결 안 됨").unwrap();
        let got = store.get_mcp_request(id).unwrap().unwrap();
        assert_eq!((got.state.as_str(), got.note.as_str(), got.decided), ("failed", "연결 안 됨", Some(200)));
        assert_eq!(store.pending_mcp_count().unwrap(), 0);
        // 대기 중인 것이 목록 맨 앞에 온다.
        let later = store.push_mcp_request("send", account.id, "메일 보내기", "", "{}", 400).unwrap();
        assert_eq!(store.list_mcp_requests(10).unwrap().iter().map(|r| r.id).collect::<Vec<_>>(), vec![later, id]);
        // 모르는 종류는 들어가지 않는다.
        assert!(store.push_mcp_request("purge", account.id, "", "", "{}", 1).is_err());
    }

    #[test]
    fn a_v1_store_is_upgraded_in_place() {
        let dir = std::env::temp_dir().join(format!("pjt-email-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mail.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(crate::SCHEMA_SQL).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute("INSERT INTO accounts (label, email, username, imap_host, imap_port, imap_security, smtp_host, smtp_port, smtp_security) VALUES ('회사', 'a@example', 'a', 'h', 993, 'tls', 'h', 465, 'tls')", []).unwrap();
        }
        let store = Store::open(&path).unwrap();
        let accounts = store.list_accounts().unwrap();
        assert_eq!(accounts.len(), 1, "있던 계정은 그대로");
        assert!(accounts[0].ai_external_disabled, "외부 AI로 보내기는 직접 켜기 전까지 꺼져 있다");
        assert!(store.list_rules().unwrap().is_empty());
        assert!(store.list_contacts().unwrap().is_empty());
        assert!(store.list_drafts().unwrap().is_empty());
        drop(store);
        Store::open(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn snoozed_mail_hides_until_its_time_and_then_returns_to_the_top() {
        let store = Store::open_in_memory().unwrap();
        let account = store.insert_account(&new_account("회사", "a@example")).unwrap().id;
        let inbox = store.upsert_folder(account, "INBOX", "INBOX", FolderRole::Inbox).unwrap();
        // 받은 지 오래된 메일일수록 번호가 작다. 1번을 미룬다.
        let ids: Vec<MessageId> = (1..=3).map(|n| store.insert_message(&new_message(account, inbox.id, n, 1000 + i64::from(n))).unwrap().unwrap()).collect();
        let key = store.mail_facts(ids[0]).unwrap().unwrap().msg_key;
        let t0 = 1_800_000_000;
        store.set_snooze(account, &key, t0 + 3600).unwrap();
        let list = |now: i64, snoozed: bool| {
            store.list_messages(&ListQuery { now, snoozed, ..Default::default() }).unwrap().into_iter().map(|m| m.id).collect::<Vec<_>>()
        };
        // 때가 되기 전: 받은편지함에서 빠지고 "다시 볼 메일"에만 있다.
        assert!(!list(t0, false).contains(&ids[0]) && list(t0, false).len() == 2);
        assert_eq!(list(t0, true), vec![ids[0]]);
        assert_eq!(store.snoozed_count(t0).unwrap(), 1);
        assert!(store.take_due_snoozes(t0).unwrap().is_empty());
        // 때가 되면: 맨 위로 올라오고 한 번만 알린다.
        let later = t0 + 3601;
        assert_eq!(list(later, false)[0], ids[0]);
        assert!(list(later, true).is_empty());
        let due = store.take_due_snoozes(later).unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0], (account, "박서연".to_string(), "제목 1".to_string()));
        assert!(store.take_due_snoozes(later).unwrap().is_empty());
        // 지금 시각을 주지 않는 조회(내부 용도)는 숨기지 않는다. 전체 검색도 숨기지 않는다.
        assert_eq!(list(0, false).len(), 3);
        assert_eq!(store.list_messages(&ListQuery { now: t0, all_folders: true, ..Default::default() }).unwrap().len(), 3);
        store.clear_snooze(account, &key).unwrap();
        assert_eq!(list(t0, false).len(), 3);
        assert_eq!(store.get_message(ids[0]).unwrap().unwrap().summary.snooze_until, None);
    }

    #[test]
    fn outbox_mail_goes_out_once_and_can_be_cancelled_before_that() {
        let store = Store::open_in_memory().unwrap();
        let account = store.insert_account(&new_account("회사", "a@example")).unwrap().id;
        let a = store.push_outbox(account, 100, "첫째", "a@x", "{\"n\":1}", "{\"d\":1}", 90).unwrap();
        let b = store.push_outbox(account, 200, "둘째", "b@x", "{\"n\":2}", "{\"d\":2}", 90).unwrap();
        assert!(store.take_due_outbox(99).unwrap().is_empty());
        // 취소하면 나가지 않고 쓰던 내용이 돌아온다.
        assert_eq!(store.remove_outbox(b).unwrap().as_deref(), Some("{\"d\":2}"));
        assert_eq!(store.take_due_outbox(1000).unwrap(), vec![(a, "{\"n\":1}".to_string())]);
        // 한 번 꺼낸 메일은 다시 꺼내지지 않고, 보내는 중에는 취소할 수 없다.
        assert!(store.take_due_outbox(1000).unwrap().is_empty());
        assert_eq!(store.remove_outbox(a).unwrap(), None);
        store.fail_outbox(a, "연결 안 됨").unwrap();
        assert_eq!(store.list_outbox().unwrap()[0].state, "failed");
        store.release_outbox(a, 1000).unwrap();
        assert_eq!(store.take_due_outbox(1000).unwrap().len(), 1);
        store.finish_outbox(a).unwrap();
        assert!(store.list_outbox().unwrap().is_empty());
        // 앱이 꺼져 있어 때를 놓친 메일은 붙들어 둔다.
        let c = store.push_outbox(account, 300, "셋째", "c@x", "{}", "", 90).unwrap();
        assert_eq!(store.hold_overdue_outbox(5000).unwrap(), 1);
        assert!(store.take_due_outbox(5000).unwrap().is_empty());
        assert_eq!(store.list_outbox().unwrap()[0].id, c);
    }

    #[test]
    fn templates_round_trip() {
        let store = Store::open_in_memory().unwrap();
        let saved = store.save_template(&Template { id: 0, name: " 견적 회신 ".into(), html: "<p>안녕하세요</p>".into() }, 1).unwrap();
        assert_eq!(saved.name, "견적 회신");
        store.save_template(&Template { id: saved.id, name: "견적 회신".into(), html: "<p>고침</p>".into() }, 2).unwrap();
        assert_eq!(store.list_templates().unwrap(), vec![Template { id: saved.id, name: "견적 회신".into(), html: "<p>고침</p>".into() }]);
        store.delete_template(saved.id).unwrap();
        assert!(store.list_templates().unwrap().is_empty());
    }
}

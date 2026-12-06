//! 가짜 IMAP 서버(평문 TCP)를 띄워 동기화 흐름을 처음부터 끝까지 확인한다.

use std::sync::{Arc, Mutex};

use async_imap::{Client, Session};
use mail_core::model::{Account, FolderRole, ListQuery, NewAccount, Security, ServerEndpoint};
use mail_core::store::Store;
use mail_sync::imap::{self, SyncOptions};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

// ───────── 가짜 서버 ─────────

#[derive(Clone)]
struct Mail {
    uid: u32,
    flags: Vec<&'static str>,
    raw: Vec<u8>,
}

struct Mailbox {
    uid_validity: u32,
    mails: Vec<Mail>,
    /// 휴지통으로 옮겨진 메일
    trash: Vec<Mail>,
    /// CREATE로 만들어진 폴더 (서버 이름 그대로)
    created: Vec<String>,
    /// 받은 명령 (STORE·COPY·MOVE·EXPUNGE만)
    commands: Vec<String>,
}

type Shared = Arc<Mutex<Mailbox>>;

fn mail(uid: u32, subject: &str, body: &str, flags: &[&'static str]) -> Mail {
    let raw = format!(
        "From: Sender {uid} <s{uid}@example.com>\r\nTo: me@example.com\r\nSubject: {subject}\r\n\
Date: Sun, 6 Dec 2026 10:{:02}:00 +0900\r\nMessage-ID: <m{uid}@example.com>\r\n\
MIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\n{body}\r\n",
        uid % 60
    );
    Mail { uid, flags: flags.to_vec(), raw: raw.into_bytes() }
}

/// "1:3,5", "7:*" 같은 집합에 드는지. `*`는 가장 큰 값이고, 범위는 뒤집혀도 된다(IMAP 규칙).
fn in_set(set: &str, n: u32, max: u32) -> bool {
    let value = |s: &str| if s == "*" { max } else { s.parse().unwrap() };
    set.split(',').any(|part| match part.split_once(':') {
        Some((a, b)) => {
            let (a, b) = (value(a), value(b));
            (a.min(b)..=a.max(b)).contains(&n)
        }
        None => value(part) == n,
    })
}

async fn serve(listener: TcpListener, shared: Shared) {
    loop {
        let Ok((socket, _)) = listener.accept().await else { return };
        tokio::spawn(handle(socket, shared.clone()));
    }
}

async fn handle(socket: TcpStream, shared: Shared) {
    let (read, mut write) = socket.into_split();
    let mut lines = BufReader::new(read).lines();
    write.write_all(b"* OK fake imap ready\r\n").await.unwrap();
    while let Ok(Some(line)) = lines.next_line().await {
        let mut words = line.splitn(2, ' ');
        let tag = words.next().unwrap().to_string();
        let rest = words.next().unwrap_or("").to_string();
        let upper = rest.to_ascii_uppercase();
        let mut out: Vec<u8> = Vec::new();
        let ok = |out: &mut Vec<u8>, text: &str| out.extend(format!("{tag} OK {text}\r\n").bytes());

        if upper.starts_with("LOGIN") {
            if rest.contains("wrong") {
                out.extend(format!("{tag} NO [AUTHENTICATIONFAILED] bad password\r\n").bytes());
            } else {
                ok(&mut out, "logged in");
            }
        } else if upper.starts_with("CAPABILITY") {
            out.extend(b"* CAPABILITY IMAP4rev1\r\n");
            ok(&mut out, "done");
        } else if upper.starts_with("LIST") {
            out.extend(b"* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n");
            out.extend(b"* LIST (\\HasNoChildren \\Sent) \"/\" \"Sent Messages\"\r\n");
            // "임시보관함"을 modified UTF-7로 적은 이름
            out.extend(b"* LIST (\\HasNoChildren) \"/\" \"&x4TC3Lz0rQDVaA-\"\r\n");
            out.extend(b"* LIST (\\Noselect \\HasChildren) \"/\" \"[Gmail]\"\r\n");
            for name in &shared.lock().unwrap().created {
                out.extend(format!("* LIST (\\HasNoChildren) \"/\" \"{name}\"\r\n").bytes());
            }
            ok(&mut out, "done");
        } else if upper.starts_with("CREATE") {
            let name = rest[7..].trim_matches('"').to_string();
            let mut mb = shared.lock().unwrap();
            if mb.created.contains(&name) {
                out.extend(format!("{tag} NO already exists\r\n").bytes());
            } else {
                mb.created.push(name);
                ok(&mut out, "created");
            }
        } else if upper.starts_with("SUBSCRIBE") {
            ok(&mut out, "subscribed");
        } else if upper.starts_with("SELECT") {
            let mb = shared.lock().unwrap();
            let next = mb.mails.iter().map(|m| m.uid).max().unwrap_or(0) + 1;
            out.extend(format!("* {} EXISTS\r\n* 0 RECENT\r\n", mb.mails.len()).bytes());
            out.extend(b"* FLAGS (\\Answered \\Flagged \\Deleted \\Seen \\Draft)\r\n");
            out.extend(format!("* OK [UIDVALIDITY {}] ok\r\n* OK [UIDNEXT {next}] ok\r\n", mb.uid_validity).bytes());
            out.extend(format!("{tag} OK [READ-WRITE] selected\r\n").bytes());
        } else if upper.starts_with("UID FETCH") || upper.starts_with("FETCH") {
            let by_uid = upper.starts_with("UID");
            let args = if by_uid { &rest[10..] } else { &rest[6..] };
            let (set, query) = args.split_once(' ').unwrap();
            let mb = shared.lock().unwrap();
            let max_uid = mb.mails.iter().map(|m| m.uid).max().unwrap_or(0);
            for (i, m) in mb.mails.iter().enumerate() {
                let seq = i as u32 + 1;
                let hit = if by_uid { in_set(set, m.uid, max_uid) } else { in_set(set, seq, mb.mails.len() as u32) };
                if !hit {
                    continue;
                }
                out.extend(format!("* {seq} FETCH (UID {} FLAGS ({})", m.uid, m.flags.join(" ")).bytes());
                if query.contains("INTERNALDATE") {
                    out.extend(format!(" INTERNALDATE \"06-Dec-2026 10:00:00 +0900\" RFC822.SIZE {}", m.raw.len()).bytes());
                }
                if query.contains("BODY.PEEK[HEADER]") {
                    let end = m.raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    out.extend(format!(" BODY[HEADER] {{{end}}}\r\n").bytes());
                    out.extend(&m.raw[..end]);
                } else if query.contains("BODY.PEEK[]") {
                    out.extend(format!(" BODY[] {{{}}}\r\n", m.raw.len()).bytes());
                    out.extend(&m.raw);
                }
                out.extend(b")\r\n");
            }
            ok(&mut out, "fetch done");
        } else if upper.starts_with("UID STORE") {
            let mut parts = rest[10..].splitn(3, ' ');
            let set = parts.next().unwrap().to_string();
            let add = parts.next().unwrap().starts_with('+');
            let flag = ["\\Seen", "\\Flagged", "\\Answered", "\\Deleted"]
                .into_iter()
                .find(|f| parts.clone().next().unwrap().contains(f))
                .unwrap();
            let mut mb = shared.lock().unwrap();
            mb.commands.push(rest.clone());
            let max_uid = mb.mails.iter().map(|m| m.uid).max().unwrap_or(0);
            for (i, m) in mb.mails.iter_mut().enumerate().filter(|(_, m)| in_set(&set, m.uid, max_uid)) {
                m.flags.retain(|f| *f != flag);
                if add {
                    m.flags.push(flag);
                }
                out.extend(format!("* {} FETCH (UID {} FLAGS ({}))\r\n", i + 1, m.uid, m.flags.join(" ")).bytes());
            }
            ok(&mut out, "store done");
        } else if upper.starts_with("UID COPY") || upper.starts_with("UID MOVE") {
            let set = rest[9..].split(' ').next().unwrap().to_string();
            let mut mb = shared.lock().unwrap();
            mb.commands.push(rest.clone());
            let max_uid = mb.mails.iter().map(|m| m.uid).max().unwrap_or(0);
            let found: Vec<Mail> = mb.mails.iter().filter(|m| in_set(&set, m.uid, max_uid)).cloned().collect();
            mb.trash.extend(found);
            if upper.starts_with("UID MOVE") {
                mb.mails.retain(|m| !in_set(&set, m.uid, max_uid));
            }
            ok(&mut out, "done");
        } else if upper.starts_with("EXPUNGE") {
            let mut mb = shared.lock().unwrap();
            mb.commands.push(rest.clone());
            while let Some(i) = mb.mails.iter().position(|m| m.flags.contains(&"\\Deleted")) {
                mb.mails.remove(i);
                out.extend(format!("* {} EXPUNGE\r\n", i + 1).bytes());
            }
            ok(&mut out, "expunged");
        } else if upper.starts_with("LOGOUT") {
            out.extend(b"* BYE bye\r\n");
            ok(&mut out, "bye");
            write.write_all(&out).await.ok();
            return;
        } else {
            out.extend(format!("{tag} BAD unknown command\r\n").bytes());
        }
        if write.write_all(&out).await.is_err() {
            return;
        }
    }
}

// ───────── 테스트 준비 ─────────

struct Fixture {
    server: Shared,
    port: u16,
    store: Store,
    account: Account,
}

async fn fixture(mails: Vec<Mail>) -> Fixture {
    let server = Arc::new(Mutex::new(Mailbox { uid_validity: 1, mails, trash: Vec::new(), created: Vec::new(), commands: Vec::new() }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(serve(listener, server.clone()));

    let store = Store::open_in_memory().unwrap();
    let endpoint = ServerEndpoint { host: "127.0.0.1".into(), port, security: Security::Tls };
    let account = store
        .insert_account(&NewAccount {
            label: "테스트".into(),
            email: "me@example.com".into(),
            display_name: "나".into(),
            username: "me@example.com".into(),
            imap: endpoint.clone(),
            smtp: endpoint,
        })
        .unwrap();
    Fixture { server, port, store, account }
}

impl Fixture {
    async fn session(&self) -> Session<TcpStream> {
        let tcp = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        let mut client = Client::new(tcp);
        client.read_response().await.unwrap();
        client.login("me@example.com", "secret").await.map_err(|(e, _)| e).unwrap()
    }

    /// 실제 동기화 루프와 같은 순서: 폴더 목록 → 받은편지함 동기화.
    async fn sync(&self, session: &mut Session<TcpStream>, opts: SyncOptions) -> imap::SyncOutcome {
        let folders = imap::refresh_folders(session, &self.store, self.account.id).await.unwrap();
        let inbox = folders.iter().find(|f| f.role == FolderRole::Inbox).unwrap();
        imap::sync_folder(session, &self.store, &self.account, inbox, opts).await.unwrap()
    }

    fn subjects(&self) -> Vec<String> {
        let q = ListQuery { limit: 100, ..Default::default() };
        self.store.list_messages(&q).unwrap().into_iter().map(|m| m.subject).collect()
    }
}

// ───────── 테스트 ─────────

#[tokio::test]
async fn initial_sync_lists_folders_and_recent_mail() {
    let fx = fixture(vec![
        mail(1, "old", "first body", &["\\Seen"]),
        mail(2, "=?UTF-8?B?6rKs7KCB7ISc?=", "견적서 보냅니다", &[]),
        mail(5, "newest", "third body", &["\\Flagged"]),
    ])
    .await;
    let mut session = fx.session().await;
    // 최근 2통만 받도록 창을 줄인다.
    let opts = SyncOptions { initial_window: 2, ..Default::default() };
    let outcome = fx.sync(&mut session, opts).await;

    assert_eq!(outcome.new_messages.len(), 2);
    assert_eq!(outcome.bodies_fetched, 2);
    // 최신이 위
    assert_eq!(fx.subjects(), ["newest", "견적서"]);

    let folders = fx.store.list_folders(fx.account.id).unwrap();
    let role = |name: &str| folders.iter().find(|f| f.path == name).map(|f| f.role);
    assert_eq!(folders.len(), 3, "\\Noselect 폴더는 빠져야 한다");
    assert_eq!(role("Sent Messages"), Some(FolderRole::Sent));
    assert_eq!(role("임시보관함"), Some(FolderRole::Drafts));

    let list = fx.store.list_messages(&ListQuery { limit: 10, ..Default::default() }).unwrap();
    assert!(list[0].flags.flagged && !list[0].flags.seen);
    assert_eq!(list[1].snippet, "견적서 보냅니다");
    assert_eq!(list[1].from.as_ref().unwrap().email, "s2@example.com");
    let full = fx.store.get_message(list[1].id).unwrap().unwrap();
    assert!(full.body_fetched);
    assert!(full.body_html.is_none());
}

#[tokio::test]
async fn second_sync_without_changes_reports_nothing() {
    let fx = fixture(vec![mail(1, "a", "x", &[]), mail(2, "b", "y", &[])]).await;
    let mut session = fx.session().await;
    fx.sync(&mut session, SyncOptions::default()).await;
    let outcome = fx.sync(&mut session, SyncOptions::default()).await;
    assert!(outcome.is_empty(), "{outcome:?}");
    assert_eq!(fx.subjects().len(), 2);
}

#[tokio::test]
async fn incremental_sync_picks_up_new_mail_flag_changes_and_deletions() {
    let fx = fixture(vec![mail(1, "one", "x", &[]), mail(2, "two", "y", &[]), mail(3, "three", "z", &[])]).await;
    let mut session = fx.session().await;
    fx.sync(&mut session, SyncOptions::default()).await;

    {
        let mut mb = fx.server.lock().unwrap();
        mb.mails.retain(|m| m.uid != 1); // 다른 기기에서 지움
        mb.mails[0].flags.push("\\Seen"); // 다른 기기에서 읽음 (uid 2)
        mb.mails.push(mail(4, "four", "new body", &[])); // 새 메일
    }
    let outcome = fx.sync(&mut session, SyncOptions::default()).await;

    assert_eq!(outcome.new_messages.len(), 1);
    assert_eq!(outcome.removed, 1);
    assert_eq!(outcome.flags_changed, 1);
    assert_eq!(outcome.bodies_fetched, 1);
    assert_eq!(fx.subjects(), ["four", "three", "two"]);
    let unread = ListQuery { unread_only: true, limit: 10, ..Default::default() };
    assert_eq!(fx.store.list_messages(&unread).unwrap().len(), 2);
    assert_eq!(fx.store.unread_counts().unwrap(), [(fx.account.id, 2)]);
}

#[tokio::test]
async fn uid_validity_change_discards_the_cache() {
    let fx = fixture(vec![mail(1, "one", "x", &[]), mail(2, "two", "y", &[])]).await;
    let mut session = fx.session().await;
    fx.sync(&mut session, SyncOptions::default()).await;

    {
        let mut mb = fx.server.lock().unwrap();
        mb.uid_validity = 2;
        mb.mails = vec![mail(1, "renumbered", "x", &[])];
    }
    let outcome = fx.sync(&mut session, SyncOptions::default()).await;
    assert_eq!(outcome.removed, 2);
    assert_eq!(outcome.new_messages.len(), 1);
    assert_eq!(fx.subjects(), ["renumbered"]);
}

#[tokio::test]
async fn emptied_mailbox_clears_local_mail() {
    let fx = fixture(vec![mail(1, "one", "x", &[])]).await;
    let mut session = fx.session().await;
    fx.sync(&mut session, SyncOptions::default()).await;
    fx.server.lock().unwrap().mails.clear();
    let outcome = fx.sync(&mut session, SyncOptions::default()).await;
    assert_eq!(outcome.removed, 1);
    assert!(fx.subjects().is_empty());
}

#[tokio::test]
async fn large_mail_body_is_fetched_on_demand_and_marked_seen() {
    let fx = fixture(vec![mail(7, "big", "only when opened", &[])]).await;
    let mut session = fx.session().await;
    // 본문을 미리 받지 않도록 한도를 0으로.
    let opts = SyncOptions { prefetch_max_size: 0, ..Default::default() };
    let outcome = fx.sync(&mut session, opts).await;
    assert_eq!(outcome.bodies_fetched, 0);
    let id = outcome.new_messages[0];
    assert!(!fx.store.get_message(id).unwrap().unwrap().body_fetched);

    // 메일을 열 때 하는 일 (INBOX는 이미 SELECT 되어 있다).
    assert_eq!(imap::fetch_bodies(&mut session, &fx.store, &[(id, 7)]).await.unwrap(), 1);
    imap::mark_seen(&mut session, 7).await.unwrap();

    let full = fx.store.get_message(id).unwrap().unwrap();
    assert_eq!(full.body_text.as_deref().map(str::trim), Some("only when opened"));
    assert!(fx.server.lock().unwrap().mails[0].flags.contains(&"\\Seen"));
    // 다음 동기화가 서버의 읽음 표시를 가져온다.
    let outcome = fx.sync(&mut session, opts).await;
    assert_eq!(outcome.flags_changed, 1);
}

#[tokio::test]
async fn wrong_password_is_reported_as_login_failure() {
    let fx = fixture(vec![]).await;
    let tcp = TcpStream::connect(("127.0.0.1", fx.port)).await.unwrap();
    let mut client = Client::new(tcp);
    client.read_response().await.unwrap();
    assert!(client.login("me@example.com", "wrong").await.is_err());
}

#[tokio::test]
async fn flags_can_be_set_and_cleared_on_the_server() {
    let fx = fixture(vec![mail(3, "one", "x", &["\\Seen"])]).await;
    let mut session = fx.session().await;
    fx.sync(&mut session, SyncOptions::default()).await;
    imap::store_flag(&mut session, 3, "\\Flagged", true).await.unwrap();
    imap::store_flag(&mut session, 3, "\\Seen", false).await.unwrap();
    assert_eq!(fx.server.lock().unwrap().mails[0].flags, ["\\Flagged"]);
    assert_eq!(imap::fetch_raw(&mut session, 3).await.unwrap().unwrap(), fx.server.lock().unwrap().mails[0].raw);
    assert!(imap::fetch_raw(&mut session, 99).await.unwrap().is_none());
}

#[tokio::test]
async fn trashing_moves_only_that_mail_with_or_without_move_support() {
    for can_move in [true, false] {
        let fx = fixture(vec![mail(1, "keep", "x", &[]), mail(2, "trash me", "y", &[]), mail(3, "keep too", "z", &[])]).await;
        let mut session = fx.session().await;
        fx.sync(&mut session, SyncOptions::default()).await;
        imap::move_to(&mut session, 2, "Trash", can_move).await.unwrap();
        {
            let mb = fx.server.lock().unwrap();
            assert_eq!(mb.mails.iter().map(|m| m.uid).collect::<Vec<_>>(), [1, 3], "can_move={can_move}");
            assert_eq!(mb.trash.len(), 1);
            assert_eq!(mb.trash[0].uid, 2);
        }
        let outcome = fx.sync(&mut session, SyncOptions::default()).await;
        assert_eq!(outcome.removed, 1);
        assert_eq!(fx.subjects(), ["keep too", "keep"]);
    }
}

#[tokio::test]
async fn work_done_while_offline_is_sent_before_the_next_sync() {
    use mail_core::model::PendingAction;
    let fx = fixture(vec![mail(1, "read later", "x", &[]), mail(2, "trash later", "y", &[]), mail(3, "delete later", "z", &[])]).await;
    let mut session = fx.session().await;
    fx.sync(&mut session, SyncOptions::default()).await;
    let inbox = fx.store.folder_by_role(fx.account.id, FolderRole::Inbox).unwrap().unwrap();
    let id_of = |uid: u32| {
        let q = ListQuery { limit: 100, ..Default::default() };
        fx.store.list_messages(&q).unwrap().into_iter().find(|m| m.uid == uid).unwrap().id
    };

    // 연결이 끊긴 동안 사용자가 한 일: 이 PC에만 적혀 있고 대기열에 들어 있다.
    fx.store.set_seen(id_of(1), true).unwrap();
    fx.store.push_pending(fx.account.id, inbox.id, 1, &PendingAction::Flag { name: "\\Seen".into(), on: true }).unwrap();
    fx.store.remove_message(id_of(2)).unwrap();
    fx.store.push_pending(fx.account.id, inbox.id, 2, &PendingAction::Move { dest_raw: "Trash".into() }).unwrap();
    fx.store.remove_message(id_of(3)).unwrap();
    fx.store.push_pending(fx.account.id, inbox.id, 3, &PendingAction::Delete).unwrap();
    // 그 사이 서버에서 사라진 메일에 대한 작업은 조용히 버려진다.
    fx.store.push_pending(fx.account.id, inbox.id, 99, &PendingAction::Flag { name: "\\Flagged".into(), on: true }).unwrap();

    let done = imap::apply_pending(&mut session, &fx.store, fx.account.id, true, false).await.unwrap();
    assert_eq!(done, 4);
    assert_eq!(fx.store.pending_count().unwrap(), 0);
    {
        let mb = fx.server.lock().unwrap();
        assert_eq!(mb.mails.iter().map(|m| m.uid).collect::<Vec<_>>(), [1]);
        assert!(mb.mails[0].flags.contains(&"\\Seen"));
        assert_eq!(mb.trash.iter().map(|m| m.uid).collect::<Vec<_>>(), [2]);
    }
    // 이어지는 동기화는 이 PC의 상태를 되돌리지 않는다.
    let outcome = fx.sync(&mut session, SyncOptions::default()).await;
    assert!(outcome.is_empty(), "{outcome:?}");
    assert_eq!(fx.subjects(), ["read later"]);
}

#[tokio::test]
async fn quarantine_folder_is_created_once_and_mail_moves_there() {
    let fx = fixture(vec![mail(1, "keep", "x", &[]), mail(2, "(광고) spam", "y", &[])]).await;
    let mut session = fx.session().await;
    fx.sync(&mut session, SyncOptions::default()).await;
    assert!(fx.store.folder_by_role(fx.account.id, FolderRole::Quarantine).unwrap().is_none());

    let jail = imap::ensure_quarantine(&mut session, &fx.store, fx.account.id).await.unwrap();
    assert_eq!((jail.path.as_str(), jail.role), (imap::QUARANTINE_NAME, FolderRole::Quarantine));
    assert_eq!(fx.server.lock().unwrap().created, [jail.raw_path.clone()]);
    // 두 번째에는 서버에 다시 만들지 않는다.
    assert_eq!(imap::ensure_quarantine(&mut session, &fx.store, fx.account.id).await.unwrap().id, jail.id);
    assert_eq!(fx.server.lock().unwrap().created.len(), 1);

    session.select("INBOX").await.unwrap();
    imap::move_to(&mut session, 2, &jail.raw_path, true).await.unwrap();
    fx.sync(&mut session, SyncOptions::default()).await;
    assert_eq!(fx.subjects(), ["keep"]);
    // 폴더 목록을 다시 읽어도 격리 폴더로 알아본다.
    let again = fx.store.folder_by_role(fx.account.id, FolderRole::Quarantine).unwrap().unwrap();
    assert_eq!(again.id, jail.id);

    // 다른 PC가 먼저 만들어 둔 폴더면(서버가 "이미 있음"으로 거절) 그대로 쓴다.
    let other = Store::open_in_memory().unwrap();
    let account = other
        .insert_account(&NewAccount {
            label: "다른 PC".into(),
            email: "me@example.com".into(),
            display_name: String::new(),
            username: "me@example.com".into(),
            imap: fx.account.imap.clone(),
            smtp: fx.account.smtp.clone(),
        })
        .unwrap();
    let reused = imap::ensure_quarantine(&mut session, &other, account.id).await.unwrap();
    assert_eq!(reused.raw_path, jail.raw_path);
}

#[tokio::test]
async fn many_mails_are_changed_with_one_command_each() {
    for can_move in [true, false] {
        let mails = (1..=6).map(|uid| mail(uid, &format!("m{uid}"), "x", &[])).collect();
        let fx = fixture(mails).await;
        let mut session = fx.session().await;
        fx.sync(&mut session, SyncOptions::default()).await;

        imap::store_flags(&mut session, &imap::uid_set(&[1, 3, 5]), "\\Seen", true).await.unwrap();
        imap::move_set(&mut session, &imap::uid_set(&[2, 3]), "Trash", can_move).await.unwrap();
        imap::delete_set(&mut session, &imap::uid_set(&[5, 6]), false).await.unwrap();
        {
            let mb = fx.server.lock().unwrap();
            assert_eq!(mb.mails.iter().map(|m| m.uid).collect::<Vec<_>>(), [1, 4], "can_move={can_move}");
            assert!(mb.mails[0].flags.contains(&"\\Seen") && mb.mails[1].flags.is_empty());
            assert_eq!(mb.trash.iter().map(|m| m.uid).collect::<Vec<_>>(), [2, 3]);
            // 메일 수만큼이 아니라 동작마다 한 번씩만 보낸다.
            let stores = mb.commands.iter().filter(|c| c.to_ascii_uppercase().starts_with("UID STORE")).count();
            let moves = mb.commands.iter().filter(|c| c.to_ascii_uppercase().starts_with("UID MOVE") || c.to_ascii_uppercase().starts_with("UID COPY")).count();
            assert_eq!((stores, moves), (if can_move { 2 } else { 3 }, 1), "{:?}", mb.commands);
        }
        let outcome = fx.sync(&mut session, SyncOptions::default()).await;
        assert_eq!((outcome.removed, outcome.flags_changed), (4, 1));
    }
}

#[tokio::test]
async fn folders_for_filing_are_created_by_name_and_bad_names_are_refused() {
    let fx = fixture(vec![mail(1, "one", "x", &[])]).await;
    let mut session = fx.session().await;
    fx.sync(&mut session, SyncOptions::default()).await;

    let site = imap::ensure_folder(&mut session, &fx.store, fx.account.id, " 현장A 견적 ").await.unwrap();
    assert_eq!((site.path.as_str(), site.role), ("현장A 견적", FolderRole::Other));
    assert_eq!(fx.server.lock().unwrap().created, [site.raw_path.clone()]);
    // 같은 이름이면 다시 만들지 않는다.
    assert_eq!(imap::ensure_folder(&mut session, &fx.store, fx.account.id, "현장A 견적").await.unwrap().id, site.id);
    assert_eq!(fx.server.lock().unwrap().created.len(), 1);
    // 동기화가 폴더 목록을 다시 읽어도 남아 있다.
    fx.sync(&mut session, SyncOptions::default()).await;
    assert!(fx.store.list_folders(fx.account.id).unwrap().iter().any(|f| f.id == site.id));

    for bad in ["", "   ", "a/b", "INBOX", "별*표", "따\"옴표", &"가".repeat(41)] {
        let refused = imap::ensure_folder(&mut session, &fx.store, fx.account.id, bad).await;
        assert!(matches!(refused, Err(imap::SyncError::BadFolderName)), "{bad:?}");
    }
    assert_eq!(fx.server.lock().unwrap().created.len(), 1);
}

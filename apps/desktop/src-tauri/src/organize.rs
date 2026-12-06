//! AI 폴더 정리를 앱에 잇는 자리.
//!
//! `suggest`는 제안 목록만 만든다(아무것도 옮기지 않는다). 옮기는 것은 사용자가 그 목록에서
//! 고른 줄을 `apply`로 보냈을 때뿐이다. 옮긴 것은 조치 기록에 남아 되돌릴 수 있다.

use mail_agent::organize::{self, Candidate, Target};
use mail_core::model::{AccountId, Folder, FolderId, FolderRole, MailFacts, MessageId};
use mail_sync::engine::{BulkAction, BulkOutcome};
use serde::{Deserialize, Serialize};

use crate::{agent, now_secs, AppState};

/// 한 번에 정리하는 메일 수.
const MAX_MAILS: usize = 100;

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum TargetView {
    #[serde(rename_all = "camelCase")]
    Folder { folder_id: FolderId },
    New { name: String },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    id: MessageId,
    sender: String,
    subject: String,
    date: i64,
    /// 지금 들어 있는 폴더
    folder_id: FolderId,
    /// 제안. 없으면 "그대로 둠"
    target: Option<TargetView>,
    reason: String,
    /// 제안을 만든 곳: local(이 PC의 규칙) / ai / 빈 글자열(제안 없음)
    source: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    account_id: AccountId,
    rows: Vec<Row>,
    /// AI에 물은 메일 수
    asked_ai: usize,
    /// AI에 묻지 않았거나 묻다가 그만둔 까닭
    ai_note: Option<String>,
    /// 다른 계정의 메일이라 뺀 수 (계정 하나씩 정리한다)
    skipped: usize,
}

/// 메일을 옮겨도 되는 폴더인가 (사용자가 만든 폴더와 보관함).
fn is_home(folder: &Folder) -> bool {
    matches!(folder.role, FolderRole::Other | FolderRole::Archive)
}

/// 제안 목록을 만든다. 아무것도 옮기지 않는다.
pub async fn suggest(state: &AppState, ids: Vec<MessageId>) -> Result<Plan, String> {
    let store = &state.store;
    let mut mails: Vec<(MailFacts, FolderId, String)> = Vec::new();
    let mut skipped = 0;
    for id in ids.into_iter().take(MAX_MAILS) {
        let (Some(facts), Some(full)) = (store.mail_facts(id).map_err(text)?, store.get_message(id).map_err(text)?) else { continue };
        if mails.first().is_some_and(|(first, _, _)| first.account_id != facts.account_id) {
            skipped += 1;
            continue;
        }
        mails.push((facts, full.summary.folder_id, full.summary.snippet));
    }
    let Some(account_id) = mails.first().map(|(m, _, _)| m.account_id) else {
        return Err("정리할 메일이 없습니다.".into());
    };
    let folders = store.list_folders(account_id).map_err(text)?;
    let homes: Vec<&Folder> = folders.iter().filter(|f| is_home(f)).collect();

    let mut rows: Vec<Row> = mails
        .iter()
        .map(|(m, folder_id, _)| Row {
            id: m.id,
            sender: m.from.as_ref().map(|a| a.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| a.email.clone())).unwrap_or_default(),
            subject: m.subject.clone(),
            date: m.date,
            folder_id: *folder_id,
            target: None,
            reason: String::new(),
            source: "",
        })
        .collect();

    // 1단계 (이 PC 안에서): 같은 보낸 곳의 메일이 이미 한 폴더에 모여 있으면 그 폴더.
    for (row, (mail, folder_id, _)) in rows.iter_mut().zip(&mails) {
        let Some(sender) = mail.from.as_ref().map(|a| a.email.as_str()).filter(|e| !e.is_empty()) else { continue };
        let counts = store.sender_folders(account_id, sender).map_err(text)?;
        if let Some((home, count)) = organize::clear_home(&counts) {
            if home != *folder_id && homes.iter().any(|f| f.id == home) {
                row.target = Some(TargetView::Folder { folder_id: home });
                row.reason = format!("같은 보낸 곳의 메일 {count}통이 이 폴더에 있습니다");
                row.source = "local";
            }
        }
    }

    // 2단계 (외부 AI): 남은 메일만, 계정에서 외부 전송을 켰고 한도 안일 때만.
    let rest: Vec<usize> = (0..rows.len()).filter(|i| rows[*i].target.is_none()).collect();
    let mut asked_ai = 0;
    let mut ai_note = None;
    if !rest.is_empty() {
        match (agent::may_send(state, account_id), agent::client(state)) {
            (Err(why), _) => ai_note = Some(why),
            (Ok(()), None) => ai_note = Some("API 키가 없습니다.".into()),
            (Ok(()), Some(client)) => {
                let names: Vec<String> = homes.iter().map(|f| f.path.clone()).collect();
                let reserved: Vec<String> = folders.iter().filter(|f| !is_home(f)).map(|f| f.path.clone()).collect();
                for batch in rest.chunks(organize::BATCH) {
                    // 묶음마다 한도를 다시 본다.
                    if let Err(why) = agent::may_send(state, account_id) {
                        ai_note = Some(why);
                        break;
                    }
                    let candidates: Vec<Candidate> = batch
                        .iter()
                        .map(|i| {
                            let (mail, _, snippet) = &mails[*i];
                            Candidate {
                                from_name: mail.from.as_ref().and_then(|a| a.name.clone()).unwrap_or_default(),
                                from_email: mail.from.as_ref().map(|a| a.email.clone()).unwrap_or_default(),
                                subject: mail.subject.clone(),
                                snippet: snippet.clone(),
                            }
                        })
                        .collect();
                    let (answer, usage) = organize::suggest(&client, &names, &reserved, &candidates).await;
                    agent::record_usage(state, client.provider(), usage);
                    match answer {
                        Ok(suggestions) => {
                            asked_ai += batch.len();
                            agent::set_error(state, None);
                            for s in suggestions {
                                let row = &mut rows[batch[s.index]];
                                let target = match s.target {
                                    Target::Folder(name) => homes.iter().find(|f| f.path == name).map(|f| TargetView::Folder { folder_id: f.id }),
                                    Target::New(name) => Some(TargetView::New { name }),
                                };
                                // 이미 그 폴더에 있는 메일이면 제안이 아니다.
                                if matches!(&target, Some(TargetView::Folder { folder_id }) if *folder_id == row.folder_id) {
                                    continue;
                                }
                                if target.is_some() {
                                    row.target = target;
                                    row.reason = s.reason;
                                    row.source = "ai";
                                }
                            }
                        }
                        Err(e) => {
                            agent::note_error(state, &e);
                            ai_note = Some(e.to_string());
                            break;
                        }
                    }
                }
            }
        }
    }
    Ok(Plan { account_id, rows, asked_ai, ai_note, skipped })
}

/// 사용자가 받아들인 한 줄.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Move {
    id: MessageId,
    /// 이미 있는 폴더로
    folder_id: Option<FolderId>,
    /// 또는 이 이름의 새 폴더로
    new_name: Option<String>,
}

/// 사용자가 고른 줄만 옮긴다. 옮긴 메일은 조치 기록에 남는다.
pub async fn apply(state: &AppState, moves: Vec<Move>) -> Result<BulkOutcome, String> {
    let store = &state.store;
    let mut total = BulkOutcome::default();
    // 같은 폴더로 가는 것끼리 묶는다: (옮길 폴더, [(메일, 옮기기 전 폴더의 서버 이름)]).
    let mut groups: Vec<(Folder, Vec<(MailFacts, String)>)> = Vec::new();
    let mut made: Vec<(AccountId, String, Folder)> = Vec::new();
    for m in moves {
        let prepared = async {
            let facts = store.mail_facts(m.id).map_err(text)?.ok_or("메일을 찾을 수 없습니다.")?;
            let origin = store
                .get_message(m.id)
                .map_err(text)?
                .and_then(|full| store.get_folder(full.summary.folder_id).ok().flatten())
                .ok_or("메일이 든 폴더를 찾을 수 없습니다.")?;
            let dest = match (m.folder_id, m.new_name.as_deref().map(str::trim).filter(|n| !n.is_empty())) {
                (Some(folder_id), _) => store.get_folder(folder_id).map_err(text)?.ok_or("옮길 폴더를 찾을 수 없습니다.")?,
                (None, Some(name)) => match made.iter().find(|(a, n, _)| *a == facts.account_id && n == name) {
                    Some((_, _, folder)) => folder.clone(),
                    None => {
                        let folder = state.engine.create_folder(facts.account_id, name.to_string()).await.map_err(text)?;
                        made.push((facts.account_id, name.to_string(), folder.clone()));
                        folder
                    }
                },
                (None, None) => return Err("옮길 폴더가 정해지지 않았습니다.".to_string()),
            };
            // 정리는 사용자가 만든 폴더·보관함·받은편지함으로만 한다(휴지통·스팸으로는 옮기지 않는다).
            if dest.account_id != facts.account_id || !(is_home(&dest) || dest.role == FolderRole::Inbox) {
                return Err(format!("\"{}\" 폴더로는 정리할 수 없습니다.", dest.path));
            }
            Ok((facts, origin.raw_path, dest))
        }
        .await;
        match prepared {
            Ok((facts, origin, dest)) => match groups.iter_mut().find(|(d, _)| d.id == dest.id) {
                Some((_, items)) => items.push((facts, origin)),
                None => groups.push((dest, vec![(facts, origin)])),
            },
            Err(e) => {
                total.failed += 1;
                total.failed_ids.push(m.id);
                total.error.get_or_insert(e);
            }
        }
    }
    for (dest, items) in groups {
        let ids: Vec<MessageId> = items.iter().map(|(m, _)| m.id).collect();
        let outcome = state.engine.bulk(ids, BulkAction::Move(dest.id)).await.map_err(text)?;
        for (mail, origin) in items.iter().filter(|(m, _)| !outcome.failed_ids.contains(&m.id)) {
            let sender = mail.from.as_ref().map(|a| a.email.to_lowercase()).unwrap_or_default();
            let _ = store.log_move(mail.account_id, &mail.msg_key, "organize", "user", &sender, &mail.subject, &dest.path, origin, now_secs());
        }
        total.absorb(outcome);
    }
    Ok(total)
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

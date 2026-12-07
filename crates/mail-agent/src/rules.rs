//! 0·1단계: 이 PC 안에서만 하는 판단. 외부로 아무것도 보내지 않는다.

use mail_core::model::{AgentRule, Category, ClassSource, Classification, MailFacts, RuleKind};

/// 메일 밖에서 알아 온 사실.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// 주소록에 있거나 내가 답장한 대화의 상대다
    pub known_sender: bool,
    /// 내 계정 주소에서 온 메일이다
    pub own_address: bool,
    pub rules: &'a [AgentRule],
    /// 사용자가 적어 둔 중요 낱말. 제목이나 본문에 들어 있으면 중요한 메일이다
    pub important_words: &'a [String],
    /// 내가 보낸 메일이고, 받는 사람 가운데 중요한 사람으로 정해 둔 이가 있다
    pub to_important: bool,
}

/// 규칙의 판단.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub classification: Classification,
    /// 어떤 경우에도 격리하지 않는다 (허용 목록·아는 상대)
    pub never_spam: bool,
    /// 규칙만으로 충분히 분명하다 (외부 AI에 묻지 않는다)
    pub confident: bool,
    /// 사용자가 정한 까닭(중요한 사람·중요 낱말)으로 중요하다. AI가 답해도 "중요"는 그대로 둔다
    pub keep_important: bool,
}

/// 사용자가 정해 둔 것 때문에 중요한 메일이면 그 까닭을 돌려준다.
/// 차단 목록에 있는 보낸 곳이면 아니다(차단이 먼저다).
pub fn important_reason(mail: &MailFacts, ctx: &Context<'_>) -> Option<String> {
    let sender = mail.from.as_ref().map(|a| a.email.trim().to_lowercase()).unwrap_or_default();
    match matching_rule(ctx.rules, &sender) {
        Some(AgentRule { kind: RuleKind::Block, .. }) | Some(AgentRule { kind: RuleKind::Category, category: Some(Category::Spam), .. }) => {
            return None;
        }
        Some(AgentRule { kind: RuleKind::Category, category: Some(Category::Important), .. }) => {
            return Some("중요한 사람으로 정해 둔 보낸 곳".into());
        }
        _ => {}
    }
    if ctx.own_address && ctx.to_important {
        return Some("중요한 사람에게 보낸 메일".into());
    }
    important_word(mail, ctx.important_words).map(|w| format!("중요 낱말 \"{w}\"이(가) 들어 있음"))
}

/// 제목이나 본문에 들어 있는 첫 중요 낱말 (대소문자는 가리지 않는다).
fn important_word<'a>(mail: &MailFacts, words: &'a [String]) -> Option<&'a str> {
    if words.is_empty() {
        return None;
    }
    let text = format!("{}\n{}", mail.subject, mail.body).to_lowercase();
    words.iter().map(|w| w.trim()).find(|w| !w.is_empty() && text.contains(&w.to_lowercase()))
}

const BILL_WORDS: [&str; 15] = [
    "청구", "결제", "납부", "고지서", "명세서", "계산서", "영수증", "요금", "지출결의", "지출 결의", "invoice", "receipt", "payment",
    "billing", "statement",
];
/// 소송·법원 문서에서 쓰는 말. "청구취지"의 "청구"는 돈을 내라는 청구서가 아니다.
const LEGAL_WORDS: [&str; 12] =
    ["청구취지", "청구원인", "청구이의", "청구기각", "청구인낙", "심판청구", "전자소송", "준비서면", "변론기일", "법원", "지법", "고법"];

/// 제목이 소송·법원 문서를 가리키는가 (법률 용어, 법원 이름, "2026가합7651" 같은 사건 번호).
pub fn legal(subject: &str) -> bool {
    LEGAL_WORDS.iter().any(|w| subject.contains(w)) || case_number(subject)
}

/// 사건 번호: 연도 네 자리 + 한글 한~세 글자 + 숫자 (2026가합7651, 2025나12345, 2024카기100).
fn case_number(subject: &str) -> bool {
    let c: Vec<char> = subject.chars().collect();
    let hangul = |ch: char| ('가'..='힣').contains(&ch);
    (0..c.len().saturating_sub(5)).any(|i| {
        let year = c[i..i + 4].iter().all(char::is_ascii_digit) && matches!((c[i], c[i + 1]), ('1', '9') | ('2', '0'));
        if !year || (i > 0 && c[i - 1].is_ascii_digit()) {
            return false;
        }
        let letters = c[i + 4..].iter().take_while(|ch| hangul(**ch)).count();
        (1..=3).contains(&letters) && c.get(i + 4 + letters).is_some_and(char::is_ascii_digit)
    })
}
const AD_MARKS: [&str; 5] = ["(광고)", "[광고]", "（광고）", "(ad)", "[ad]"];
const ROBOT_SENDERS: [&str; 9] =
    ["noreply", "no-reply", "no_reply", "donotreply", "do-not-reply", "notification", "notify", "alert", "mailer-daemon"];

pub fn judge(mail: &MailFacts, ctx: &Context<'_>) -> Verdict {
    let sender = mail.from.as_ref().map(|a| a.email.trim().to_lowercase()).unwrap_or_default();
    let subject = mail.subject.to_lowercase();
    let rule = matching_rule(ctx.rules, &sender);

    let done = |category, importance, spam_score, reason: &str, never_spam, confident| Verdict {
        classification: Classification {
            category,
            importance,
            spam_score,
            needs_reply: false,
            summary: String::new(),
            reason: reason.to_string(),
            source: ClassSource::Rule,
        },
        never_spam,
        confident,
        keep_important: false,
    };
    let important = |reason: &str, never_spam, confident| {
        let mut v = done(Category::Important, 80, 0, reason, never_spam, confident);
        v.keep_important = true;
        v
    };

    // 0단계: 사용자가 정해 둔 것이 가장 먼저다.
    match rule {
        Some(AgentRule { kind: RuleKind::Block, .. }) | Some(AgentRule { kind: RuleKind::Category, category: Some(Category::Spam), .. }) => {
            return done(Category::Spam, 0, 100, "차단 목록에 있는 보낸 곳", false, true);
        }
        // 중요한 사람: 분류는 정해졌지만 요약·답장 필요 여부는 AI가 더할 수 있다.
        Some(AgentRule { kind: RuleKind::Category, category: Some(Category::Important), .. }) => {
            return important("중요한 사람으로 정해 둔 보낸 곳", true, false);
        }
        Some(AgentRule { kind: RuleKind::Category, category: Some(category), .. }) => {
            return done(*category, 30, 0, "이 보낸 곳은 직접 정한 분류를 따름", true, true);
        }
        _ => {}
    }
    let allowed = matches!(rule, Some(AgentRule { kind: RuleKind::Allow, .. }));
    let never_spam = allowed || ctx.known_sender || ctx.own_address;

    // 1단계: 헤더와 제목으로 짐작한다.
    let s = &mail.signals;
    let auth_failed = s.dmarc == Some(false) || (s.spf == Some(false) && s.dkim != Some(true));
    let ad = AD_MARKS.iter().any(|m| subject.contains(m));
    let mut spam_score = 0u8;
    if !never_spam {
        if ad {
            spam_score += 40;
        }
        if auth_failed {
            spam_score += 45;
        }
        if sender.is_empty() {
            spam_score += 20;
        }
    }
    let spam_score = spam_score.min(100);
    if spam_score >= crate::pipeline::QUARANTINE_AT {
        return done(Category::Spam, 0, spam_score, "발신 인증에 실패한 광고 메일", false, true);
    }

    // 사용자가 정한 중요한 사람·중요 낱말은 헤더·제목으로 하는 짐작보다 먼저다.
    if ctx.own_address && ctx.to_important {
        return important("중요한 사람에게 보낸 메일", true, true);
    }
    if let Some(reason) = important_reason(mail, ctx) {
        return important(&reason, never_spam, false);
    }

    let robot = ROBOT_SENDERS.iter().any(|w| sender.split('@').next().unwrap_or_default().contains(w));
    let legal = legal(&subject);
    let bill = !legal && BILL_WORDS.iter().any(|w| subject.contains(w));
    // 발신 인증에 실패한 메일은 규칙만으로 단정하지 않는다(청구서를 흉내 낸 사기일 수 있다).
    let sure = !auth_failed;
    if ad {
        done(Category::Newsletter, 10, spam_score, "제목에 광고 표시가 있음", never_spam, sure)
    } else if legal && auth_failed {
        // 법원을 내세운 사기가 흔하다. 인증에 실패했으면 중요로 올리지 않고 AI가 있으면 다시 보게 한다.
        done(Category::Normal, 30, spam_score, "법원·소송 문서처럼 보이지만 발신 인증에 실패함", never_spam, false)
    } else if legal {
        // 청구서가 아니다. 챙겨야 하는 메일로 두고, AI를 쓸 수 있으면 요약을 더한다.
        done(Category::Important, 70, spam_score, "법원·소송 관련 메일", never_spam, false)
    } else if bill {
        done(Category::Bill, 60, spam_score, "제목에 청구·결제 관련 낱말이 있음", never_spam, sure)
    } else if s.list {
        done(Category::Newsletter, 10, spam_score, "수신거부 헤더가 있는 구독 메일", never_spam, sure)
    } else if s.bulk || robot {
        done(Category::Notice, 20, spam_score, "자동으로 보낸 알림 메일", never_spam, sure)
    } else if ctx.known_sender {
        done(Category::Important, 70, 0, "주소록에 있거나 답장한 적 있는 상대", true, false)
    } else if auth_failed {
        done(Category::Normal, 30, spam_score, "발신 인증에 실패함", never_spam, false)
    } else {
        done(Category::Normal, 40, spam_score, "특별한 표시가 없는 메일", never_spam, false)
    }
}

/// 이 주소에 해당하는 규칙. 주소를 콕 집은 규칙이 도메인 규칙보다 먼저다.
fn matching_rule<'a>(rules: &'a [AgentRule], sender: &str) -> Option<&'a AgentRule> {
    if sender.is_empty() {
        return None;
    }
    let hits = || rules.iter().filter(|r| r.matches(sender));
    hits().find(|r| !r.pattern.starts_with('@')).or_else(|| hits().next())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use mail_core::model::{Address, Signals};

    pub(crate) fn mail(from: &str, subject: &str, signals: Signals) -> MailFacts {
        MailFacts {
            id: 1,
            account_id: 1,
            msg_key: "<1@example>".into(),
            thread_key: "<1@example>".into(),
            from: (!from.is_empty()).then(|| Address { name: None, email: from.into() }),
            subject: subject.into(),
            body: "본문".into(),
            date: 0,
            seen: false,
            has_attachments: false,
            signals,
        }
    }

    pub(crate) fn rule(pattern: &str, kind: RuleKind, category: Option<Category>) -> AgentRule {
        AgentRule { id: 0, pattern: pattern.into(), kind, category }
    }

    const NOBODY: Context<'static> = Context { known_sender: false, own_address: false, rules: &[], important_words: &[], to_important: false };
    const FAILED: Signals = Signals { spf: Some(false), dkim: None, dmarc: Some(false), list: false, bulk: false };

    #[test]
    fn user_lists_come_first() {
        let rules = [
            rule("@shop.example", RuleKind::Block, None),
            rule("ok@shop.example", RuleKind::Allow, None),
            rule("news@paper.example", RuleKind::Category, Some(Category::Newsletter)),
        ];
        let ctx = Context { rules: &rules, ..NOBODY };

        let blocked = judge(&mail("ad@shop.example", "안녕하세요", Signals::default()), &ctx);
        assert_eq!((blocked.classification.category, blocked.classification.spam_score), (Category::Spam, 100));
        assert!(blocked.confident && !blocked.never_spam);

        // 주소를 콕 집은 허용이 도메인 차단보다 먼저다. 인증에 실패한 광고여도 격리하지 않는다.
        let allowed = judge(&mail("OK@shop.example", "(광고) 특가", FAILED), &ctx);
        assert!(allowed.never_spam);
        assert_eq!((allowed.classification.category, allowed.classification.spam_score), (Category::Newsletter, 0));

        let fixed = judge(&mail("news@paper.example", "결제 안내", Signals::default()), &ctx);
        assert_eq!(fixed.classification.category, Category::Newsletter);
        assert!(fixed.confident && fixed.never_spam);
    }

    #[test]
    fn known_people_are_important_and_never_spam() {
        let ctx = Context { known_sender: true, ..NOBODY };
        let v = judge(&mail("park@hanbit.example", "(광고) 같은 제목이어도", FAILED), &ctx);
        assert!(v.never_spam);
        assert_eq!(v.classification.spam_score, 0);
        let plain = judge(&mail("park@hanbit.example", "검토 부탁드립니다", Signals::default()), &ctx);
        assert_eq!(plain.classification.category, Category::Important);
        assert!(!plain.confident, "요약·답장 필요 여부는 AI가 더할 수 있다");
    }

    #[test]
    fn headers_and_subject_decide_the_rest() {
        let judge_one = |from: &str, subject: &str, signals: Signals| judge(&mail(from, subject, signals), &NOBODY);

        let spam = judge_one("x@bad.example", "(광고) 대출 상담", FAILED);
        assert_eq!(spam.classification.category, Category::Spam);
        assert!(spam.classification.spam_score >= crate::pipeline::QUARANTINE_AT && spam.confident);

        let ad = judge_one("x@shop.example", "(광고) 겨울 특가", Signals { dmarc: Some(true), ..Default::default() });
        assert_eq!((ad.classification.category, ad.classification.spam_score), (Category::Newsletter, 40));

        // 소송 문서의 "청구취지"는 청구서가 아니다.
        let court = judge_one("noreply@court.example", "서울중앙지법 2026가합7651에 대한 답변서(청구취지/원인)(문건) 접수되었습니다.", Signals::default());
        assert_eq!(court.classification.category, Category::Important);
        assert!(!court.confident, "AI를 쓸 수 있으면 요약을 더한다");
        let fake_court = judge_one("noreply@court.example", "법원 등기 미수령 안내 결제 필요", FAILED);
        assert_eq!(fake_court.classification.category, Category::Normal);
        assert!(legal("2025나12345 판결 선고") && legal("청구원인 변경 신청") && !legal("2026년 12월 요금 청구서") && !legal("주문 20261207001 결제 완료"));
        let tax = judge_one("tax@saesol.example", "전자계산서 발행 안내", Signals::default());
        assert_eq!(tax.classification.category, Category::Bill);
        let bill = judge_one("bill@saesol.example", "12월 통신요금 청구서", Signals::default());
        assert_eq!(bill.classification.category, Category::Bill);
        assert!(bill.confident);
        // 인증에 실패한 "청구서"는 규칙만으로 단정하지 않는다.
        let fake_bill = judge_one("bill@saesol.example", "12월 통신요금 청구서", FAILED);
        assert!(!fake_bill.confident);
        assert_eq!(fake_bill.classification.spam_score, 45);

        let list = judge_one("news@archi.example", "이번 주 읽을거리", Signals { list: true, ..Default::default() });
        assert_eq!(list.classification.category, Category::Newsletter);
        let robot = judge_one("no-reply@portal.example", "새 기기에서 로그인했습니다", Signals::default());
        assert_eq!(robot.classification.category, Category::Notice);
        let bulk = judge_one("sys@portal.example", "안내", Signals { bulk: true, ..Default::default() });
        assert_eq!(bulk.classification.category, Category::Notice);

        let stranger = judge_one("lee@daehan.example", "견적 문의드립니다", Signals::default());
        assert_eq!(stranger.classification.category, Category::Normal);
        assert!(!stranger.confident);
        assert!(judge_one("", "제목만", Signals::default()).classification.spam_score > 0);
    }

    #[test]
    fn people_and_words_the_user_picked_make_mail_important() {
        let rules = [
            rule("@court.example", RuleKind::Category, Some(Category::Important)),
            rule("spam@firm.example", RuleKind::Block, None),
        ];
        let words = ["소장".to_string(), "Deadline".to_string()];
        let ctx = Context { rules: &rules, important_words: &words, ..NOBODY };

        // 중요한 사람: 자동 발송 표시가 있어도 중요하고, 격리하지 않는다.
        let person = judge(&mail("no-reply@court.example", "(광고) 안내", FAILED), &ctx);
        assert_eq!(person.classification.category, Category::Important);
        assert!(person.never_spam && person.keep_important && !person.confident);

        // 중요 낱말: 제목이든 본문이든, 대소문자를 가리지 않는다.
        let subject = judge(&mail("lee@daehan.example", "소장 부본 송달", Signals::default()), &ctx);
        assert_eq!(subject.classification.category, Category::Important);
        assert!(subject.classification.reason.contains("소장") && subject.keep_important);
        let mut body = mail("news@archi.example", "이번 주", Signals { list: true, ..Default::default() });
        body.body = "the DEADLINE is friday".into();
        assert_eq!(judge(&body, &ctx).classification.category, Category::Important);

        // 차단이 먼저고, 인증에 실패한 광고는 낱말이 있어도 격리한다.
        assert_eq!(judge(&mail("spam@firm.example", "소장", Signals::default()), &ctx).classification.category, Category::Spam);
        assert_eq!(judge(&mail("x@bad.example", "(광고) 소장", FAILED), &ctx).classification.category, Category::Spam);
        assert_eq!(important_reason(&mail("spam@firm.example", "소장", Signals::default()), &ctx), None);

        // 중요한 사람에게 내가 보낸 메일.
        let sent = Context { own_address: true, to_important: true, ..NOBODY };
        let v = judge(&mail("me@my.example", "회신드립니다", Signals::default()), &sent);
        assert_eq!(v.classification.category, Category::Important);
        assert!(v.confident);
        assert_eq!(judge(&mail("lee@daehan.example", "안녕하세요", Signals::default()), &ctx).classification.category, Category::Normal);
    }
}

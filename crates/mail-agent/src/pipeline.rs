//! 단계를 묶어 메일 한 통의 분류와 격리 여부를 정한다.

use mail_core::model::{Category, ClassSource, Classification, MailFacts};

use crate::classify::{AiVerdict, Classifier};
use crate::provider::{AiError, TokenUse};
use crate::rules::{self, Context, Verdict};

/// 스팸 점수가 이 값 이상이면 격리한다.
pub const QUARANTINE_AT: u8 = 85;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// 이 메일을 외부 AI에 물어도 되는가 (계정에서 허용, 키 있음, 월 한도 안)
    pub use_ai: bool,
    /// 격리해도 되는가 (기존 메일을 한꺼번에 분류할 때는 딱지만 붙인다)
    pub may_quarantine: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub classification: Classification,
    /// 격리 폴더로 옮긴다. 에이전트가 메일에 하는 조치는 이것 하나뿐이다(삭제·발송은 없다).
    pub quarantine: bool,
    /// 외부 AI에 물었으면 그때 쓴 토큰
    pub usage: Option<TokenUse>,
    /// 외부 AI에 물었지만 답을 쓰지 못한 까닭 (규칙의 판단으로 대신했다)
    pub ai_error: Option<AiError>,
}

pub async fn decide<C: Classifier>(mail: &MailFacts, ctx: &Context<'_>, policy: Policy, ai: Option<&C>) -> Decision {
    let verdict = rules::judge(mail, ctx);
    let mut usage = None;
    let mut ai_error = None;
    let mut classification = verdict.classification.clone();

    if let (false, true, Some(ai)) = (verdict.confident, policy.use_ai, ai) {
        let reply = ai.classify(mail, &verdict.classification).await;
        usage = Some(reply.usage);
        match reply.verdict {
            Ok(answer) => classification = merge(&verdict, answer),
            Err(e) => ai_error = Some(e),
        }
    }

    let quarantine = policy.may_quarantine && !verdict.never_spam && classification.spam_score >= QUARANTINE_AT;
    Decision { classification, quarantine, usage, ai_error }
}

/// 규칙의 판단 위에 AI의 답을 얹는다. 사용자가 정한 것(허용·아는 상대)과 헤더가 말해 주는 것은
/// AI가 뒤집지 못한다.
fn merge(rule: &Verdict, ai: AiVerdict) -> Classification {
    let spam_score = if rule.never_spam { 0 } else { ai.spam_confidence.max(rule.classification.spam_score) };
    let category = match ai.category {
        _ if spam_score >= QUARANTINE_AT => Category::Spam,
        // 사용자가 정한 중요한 사람·중요 낱말은 AI가 낮추지 못한다.
        _ if rule.keep_important => Category::Important,
        Category::Spam if rule.never_spam => Category::Normal,
        other => other,
    };
    let kept = rule.keep_important && category == Category::Important;
    Classification {
        category,
        importance: match category {
            Category::Spam => 0,
            _ if kept => ai.importance.max(rule.classification.importance),
            _ => ai.importance,
        },
        spam_score,
        needs_reply: ai.needs_reply && category != Category::Spam,
        summary: ai.summary,
        // 왜 중요한지는 사용자가 정한 까닭을 보여 준다.
        reason: if kept { rule.classification.reason.clone() } else { ai.reason },
        source: ClassSource::Ai,
    }
}

/// 알림을 띄울 만한 메일인가: 중요하거나 답장을 기다리는 메일만.
pub fn worth_notifying(c: &Classification) -> bool {
    c.category == Category::Important || (c.needs_reply && c.category != Category::Spam)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::AiReply;
    use crate::rules::tests::{mail, rule};
    use mail_core::model::{RuleKind, Signals};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// 늘 같은 답을 하고, 몇 번 불렸는지 세는 가짜 분류기.
    struct Fake {
        answer: Result<AiVerdict, AiError>,
        calls: AtomicUsize,
    }

    impl Fake {
        fn says(category: Category, spam_confidence: u8) -> Self {
            let answer = AiVerdict {
                category,
                importance: 90,
                spam_confidence,
                needs_reply: true,
                summary: "요약".into(),
                reason: "AI의 까닭".into(),
            };
            Fake { answer: Ok(answer), calls: AtomicUsize::new(0) }
        }

        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    impl Classifier for Fake {
        async fn classify(&self, _mail: &MailFacts, _guess: &Classification) -> AiReply {
            self.calls.fetch_add(1, Ordering::SeqCst);
            AiReply { verdict: self.answer.clone(), usage: TokenUse { input: 100, output: 20 } }
        }
    }

    const NOBODY: Context<'static> = Context { known_sender: false, own_address: false, rules: &[], important_words: &[], to_important: false };
    const ALL_ON: Policy = Policy { use_ai: true, may_quarantine: true };
    const FAILED: Signals = Signals { spf: Some(false), dkim: None, dmarc: Some(false), list: false, bulk: false };

    fn stranger() -> MailFacts {
        mail("lee@daehan.example", "견적 문의드립니다", Signals::default())
    }

    #[tokio::test]
    async fn accounts_that_did_not_opt_in_never_reach_the_ai() {
        let ai = Fake::says(Category::Spam, 99);
        let off = Policy { use_ai: false, may_quarantine: true };
        let d = decide(&stranger(), &NOBODY, off, Some(&ai)).await;
        assert_eq!(ai.calls(), 0);
        assert_eq!((d.classification.source, d.classification.category), (ClassSource::Rule, Category::Normal));
        assert!(!d.quarantine && d.usage.is_none());
        // 키가 없어 분류기를 만들지 못한 경우도 마찬가지로 규칙만 쓴다.
        let d = decide::<Fake>(&stranger(), &NOBODY, ALL_ON, None).await;
        assert_eq!(d.classification.source, ClassSource::Rule);
    }

    #[tokio::test]
    async fn clear_cases_are_settled_by_rules_without_the_ai() {
        let ai = Fake::says(Category::Important, 0);
        let bill = mail("bill@saesol.example", "12월 요금 청구서", Signals::default());
        assert_eq!(decide(&bill, &NOBODY, ALL_ON, Some(&ai)).await.classification.category, Category::Bill);
        let rules = [rule("ad@shop.example", RuleKind::Block, None)];
        let ctx = Context { rules: &rules, ..NOBODY };
        let blocked = decide(&mail("ad@shop.example", "안녕하세요", Signals::default()), &ctx, ALL_ON, Some(&ai)).await;
        assert!(blocked.quarantine);
        assert_eq!(ai.calls(), 0, "분명한 메일은 외부로 보내지 않는다");
    }

    #[tokio::test]
    async fn only_high_spam_scores_are_quarantined() {
        let low = decide(&stranger(), &NOBODY, ALL_ON, Some(&Fake::says(Category::Spam, 84))).await;
        assert!(!low.quarantine, "85 미만은 딱지만 붙이고 받은편지함에 둔다");
        assert_eq!(low.classification.category, Category::Spam);

        let ai = Fake::says(Category::Spam, 85);
        let high = decide(&stranger(), &NOBODY, ALL_ON, Some(&ai)).await;
        assert!(high.quarantine);
        assert_eq!((high.classification.importance, high.classification.needs_reply), (0, false));
        assert_eq!(high.usage, Some(TokenUse { input: 100, output: 20 }));

        // 기존 메일을 한꺼번에 분류할 때는 딱지만 붙인다.
        let labels_only = Policy { use_ai: true, may_quarantine: false };
        assert!(!decide(&stranger(), &NOBODY, labels_only, Some(&ai)).await.quarantine);
    }

    #[tokio::test]
    async fn known_people_and_allowed_senders_are_never_quarantined() {
        let ai = Fake::says(Category::Spam, 100);
        let known = Context { known_sender: true, ..NOBODY };
        let d = decide(&stranger(), &known, ALL_ON, Some(&ai)).await;
        assert!(!d.quarantine);
        assert_eq!((d.classification.category, d.classification.spam_score), (Category::Normal, 0));

        let rules = [rule("@daehan.example", RuleKind::Allow, None)];
        let allowed = Context { rules: &rules, ..NOBODY };
        assert!(!decide(&stranger(), &allowed, ALL_ON, Some(&ai)).await.quarantine);
    }

    #[tokio::test]
    async fn the_ai_cannot_talk_down_what_the_headers_say() {
        // 인증에 실패한 "청구서"가 본문으로 AI를 구슬려 "중요·스팸 아님"을 받아내도, 규칙이 매긴 점수는 남는다.
        let ai = Fake::says(Category::Important, 0);
        let fake_bill = mail("bill@saesol.example", "12월 요금 청구서", FAILED);
        let d = decide(&fake_bill, &NOBODY, ALL_ON, Some(&ai)).await;
        assert_eq!(ai.calls(), 1);
        assert_eq!(d.classification.spam_score, 45);
        assert!(!d.quarantine);
    }

    #[tokio::test]
    async fn the_ai_adds_a_summary_but_cannot_demote_what_the_user_marked_important() {
        let ai = Fake::says(Category::Newsletter, 10);
        let words = ["견적".to_string()];
        let ctx = Context { important_words: &words, ..NOBODY };
        let d = decide(&stranger(), &ctx, ALL_ON, Some(&ai)).await;
        assert_eq!(ai.calls(), 1);
        assert_eq!((d.classification.category, d.classification.source), (Category::Important, ClassSource::Ai));
        assert_eq!(d.classification.summary, "요약");
        assert!(d.classification.reason.contains("견적") && d.classification.importance >= 80);
        // AI가 스팸이라고 강하게 말하면(85 이상) 낱말만으로는 막지 못한다.
        let spam = decide(&stranger(), &ctx, ALL_ON, Some(&Fake::says(Category::Spam, 95))).await;
        assert_eq!(spam.classification.category, Category::Spam);
    }

    #[tokio::test]
    async fn an_ai_failure_falls_back_to_the_rule_verdict() {
        let ai = Fake { answer: Err(AiError::Refused), calls: AtomicUsize::new(0) };
        let d = decide(&stranger(), &NOBODY, ALL_ON, Some(&ai)).await;
        assert_eq!(d.ai_error, Some(AiError::Refused));
        assert_eq!((d.classification.source, d.classification.category), (ClassSource::Rule, Category::Normal));
        assert!(!d.quarantine);
        assert!(d.usage.is_some(), "실패해도 쓴 토큰은 센다");
    }

    #[test]
    fn only_important_or_awaiting_reply_mail_notifies() {
        let c = |category, needs_reply| Classification {
            category,
            importance: 0,
            spam_score: 0,
            needs_reply,
            summary: String::new(),
            reason: String::new(),
            source: ClassSource::Rule,
        };
        assert!(worth_notifying(&c(Category::Important, false)));
        assert!(worth_notifying(&c(Category::Normal, true)));
        assert!(!worth_notifying(&c(Category::Normal, false)));
        assert!(!worth_notifying(&c(Category::Newsletter, false)));
        assert!(!worth_notifying(&c(Category::Spam, true)));
    }
}

//! AI 메일 에이전트: 새 메일을 분류하고, 스팸으로 보이는 메일을 격리할지 정한다.
//!
//! 화면·OS·메일 서버에 의존하지 않는다 — 이후 맥미니 허브 데몬으로 분리하기 위함.
//! 이 크레이트가 내놓는 것은 **판단**뿐이다(분류, 격리 여부). 메일을 옮기거나 알리는 일은
//! 앱이 하고, 지우거나 보내는 판단은 아예 없다.
//!
//! 단계:
//! 0. [`rules`] — 결정적 판별(허용·차단 목록, 아는 상대, 발신 인증 결과)
//! 1. [`rules`] — 휴리스틱(청구 낱말, 수신거부 헤더, 광고 표지)
//! 2. [`classify`] — 애매한 메일만 외부 AI에 묻는다(계정에서 허용했을 때만)
//! 3. [`pipeline`] — 결과를 묶어 격리 여부를 정한다
//!
//! 그 밖에 [`organize`]가 "어느 폴더에 둘지"를 제안한다(옮기는 것은 사용자가 고른 것만).
//! 외부 AI로 가는 길은 [`provider`] 하나뿐이고, 사용자가 고른 서비스 한 곳으로만 간다
//! (Claude, ChatGPT, Gemini, Grok, Kimi).

pub mod classify;
mod claude;
pub mod cli;
mod openai;
pub mod organize;
pub mod pipeline;
pub mod provider;
pub mod remote;
pub mod rules;
pub mod search;
pub mod slack_chat;

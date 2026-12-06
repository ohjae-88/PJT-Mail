//! 메일 클라이언트의 플랫폼 중립 코어.
//!
//! 이 크레이트는 UI와 OS에 의존하지 않는다. Keychain, 알림, 데이터 경로처럼
//! 플랫폼마다 다른 기능은 [`platform`]의 trait로 정의하고 앱 쪽에서 구현을 주입한다
//! (macOS → Windows → iOS/Android 확장 대비).

pub mod model;
pub mod platform;
pub mod store;

/// SQLite 스키마. 저장소가 처음 열릴 때 적용한다.
pub const SCHEMA_SQL: &str = include_str!("schema.sql");
/// v1 → v2에서 더하는 표.
pub const SCHEMA_V2_SQL: &str = include_str!("schema_v2.sql");
/// v2 → v3에서 더하는 표.
pub const SCHEMA_V3_SQL: &str = include_str!("schema_v3.sql");
/// v3 → v4에서 더하는 표.
pub const SCHEMA_V4_SQL: &str = include_str!("schema_v4.sql");
/// v4 → v5에서 바꾸는 표.
pub const SCHEMA_V5_SQL: &str = include_str!("schema_v5.sql");
pub const SCHEMA_V6_SQL: &str = include_str!("schema_v6.sql");
pub const SCHEMA_V7_SQL: &str = include_str!("schema_v7.sql");

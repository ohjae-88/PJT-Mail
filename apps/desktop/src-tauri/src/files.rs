//! 받은 첨부를 파일로 다룰 때 쓰는 작은 함수들.

use std::path::{Path, PathBuf};

/// 메일에 적힌 파일 이름을 안전한 이름으로 바꾼다 (경로 구분자·제어 문자 제거, 숨김 파일 방지).
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '\0') || c.is_control() { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim();
    #[cfg(windows)]
    let cleaned = windows_name(cleaned);
    #[cfg(windows)]
    let cleaned = cleaned.as_str();
    if cleaned.is_empty() { "첨부".to_string() } else { cleaned.to_string() }
}

/// Windows가 파일 이름에 받지 않는 것을 고친다: `< > " | ? *`, 끝의 점·빈칸, 장치 이름(CON·NUL·COM1…).
#[cfg(windows)]
fn windows_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if matches!(c, '<' | '>' | '"' | '|' | '?' | '*') { '_' } else { c }).collect();
    let cleaned = cleaned.trim_end_matches(['.', ' ']);
    let stem = cleaned.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if device { format!("_{cleaned}") } else { cleaned.to_string() }
}

/// 소문자 확장자 ("pdf"). 없으면 빈 문자열.
pub fn extension(name: &str) -> String {
    Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// `dir` 안에서 아직 쓰이지 않은 경로. 겹치면 "이름 (1).pdf"처럼 번호를 붙인다.
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let path = Path::new(name);
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|candidate| !candidate.exists())
        .expect("끝없는 수열")
}

/// 기본 프로그램으로 바로 열어도 되는 문서·그림 형식인가. 실행 파일·스크립트는 아니다.
pub fn is_openable(name: &str) -> bool {
    matches!(
        extension(name).as_str(),
        "pdf" | "hwp" | "hwpx" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "csv" | "rtf"
            | "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic" | "html" | "htm" | "zip"
    )
}

/// 글 파일을 문자열로 읽는다. UTF-8이 아니면 국내 문서에 흔한 EUC-KR로 읽어 본다.
pub fn decode_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_string(),
        Err(_) => encoding_rs::EUC_KR.decode(bytes).0.into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_escape_the_folder() {
        assert_eq!(safe_name("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe_name(".bashrc"), "bashrc");
        assert_eq!(safe_name("  12월 청구서.pdf "), "12월 청구서.pdf");
        assert_eq!(safe_name("..."), "첨부");
    }

    #[cfg(windows)]
    #[test]
    fn names_windows_refuses_are_fixed() {
        assert_eq!(safe_name("Re: 견적 <최종>? \"A|B\"*.pdf"), "Re_ 견적 _최종__ _A_B__.pdf");
        assert_eq!(safe_name("보고서. "), "보고서");
        assert_eq!(safe_name("con.txt"), "_con.txt");
        assert_eq!(safe_name("COM1"), "_COM1");
        assert_eq!(safe_name("common.txt"), "common.txt");
    }

    #[test]
    fn executables_are_not_opened_directly() {
        assert!(is_openable("세금계산서.HTML"));
        assert!(is_openable("도면.hwpx"));
        assert!(!is_openable("invoice.pdf.command"));
        assert!(!is_openable("setup.app"));
        assert!(!is_openable("noext"));
    }

    #[test]
    fn duplicate_names_get_a_number() {
        let dir = std::env::temp_dir().join(format!("pjt-email-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.pdf"), b"x").unwrap();
        assert_eq!(free_path(&dir, "a.pdf"), dir.join("a (1).pdf"));
        assert_eq!(free_path(&dir, "b.pdf"), dir.join("b.pdf"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_euc_kr_text() {
        assert_eq!(decode_text(b"\xbe\xc8\xb3\xe7"), "안녕");
        assert_eq!(decode_text("안녕".as_bytes()), "안녕");
    }
}

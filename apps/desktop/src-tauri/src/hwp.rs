//! 한글 문서(HWP·HWPX)에서 글자만 뽑는다. 표·그림·모양은 보여 주지 못한다.
//! 모양까지 보려면 "기본 앱으로 열기"(한글 뷰어)를 쓴다.

use std::io::{Cursor, Read};

/// 풀어낸 내용이 이보다 크면 그만 읽는다 (압축 폭탄 방지).
const MAX_STREAM: u64 = 64 * 1024 * 1024;
/// 화면에 보여 줄 글자 수 한도.
const MAX_TEXT: usize = 2 * 1024 * 1024;

pub fn is_hwp(ext: &str) -> bool {
    matches!(ext, "hwp" | "hwpx")
}

/// 문서의 글. 읽을 수 없으면 사용자에게 보여 줄 까닭을 돌려준다.
pub fn text_of(ext: &str, data: &[u8]) -> Result<String, String> {
    let text = if ext == "hwpx" || data.starts_with(b"PK") { hwpx_text(data) } else { hwp5_text(data) }?;
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("이 문서에서 글자를 찾지 못했습니다. \"기본 앱으로 열기\"를 눌러 확인하세요.".into());
    }
    Ok(text)
}

fn unreadable() -> String {
    "한글 문서를 읽지 못했습니다. \"기본 앱으로 열기\"를 눌러 확인하세요.".to_string()
}

fn read_capped(reader: impl Read) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    reader.take(MAX_STREAM).read_to_end(&mut out).map_err(|_| unreadable())?;
    Ok(out)
}

// ───────── HWPX (zip + XML) ─────────

fn hwpx_text(data: &[u8]) -> Result<String, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| unreadable())?;
    let mut sections: Vec<(u32, String)> = archive
        .file_names()
        .filter_map(|name| name.ok().map(|n| n.into_owned()))
        .filter_map(|name| {
            let number = name.strip_prefix("Contents/section")?.strip_suffix(".xml")?.parse().ok()?;
            Some((number, name))
        })
        .collect();
    sections.sort();
    let mut text = String::new();
    for (_, name) in sections {
        let file = archive.by_name(&name).map_err(|_| unreadable())?;
        let xml = String::from_utf8_lossy(&read_capped(file)?).into_owned();
        section_text(&xml, &mut text);
        if text.len() > MAX_TEXT {
            break;
        }
    }
    Ok(text)
}

/// `<hp:t>` 안의 글을 모으고, 문단(`</hp:p>`)마다 줄을 바꾼다.
fn section_text(xml: &str, out: &mut String) {
    let mut rest = xml;
    let mut in_text = false;
    while let Some(start) = rest.find('<') {
        if in_text {
            out.push_str(&unescape(&rest[..start]));
        }
        let Some(end) = rest[start..].find('>') else { break };
        let tag = &rest[start + 1..start + end];
        let name = tag.trim_start_matches('/').split([' ', '/', '\t', '\n']).next().unwrap_or("");
        let closing = tag.starts_with('/');
        let empty = tag.ends_with('/');
        match name {
            "hp:t" if !empty => in_text = !closing,
            "hp:p" if closing => out.push('\n'),
            "hp:lineBreak" if in_text => out.push('\n'),
            "hp:tab" if in_text => out.push('\t'),
            _ => {}
        }
        rest = &rest[start + end + 1..];
    }
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

// ───────── HWP 5 (복합 파일 + 압축된 레코드) ─────────

const TAG_PARA_TEXT: u32 = 67;

fn hwp5_text(data: &[u8]) -> Result<String, String> {
    let mut file = cfb::CompoundFile::open(Cursor::new(data)).map_err(|_| unreadable())?;
    let header = read_capped(file.open_stream("/FileHeader").map_err(|_| unreadable())?)?;
    if header.len() < 40 || !header.starts_with(b"HWP Document File") {
        return Err(unreadable());
    }
    let flags = u32::from_le_bytes([header[36], header[37], header[38], header[39]]);
    let compressed = flags & 1 != 0;
    if flags & 0b10 != 0 {
        return Err("암호가 걸린 한글 문서입니다. \"기본 앱으로 열기\"로 한글에서 여세요.".into());
    }
    if flags & 0b100 != 0 {
        return Err("배포용 한글 문서는 앱 안에서 볼 수 없습니다. \"기본 앱으로 열기\"로 한글에서 여세요.".into());
    }
    let mut text = String::new();
    for number in 0.. {
        let path = format!("/BodyText/Section{number}");
        if !file.is_stream(&path) {
            break;
        }
        let raw = read_capped(file.open_stream(&path).map_err(|_| unreadable())?)?;
        let records = if compressed { read_capped(flate2::read::DeflateDecoder::new(&raw[..]))? } else { raw };
        records_text(&records, &mut text);
        if text.len() > MAX_TEXT {
            break;
        }
    }
    Ok(text)
}

/// 레코드를 차례로 읽어 문단 글(PARA_TEXT)만 모은다.
fn records_text(mut data: &[u8], out: &mut String) {
    while data.len() >= 4 {
        let head = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        data = &data[4..];
        let tag = head & 0x3ff;
        let mut size = (head >> 20) as usize;
        if size == 0xfff {
            if data.len() < 4 {
                return;
            }
            size = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
            data = &data[4..];
        }
        if size > data.len() {
            return;
        }
        if tag == TAG_PARA_TEXT {
            para_text(&data[..size], out);
            out.push('\n');
        }
        data = &data[size..];
    }
}

/// 문단 글은 UTF-16이고, 32보다 작은 값은 조판 부호다. 부호에 따라 1칸 또는 8칸을 차지한다.
fn para_text(bytes: &[u8], out: &mut String) {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    let mut plain = Vec::new();
    let mut i = 0;
    while i < units.len() {
        let c = units[i];
        match c {
            0 | 13 => i += 1,
            10 => {
                plain.push(b'\n' as u16);
                i += 1;
            }
            9 => {
                plain.push(b'\t' as u16);
                i += 8;
            }
            24..=31 => {
                plain.push(if c == 24 { b'-' as u16 } else { b' ' as u16 });
                i += 1;
            }
            1..=23 => i += 8,
            _ => {
                plain.push(c);
                i += 1;
            }
        }
    }
    out.extend(char::decode_utf16(plain).map(|r| r.unwrap_or('\u{fffd}')));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn hwpx_text_is_read_in_section_order() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("Contents/section1.xml", options).unwrap();
        zip.write_all("<hs:sec><hp:p><hp:run><hp:t>둘째 쪽</hp:t></hp:run></hp:p></hs:sec>".as_bytes()).unwrap();
        zip.start_file("Contents/section0.xml", options).unwrap();
        zip.write_all(
            "<hs:sec><hp:p id=\"1\"><hp:run><hp:t>청구 금액 &lt;1,200,000&gt;</hp:t></hp:run><hp:run><hp:t/></hp:run></hp:p>\
             <hp:p><hp:run charPrIDRef=\"0\"><hp:t>첫 줄<hp:lineBreak/>다음 줄</hp:t></hp:run></hp:p></hs:sec>"
                .as_bytes(),
        )
        .unwrap();
        let data = zip.finish().unwrap().into_inner();
        assert_eq!(text_of("hwpx", &data).unwrap(), "청구 금액 <1,200,000>\n첫 줄\n다음 줄\n둘째 쪽");
    }

    fn record(tag: u32, payload: &[u8]) -> Vec<u8> {
        let mut out = ((tag) | ((payload.len() as u32) << 20)).to_le_bytes().to_vec();
        out.extend(payload);
        out
    }

    fn utf16(units: &[u16]) -> Vec<u8> {
        units.iter().flat_map(|u| u.to_le_bytes()).collect()
    }

    fn hwp(flags: u32, section: &[u8]) -> Vec<u8> {
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        let mut header = b"HWP Document File".to_vec();
        header.resize(36, 0);
        header.extend(flags.to_le_bytes());
        header.resize(256, 0);
        file.create_stream("/FileHeader").unwrap().write_all(&header).unwrap();
        file.create_storage("/BodyText").unwrap();
        file.create_stream("/BodyText/Section0").unwrap().write_all(section).unwrap();
        file.flush().unwrap();
        file.into_inner().into_inner()
    }

    #[test]
    fn hwp5_paragraphs_are_read_and_layout_codes_skipped() {
        let mut first: Vec<u16> = vec![2, 0, 0, 0, 0, 0, 0, 2]; // 구역 정의(8칸짜리 조판 부호)
        first.extend("견적서".encode_utf16());
        first.push(13);
        let mut second: Vec<u16> = "합계".encode_utf16().collect();
        second.extend([9, 0, 0, 0, 0, 0, 0, 9]); // 탭
        second.extend("1,200,000".encode_utf16());
        second.push(13);
        let mut records = record(66, &[0; 22]);
        records.extend(record(TAG_PARA_TEXT, &utf16(&first)));
        records.extend(record(68, &[0; 8]));
        records.extend(record(TAG_PARA_TEXT, &utf16(&second)));

        let mut deflater = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        deflater.write_all(&records).unwrap();
        let packed = deflater.finish().unwrap();

        assert_eq!(text_of("hwp", &hwp(1, &packed)).unwrap(), "견적서\n합계\t1,200,000");
        assert_eq!(text_of("hwp", &hwp(0, &records)).unwrap(), "견적서\n합계\t1,200,000", "압축 안 된 문서");
    }

    #[test]
    fn locked_or_broken_hwp_says_why() {
        assert!(text_of("hwp", &hwp(0b11, &[])).unwrap_err().contains("암호"));
        assert!(text_of("hwp", b"not a document").unwrap_err().contains("읽지 못했습니다"));
        assert!(text_of("hwpx", b"PK broken").unwrap_err().contains("읽지 못했습니다"));
    }
}

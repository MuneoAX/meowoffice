//! 대화 보관함: 앱을 껐다 켜도 오피스 대화가 이어지게 데이터 폴더(로그 폴더의 형제)에 저장한다.
//!
//! - `chats.json`: 앱에서 만들었거나 이어 쓴 1:1 대화 세션의 정보(서비스·세션 id·작업 폴더·승인 방식·제목·시각·턴 수).
//!   본문은 넣지 않는다(원본은 각 서비스가 보관하고 `chatlog` 가 읽는다). `runner` 가 만들기·보내기·턴 끝·열쇠 바뀜·닫기 때 갱신한다.
//! - `teams.json`: 팀 채팅방(회의실). 화면 쪽 `ui/office/team.js` 가 만든 JSON 을 그대로 보관한다(본문 포함 — 이 PC 에만).
//! - `meetings/*.md`: 회의록. 팀 채팅방의 '회의록' 이 쓴다. 사용자 문서라 개발 빌드와 같이 쓴다.
//!
//! 개발 빌드(debug)는 `chats.dev.json`·`teams.dev.json` 을 쓴다(`progress.dev.json` 과 같은 규칙 — 설치본과 동시에 떠도 서로 덮어쓰지 않게).
//! 규칙: 이 모듈은 대화 본문·경로를 로그에 남기지 않는다(개수·바이트 수만).

use crate::runner::{Mode, Service};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// 상태 파일 쓰기를 한 줄로 세운다(임시 파일 이름이 파일마다 하나라 동시에 쓰면 서로 덮거나 깨진 내용이 본 파일이 된다).
static WRITING: Mutex<()> = Mutex::new(());
/// 마지막으로 쓴 팀 채팅방 보관본의 `savedAt`(epoch ms). 비동기 명령이 순서를 바꿔 닿아도 옛 사본이 새 사본을 덮지 않게.
/// 잠금 순서: `TEAM_AT` → `WRITING`.
static TEAM_AT: Mutex<u64> = Mutex::new(0);

/// 1:1 대화 정보를 남겨 두는 기간(마지막 활동 기준).
const KEEP: Duration = Duration::from_secs(30 * 86400);
/// 1:1 대화 정보를 남겨 두는 개수(최근 활동 순).
const MAX_CHATS: usize = 300;
/// 팀 채팅방 파일 크기 상한.
const MAX_TEAM_BYTES: usize = 20 * 1024 * 1024;
/// 회의록 한 편 크기 상한.
const MAX_MINUTES_BYTES: usize = 4 * 1024 * 1024;

/// 저장해 두는 1:1 대화 세션 정보.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SavedChat {
    pub service: Service,
    /// 서비스 세션 id.
    pub id: String,
    /// 작업 폴더.
    pub cwd: String,
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub title: String,
    /// Claude: 이 폴더의 설정·MCP 를 불러도 되는지.
    #[serde(default)]
    pub trusted: bool,
    /// Claude: 아직 첫 턴 전인 사본의 원본 세션 id.
    #[serde(default)]
    pub fork_src: Option<String>,
    /// Claude: 기록 파일이 생겼는지.
    #[serde(default)]
    pub started: bool,
    /// 이미 있던 세션을 열기만 해서 등록됐는지(`Session::adopted`).
    #[serde(default)]
    pub adopted: bool,
    pub started_at: String,
    pub last_at: String,
    #[serde(default)]
    pub turn_no: u32,
}

/// `chats.json` 의 모양.
#[derive(Serialize, Deserialize, Default)]
struct ChatsFile {
    #[serde(default)]
    v: u32,
    #[serde(default)]
    chats: Vec<SavedChat>,
}

/// 데이터 폴더(로그 폴더의 부모). 시험(`cargo test`)에서는 임시 폴더 — 실행기 시험이 실제 `chats.dev.json` 에 가짜 대화를 남기지 않게.
fn base() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("meow-chatstore-test-{}", std::process::id()));
    }
    let logs = crate::applog::dir();
    logs.parent().map(Path::to_path_buf).unwrap_or(logs)
}

/// 데이터 폴더 안 상태 파일 경로. 개발 빌드는 `<이름>.dev.json`.
fn state_file(stem: &str) -> PathBuf {
    base().join(if cfg!(debug_assertions) { format!("{stem}.dev.json") } else { format!("{stem}.json") })
}

/// 회의록 폴더.
pub fn meetings_dir() -> PathBuf {
    base().join("meetings")
}

/// 임시 파일에 쓴 뒤 바꿔 끼운다(쓰다 끊겨도 이전 파일이 남게). 쓰기는 `WRITING` 으로 한 번에 하나만.
///
/// # 인자
/// - `path`: 본 파일 경로
/// - `data`: 쓸 내용
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

/// RFC 3339 시각부터 지금까지 흐른 시간(미래·못 읽는 값은 0).
pub fn since(iso: &str) -> Duration {
    chrono::DateTime::parse_from_rfc3339(iso)
        .ok()
        .and_then(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).to_std().ok())
        .unwrap_or_default()
}

/// 보관 기간이 지난 것을 빼고 최근 활동 순으로 `MAX_CHATS` 개만 남긴다.
///
/// # 인자
/// - `v`: 대화 정보들
/// - `age`: 시각 문자열 → 흐른 시간(시험에서 바꿔 끼움)
fn prune_with(v: &mut Vec<SavedChat>, age: impl Fn(&str) -> Duration) {
    v.retain(|c| !c.id.is_empty() && age(&c.last_at) < KEEP);
    v.sort_by(|a, b| b.last_at.cmp(&a.last_at));
    v.truncate(MAX_CHATS);
}

/// 저장된 1:1 대화 정보(없거나 못 읽으면 빈 목록).
pub fn load_chats() -> Vec<SavedChat> {
    let mut v = std::fs::read_to_string(state_file("chats"))
        .ok()
        .and_then(|s| serde_json::from_str::<ChatsFile>(&s).ok())
        .map(|f| f.chats)
        .unwrap_or_default();
    prune_with(&mut v, since);
    v
}

/// 1:1 대화 정보를 저장한다(보관 기간·개수 상한 적용). 실패는 경고 로그만.
pub fn save_chats(mut v: Vec<SavedChat>) {
    prune_with(&mut v, since);
    let n = v.len();
    let res = serde_json::to_vec(&ChatsFile { v: 1, chats: v }).map_err(std::io::Error::other).and_then(|b| write_atomic(&state_file("chats"), &b));
    if let Err(e) = res {
        log::warn!("대화 정보 저장 실패({n}개): {}", e.kind());
    }
}

/// 팀 채팅방 보관본(없으면 None — 화면이 예전 localStorage 값으로 대신하고 다음 저장 때 파일로 옮긴다).
///
/// # 참조
/// UI 의 `invoke('team_store_load')`(office/team.js restore) 가 호출.
#[tauri::command(async)]
pub fn team_store_load() -> Option<String> {
    std::fs::read_to_string(state_file("teams")).ok().filter(|s| serde_json::from_str::<serde_json::Value>(s).is_ok())
}

/// 팀 채팅방 보관본을 쓴다. JSON 이 아니거나 너무 크면 거부하고, 이미 쓴 것보다 옛 사본(`savedAt` 이 작음)이면 건너뛴다.
///
/// # 인자
/// - `data`: team.js 가 만든 JSON 문자열(`{ v, savedAt, rooms }`)
///
/// # 참조
/// UI 의 `invoke('team_store_save')`(office/team.js save) 가 호출.
#[tauri::command(async)]
pub fn team_store_save(data: String) -> Result<(), String> {
    if data.len() > MAX_TEAM_BYTES {
        return Err("too_large".into());
    }
    let v = serde_json::from_str::<serde_json::Value>(&data).map_err(|_| "bad_json".to_string())?;
    let at = v.get("savedAt").and_then(serde_json::Value::as_u64).unwrap_or(0);
    let mut last = TEAM_AT.lock().unwrap_or_else(|e| e.into_inner());
    if at < *last {
        log::debug!("팀 채팅방 저장 건너뜀: 더 새 사본을 이미 씀");
        return Ok(());
    }
    write_atomic(&state_file("teams"), data.as_bytes()).map_err(|e| {
        log::warn!("팀 채팅방 저장 실패({}바이트): {}", data.len(), e.kind());
        e.to_string()
    })?;
    *last = at;
    Ok(())
}

/// 파일 이름에 쓸 수 없는 글자를 빼고 앞 40자만.
fn safe_name(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { ' ' } else { c })
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let t: String = t.chars().take(40).collect();
    let t = t.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    if t.is_empty() { "meeting".into() } else { t }
}

/// 회의록을 `meetings/<날짜 시각> <제목>.md` 로 저장한다(같은 이름이 있으면 번호를 붙임).
///
/// # 인자
/// - `title`: 회의 제목(파일 이름에 씀)
/// - `body`: 마크다운 본문
///
/// # 반환
/// 저장한 파일 이름(폴더 제외). 실패는 오류 문자열.
///
/// # 참조
/// UI 의 `invoke('minutes_save')`(office/team.js) 가 호출.
#[tauri::command(async)]
pub fn minutes_save(title: String, body: String) -> Result<String, String> {
    if body.trim().is_empty() {
        return Err("empty".into());
    }
    if body.len() > MAX_MINUTES_BYTES {
        return Err("too_large".into());
    }
    let dir = meetings_dir();
    let stem = format!("{} {}", chrono::Local::now().format("%Y-%m-%d %H%M"), safe_name(&title));
    let mut name = format!("{stem}.md");
    let mut n = 2;
    while dir.join(&name).exists() {
        name = format!("{stem} ({n}).md");
        n += 1;
    }
    write_atomic(&dir.join(&name), body.as_bytes()).map_err(|e| {
        log::warn!("회의록 저장 실패({}바이트): {}", body.len(), e.kind());
        e.to_string()
    })?;
    log::info!("회의록 저장({}바이트)", body.len());
    Ok(name)
}

/// 저장한 회의록 파일을 기본 앱으로 연다. 이름만 받는다(폴더 구분자·`..` 거부).
///
/// # 참조
/// UI 의 `invoke('minutes_open')`(office/team.js) 가 호출.
#[tauri::command(async)]
pub fn minutes_open(file: String) -> Result<(), String> {
    // `/`·`\` 를 막으면 폴더 밖으로 못 나간다 — ".." 은 "음... 그래서" 같은 제목에 흔해서 막지 않는다. `:` 는 Windows 드라이브 상대 경로(C:x.md) 방지
    if file.is_empty() || file.contains(['/', '\\', ':']) || !file.ends_with(".md") {
        return Err("bad_name".into());
    }
    let p = meetings_dir().join(&file);
    if !p.is_file() {
        return Err("not_found".into());
    }
    crate::open_link(&p.display().to_string())
}

/// 회의록 폴더를 연다(없으면 만든다).
///
/// # 참조
/// UI 의 `invoke('minutes_dir_open')`(office/team.js) 가 호출.
#[tauri::command(async)]
pub fn minutes_dir_open() -> Result<(), String> {
    let d = meetings_dir();
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    crate::open_link(&d.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, last_at: &str) -> SavedChat {
        SavedChat {
            service: Service::Claude,
            id: id.into(),
            cwd: "C:/w".into(),
            mode: Mode::AcceptEdits,
            title: String::new(),
            trusted: true,
            fork_src: None,
            started: true,
            adopted: false,
            started_at: last_at.into(),
            last_at: last_at.into(),
            turn_no: 1,
        }
    }

    #[test]
    fn prune_drops_old_and_keeps_recent_first() {
        let mut v = vec![chat("a", "2026-01-01T00:00:00Z"), chat("b", "2026-01-03T00:00:00Z"), chat("", "2026-01-04T00:00:00Z"), chat("old", "2025-01-01T00:00:00Z")];
        prune_with(&mut v, |t| if t.starts_with("2025") { KEEP * 2 } else { Duration::ZERO });
        assert_eq!(v.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
    }

    #[test]
    fn prune_caps_count() {
        let mut v: Vec<SavedChat> = (0..MAX_CHATS + 5).map(|i| chat(&format!("s{i:04}"), &format!("2026-01-01T00:{:02}:{:02}Z", i / 60 % 60, i % 60))).collect();
        prune_with(&mut v, |_| Duration::ZERO);
        assert_eq!(v.len(), MAX_CHATS);
    }

    #[test]
    fn saved_chat_roundtrip_and_old_fields_default() {
        let c = chat("x", "2026-01-01T00:00:00Z");
        let back: SavedChat = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
        let min: SavedChat = serde_json::from_str(r#"{"service":"codex","id":"t1","cwd":"/w","started_at":"x","last_at":"x"}"#).unwrap();
        assert_eq!((min.mode, min.turn_no, min.fork_src), (Mode::Ask, 0, None));
    }

    #[test]
    fn since_handles_bad_and_future() {
        assert_eq!(since("nope"), Duration::ZERO);
        assert_eq!(since("2999-01-01T00:00:00Z"), Duration::ZERO);
        assert!(since("2020-01-01T00:00:00Z") > Duration::from_secs(86400));
    }

    #[test]
    fn safe_name_strips_path_chars() {
        assert_eq!(safe_name("a/b\\c:d*?\"<>|e"), "a b c d e");
        assert_eq!(safe_name("  ..  "), "meeting");
        assert_eq!(safe_name(&"가".repeat(60)).chars().count(), 40);
        // 제목 가운데 "..." 은 남고, 그 이름으로 [열기]가 거부되지 않아야 한다
        assert_eq!(safe_name("음... 이거 어떻게 할까"), "음... 이거 어떻게 할까");
        assert_eq!(minutes_open("2026-12-01 1830 음... 이거.md".into()), Err("not_found".into()));
        for bad in ["../x.md", "a/b.md", "a\\b.md", "C:x.md", "x.txt", ""] {
            assert_eq!(minutes_open(bad.into()), Err("bad_name".into()), "{bad}");
        }
    }
}

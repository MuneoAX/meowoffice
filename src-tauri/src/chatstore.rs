//! 대화 보관함: 앱을 껐다 켜도 오피스 대화가 이어지게 데이터 폴더(로그 폴더의 형제)에 저장한다.
//!
//! - `chats.json`: 앱에서 만들었거나 이어 쓴 1:1 대화 세션의 정보(서비스·세션 id·작업 폴더·승인 방식·제목·시각·턴 수).
//!   본문은 넣지 않는다(원본은 각 서비스가 보관하고 `chatlog` 가 읽는다). `runner` 가 만들기·보내기·턴 끝·열쇠 바뀜·닫기 때 갱신한다.
//! - `residents.json`: 상시근로자 고양이의 본 대화(프로필·예약 작업·실행 기록 포함)와 예약 실행 대화. 형식은 `chats.json` 과 같고,
//!   옛 버전이 모르는 파일이라 그 버전이 `chats.json` 을 다시 써도 프로필이 지워지지 않는다(예전에 `chats.json` 안에 둔 것은 읽어서 옮긴다).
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
/// 예약 실행 대화를 남겨 두는 기간·개수(실행 기록 [열기] 용).
const KEEP_JOB_RUNS: Duration = Duration::from_secs(7 * 86400);
const MAX_JOB_RUNS: usize = 60;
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
    /// 대화창에서 고른 모델(None = 서비스 설정대로).
    #[serde(default)]
    pub model: Option<String>,
    /// Codex: 모델을 기본값으로 되돌려 달라고 함(다음 턴에 한 번 적용 — `Session::model_reset`).
    #[serde(default)]
    pub model_reset: bool,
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
    /// 있으면 상시근로자 고양이의 본 대화(보관 기간·개수 정리에서 빠짐).
    #[serde(default)]
    pub resident: Option<Resident>,
    /// 있으면 예약 실행용 임시 대화(주인 고양이의 `Resident::rid`) — 고양이로 보이지 않는다.
    #[serde(default)]
    pub job_of: Option<String>,
    /// 있으면 이 대화와 이어진 슬랙 스레드(없으면 칸을 쓰지 않는다).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slack: Option<crate::slack::Link>,
}

/// 상시근로자 고양이 프로필. 서비스·작업 폴더·승인 방식은 `SavedChat` 의 칸을 쓴다.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Resident {
    /// 바뀌지 않는 id(대화 열쇠가 바뀌어도 실행 기록이 따라감).
    #[serde(default)]
    pub rid: String,
    pub name: String,
    /// 품종(빈 값 = 열쇠로 정해짐).
    #[serde(default)]
    pub breed: String,
    /// "office" | "marketing" | "planning" | "designer" | "support" | "finance" | "hr" | "legal" | "management" (id 는 저장값이라 바꾸지 않음, 표시 이름은 i18n).
    pub position: String,
    /// 예약 실행을 본 대화에 이어서(기본 false = 실행마다 새 대화).
    #[serde(default)]
    pub keep: bool,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub skill: Skill,
    #[serde(default)]
    pub jobs: Vec<Job>,
    /// 최근 실행 기록(최신이 뒤).
    #[serde(default)]
    pub runs: Vec<Run>,
    /// 하루 실행 상한용: 날짜(`%Y-%m-%d`)와 그날 시작한 실행 수.
    #[serde(default)]
    pub day: String,
    #[serde(default)]
    pub day_runs: u32,
}

/// 고른 스킬: 프리셋 id 하나 또는 직접 입력(둘 다 없으면 스킬 없음).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Skill {
    #[serde(default)]
    pub preset: Option<String>,
    #[serde(default)]
    pub custom: Option<String>,
}

/// 예약 작업.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Job {
    pub id: String,
    pub title: String,
    pub prompt: String,
    pub when: When,
    #[serde(default)]
    pub on: bool,
    /// 처리한 마지막 예정 시각(지역 벽시계 `%Y-%m-%dT%H:%M`).
    #[serde(default)]
    pub last: String,
    /// 연속 실패 수.
    #[serde(default)]
    pub fails: u8,
}

/// 예약 종류(cron 식 없이 세 가지만).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum When {
    /// 간격(분).
    Every { min: u32 },
    /// 매일·요일 시각(`HH:MM`, days 는 0=일…6=토, 비면 매일).
    At {
        hm: String,
        #[serde(default)]
        days: Vec<u8>,
    },
    /// 한 번(지역 시각 `%Y-%m-%dT%H:%M`).
    Once { at: String },
}

/// 실행 기록 한 줄. `result` = running | done | failed | interrupted | skipped_missed | skipped_busy | skipped_cap | skipped_talking.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Run {
    pub job: String,
    pub due: String,
    #[serde(default)]
    pub started: String,
    #[serde(default)]
    pub ended: Option<String>,
    pub result: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub denied: u32,
    /// 실행한 대화 열쇠(끝날 때의 열쇠).
    #[serde(default)]
    pub key: String,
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
    // 상시근로자 본 대화는 늘 남기고, 예약 실행 대화는 따로 적게(사용자 대화 300개 몫을 밀어내지 않게)
    v.retain(|c| !c.id.is_empty() && (c.resident.is_some() || age(&c.last_at) < if c.job_of.is_some() { KEEP_JOB_RUNS } else { KEEP }));
    v.sort_by(|a, b| b.last_at.cmp(&a.last_at));
    let (mut chats, mut runs) = (0, 0);
    v.retain(|c| match (&c.resident, &c.job_of) {
        (Some(_), _) => true,
        (None, Some(_)) => {
            runs += 1;
            runs <= MAX_JOB_RUNS
        }
        _ => {
            chats += 1;
            chats <= MAX_CHATS
        }
    });
}

/// 상태 파일 하나의 대화 목록(없거나 못 읽으면 빈 목록).
fn read_chats(stem: &str) -> Vec<SavedChat> {
    std::fs::read_to_string(state_file(stem)).ok().and_then(|s| serde_json::from_str::<ChatsFile>(&s).ok()).map(|f| f.chats).unwrap_or_default()
}

/// 상시근로자 몫(본 대화·예약 실행 대화)인지 — `residents.json` 에 따로 둔다(옛 버전이 `chats.json` 을 다시 쓰며 모르는 칸을 지우거나 30일 정리로 없애지 않게).
fn resident_side(c: &SavedChat) -> bool {
    c.resident.is_some() || c.job_of.is_some()
}

/// 두 파일을 합친다: `residents.json` 이 먼저이고, `chats.json` 에 같은 대화가 또 있으면(이번 빌드가 예전에 그 안에 쓴 것·옛 버전이 칸을 지운 사본) 버린다.
fn merge_chats(residents: Vec<SavedChat>, chats: Vec<SavedChat>) -> Vec<SavedChat> {
    let mut v = residents;
    for c in chats {
        if !v.iter().any(|x| x.service == c.service && x.id == c.id) {
            v.push(c);
        }
    }
    v
}

/// 저장된 1:1 대화 정보(두 파일을 합친 것).
pub fn load_chats() -> Vec<SavedChat> {
    let mut v = merge_chats(read_chats("residents"), read_chats("chats"));
    prune_with(&mut v, since);
    v
}

/// 1:1 대화 정보를 저장한다(보관 기간·개수 상한 적용): 상시근로자 몫은 `residents.json`, 나머지는 `chats.json`. 실패는 경고 로그만.
pub fn save_chats(mut v: Vec<SavedChat>) {
    prune_with(&mut v, since);
    let (res, chats): (Vec<SavedChat>, Vec<SavedChat>) = v.into_iter().partition(resident_side);
    for (stem, list) in [("residents", res), ("chats", chats)] {
        let n = list.len();
        let r = serde_json::to_vec(&ChatsFile { v: 1, chats: list }).map_err(std::io::Error::other).and_then(|b| write_atomic(&state_file(stem), &b));
        if let Err(e) = r {
            log::warn!("대화 정보 저장 실패({stem}, {n}개): {}", e.kind());
        }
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
pub(crate) fn safe_name(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| if c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { ' ' } else { c })
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    let t: String = t.chars().take(40).collect();
    let t = t.trim_matches(|c: char| c == '.' || c.is_whitespace()).to_string();
    if t.is_empty() { "meeting".into() } else { t }
}

/// 회의록 파일 이름으로 쓸 수 있는지. `/`·`\` 를 막으면 폴더 밖으로 못 나간다 — ".." 은 "음... 그래서" 같은 제목에 흔해서 막지 않는다. `:` 는 Windows 드라이브 상대 경로(C:x.md) 방지
fn minutes_name_ok(file: &str) -> bool {
    !file.is_empty() && !file.contains(['/', '\\', ':']) && file.ends_with(".md")
}

/// 회의록을 `meetings/<날짜 시각> <제목>.md` 로 저장한다(같은 이름이 있으면 번호를 붙임).
/// `file` 을 주면(그 방의 앞 회의록 파일 이름) 새 파일을 만들지 않고 그 파일을 덮어쓴다 — 바퀴마다 자동으로 쓰는 회의록이 쌓이지 않게.
///
/// # 인자
/// - `title`: 회의 제목(파일 이름에 씀)
/// - `body`: 마크다운 본문
/// - `file`: 덮어쓸 파일 이름(폴더 제외). 없거나 쓸 수 없는 이름이면 새 파일
///
/// # 반환
/// 저장한 파일 이름(폴더 제외). 실패는 오류 문자열.
///
/// # 참조
/// UI 의 `invoke('minutes_save')`(office/team.js) 가 호출.
#[tauri::command(async)]
pub fn minutes_save(title: String, body: String, file: Option<String>) -> Result<String, String> {
    if body.trim().is_empty() {
        return Err("empty".into());
    }
    if body.len() > MAX_MINUTES_BYTES {
        return Err("too_large".into());
    }
    let dir = meetings_dir();
    let name = match file.filter(|f| minutes_name_ok(f)) {
        Some(f) => f,
        None => {
            let stem = format!("{} {}", chrono::Local::now().format("%Y-%m-%d %H%M"), safe_name(&title));
            let mut name = format!("{stem}.md");
            let mut n = 2;
            while dir.join(&name).exists() {
                name = format!("{stem} ({n}).md");
                n += 1;
            }
            name
        }
    };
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
    if !minutes_name_ok(&file) {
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
            model: None,
            model_reset: false,
            fork_src: None,
            started: true,
            adopted: false,
            started_at: last_at.into(),
            last_at: last_at.into(),
            turn_no: 1,
            resident: None,
            job_of: None,
            slack: None,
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
        assert_eq!((min.mode, min.turn_no, min.fork_src, min.resident, min.job_of), (Mode::Ask, 0, None, None, None));
        let mut r = chat("r", "2026-01-01T00:00:00Z");
        let job = Job { id: "j".into(), title: "t".into(), prompt: "p".into(), when: When::At { hm: "09:00".into(), days: vec![1] }, on: true, last: String::new(), fails: 0 };
        r.resident = Some(Resident { rid: "r1".into(), name: "나비".into(), position: "office".into(), jobs: vec![job], ..Default::default() });
        let back: SavedChat = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert_eq!(back, r);
        let w: When = serde_json::from_str(r#"{"kind":"every","min":30}"#).unwrap();
        assert_eq!(w, When::Every { min: 30 });
    }

    /// 상시근로자 몫은 따로 쓰고, 합칠 때는 residents 쪽이 이기며 chats 의 같은 대화(칸이 지워진 사본)는 버린다.
    #[test]
    fn residents_split_and_merge() {
        let mut res = chat("res", "2026-01-01T00:00:00Z");
        res.resident = Some(Resident { rid: "r1".into(), name: "n".into(), position: "office".into(), ..Default::default() });
        let mut run = chat("run", "2026-01-01T00:00:00Z");
        run.job_of = Some("r1".into());
        let (side, rest): (Vec<SavedChat>, Vec<SavedChat>) = vec![res.clone(), run.clone(), chat("u", "x")].into_iter().partition(resident_side);
        assert_eq!((side.len(), rest[0].id.as_str()), (2, "u"));
        let stripped = chat("res", "2026-01-02T00:00:00Z"); // 옛 버전이 resident 칸을 지우고 다시 쓴 사본
        let v = merge_chats(vec![res, run], vec![stripped, chat("u", "x")]);
        assert_eq!(v.len(), 3);
        assert!(v.iter().find(|c| c.id == "res").unwrap().resident.is_some());
    }

    #[test]
    fn prune_keeps_residents_and_caps_job_runs() {
        let mut res = chat("res", "2025-01-01T00:00:00Z");
        res.resident = Some(Resident { rid: "r1".into(), name: "n".into(), position: "office".into(), ..Default::default() });
        let mut v = vec![res, chat("old", "2025-01-01T00:00:00Z")];
        for i in 0..MAX_JOB_RUNS + 3 {
            let mut c = chat(&format!("j{i:03}"), &format!("2026-01-01T00:{:02}:00Z", i % 60));
            c.job_of = Some("r1".into());
            v.push(c);
        }
        // 2025 = 30일 넘음: 상주 대화만 남고 실행 대화는 개수 상한
        prune_with(&mut v, |t| if t.starts_with("2025") { KEEP * 2 } else { Duration::ZERO });
        assert!(v.iter().any(|c| c.id == "res") && !v.iter().any(|c| c.id == "old"));
        assert_eq!(v.iter().filter(|c| c.job_of.is_some()).count(), MAX_JOB_RUNS);
        // 실행 대화는 7일, 사용자 대화는 30일
        let mut run = chat("jold", "x");
        run.job_of = Some("r1".into());
        let mut v2 = vec![run, chat("u", "x")];
        prune_with(&mut v2, |_| KEEP_JOB_RUNS * 2);
        assert_eq!(v2.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["u"]);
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
            assert!(!minutes_name_ok(bad), "{bad}"); // minutes_save 는 이런 이름을 덮어쓰지 않고 새 파일을 만든다
        }
    }
}

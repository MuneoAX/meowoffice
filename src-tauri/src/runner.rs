//! 채팅 실행기 공통 계층 — 오피스 채팅이 Claude(`claude -p`)·Codex(app-server)·Antigravity(`agy -p=`)에 말을 걸고 답을 받는 통로.
//! 설계서: docs/CHAT-DESIGN.md. 세션은 Rust 가 소유하고 오피스 창은 붙었다 떼는 뷰다(창이 닫혀도 턴은 계속).
//!
//! - 공통 형식: `Service`·`SessionSpec`·`Mode`·`ChatState`·`AgentEvent`·`ErrCode`.
//! - 상태 머신: 순수 함수 `step` 하나로만 전이한다(8.1 표). 동시 실행 수(`Runner::active`)는 전이에서 자동으로 맞춘다(불변식 ≤ 3).
//! - 전달: 오피스 창으로 `chat` 이벤트 `{key, seq, ev}`. 현재 턴의 이벤트만 세션별 버퍼에 두고 본문은 디스크에 저장하지 않는다.
//! - 충돌 판정: 다른 프로세스가 쥐고 있을 수 있으면 보기만(4장). 탈출구는 사본으로 이어가기(`chat_fork`).
//! - 로그 규칙(10.1): 이 모듈 계열(`runner*`·`appserver`·`chatlog`)은 대화 본문·도구 입출력·명령·경로 전체·RPC 내용을 로그에 넣지 않는다.
//!   로그에는 `log_line` 등 요약 함수의 반환값(종류·글자 수)만 쓴다.

use crate::appserver::AppServer;
use crate::jobobj::Job;
use crate::chatstore::{self, Resident, SavedChat};
use crate::{chatlog, codex, config, local, office, permit, resident, runner_agy, runner_claude, runner_codex, skills, slack};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

/// 전체 동시 답변 수 상한(세션당 턴은 1개).
pub const MAX_ACTIVE_TURNS: usize = 3;
/// 현재 턴 이벤트 버퍼 상한(개수·바이트). 넘으면 이어진 `Delta` 를 합쳐 줄인다.
const LIVE_MAX_EVENTS: usize = 2000;
const LIVE_MAX_BYTES: usize = 1 << 20;
/// 턴이 끝난 뒤에도 세션을 "소유"로 보는 시간(늦게 도착하는 전역 훅 이벤트 흡수).
const OWNED_GRACE: Duration = Duration::from_secs(30);
/// 첫 이벤트가 이 시간 안에 안 오면 시작 실패(8.1).
const SEND_TIMEOUT: Duration = Duration::from_secs(60);
/// 중단 요청 뒤 이 시간이 지나면 강제 종료(8.1).
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(5);
/// 턴 중 이 시간 동안 이벤트가 없으면 `Notice{quiet}` 만 표시.
const QUIET_NOTICE: Duration = Duration::from_secs(300);
/// 대기·보기만 세션이 이 시간 동안 조용하면 등록부에서 정리.
const PRUNE_AFTER: Duration = Duration::from_secs(2 * 3600);
/// 채팅 세션 목록(`chat_sessions`)에서 조용한 세션을 뺄 시간(7.6: 마지막 활동 후 30분).
const LIST_WINDOW: Duration = Duration::from_secs(30 * 60);
/// 상시근로자 고양이 수 상한.
const MAX_RESIDENTS: usize = 10;
/// Codex 소유 스레드가 없고 이 시간 동안 요청이 없으면 app-server 종료.
const CODEX_IDLE: Duration = Duration::from_secs(600);

// ── 공통 형식 ───────────────────────────────────────────────────────────────

/// 대화 서비스. 고양이 열쇠 접두: Claude `L:`, Codex `P:chatgpt:`, Antigravity `P:antigravity:`.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    #[serde(alias = "Claude")]
    Claude,
    #[serde(alias = "chatgpt", alias = "Codex")]
    Codex,
    #[serde(alias = "Antigravity")]
    Antigravity,
}

impl Service {
    /// 사무실·권한 카드가 쓰는 서비스 이름: "claude" | "chatgpt" | "antigravity".
    pub fn provider(self) -> &'static str {
        match self {
            Service::Claude => "claude",
            Service::Codex => "chatgpt",
            Service::Antigravity => "antigravity",
        }
    }

    /// 서비스 세션 id → 고양이 열쇠.
    pub fn key(self, id: &str) -> String {
        match self {
            Service::Claude => format!("L:{id}"),
            Service::Codex => format!("P:chatgpt:{id}"),
            Service::Antigravity => format!("P:antigravity:{id}"),
        }
    }

    /// 열쇠 → (서비스, 세션 id). 클라우드(`C:`)·모르는 접두는 None.
    pub fn parse_key(key: &str) -> Option<(Service, String)> {
        let (svc, id) = if let Some(id) = key.strip_prefix("L:") {
            (Service::Claude, id)
        } else if let Some(id) = key.strip_prefix("P:chatgpt:") {
            (Service::Codex, id)
        } else if let Some(id) = key.strip_prefix("P:antigravity:") {
            (Service::Antigravity, id)
        } else {
            return None;
        };
        (!id.is_empty()).then(|| (svc, id.to_string()))
    }
}

/// 승인 방식. Claude: Ask=manual / AcceptEdits / ReadOnly=plan / UserDefault=플래그 생략.
/// Codex: Ask·AcceptEdits=approvalPolicy on-request, ReadOnly=never+read-only, UserDefault=둘 다 생략.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// 결재 받기(기본).
    #[default]
    Ask,
    /// 파일 수정은 자동.
    #[serde(alias = "acceptEdits")]
    AcceptEdits,
    /// 읽기만.
    #[serde(alias = "readOnly")]
    ReadOnly,
    /// 사용자가 서비스 설정에 둔 값.
    #[serde(alias = "userDefault")]
    UserDefault,
}

/// 세션 생성 명세(설계서 3.2). `role`·`ephemeral` 은 회의실(2단계)이 쓸 자리로 1단계에서 미리 잡아 둔 것(아직 만드는 곳 없음).
#[allow(dead_code)]
#[derive(Clone, Debug)]
pub struct SessionSpec {
    pub service: Service,
    pub cwd: PathBuf,
    pub resume: Option<String>,
    pub fork: bool,
    pub mode: Mode,
    pub role: Option<String>,
    pub ephemeral: bool,
}

/// 대화 세션 상태(8.1).
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum ChatState {
    ViewOnly,
    Idle,
    Sending,
    Streaming,
    AwaitingApproval,
    Interrupting,
    Error,
}

impl ChatState {
    /// 동시 실행 수에 들어가는 상태인지.
    pub fn is_active(self) -> bool {
        matches!(self, ChatState::Sending | ChatState::Streaming | ChatState::AwaitingApproval | ChatState::Interrupting)
    }
}

/// 도구 종류(대화 목록 아이콘용).
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum ToolKind {
    Command,
    File,
    Mcp,
    Web,
    Other,
}

/// 턴 결과.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Done,
    Failed,
    Interrupted,
}

/// 오류 분류. 문구는 UI 사전에서(문자열로 전달). 종료 코드 같은 세부는 로그에만.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum ErrCode {
    Auth,
    Limit,
    NoCli,
    Spawn,
    ProcessExit,
    Timeout,
    AppServerExit,
    Rpc,
    /// Antigravity: 문지기 훅이 걸리지 않은 턴이라 멈춤(runner_agy).
    NoGate,
    /// 권한 서버가 포트를 못 잡아 채팅 결재 훅을 붙일 수 없음(runner_claude).
    HookPort,
    Unknown,
}

impl ErrCode {
    /// 로그·이유 문자열용 이름(serde 이름과 같음).
    pub fn as_str(self) -> &'static str {
        match self {
            ErrCode::Auth => "auth",
            ErrCode::Limit => "limit",
            ErrCode::NoCli => "no_cli",
            ErrCode::Spawn => "spawn",
            ErrCode::ProcessExit => "process_exit",
            ErrCode::Timeout => "timeout",
            ErrCode::AppServerExit => "app_server_exit",
            ErrCode::Rpc => "rpc",
            ErrCode::NoGate => "no_gate",
            ErrCode::HookPort => "hook_port",
            ErrCode::Unknown => "unknown",
        }
    }
}

/// 실행기 → UI 이벤트(설계서 3.2). `serde(tag = "t")`.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum AgentEvent {
    State { state: ChatState, reason: Option<String> },
    Rekey { to: String },
    UserMessage { id: String, text: String },
    TurnStart { turn: String },
    Delta { item: String, text: String },
    Message { item: String, text: String },
    ToolStart { item: String, kind: ToolKind, title: String, detail: String },
    ToolEnd { item: String, ok: bool, summary: String },
    Approval { permit: String, question: bool },
    ApprovalDone { permit: String },
    Usage { input: u64, output: u64, cached: u64, cost_usd: Option<f64>, context_pct: Option<f64> },
    TurnEnd { turn: String, outcome: Outcome, error: Option<ErrCode> },
    Notice { code: String },
}

/// 이벤트 요약(로그 전용). 종류와 글자 수만 — 본문·제목·상세·요약·질문은 절대 넣지 않는다.
///
/// # 인자
/// - `ev`: 이벤트
///
/// # 반환
/// 예: `delta len=12`, `tool_start kind=command`, `turn_end outcome=done`.
pub fn log_line(ev: &AgentEvent) -> String {
    let n = |s: &str| s.chars().count();
    match ev {
        AgentEvent::State { state, reason } => format!("state {:?} reason={}", state, reason.as_deref().unwrap_or("-")),
        AgentEvent::Rekey { .. } => "rekey".into(),
        AgentEvent::UserMessage { text, .. } => format!("user_message len={}", n(text)),
        AgentEvent::TurnStart { .. } => "turn_start".into(),
        AgentEvent::Delta { text, .. } => format!("delta len={}", n(text)),
        AgentEvent::Message { text, .. } => format!("message len={}", n(text)),
        AgentEvent::ToolStart { kind, title, detail, .. } => format!("tool_start kind={:?} title_len={} detail_len={}", kind, n(title), n(detail)),
        AgentEvent::ToolEnd { ok, summary, .. } => format!("tool_end ok={ok} summary_len={}", n(summary)),
        AgentEvent::Approval { question, .. } => format!("approval question={question}"),
        AgentEvent::ApprovalDone { .. } => "approval_done".into(),
        AgentEvent::Usage { input, output, cached, .. } => format!("usage in={input} out={output} cached={cached}"),
        AgentEvent::TurnEnd { outcome, error, .. } => format!("turn_end outcome={:?} error={}", outcome, error.map(|e| e.as_str()).unwrap_or("-")),
        AgentEvent::Notice { code } => format!("notice {code}"),
    }
}

// ── 상태 머신 ───────────────────────────────────────────────────────────────

/// 상태 전이를 일으키는 사건(8.1 표의 "사건" 열).
#[derive(Clone, Debug, PartialEq)]
pub enum Trigger {
    /// 보기만 상태의 주기 재판정(충돌 있음 여부).
    Recheck { conflict: bool },
    /// 사용자가 확인한 "여기서 이어받기".
    Takeover,
    /// `chat_send`(재판정 결과·동시 실행 여유).
    Send { conflict: bool, capacity: bool },
    /// 첫 `TurnStart`/`Delta` 등 턴 이벤트.
    FirstEvent,
    /// 시작 실패(실행 파일 없음·RPC 오류).
    StartFailed,
    /// 첫 이벤트 60초 대기 초과.
    SendTimeout,
    /// `chat_interrupt`.
    Interrupt,
    /// 승인 요청 도착.
    ApprovalOpen,
    /// 승인 요청 모두 해소(수락·거절·자동 수락·다른 곳에서 해소).
    ApprovalClosed,
    /// 승인 30분 초과.
    ApprovalTimeout,
    /// 턴 종료.
    TurnEnd(Outcome),
    /// 프로세스·app-server 죽음. 지금 어댑터는 `TurnEnd{failed}` 로 알리므로 아직 보내는 곳은 없지만 8.1 표의 행이라 상태 머신에 둔다.
    #[allow(dead_code)]
    ProcessDied,
    /// 중단 5초 초과.
    InterruptTimeout,
    /// `chat_open` 재진입(충돌 있음 여부).
    Reopen { conflict: bool },
}

/// 전이와 함께 호출한 쪽이 수행할 동작.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// 턴 시작(프로세스·RPC).
    StartTurn,
    /// 보기만이라 거부.
    RejectViewOnly,
    /// 동시 실행 초과로 거부.
    RejectBusy,
    /// 진행 중 턴 중단(프로세스 종료·turn/interrupt).
    KillTurn,
    /// 강제 종료(Codex: app-server 재시작).
    ForceKill,
    /// 대기 승인 제거(Codex 는 cancel 응답).
    CancelApprovals,
    /// 완료 보고(알림·간식).
    ReportDone,
    /// 승인 시간 초과 안내.
    NoticeApprovalTimeout,
    /// 불가능한 전이 — 아무것도 하지 않음.
    Ignore,
}

/// 상태 머신(설계서 8.1). 순수 함수 — 모든 상태 전이는 이 함수 하나로만 한다.
///
/// # 인자
/// - `state`: 현재 상태
/// - `t`: 사건
///
/// # 반환
/// (다음 상태, 동작 목록). 불가능한 전이는 (현재 상태, `[Ignore]`).
pub fn step(state: ChatState, t: &Trigger) -> (ChatState, Vec<Action>) {
    use Action::*;
    use ChatState as S;
    use Trigger as T;
    let ignore = (state, vec![Ignore]);
    match (state, t) {
        // 보기만
        (S::ViewOnly, T::Recheck { conflict: false }) => (S::Idle, vec![]),
        (S::ViewOnly, T::Recheck { conflict: true }) => (S::ViewOnly, vec![]),
        (S::ViewOnly, T::Takeover) => (S::Idle, vec![]),
        (S::ViewOnly, T::Send { .. }) => (S::ViewOnly, vec![RejectViewOnly]),
        (S::ViewOnly | S::Idle | S::Error, T::Reopen { conflict: true }) => (S::ViewOnly, vec![]),
        (S::ViewOnly | S::Idle | S::Error, T::Reopen { conflict: false }) => (S::Idle, vec![]),
        // 대기·오류에서 보내기
        (S::Idle | S::Error, T::Send { conflict: true, .. }) => (S::ViewOnly, vec![RejectViewOnly]),
        (S::Idle | S::Error, T::Send { capacity: false, .. }) => (state, vec![RejectBusy]),
        (S::Idle | S::Error, T::Send { .. }) => (S::Sending, vec![StartTurn]),
        // 보내는 중
        (S::Sending, T::FirstEvent) => (S::Streaming, vec![]),
        (S::Sending, T::StartFailed) => (S::Error, vec![]),
        (S::Sending, T::SendTimeout) => (S::Error, vec![KillTurn]),
        // 답변 중·보내는 중 공통
        (S::Sending | S::Streaming, T::Interrupt) => (S::Interrupting, vec![KillTurn]),
        (S::Sending | S::Streaming, T::ApprovalOpen) => (S::AwaitingApproval, vec![]),
        (S::Sending | S::Streaming | S::AwaitingApproval, T::TurnEnd(Outcome::Done)) => (S::Idle, vec![ReportDone]),
        (S::Sending | S::Streaming | S::AwaitingApproval, T::TurnEnd(Outcome::Failed)) => (S::Error, vec![]),
        (S::Sending | S::Streaming | S::AwaitingApproval, T::TurnEnd(Outcome::Interrupted)) => (S::Idle, vec![]),
        (S::Sending | S::Streaming, T::ProcessDied) => (S::Error, vec![CancelApprovals]),
        // 승인 대기
        (S::AwaitingApproval, T::ApprovalOpen) => (S::AwaitingApproval, vec![]),
        (S::AwaitingApproval, T::ApprovalClosed) => (S::Streaming, vec![]),
        (S::AwaitingApproval, T::ApprovalTimeout) => (S::Idle, vec![CancelApprovals, NoticeApprovalTimeout]),
        (S::AwaitingApproval, T::Interrupt) => (S::Interrupting, vec![CancelApprovals, KillTurn]),
        (S::AwaitingApproval, T::ProcessDied) => (S::Error, vec![CancelApprovals]),
        // 중단 중
        (S::Interrupting, T::TurnEnd(_) | T::ProcessDied) => (S::Idle, vec![CancelApprovals]),
        (S::Interrupting, T::InterruptTimeout) => (S::Idle, vec![ForceKill, CancelApprovals]),
        (S::Interrupting, T::ApprovalOpen | T::ApprovalClosed | T::FirstEvent) => (S::Interrupting, vec![]),
        _ => ignore,
    }
}

// ── 폴더 검사 ───────────────────────────────────────────────────────────────

/// 비교용 문자열: UNC 접두(`\\?\`) 제거, `/`→`\`, 소문자, 끝 구분자 제거.
fn norm(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\");
    let s = s.strip_prefix("\\\\?\\").filter(|r| !r.starts_with("UNC\\")).unwrap_or(&s).to_string();
    s.trim_end_matches('\\').to_lowercase()
}

/// `child` 가 `base` 와 같거나 그 아래인지(정규화된 문자열 비교).
fn is_under(child: &str, base: &str) -> bool {
    !base.is_empty() && (child == base || child.starts_with(&format!("{base}\\")))
}

/// 존재하면 정규화한 경로를 비교 문자열로 만든다.
fn norm_canon(p: &Path) -> String {
    norm(&std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()))
}

/// 드라이브 루트(상위가 없는 경로)인지.
fn is_root(p: &Path) -> bool {
    p.parent().is_none() || norm(p).len() <= 2
}

/// 작업 폴더 검사(10.3). 절대 경로 + 존재하는 폴더 + 정규화 성공이어야 하고, 드라이브 루트·홈 폴더 자체·시스템 폴더·설정/데이터 폴더 아래는 거부한다.
///
/// # 인자
/// - `path`: 검사할 경로
/// - `deny_under`: 그 아래를 거부할 폴더들
/// - `home`: 홈 폴더(자체를 거부)
///
/// # 반환
/// 정규화한 경로. 거부 사유는 코드 문자열(`bad_cwd`·`cwd_root`·`cwd_home`·`cwd_denied`).
pub fn check_cwd(path: &Path, deny_under: &[PathBuf], home: Option<&Path>) -> Result<PathBuf, &'static str> {
    if !path.is_absolute() {
        return Err("bad_cwd");
    }
    let canon = std::fs::canonicalize(path).map_err(|_| "bad_cwd")?;
    if !canon.is_dir() {
        return Err("bad_cwd");
    }
    if is_root(&canon) {
        return Err("cwd_root");
    }
    let n = norm(&canon);
    if home.is_some_and(|h| norm_canon(h) == n) {
        return Err("cwd_home");
    }
    if deny_under.iter().any(|d| is_under(&n, &norm_canon(d))) {
        return Err("cwd_denied");
    }
    let s = canon.to_string_lossy();
    Ok(match s.strip_prefix("\\\\?\\") {
        Some(r) if !r.starts_with("UNC\\") => PathBuf::from(r),
        _ => canon,
    })
}

/// 실제 PC 의 거부 폴더 목록(시스템·Program Files·Claude/Codex/Gemini 설정·이 앱의 데이터·설치 폴더).
fn deny_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    for var in ["WINDIR", "SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
        if let Some(p) = std::env::var_os(var).filter(|p| !p.is_empty()) {
            v.push(PathBuf::from(p));
        }
    }
    v.push(config::claude_dir(&config::load().config));
    if let Some(c) = codex::codex_home() {
        v.push(c);
    }
    if let Some(b) = directories::BaseDirs::new() {
        v.push(b.home_dir().join(".gemini"));
    }
    if let Some(d) = directories::ProjectDirs::from("co.kr", "muneo", "muneo-claude-usage-tray") {
        v.push(d.data_local_dir().to_path_buf());
        v.push(d.config_dir().to_path_buf());
    }
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        v.push(d);
    }
    v
}

/// Antigravity 채팅에서 어떤 승인으로도 쓰게 두지 않는 폴더: 이 앱의 데이터·설정·설치 폴더와 Antigravity 설정 폴더(hooks.json·config.json).
pub fn agy_guard_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Some(d) = directories::ProjectDirs::from("co.kr", "muneo", "muneo-claude-usage-tray") {
        v.push(d.data_local_dir().to_path_buf());
        v.push(d.config_dir().to_path_buf());
    }
    if let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        v.push(d);
    }
    if let Some(d) = crate::provider_hook::Provider::Agy.dir() {
        v.push(d);
    }
    v
}

/// `child` 가 `base` 와 같거나 그 아래인지(대소문자·구분자 무시, `..` 은 글자 그대로 접어서 비교). `child` 가 상대 경로면 `cwd` 기준.
/// 둘 다 실제 위치로 비교한다: `child` 는 존재하는 가장 긴 조상을 실제 경로로 바꾼 뒤 나머지를 붙인다 — 작업 폴더 안 바로가기(심볼릭 링크·정션)가
/// 보호 폴더를 가리키면 그 너머 쓰기가 보호 폴더 안으로, 작업 폴더 밖으로 판정되게.
pub fn path_under(child: &str, base: &Path, cwd: &Path) -> bool {
    let mut out = PathBuf::new();
    for c in cwd.join(child).components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            c => out.push(c),
        }
    }
    is_under(&norm(&real_path(&out)), &norm(&real_path(base)))
}

/// 존재하는 가장 긴 조상을 실제 경로(바로가기 해석)로 바꾸고 아직 없는 나머지를 붙인다. 아무 조상도 못 풀면 그대로.
fn real_path(p: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut cur = p;
    loop {
        if let Ok(r) = std::fs::canonicalize(cur) {
            return rest.iter().rev().fold(r, |acc: PathBuf, x| acc.join(x));
        }
        match (cur.file_name(), cur.parent()) {
            (Some(n), Some(par)) => {
                rest.push(n.to_os_string());
                cur = par;
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// 홈 폴더.
fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf())
}

/// 새 대화·이어가기에서 쓸 작업 폴더를 검사한다(실제 PC 기준).
pub fn check_cwd_real(path: &str) -> Result<PathBuf, &'static str> {
    check_cwd(Path::new(path.trim()), &deny_dirs(), home_dir().as_deref())
}

/// 자동 수락을 적용해도 되는 작업 폴더인지(5.1). 비었거나 홈·드라이브 루트면 false.
pub fn auto_allow_cwd_ok(cwd: &str) -> bool {
    if cwd.trim().is_empty() {
        return false;
    }
    let p = std::fs::canonicalize(cwd).unwrap_or_else(|_| PathBuf::from(cwd));
    if is_root(&p) {
        return false;
    }
    !home_dir().is_some_and(|h| norm_canon(&h) == norm(&p))
}

// ── 보조 ────────────────────────────────────────────────────────────────────

/// 글자 수 기준으로 자른다(바이트 경계 안전).
pub fn truncate(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// 앞 `max` 바이트(문자 경계로 내림)만 남긴다.
pub fn truncate_bytes(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut i = max;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    s[..i].to_string()
}

/// 도구 이름·입력 → (종류, 제목, 상세). 상세는 명령·경로·주소(2KB 상한). 로그에는 쓰지 않는다.
pub fn tool_summary(name: &str, input: &Value) -> (ToolKind, String, String) {
    let s = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_string);
    let base = |p: &str| p.rsplit(['\\', '/']).find(|x| !x.is_empty()).unwrap_or(p).to_string();
    let first_line = |t: &str| truncate(t.lines().next().unwrap_or("").trim(), 80);
    let compact = || {
        let t = input.to_string();
        if t == "null" || t == "{}" {
            String::new()
        } else {
            truncate_bytes(&t, 600)
        }
    };
    match name {
        "Bash" | "PowerShell" => {
            let cmd = s("command").unwrap_or_default();
            let title = s("description").map(|d| truncate(&d, 80)).unwrap_or_else(|| first_line(&cmd));
            (ToolKind::Command, title, truncate_bytes(&cmd, 2048))
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let p = s("file_path").or_else(|| s("notebook_path")).unwrap_or_default();
            (ToolKind::File, format!("{name} {}", base(&p)), p)
        }
        "WebFetch" | "WebSearch" => {
            let d = s("url").or_else(|| s("query")).unwrap_or_default();
            (ToolKind::Web, format!("{name} {}", truncate(&d, 60)), truncate_bytes(&d, 600))
        }
        n if n.starts_with("mcp__") => (ToolKind::Mcp, n.trim_start_matches("mcp__").replace("__", "/"), compact()),
        _ => {
            let hint = s("file_path").or_else(|| s("pattern")).or_else(|| s("path")).or_else(|| s("query")).map(|d| base(&d)).unwrap_or_default();
            (ToolKind::Other, if hint.is_empty() { name.to_string() } else { format!("{name} {hint}") }, compact())
        }
    }
}

/// 프로세스 트리를 강제 종료(Job 이 없을 때의 대체 수단).
///
/// Unix 에서는 `own_process_group` 으로 띄운 자식이라 pid 가 곧 프로세스 그룹 id — 그룹째 SIGKILL 해서
/// 후손(MCP 서버·bash 도구·node)도 함께 끝낸다. 그룹이 없으면(이미 끝남·그룹 없이 띄움) pid 하나만.
pub fn kill_pid(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).creation_flags(0x0800_0000).output();
    }
    #[cfg(unix)]
    unsafe {
        let group = libc::killpg(pid as libc::pid_t, libc::SIGKILL) == 0;
        if !group {
            libc::kill(pid as libc::pid_t, libc::SIGKILL);
        }
        log::debug!("kill_pid {pid}: 그룹 종료={group}");
    }
}

/// 자식을 새 프로세스 그룹의 리더로 띄우게 한다(Unix) — `kill_pid` 가 그룹째 끝낼 수 있게. Windows 는 Job 이 대신하므로 아무것도 안 함.
pub fn own_process_group(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

/// 난수 UUID v4 문자열. `config::new_token` 의 난수(16진 32자)를 UUID 형식으로 바꾼다(새 의존성 없음).
pub fn new_uuid() -> String {
    let h: Vec<char> = config::new_token().chars().collect();
    let variant = ['8', '9', 'a', 'b'][(h[16].to_digit(16).unwrap_or(0) % 4) as usize];
    let at = |a: usize, b: usize| h[a..b].iter().collect::<String>();
    format!("{}-{}-4{}-{}{}-{}", at(0, 8), at(8, 12), at(13, 16), variant, at(17, 20), at(20, 32))
}

/// 열쇠 앞 8자(로그용).
fn key8(key: &str) -> String {
    key.chars().take(8).collect()
}

/// 폴더 경로의 마지막 이름(프로젝트 표시용).
pub fn project_of(cwd: &Path) -> String {
    cwd.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// 현재 시각(RFC3339, 초 단위).
fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// 사용자가 이 폴더(또는 그 위 폴더)를 신뢰한다고 확인했는지(순수 함수).
///
/// 앱에서 확인한 목록(`trusted_dirs`)과 Claude Code 가 직접 물어 받은 신뢰(.claude.json `projects.<경로>.hasTrustDialogAccepted`)를 본다.
/// 기록 폴더(projects/<이름>)가 있는지로는 판단하지 않는다 — 첫 대화만 지나면 확인 없이 신뢰되고, 이름 규칙상 다른 폴더와 겹친다.
fn dir_trusted(cwd: &Path, mine: &[String], claude_json: &Value) -> bool {
    let n = norm(cwd);
    let accepted = claude_json
        .get("projects")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(_, v)| v.get("hasTrustDialogAccepted").and_then(Value::as_bool) == Some(true))
        .map(|(k, _)| k.as_str());
    mine.iter().map(String::as_str).chain(accepted).any(|d| is_under(&n, &norm(Path::new(d))))
}

/// 상시근로자 기본 작업 폴더들의 부모(`문서/Meowffice`). 앱이 만드는 곳이라 신뢰한다(`folder_trusted`).
fn resident_base() -> Option<PathBuf> {
    directories::UserDirs::new().and_then(|u| u.document_dir().map(|d| d.join("Meowffice")))
}

/// 이 PC 의 설정·.claude.json·상시근로자 기본 폴더로 `dir_trusted` 를 판정한다.
pub(crate) fn folder_trusted(cwd: &Path, cfg: &config::Config) -> bool {
    let claude_json = std::fs::read_to_string(crate::mcpreg::path(cfg)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
    let mut mine = cfg.trusted_dirs.clone();
    mine.extend(resident_base().map(|b| std::fs::canonicalize(&b).unwrap_or(b).display().to_string()));
    dir_trusted(cwd, &mine, &claude_json)
}

// ── 턴 제어·세션 ────────────────────────────────────────────────────────────

/// 진행 중 턴의 종료 수단. Claude·Antigravity 는 자식 프로세스(Job), Codex 는 쓰지 않는다.
pub struct TurnCtl {
    /// 종료 요청이 있었는지(프로세스가 아직 안 떠 있어도 뜨자마자 끝냄).
    pub killed: AtomicBool,
    proc: Mutex<Option<(u32, Option<Job>)>>,
    /// Antigravity: 이 턴 전용 문지기 토큰(환경변수로 agy 에 넘기고 훅이 앱에 되돌려 줌). 다른 서비스는 빈 값.
    pub gate: String,
    /// Antigravity: 이 턴의 훅 호출(핑·결재)이 한 번이라도 앱에 닿았는지.
    pub hit: AtomicBool,
    /// Antigravity: 사용자가 결재를 거절함(그 뒤 또 도구를 쓰려 하면 턴을 끝냄).
    pub denied: AtomicBool,
}

impl TurnCtl {
    /// 새 제어 객체.
    pub fn new() -> Arc<TurnCtl> {
        Self::with_gate(String::new())
    }

    /// 문지기 토큰이 있는 제어 객체(Antigravity).
    pub fn with_gate(gate: String) -> Arc<TurnCtl> {
        Arc::new(TurnCtl { killed: AtomicBool::new(false), proc: Mutex::new(None), gate, hit: AtomicBool::new(false), denied: AtomicBool::new(false) })
    }

    /// 띄운 자식 프로세스를 등록한다. 이미 종료 요청이 있었으면 바로 끝낸다.
    pub fn attach(&self, pid: u32, job: Option<Job>) {
        *self.proc.lock().unwrap() = Some((pid, job));
        if self.killed.load(Ordering::SeqCst) {
            self.kill();
        }
    }

    /// 자식 프로세스 트리를 끝낸다.
    pub fn kill(&self) {
        self.killed.store(true, Ordering::SeqCst);
        if let Some((pid, job)) = self.proc.lock().unwrap().as_ref() {
            match job {
                Some(j) => j.terminate(),
                None => kill_pid(*pid),
            }
        }
    }

    /// 이 턴의 모든 프로세스 pid — 등록된 자식 pid 와 Job 안의 후손들(없으면 자식 pid 만).
    pub fn pids(&self) -> Vec<u32> {
        let g = self.proc.lock().unwrap();
        let Some((pid, job)) = g.as_ref() else { return Vec::new() };
        let mut v = job.as_ref().map(Job::pids).unwrap_or_default();
        if !v.contains(pid) {
            v.push(*pid);
        }
        v
    }
}

/// Codex 서버 요청 하나(승인 대기)의 취소·해소 표식.
pub struct ReqCtl {
    /// 요청 id(JSON 문자열 표기) — `serverRequest/resolved` 와 대조.
    pub rid: String,
    /// 서버가 `serverRequest/resolved` 로 알림(응답 불필요).
    pub resolved: AtomicBool,
    /// 우리 쪽 중단(응답은 cancel).
    pub cancel: AtomicBool,
}

impl ReqCtl {
    /// 요청 id 로 새 표식.
    pub fn new(rid: String) -> ReqCtl {
        ReqCtl { rid, resolved: AtomicBool::new(false), cancel: AtomicBool::new(false) }
    }
}

/// 실행기가 아는 대화 세션 하나.
pub struct Session {
    pub key: String,
    pub service: Service,
    pub id: String,
    pub cwd: PathBuf,
    pub cwd_ok: bool,
    pub mode: Mode,
    /// 대화창에서 고른 모델(None = 서비스 설정대로). 다음 턴부터 쓰인다.
    pub model: Option<String>,
    /// Codex: 스레드에 남은 모델 덮어쓰기를 다음 턴에 기본 모델로 되돌려야 함(스레드가 마지막 모델을 기억하므로 인자를 빼는 것만으로는 안 돌아간다).
    pub model_reset: bool,
    pub state: ChatState,
    pub why: Option<String>,
    pub title: String,
    pub started_at: String,
    pub last_at: String,
    pub last_touch: Instant,
    seq: u64,
    live: VecDeque<(u64, AgentEvent)>,
    live_bytes: usize,
    /// Claude: 첫 턴이 이 세션에서 갈라져 나옴(`--resume <원본> --fork-session`).
    pub fork_src: Option<String>,
    /// Claude: 기록이 생겼는지(init 을 본 뒤) — 이후 턴은 `--resume`.
    pub started: bool,
    /// Claude: 이 폴더의 설정·MCP 를 불러도 되는지(10.3).
    pub trusted: bool,
    pub ctl: Option<Arc<TurnCtl>>,
    /// 직전 턴 프로세스들(자식·후손)의 pid — 턴이 끝난 직후 아직 사라지지 않은 세션 파일을 "다른 프로세스"로 오판하지 않으려고 20초 동안 제외에 쓴다.
    pub last_pids: Vec<u32>,
    pub approvals: HashSet<String>,
    pub turn_no: u32,
    pub turn: String,
    pub codex_turn: Option<String>,
    pub codex_loaded: bool,
    pub codex_files: HashMap<String, Vec<String>>,
    pub reqs: Vec<Arc<ReqCtl>>,
    pub last_event: Instant,
    pub last_end: Option<Instant>,
    pub interrupting_since: Option<Instant>,
    pub quiet_noted: bool,
    pub warned_writer: bool,
    /// 이미 있던 세션을 보려고 열기만 해서 등록됨(ensure_session). 이 앱에서 턴을 한 번도 보내지 않았으면 chat_sessions 에 올리지 않는다 —
    /// 고양이를 누르기만 해도 진행 시간·마지막 갱신이 누른 시각으로 덮이고 퇴근이 늦어지던 문제.
    pub adopted: bool,
    /// 상시근로자 고양이 프로필(본 대화만). 있으면 정리·목록 창과 무관하게 늘 있다.
    pub resident: Option<Resident>,
    /// 예약 실행 대화의 주인 rid(고양이로 보이지 않음).
    pub job_of: Option<String>,
    /// 이 턴이 예약(무인) 실행인지 — `chat_send` 가 턴마다 덮어쓴다.
    pub unattended: bool,
    /// 진행 중인 예약 실행(`resident::finish_runs` 가 턴이 끝나면 닫는다).
    pub run: Option<resident::RunTag>,
    /// 이 턴에서 무인이라 바로 거절한 결재 수(`Run::denied`).
    pub denied: u32,
    /// 사람이 마지막으로 말을 보낸 시각(예약 실행 턴 제외).
    pub user_at: Option<Instant>,
    /// 이 대화에 마지막으로 붙여 보낸 스킬의 표식(`skills::stamp`, 0 = 아직 안 보냄).
    pub skill_sent: u64,
    /// 이 대화와 이어진 슬랙 스레드(보관함에 남는다). 사본으로 이어가기는 복사하지 않는다 — 한 스레드에 고양이 둘이 붙으면 안 된다.
    pub slack: Option<slack::Link>,
    /// 슬랙 스레드의 메모리 상태(대기 줄·밀린 글·이번 턴 상태 메시지).
    pub slack_live: slack::Live,
    /// 이번 턴에 주인이 아닌 사람의 슬랙 글이 들어 있음 — 전역 자동 수락을 쓰지 않고 주인에게 묻는다(`permit::Host::chat_guest`). 턴마다 덮어쓴다.
    pub guest: bool,
}

impl Session {
    /// 새 세션(대기 상태).
    pub fn new(service: Service, id: &str, cwd: PathBuf, cwd_ok: bool, mode: Mode, title: String, trusted: bool) -> Session {
        let now = now_iso();
        Session {
            key: service.key(id),
            service,
            id: id.to_string(),
            cwd,
            cwd_ok,
            mode,
            model: None,
            model_reset: false,
            state: ChatState::Idle,
            why: None,
            title,
            started_at: now.clone(),
            last_at: now,
            last_touch: Instant::now(),
            seq: 0,
            live: VecDeque::new(),
            live_bytes: 0,
            fork_src: None,
            started: false,
            trusted,
            ctl: None,
            last_pids: Vec::new(),
            approvals: HashSet::new(),
            turn_no: 0,
            turn: String::new(),
            codex_turn: None,
            codex_loaded: false,
            codex_files: HashMap::new(),
            reqs: vec![],
            last_event: Instant::now(),
            last_end: None,
            interrupting_since: None,
            quiet_noted: false,
            warned_writer: false,
            adopted: false,
            resident: None,
            job_of: None,
            unattended: false,
            run: None,
            denied: 0,
            user_at: None,
            skill_sent: 0,
            slack: None,
            slack_live: slack::Live::default(),
            guest: false,
        }
    }

    /// 이벤트 한 개를 버퍼에 쌓고 seq 를 매긴다. 버퍼가 상한을 넘으면 이어진 `Delta` 를 합친다.
    ///
    /// # 반환
    /// 매긴 seq.
    fn push(&mut self, ev: AgentEvent) -> u64 {
        self.seq += 1;
        self.last_at = now_iso();
        self.last_touch = Instant::now();
        self.live_bytes += event_bytes(&ev);
        self.live.push_back((self.seq, ev));
        if self.live.len() > LIVE_MAX_EVENTS || self.live_bytes > LIVE_MAX_BYTES {
            self.compact();
        }
        self.seq
    }

    /// 같은 항목의 이어진 `Delta` 를 하나로 합친다(압축).
    fn compact(&mut self) {
        let mut out: VecDeque<(u64, AgentEvent)> = VecDeque::with_capacity(self.live.len());
        for (seq, ev) in self.live.drain(..) {
            if let (AgentEvent::Delta { item, text }, Some((pseq, AgentEvent::Delta { item: pitem, text: ptext }))) = (&ev, out.back_mut()) {
                if item == pitem {
                    ptext.push_str(text);
                    *pseq = seq;
                    continue;
                }
            }
            out.push_back((seq, ev));
        }
        self.live_bytes = out.iter().map(|(_, e)| event_bytes(e)).sum();
        self.live = out;
    }
}

/// 이벤트가 차지하는 대략의 바이트(버퍼 상한 계산용).
fn event_bytes(ev: &AgentEvent) -> usize {
    64 + match ev {
        AgentEvent::Delta { text, .. } | AgentEvent::Message { text, .. } | AgentEvent::UserMessage { text, .. } => text.len(),
        AgentEvent::ToolStart { title, detail, .. } => title.len() + detail.len(),
        AgentEvent::ToolEnd { summary, .. } => summary.len(),
        _ => 0,
    }
}

/// Codex app-server 보관함.
#[derive(Default)]
pub struct CodexSlot {
    pub server: Option<Arc<AppServer>>,
    /// 최근 시작 실패 시각들(5분 안 3번이면 사용자 재시도 전까지 자동 시작 안 함).
    pub fails: Vec<Instant>,
    pub last_used: Option<Instant>,
    /// 어떤 스레드가 app-server 를 시작하는 중(락 밖에서 시작하므로 중복 시작을 막는 표식).
    pub starting: bool,
}

/// 충돌 판정에 쓰는 세션 사본(잠금 밖에서 파일을 읽기 위해).
struct Snap {
    service: Service,
    id: String,
    cwd_ok: bool,
    child_pids: Vec<u32>,
    turn_active: bool,
    own_recent: bool,
    codex_loaded: bool,
}

/// 채팅 실행기(앱에 하나). `AppState.runner` 에 들어 있다.
pub struct Runner {
    pub sessions: Mutex<HashMap<String, Session>>,
    active: AtomicUsize,
    /// 서비스 세션 id → None(턴 진행 중) | Some(끝난 시각). 전역 훅 중복 방지용(`is_owned`).
    owned: Mutex<HashMap<String, Option<Instant>>>,
    pub codex: Mutex<CodexSlot>,
    /// 보관함(`chatstore`)에 적어 둔 1:1 대화 정보(열쇠 → 정보). 앱을 다시 켜면 여기서 세션을 되살린다.
    /// 잠금 순서: `sessions` → `saved` (거꾸로 잡지 않는다).
    saved: Mutex<HashMap<String, SavedChat>>,
    /// 보관함 파일 쓰기를 한 줄로 세운다(늦게 뜬 옛 사본이 새 사본을 덮지 않게). 잠금 순서: `flushing` → `saved`.
    flushing: Mutex<()>,
    app: OnceLock<AppHandle>,
    stopping: AtomicBool,
    /// 시험: 오피스 창으로 보냈을 이벤트(앱 핸들 없이 확인)
    #[cfg(test)]
    sent: Mutex<Vec<Value>>,
}

/// 보관함 정보로 세션을 되살린다(대기 상태). 마지막 활동 시각은 저장된 값을 이어 쓴다.
///
/// # 반환
/// 세션과, `last_touch` 를 저장된 마지막 활동 시각만큼 되돌려 맞췄는지(못 맞추면 지금 시각).
fn session_from_saved(c: &SavedChat) -> (Session, bool) {
    let (cwd, ok) = match check_cwd_real(&c.cwd) {
        Ok(p) => (p, true),
        Err(_) => (PathBuf::from(&c.cwd), false),
    };
    let mut s = Session::new(c.service, &c.id, cwd, ok, c.mode, c.title.clone(), c.trusted);
    s.model = c.model.clone();
    s.model_reset = c.model_reset;
    s.fork_src = c.fork_src.clone();
    s.started = c.started;
    s.adopted = c.adopted;
    s.turn_no = c.turn_no;
    s.resident = c.resident.clone();
    s.job_of = c.job_of.clone();
    s.slack = c.slack.clone();
    s.started_at = c.started_at.clone();
    s.last_at = c.last_at.clone();
    let back = Instant::now().checked_sub(chatstore::since(&c.last_at));
    if let Some(t) = back {
        s.last_touch = t;
    }
    (s, back.is_some())
}

/// 세션 → 보관함 정보. 열기만 하고 이 앱에서 말한 적 없는 세션(adopted, 턴 0)은 남기지 않는다.
fn saved_of(s: &Session) -> Option<SavedChat> {
    if s.adopted && s.turn_no == 0 {
        return None;
    }
    Some(SavedChat {
        service: s.service,
        id: s.id.clone(),
        cwd: s.cwd.to_string_lossy().into_owned(),
        mode: s.mode,
        model: s.model.clone(),
        model_reset: s.model_reset,
        title: s.title.clone(),
        trusted: s.trusted,
        fork_src: s.fork_src.clone(),
        started: s.started,
        adopted: s.adopted,
        started_at: s.started_at.clone(),
        last_at: s.last_at.clone(),
        turn_no: s.turn_no,
        resident: s.resident.clone(),
        job_of: s.job_of.clone(),
        slack: s.slack.clone(),
    })
}

/// 화면이 보낸 모델 이름 검사: 빈 값은 None(서비스 설정대로), 실행 인자로 들어가므로 100자 이하의 영숫자와 `-._:/[]` 만.
fn check_model(m: Option<String>) -> Result<Option<String>, String> {
    let m = m.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if m.as_ref().is_some_and(|s| s.len() > 100 || s.starts_with('-') || !s.chars().all(|c| c.is_ascii_alphanumeric() || "-._:/[]".contains(c))) {
        return Err("bad_model".into());
    }
    Ok(m)
}

/// 화면이 보낸 새 상시근로자 프로필: 검사·정리한 뒤 작업·기록은 비우고 rid 를 새로 매긴다.
fn new_resident(r: Resident) -> Result<Resident, String> {
    Ok(Resident { rid: new_uuid(), keep: false, paused: false, jobs: Vec::new(), runs: Vec::new(), day: String::new(), day_runs: 0, ..check_profile(r)? })
}

/// 상시근로자 프로필 검사·정리(이름 1~40자, 포지션 9종, 스킬 프리셋 또는 직접 입력 8KB). 이름·포지션·스킬만 바꿔 돌려준다.
pub fn check_profile(r: Resident) -> Result<Resident, String> {
    let name = r.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 {
        return Err("bad_name".into());
    }
    if !["office", "marketing", "planning", "designer", "support", "finance", "hr", "legal", "management"].contains(&r.position.as_str()) {
        return Err("bad_position".into());
    }
    let mut skill = r.skill;
    skill.custom = skill.custom.map(|c| c.trim().to_string()).filter(|c| !c.is_empty());
    if skill.preset.as_deref().is_some_and(|p| !skills::known(p)) || skill.custom.as_ref().is_some_and(|c| c.len() > skills::CUSTOM_MAX) {
        return Err("bad_skill".into());
    }
    Ok(Resident { name, skill, ..r })
}

/// 상시근로자의 기본 작업 폴더 `문서/Meowffice/<이름>` 을 만들고 경로를 돌려준다(앱 데이터 폴더는 작업 폴더로 거부되므로 문서 폴더).
fn resident_dir(name: &str) -> Result<String, String> {
    let d = resident_base().ok_or("bad_cwd")?.join(chatstore::safe_name(name));
    std::fs::create_dir_all(&d).map_err(|e| {
        log::warn!("상시근로자 폴더 만들기 실패: {}", e.kind());
        "bad_cwd".to_string()
    })?;
    Ok(d.to_string_lossy().into_owned())
}

impl Runner {
    /// 빈 실행기.
    pub fn new() -> Arc<Runner> {
        Arc::new(Runner {
            sessions: Mutex::new(HashMap::new()),
            active: AtomicUsize::new(0),
            owned: Mutex::new(HashMap::new()),
            codex: Mutex::new(CodexSlot::default()),
            saved: Mutex::new(HashMap::new()),
            flushing: Mutex::new(()),
            app: OnceLock::new(),
            stopping: AtomicBool::new(false),
            #[cfg(test)]
            sent: Mutex::new(Vec::new()),
        })
    }

    // ── 보관(앱을 다시 켜도 이어지게) ───────────────────────────────────────

    /// 보관함을 읽어 들인다(시작 때 1회). 정리 시간(`PRUNE_AFTER`) 안에 활동한 세션은 바로 등록부에 되살려
    /// 사무실 고양이·대화 목록이 그대로 보이게 하고, 나머지는 열 때(`ensure_session`) 보관된 승인 방식·작업 폴더로 되살린다.
    fn restore_saved(&self) {
        let list = chatstore::load_chats();
        let n = list.len();
        let mut live = 0;
        let mut g = self.sessions.lock().unwrap();
        let mut saved = self.saved.lock().unwrap();
        let mut quit = 0;
        for mut c in list {
            let key = c.service.key(&c.id);
            // 실행 중에 앱이 꺼진 예약 실행은 다음 시작 때 닫는다
            for x in c.resident.iter_mut().flat_map(|r| r.runs.iter_mut()).filter(|x| x.result == "running") {
                x.result = "interrupted".into();
                x.error = Some("app_quit".into());
                quit += 1;
            }
            // 상시근로자는 마지막 활동과 무관하게 늘 사무실에 있다
            let resident = c.resident.is_some();
            if (resident || chatstore::since(&c.last_at) < PRUNE_AFTER) && !g.contains_key(&key) {
                let (s, backdated) = session_from_saved(&c);
                if backdated || resident {
                    g.insert(key.clone(), s);
                    live += 1;
                }
            }
            saved.insert(key, c);
        }
        log::info!("대화 보관함: {n}개 읽음, {live}개 되살림, 앱 종료로 끊긴 예약 실행 {quit}개");
        drop((g, saved));
        if quit > 0 {
            self.flush();
        }
    }

    /// 세션 정보를 보관함에 적는다(`sessions` 잠금을 쥔 채 호출). 바뀌었으면 true.
    fn remember(&self, s: &Session) -> bool {
        let Some(c) = saved_of(s) else { return false };
        let mut saved = self.saved.lock().unwrap();
        if saved.get(&s.key) == Some(&c) {
            return false;
        }
        saved.insert(s.key.clone(), c);
        true
    }

    /// 보관함을 파일에 쓴다(`sessions`·`saved` 잠금 밖에서 호출). 사본 뜨기부터 쓰기까지 `flushing` 을 쥔다.
    fn flush(&self) {
        if cfg!(test) {
            return; // 시험이 사용자 보관함 파일을 덮지 않게
        }
        let _one = self.flushing.lock().unwrap_or_else(|e| e.into_inner());
        let v: Vec<SavedChat> = self.saved.lock().unwrap().values().cloned().collect();
        chatstore::save_chats(v);
    }

    /// 보관함에만 있는(지금 떠 있지 않은) 대화까지 고른 슬랙 연동을 지우고 파일에 쓴다. 지운 개수.
    pub(crate) fn unlink_saved(&self, pick: impl Fn(&slack::Link) -> bool) -> usize {
        let n = {
            let mut saved = self.saved.lock().unwrap();
            saved.values_mut().filter(|c| c.slack.as_ref().is_some_and(&pick)).map(|c| c.slack = None).count()
        };
        if n > 0 {
            self.flush();
        }
        n
    }

    /// 열쇠의 세션 정보를 보관함에 적고, 바뀌었으면 파일에 쓴다.
    pub(crate) fn persist(&self, key: &str) {
        let changed = {
            let g = self.sessions.lock().unwrap();
            g.get(key).is_some_and(|s| self.remember(s))
        };
        if changed {
            self.flush();
        }
    }

    /// 앱 핸들을 붙이고 감시 스레드를 시작한다(setup 에서 1회).
    pub fn start(self: &Arc<Self>, app: AppHandle) {
        self.restore_saved();
        let _ = self.app.set(app);
        let rt = self.clone();
        std::thread::spawn(move || {
            let mut tick = 0u64;
            loop {
                std::thread::sleep(Duration::from_secs(1));
                if rt.stopping.load(Ordering::SeqCst) {
                    return;
                }
                tick += 1;
                rt.tick(tick);
            }
        });
    }

    /// 슬랙 스레드 → 이 PC 의 세션 열쇠(`thread_ts` 가 비면 그 채널의 채널 모드 대화). 등록부에 없으면 보관함에서 찾는다(오래 쉬어 정리된 세션도 답글이 오면 되살린다).
    pub fn slack_find(&self, channel: &str, thread_ts: &str) -> Option<String> {
        let hit = |l: &Option<slack::Link>| l.as_ref().is_some_and(|l| l.channel == channel && l.thread_ts == thread_ts);
        let found = self.sessions.lock().unwrap().values().find(|s| hit(&s.slack)).map(|s| s.key.clone());
        found.or_else(|| self.saved.lock().unwrap().iter().find(|(_, c)| hit(&c.slack)).map(|(k, _)| k.clone()))
    }

    /// 슬랙 스레드와 이어진, 등록부에 있는 세션 열쇠들(연결될 때 밀린 글을 확인할 대상).
    pub fn slack_keys(&self) -> Vec<String> {
        self.sessions.lock().unwrap().values().filter(|s| s.slack.is_some()).map(|s| s.key.clone()).collect()
    }

    /// 앱 종료 정리 중인지.
    pub fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// 앱 핸들(시작 전이면 None).
    pub fn app(&self) -> Option<&AppHandle> {
        self.app.get()
    }

    /// 지금 답변 중인 턴 수.
    pub fn active_count(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }

    // ── 소유 세션(훅 중복 방지) ─────────────────────────────────────────────

    /// 이 서비스 세션 id 를 실행기가 소유 중인지(턴 진행 중이거나 끝난 지 `OWNED_GRACE` 이내).
    pub fn is_owned(&self, id: &str) -> bool {
        match self.owned.lock().unwrap().get(id) {
            Some(None) => true,
            Some(Some(t)) => t.elapsed() < OWNED_GRACE,
            None => false,
        }
    }

    /// 이 열쇠의 대화를 실행기가 아는지(등록부 또는 보관함) — 알림 카드 답장을 이 앱의 대화로 보낼 수 있는지 판정.
    pub fn knows(&self, key: &str) -> bool {
        self.sessions.lock().unwrap().contains_key(key) || self.saved.lock().unwrap().contains_key(key)
    }

    /// 이 서비스 세션 id 가 상시근로자 대화(본 대화·예약 실행 대화)면 Some(지금 턴이 무인 예약 실행인지). `permit::Host::chat_resident`.
    pub fn resident_turn(&self, id: &str) -> Option<bool> {
        let g = self.sessions.lock().unwrap();
        let s = g.values().find(|s| s.id == id && (s.resident.is_some() || s.job_of.is_some()))?;
        Some(s.unattended)
    }

    /// 이 서비스 세션 id 의 지금 턴에 주인이 아닌 사람의 슬랙 글이 들어 있는지. `permit::Host::chat_guest`.
    pub fn is_guest(&self, id: &str) -> bool {
        self.sessions.lock().unwrap().values().any(|s| s.id == id && s.guest)
    }

    /// 이 서비스 세션 id 의 대화가 읽기 전용 모드인지(없는 세션이면 false).
    pub fn is_readonly(&self, id: &str) -> bool {
        self.sessions.lock().unwrap().values().any(|s| s.id == id && s.mode == Mode::ReadOnly)
    }

    /// Antigravity 문지기 훅이 닿음: 이 토큰의 턴을 찾아 "훅이 걸림"을 표시하고 판정에 쓸 값을 돌려준다.
    ///
    /// # 반환
    /// (서비스 세션 id, 작업 폴더, 승인 방식). 진행 중인 Antigravity 턴의 토큰이 아니면 None.
    pub fn agy_gate(&self, gate: &str) -> Option<(String, PathBuf, Mode)> {
        if gate.is_empty() {
            return None;
        }
        let g = self.sessions.lock().unwrap();
        let s = g.values().find(|s| s.service == Service::Antigravity && s.ctl.as_ref().is_some_and(|c| c.gate == gate))?;
        s.ctl.as_ref()?.hit.store(true, Ordering::SeqCst);
        Some((s.id.clone(), s.cwd.clone(), s.mode))
    }

    /// Antigravity 결재 거절·시간 초과: 거절을 표시하고(다음 도구에서 턴을 끝냄), `kill` 이면 바로 끝낸다.
    pub fn agy_gate_denied(&self, gate: &str, kill: bool) {
        let ctl = self.sessions.lock().unwrap().values().find_map(|s| s.ctl.clone().filter(|c| !gate.is_empty() && c.gate == gate));
        if let Some(c) = ctl {
            c.denied.store(true, Ordering::SeqCst);
            if kill {
                c.kill();
            }
        }
    }

    fn own(&self, id: &str) {
        self.owned.lock().unwrap().insert(id.to_string(), None);
    }

    fn disown_later(&self, id: &str) {
        if let Some(v) = self.owned.lock().unwrap().get_mut(id) {
            *v = Some(Instant::now());
        }
    }

    // ── 이벤트·전이 ─────────────────────────────────────────────────────────

    /// 이벤트를 세션 버퍼에 쌓고 오피스 창에 보낸다(잠금을 쥔 채 호출). 슬랙 스레드와 이어진 세션이면 같은 이벤트를 스레드로도 보낸다
    /// (서비스 공통 — 여기서는 줄에 넣기만 하고 네트워크는 슬랙 보내기 스레드가 부른다).
    pub(crate) fn emit_in(&self, s: &mut Session, ev: AgentEvent) {
        if !matches!(ev, AgentEvent::Delta { .. }) {
            log::debug!("채팅 {} · {}", key8(&s.key), log_line(&ev));
        }
        if let Some(l) = &s.slack {
            slack::outs(l, &mut s.slack_live, &ev, Instant::now()).into_iter().for_each(slack::enqueue);
            slack::uploads(l, &mut s.slack_live, &s.cwd, &ev).into_iter().for_each(slack::enqueue); // 답 글 뒤에
        }
        let payload = json!({ "key": s.key, "ev": ev });
        let seq = s.push(ev);
        #[cfg(test)]
        self.sent.lock().unwrap().push(payload.clone());
        if let Some(app) = self.app.get() {
            let mut p = payload;
            p["seq"] = json!(seq);
            let _ = app.emit_to(office::LABEL, "chat", p);
        }
    }

    /// 상태 머신을 한 번 돌린다(잠금을 쥔 채). 상태가 바뀌면 동시 실행 수를 맞추고 `State` 이벤트를 낸다.
    fn apply_in(&self, s: &mut Session, t: &Trigger, reason: Option<&str>) -> Vec<Action> {
        let (next, acts) = step(s.state, t);
        if next != s.state {
            match (s.state.is_active(), next.is_active()) {
                (false, true) => {
                    self.active.fetch_add(1, Ordering::SeqCst);
                }
                (true, false) => {
                    // 활성 상태를 벗어나는 모든 전이에서 소유 표식을 시한부로 바꾼다(시간 초과 등 `TurnEnd` 없이 끝나는 경로 포함).
                    self.disown_later(&s.id);
                    // 증감은 모두 세션 잠금 안에서만 일어나므로 읽고 빼도 경쟁이 없다.
                    if self.active.load(Ordering::SeqCst) > 0 {
                        self.active.fetch_sub(1, Ordering::SeqCst);
                    }
                }
                _ => {}
            }
            s.state = next;
            s.why = reason.map(str::to_string);
            if next == ChatState::Interrupting {
                s.interrupting_since = Some(Instant::now());
            }
            self.emit_in(s, AgentEvent::State { state: next, reason: reason.map(str::to_string) });
        }
        acts
    }

    /// 열쇠로 세션을 찾아 상태 머신을 돌리고 동작을 수행한다.
    fn apply(self: &Arc<Self>, key: &str, t: Trigger, reason: Option<&str>) {
        let acts = {
            let mut g = self.sessions.lock().unwrap();
            match g.get_mut(key) {
                Some(s) => self.apply_in(s, &t, reason),
                None => return,
            }
        };
        self.run_actions(key, acts);
    }

    /// 상태 머신이 돌려준 동작을 수행한다(잠금 밖).
    fn run_actions(self: &Arc<Self>, key: &str, acts: Vec<Action>) {
        for a in acts {
            match a {
                Action::KillTurn => self.kill_turn(key),
                Action::ForceKill => self.force_kill(key),
                Action::CancelApprovals => self.cancel_approvals(key),
                Action::ReportDone => self.report_done(key),
                Action::NoticeApprovalTimeout => self.emit(key, AgentEvent::Notice { code: "approval_timeout".into() }),
                Action::StartTurn | Action::RejectViewOnly | Action::RejectBusy | Action::Ignore => {}
            }
        }
    }

    /// 이벤트를 하나 내보낸다(버퍼·오피스 창).
    pub fn emit(&self, key: &str, ev: AgentEvent) {
        let mut g = self.sessions.lock().unwrap();
        if let Some(s) = g.get_mut(key) {
            self.emit_in(s, ev);
        }
    }

    /// 어댑터가 올리는 이벤트의 공통 처리: 쌓고 보낸 뒤 상태 머신에 반영한다(`TurnEnd` 는 끝 처리 포함).
    pub fn on_event(self: &Arc<Self>, key: &str, ev: AgentEvent) {
        self.on_event_turn(key, None, ev);
    }

    /// `on_event` 에 턴 표식을 더한 것. `turn` 이 있고 세션의 현재 턴(`Session::turn`)과 다르면 이전 턴 스레드가 늦게 올린 이벤트라 버린다
    /// (시간 초과로 끝난 뒤 새 `chat_send` 로 시작한 턴을 이전 턴의 `TurnEnd` 가 끊지 않게). Codex 는 `codex_turn` 으로 이미 거르므로 None.
    pub fn on_event_turn(self: &Arc<Self>, key: &str, turn: Option<&str>, ev: AgentEvent) {
        let trig = match &ev {
            AgentEvent::TurnStart { .. }
            | AgentEvent::Delta { .. }
            | AgentEvent::Message { .. }
            | AgentEvent::ToolStart { .. }
            | AgentEvent::ToolEnd { .. }
            | AgentEvent::Usage { .. } => Some(Trigger::FirstEvent),
            AgentEvent::TurnEnd { outcome, .. } => Some(Trigger::TurnEnd(*outcome)),
            _ => None,
        };
        let end = match &ev {
            AgentEvent::TurnEnd { outcome, error, .. } => Some((*outcome, *error)),
            _ => None,
        };
        let acts = {
            let mut g = self.sessions.lock().unwrap();
            let Some(s) = g.get_mut(key) else { return };
            if turn.is_some_and(|t| t != s.turn) {
                log::debug!("채팅 {} 지난 턴 이벤트 버림", key8(&s.key));
                return;
            }
            s.last_event = Instant::now();
            s.quiet_noted = false;
            self.emit_in(s, ev);
            let reason = end.and_then(|(_, e)| e).map(|e| e.as_str());
            let acts = match &trig {
                Some(t) => self.apply_in(s, t, reason),
                None => vec![],
            };
            if let Some((outcome, _)) = end {
                s.last_end = Some(Instant::now());
                s.last_pids = s.ctl.as_ref().map(|c| c.pids()).unwrap_or_default();
                s.ctl = None;
                s.codex_turn = None;
                s.approvals.clear();
                s.reqs.clear();
                s.interrupting_since = None;
                if let Some(r) = s.run.as_mut() {
                    r.outcome = Some(outcome);
                }
                if outcome == Outcome::Done {
                    s.live.clear();
                    s.live_bytes = 0;
                }
                self.disown_later(&s.id);
            }
            acts
        };
        if end.is_some() {
            self.persist(key); // 턴이 끝남: 마지막 활동 시각·제목을 보관함에
        }
        self.run_actions(key, acts);
        if end.is_some() {
            slack::drain(self, key); // 답변 중에 슬랙으로 온 글을 다음 턴으로
        }
    }

    /// 시작 실패(실행 파일 없음·RPC 오류 등): 보내는 중 → 오류.
    pub fn fail_start(self: &Arc<Self>, key: &str, code: ErrCode) {
        log::warn!("채팅 {} 시작 실패: {}", key8(key), code.as_str());
        {
            let mut g = self.sessions.lock().unwrap();
            if let Some(s) = g.get_mut(key) {
                s.ctl = None;
                s.skill_sent = 0; // 에이전트에 닿지 못한 턴: 다음 턴에 스킬을 다시 붙인다
                self.disown_later(&s.id);
            }
        }
        self.apply(key, Trigger::StartFailed, Some(code.as_str()));
    }

    /// Claude: 첫 `init` 을 본 뒤 호출 — 기록이 생겼음을 표시하고 갈라 나온 출처를 지운다. id 가 다르면 열쇠를 바꾼다.
    pub fn mark_started(&self, key: &str, session_id: &str) -> String {
        let to = {
            let mut g = self.sessions.lock().unwrap();
            let Some(mut s) = g.remove(key) else { return key.to_string() };
            s.started = true;
            s.fork_src = None;
            let to = if !session_id.is_empty() && s.id != session_id {
                self.owned.lock().unwrap().insert(session_id.to_string(), None);
                let to = s.service.key(session_id);
                // 화면은 옛 열쇠로만 이 세션을 안다 — 열쇠를 바꾸기 전에 옛 열쇠로 알린다
                self.emit_in(&mut s, AgentEvent::Rekey { to: to.clone() });
                s.id = session_id.to_string();
                s.key = to.clone();
                self.saved.lock().unwrap().remove(key);
                to
            } else {
                key.to_string()
            };
            self.remember(&s);
            g.insert(to.clone(), s);
            to
        };
        self.flush(); // 기록이 생김(이후 --resume)·열쇠가 바뀜: 다시 켜도 같은 세션으로 이어지게
        to
    }

    /// 승인 카드 수명 사건(`permit::Host::chat_approval` 이 호출). `sid` = 서비스 세션 id.
    pub fn on_approval(self: &Arc<Self>, sid: &str, ev: permit::ChatApproval) {
        use permit::ChatApproval as A;
        // 결재 내용은 세션 잠금 밖에서 읽는다(결재 목록 잠금과 겹쳐 쥐지 않게)
        let permit = if let A::Open { id, .. } = &ev { slack::permit(id) } else { None };
        let acts = {
            let mut g = self.sessions.lock().unwrap();
            let Some(s) = g.values_mut().find(|s| s.id == sid) else { return };
            if let Some(l) = &s.slack {
                slack::approval(l, &mut s.slack_live, &ev, permit.as_ref()).into_iter().for_each(slack::enqueue);
            }
            match ev {
                A::Open { id, question } => {
                    s.approvals.insert(id.clone());
                    let a = self.apply_in(s, &Trigger::ApprovalOpen, None);
                    self.emit_in(s, AgentEvent::Approval { permit: id, question });
                    a
                }
                A::Closed { id, .. } => {
                    let had = s.approvals.remove(&id);
                    if had {
                        self.emit_in(s, AgentEvent::ApprovalDone { permit: id });
                    }
                    if s.approvals.is_empty() {
                        self.apply_in(s, &Trigger::ApprovalClosed, None)
                    } else {
                        vec![]
                    }
                }
                A::Denied => {
                    s.denied += 1;
                    vec![]
                }
                A::TimedOut { id } => {
                    s.approvals.remove(&id);
                    self.emit_in(s, AgentEvent::ApprovalDone { permit: id });
                    s.approvals.clear();
                    self.apply_in(s, &Trigger::ApprovalTimeout, None)
                }
            }
        };
        let key = self.sessions.lock().unwrap().values().find(|s| s.id == sid).map(|s| s.key.clone());
        if let Some(k) = key {
            self.run_actions(&k, acts);
        }
    }

    /// 진행 중 턴 중단: Claude·Antigravity 는 프로세스 트리 종료, Codex 는 `turn/interrupt`.
    fn kill_turn(self: &Arc<Self>, key: &str) {
        let (service, ctl) = {
            let g = self.sessions.lock().unwrap();
            match g.get(key) {
                Some(s) => (s.service, s.ctl.clone()),
                None => return,
            }
        };
        match service {
            Service::Claude | Service::Antigravity => {
                if let Some(c) = ctl {
                    c.kill();
                }
            }
            Service::Codex => {
                let rt = self.clone();
                let key = key.to_string();
                std::thread::spawn(move || runner_codex::interrupt(&rt, &key));
            }
        }
    }

    /// 강제 종료: Claude 는 다시 프로세스 종료, Codex 는 app-server 를 끝낸다(다음 사용 때 다시 시작).
    fn force_kill(self: &Arc<Self>, key: &str) {
        let (service, ctl) = {
            let g = self.sessions.lock().unwrap();
            match g.get(key) {
                Some(s) => (s.service, s.ctl.clone()),
                None => return,
            }
        };
        match service {
            Service::Claude | Service::Antigravity => {
                if let Some(c) = ctl {
                    c.kill();
                }
            }
            Service::Codex => {
                let srv = self.codex.lock().unwrap().server.clone();
                if let Some(srv) = srv {
                    srv.kill();
                }
            }
        }
    }

    /// 이 세션의 대기 승인을 모두 거둔다(권한 목록에서 제거 → 기다리던 스레드가 풀림. Codex 는 cancel 응답).
    pub fn cancel_approvals(&self, key: &str) {
        let (sid, reqs) = {
            let g = self.sessions.lock().unwrap();
            match g.get(key) {
                Some(s) => (s.id.clone(), s.reqs.clone()),
                None => return,
            }
        };
        for r in reqs {
            r.cancel.store(true, Ordering::SeqCst);
        }
        if let Some(app) = self.app.get() {
            let changed = app.state::<crate::AppState>().permits.lock().unwrap().drop_session(&sid);
            if changed {
                permit::Host::changed(&crate::PermitHost(app.clone()));
            }
        }
    }

    /// 완료 보고(알림·간식). 중단·실패는 보고하지 않는다.
    fn report_done(&self, key: &str) {
        let (service, id, project) = {
            let g = self.sessions.lock().unwrap();
            match g.get(key) {
                Some(s) if s.run.is_some() => return, // 예약 실행: 알림·간식은 `resident::finish_runs` 가 주인 고양이 몫으로 한 번
                Some(s) => (s.service, s.id.clone(), project_of(&s.cwd)),
                None => return,
            }
        };
        if let Some(app) = self.app.get() {
            crate::chat_turn_done(app, service.provider(), &id, &project);
        }
    }

    // ── 충돌 판정(4장) ──────────────────────────────────────────────────────

    /// 세션 사본을 뜬다.
    fn snap(&self, key: &str) -> Option<Snap> {
        let g = self.sessions.lock().unwrap();
        let s = g.get(key)?;
        Some(Snap {
            service: s.service,
            id: s.id.clone(),
            cwd_ok: s.cwd_ok,
            child_pids: match s.ctl.as_ref().map(|c| c.pids()).filter(|v| !v.is_empty()) {
                Some(v) => v,
                None if s.last_end.is_some_and(|t| t.elapsed() < Duration::from_secs(20)) => s.last_pids.clone(),
                None => Vec::new(),
            },
            turn_active: s.state.is_active(),
            own_recent: s.last_end.is_some_and(|t| t.elapsed() < Duration::from_secs(20)),
            codex_loaded: s.codex_loaded,
        })
    }

    /// 충돌 판정. 충돌이 있으면 사유 코드(`open_elsewhere`·`just_written`·`in_use`·`maybe_open`·`sub_agent`·`bad_cwd`), 없으면 None.
    fn judge(&self, sn: &Snap) -> Option<String> {
        if !sn.cwd_ok {
            return Some("bad_cwd".into());
        }
        match sn.service {
            Service::Claude => {
                let dir = config::claude_dir(&config::load().config);
                let exclude = &sn.child_pids;
                if local::session_owner(&dir, &sn.id, exclude).is_some() {
                    return Some("open_elsewhere".into());
                }
                if sn.turn_active || sn.own_recent {
                    return None;
                }
                let fresh = local::find_transcript(&dir, &sn.id)
                    .and_then(|p| std::fs::metadata(p).ok())
                    .and_then(|m| m.modified().ok())
                    .is_some_and(|t| t.elapsed().unwrap_or_default() < Duration::from_secs(15));
                fresh.then(|| "just_written".into())
            }
            Service::Codex => {
                if sn.codex_loaded {
                    return None;
                }
                match codex::session_activity(&sn.id) {
                    codex::Activity::Sub => Some("sub_agent".into()),
                    codex::Activity::Busy => Some("in_use".into()),
                    codex::Activity::Idle => Some("maybe_open".into()),
                    codex::Activity::Quiet => None,
                }
            }
            // shortcut: 터미널의 agy 가 같은 대화를 함께 쓰는지는 보지 않는다(이 앱에서 만든 대화만 다룸). 겹쳐 쓰는 일이 생기면 presence/<id>.lock 으로 판정.
            Service::Antigravity => None,
        }
    }

    // ── Tauri 명령 본체 ─────────────────────────────────────────────────────

    /// 기존 세션을 읽어 등록한다(없으면 `not_found`). 프로세스는 띄우지 않는다.
    pub(crate) fn ensure_session(self: &Arc<Self>, key: &str) -> Result<(), String> {
        if self.sessions.lock().unwrap().contains_key(key) {
            return Ok(());
        }
        // 보관함에 있으면(이 앱에서 만들었거나 이어 쓴 대화) 저장된 승인 방식·작업 폴더·사본 출처로 되살린다 — 첫 턴 전이라 기록 파일이 없어도 된다.
        let kept = self.saved.lock().unwrap().get(key).cloned();
        if let Some(c) = kept {
            let (mut s, _) = session_from_saved(&c);
            s.last_touch = Instant::now(); // 지금 연 대화: 정리 시간(PRUNE_AFTER)을 지금부터 센다(되돌린 시각이면 다음 정리에 바로 빠짐)
            self.sessions.lock().unwrap().entry(key.to_string()).or_insert(s);
            return Ok(());
        }
        let (svc, id) = Service::parse_key(key).ok_or("not_found")?;
        let s = match svc {
            Service::Claude => {
                let dir = config::claude_dir(&config::load().config);
                let path = local::find_transcript(&dir, &id).ok_or("not_found")?;
                let meta = chatlog::claude_meta(&path).ok_or("not_found")?;
                let (cwd, ok) = match check_cwd_real(&meta.cwd) {
                    Ok(p) => (p, true),
                    Err(_) => (PathBuf::from(&meta.cwd), false),
                };
                let mut s = Session::new(svc, &id, cwd, ok, Mode::Ask, meta.title, true);
                s.started = true;
                s.adopted = true;
                s
            }
            Service::Codex => {
                let m = runner_codex::thread_meta(self, &id).map_err(|e| e.as_str().to_string())?;
                let (cwd, ok) = match check_cwd_real(&m.cwd) {
                    Ok(p) => (p, true),
                    Err(_) => (PathBuf::from(&m.cwd), false),
                };
                let mut s = Session::new(svc, &id, cwd, ok, Mode::Ask, m.title, true);
                s.adopted = true;
                s
            }
            // IDE 대화(같은 접두)는 CLI 로 이어갈 수 없다 — 이 앱에서 만든 대화(보관함)만 연다.
            Service::Antigravity => return Err("not_found".into()),
        };
        self.sessions.lock().unwrap().entry(key.to_string()).or_insert(s);
        Ok(())
    }

    /// `chat_open`: 충돌 판정 후 현재 상태·진행 중 턴 이벤트를 돌려준다. 프로세스는 띄우지 않는다.
    pub fn chat_open(self: &Arc<Self>, key: &str) -> Result<Value, String> {
        if key.starts_with("C:") {
            return Ok(json!({
                "state": ChatState::ViewOnly, "can_send": false, "why": "cloud", "live": [], "seq": 0,
                "meta": { "key": key, "service": "claude", "provider": "claude", "cloud": true }
            }));
        }
        self.ensure_session(key)?;
        let conflict = self.snap(key).and_then(|sn| self.judge(&sn));
        let acts = {
            let mut g = self.sessions.lock().unwrap();
            let s = g.get_mut(key).ok_or("not_found")?;
            let acts = self.apply_in(s, &Trigger::Reopen { conflict: conflict.is_some() }, conflict.as_deref());
            if conflict.is_none() && s.state == ChatState::Idle {
                s.why = None;
            }
            acts
        };
        self.run_actions(key, acts);
        let g = self.sessions.lock().unwrap();
        let s = g.get(key).ok_or("not_found")?;
        if s.slack.is_some() {
            // 대화를 열 때 스레드의 밀린 글을 확인한다(다른 PC 로 간 글 포함). 달라졌으면 `Notice{slack_thread}` 가 온다
            let (rt, key) = (self.clone(), key.to_string());
            std::thread::spawn(move || slack::catch_up(&rt, &key));
        }
        let live: Vec<Value> = s.live.iter().map(|(seq, ev)| json!({ "key": s.key, "seq": seq, "ev": ev })).collect();
        Ok(json!({
            "state": s.state,
            "can_send": s.state == ChatState::Idle,
            "why": s.why,
            "live": live,
            "seq": s.seq,
            "meta": {
                "key": s.key, "service": s.service, "provider": s.service.provider(), "id": s.id,
                "cwd": s.cwd.to_string_lossy(), "project": project_of(&s.cwd), "title": s.title, "mode": s.mode, "model": s.model,
                "trusted": s.trusted, "can_takeover": s.service == Service::Codex && s.why.as_deref() == Some("maybe_open"),
                "turn_active": s.state.is_active(), "started_at": s.started_at, "last_at": s.last_at,
                "slack": s.slack.as_ref().map(|l| json!({ "dm": l.channel.starts_with('D'), "missed": s.slack_live.missed.len(), "lost": s.slack_live.lost })),
            }
        }))
    }

    /// `chat_sessions`: 실행기가 아는 세션 목록(최근 30분 안 활동이거나 진행 중인 것).
    pub fn chat_sessions(&self) -> Vec<Value> {
        let g = self.sessions.lock().unwrap();
        // 예약 실행 대화는 고양이로 보이지 않고 주인 줄의 busy 에 합친다
        let run_busy = |rid: &str| g.values().any(|x| x.job_of.as_deref() == Some(rid) && x.state.is_active());
        let mut v: Vec<&Session> = g
            .values()
            .filter(|s| s.resident.is_some() || (s.job_of.is_none() && (s.state.is_active() || (s.last_touch.elapsed() < LIST_WINDOW && (!s.adopted || s.turn_no > 0)))))
            .collect();
        v.sort_by(|a, b| b.last_at.cmp(&a.last_at));
        v.into_iter()
            .map(|s| {
                let busy = s.state.is_active() || s.resident.as_ref().is_some_and(|r| run_busy(&r.rid));
                let resident = s.resident.as_ref().map(|r| {
                    json!({ "rid": r.rid, "name": r.name, "breed": r.breed, "position": r.position, "paused": r.paused, "jobs_on": r.jobs.iter().any(|j| j.on) })
                });
                json!({
                    "key": s.key, "service": s.service, "provider": s.service.provider(), "state": s.state,
                    "cwd": s.cwd.to_string_lossy(), "project": project_of(&s.cwd), "title": s.title,
                    "busy": busy, "started_at": s.started_at, "last_at": s.last_at, "resident": resident, "slack": s.slack.is_some(),
                    // 슬랙에서 불러 상시 고양이 모습을 빌린 대화: 사무실도 그 이름·품종으로
                    "look": s.slack.as_ref().map(|l| json!({ "name": l.name, "breed": l.breed })),
                })
            })
            .collect()
    }

    /// 로컬·다른 서비스 조회와 지난 세션 목록이 따로 다루지 않을 열쇠 → 주인 고양이 열쇠(이름·품종을 빌려 씀, 해고됐으면 빈 값).
    /// 예약 실행 대화(보관함에 남은 것 전부)와 상시근로자 본 대화(제 자신이 주인 — 고양이는 chat_sessions 줄로만).
    pub fn hidden_keys(&self) -> Vec<(String, String)> {
        let runs: Vec<(String, String)> = self.saved.lock().unwrap().iter().filter_map(|(k, c)| Some((k.clone(), c.job_of.clone()?))).collect();
        let g = self.sessions.lock().unwrap();
        let owner = |rid: &str| g.values().find(|s| s.resident.as_ref().is_some_and(|r| r.rid == rid)).map(|s| s.key.clone()).unwrap_or_default();
        let mut v: Vec<(String, String)> = runs.into_iter().map(|(k, rid)| (k, owner(&rid))).collect();
        for s in g.values() {
            if s.resident.is_some() {
                v.push((s.key.clone(), s.key.clone()));
            } else if let Some(rid) = &s.job_of {
                v.push((s.key.clone(), owner(rid)));
            }
        }
        v.sort();
        v.dedup_by(|a, b| a.0 == b.0);
        v
    }

    /// `chat_history`: 지난 대화 한 페이지.
    pub fn chat_history(self: &Arc<Self>, key: &str, cursor: Option<String>, limit: Option<usize>) -> Result<Value, String> {
        if key.starts_with("C:") {
            return Ok(json!({ "items": [], "next_cursor": null }));
        }
        let (svc, id) = Service::parse_key(key).ok_or("not_found")?;
        let mut page = match svc {
            Service::Claude => {
                let dir = config::claude_dir(&config::load().config);
                let lim = limit.unwrap_or(40);
                // 사본 세션은 첫 말을 보내기 전엔 기록 파일이 없다 — 갈라 나온 원본의 기록을 대신 보여 준다.
                let src = self.sessions.lock().unwrap().get(key).and_then(|s| s.fork_src.clone());
                match chatlog::claude_page(&dir, &id, cursor.as_deref(), lim) {
                    Some(p) => p,
                    None => src.and_then(|o| chatlog::claude_page(&dir, &o, cursor.as_deref(), lim)).ok_or("not_found")?,
                }
            }
            Service::Codex => runner_codex::history(self, &id, cursor.as_deref(), limit.unwrap_or(10)).map_err(|e| e.as_str().to_string())?,
            Service::Antigravity => runner_agy::history(&id, cursor.as_deref(), limit.unwrap_or(40)).ok_or("not_found")?,
        };
        // 상시근로자 턴에 붙였던 스킬 블록은 사용자 말풍선에 보이지 않게
        for it in page.items.iter_mut().filter(|i| i.role == "user") {
            it.text = skills::strip(&it.text).to_string();
        }
        serde_json::to_value(page).map_err(|e| e.to_string())
    }

    /// `chat_new`: 폴더 검사 후 새 세션을 만든다. Claude 는 UUID 를 직접 만들고, Codex 는 `thread/start` 로 id 를 받는다.
    /// Antigravity 는 첫 턴의 init 이 대화 id 를 정하므로 임시 id 로 만들고 그때 열쇠를 바꾼다(`mark_started` → `Rekey`).
    /// `resident` 가 있으면 상시근로자 고양이(상한 `MAX_RESIDENTS`)로 만든다 — 작업 폴더가 비면 `문서/Meowffice/<이름>` 을 만들어 쓴다.
    pub fn chat_new(self: &Arc<Self>, service: Service, cwd: &str, mode: Mode, trust_ack: bool, trust_dir: bool, resident: Option<Resident>) -> Result<Value, String> {
        let resident = match resident {
            Some(r) => {
                let n = self.saved.lock().unwrap().values().filter(|c| c.resident.is_some()).count();
                log::debug!("상시근로자 고용: 지금 {n}명, 상한 {MAX_RESIDENTS}");
                if n >= MAX_RESIDENTS {
                    return Err("resident_limit".into());
                }
                Some(new_resident(r)?)
            }
            None => None,
        };
        let cwd = match &resident {
            Some(r) if cwd.trim().is_empty() => resident_dir(&r.name)?,
            // 폴더를 안 고르면 이 사용자 계정의 문서 폴더(Windows 는 OneDrive 로 옮긴 위치도 그대로)
            _ if cwd.trim().is_empty() => directories::UserDirs::new()
                .and_then(|u| u.document_dir().map(|d| d.to_string_lossy().into_owned()))
                .ok_or_else(|| "bad_cwd".to_string())?,
            _ => cwd.to_string(),
        };
        let cwd = check_cwd_real(&cwd).map_err(str::to_string)?;
        let key = match service {
            Service::Claude => {
                let l = config::load();
                let mut cfg = l.config;
                let known = folder_trusted(&cwd, &cfg);
                // 이번에 신뢰한다고 확인했으면 기억한다(설정 파일을 못 읽은 상태면 저장하지 않음 — 다른 설정을 기본값으로 덮지 않게)
                if trust_dir && !known && l.note.is_none() {
                    cfg.trusted_dirs.push(cwd.display().to_string());
                    if let Err(e) = config::save(&l.path, &cfg) {
                        log::warn!("신뢰 폴더 저장 실패: {e}");
                    }
                }
                let trusted = known || trust_dir;
                log::debug!("claude 새 대화 신뢰 판정: 저장된 신뢰 {known} · 이번 확인 {trust_dir} · 확인 없이 진행 {trust_ack} → 신뢰 {trusted}");
                if !trusted && !trust_ack {
                    return Err("trust_required".into());
                }
                let id = new_uuid();
                let s = Session::new(service, &id, cwd, true, mode, String::new(), trusted);
                let key = s.key.clone();
                self.sessions.lock().unwrap().insert(key.clone(), s);
                key
            }
            Service::Codex => {
                let id = runner_codex::start_thread(self, &cwd, mode).map_err(|e| e.as_str().to_string())?;
                let mut s = Session::new(service, &id, cwd, true, mode, String::new(), true);
                s.codex_loaded = true;
                let key = s.key.clone();
                self.sessions.lock().unwrap().insert(key.clone(), s);
                key
            }
            Service::Antigravity => {
                let s = Session::new(service, &new_uuid(), cwd, true, mode, String::new(), true);
                let key = s.key.clone();
                self.sessions.lock().unwrap().insert(key.clone(), s);
                key
            }
        };
        if let Some(s) = self.sessions.lock().unwrap().get_mut(&key) {
            s.resident = resident;
        }
        self.persist(&key);
        Ok(json!({ "key": key }))
    }

    /// `chat_fork`: 사본 세션을 만든다(원본은 그대로 둠).
    pub fn chat_fork(self: &Arc<Self>, key: &str) -> Result<Value, String> {
        self.ensure_session(key)?;
        let (service, id, cwd, mode, title, cwd_ok, trusted, model, model_reset) = {
            let g = self.sessions.lock().unwrap();
            let s = g.get(key).ok_or("not_found")?;
            (s.service, s.id.clone(), s.cwd.clone(), s.mode, s.title.clone(), s.cwd_ok, s.trusted, s.model.clone(), s.model_reset)
        };
        if !cwd_ok {
            return Err("bad_cwd".into());
        }
        let new_key = match service {
            Service::Claude => {
                let nid = new_uuid();
                let mut s = Session::new(service, &nid, cwd, true, mode, title, trusted); // 사본은 원본의 신뢰를 그대로
                s.fork_src = Some(id);
                s.model = model;
                let k = s.key.clone();
                self.sessions.lock().unwrap().insert(k.clone(), s);
                k
            }
            Service::Codex => {
                let nid = runner_codex::fork_thread(self, &id, mode).map_err(|e| e.as_str().to_string())?;
                let mut s = Session::new(service, &nid, cwd, true, mode, title, true);
                s.codex_loaded = true;
                (s.model, s.model_reset) = (model, model_reset); // 사본 스레드도 원본의 마지막 모델을 물려받는다
                let k = s.key.clone();
                self.sessions.lock().unwrap().insert(k.clone(), s);
                k
            }
            Service::Antigravity => return Err("unsupported".into()),
        };
        self.persist(&new_key);
        Ok(json!({ "key": new_key }))
    }

    /// `chat_send`: 판정 재확인 후 턴을 시작한다. 거부 사유는 `view_only`·`busy_limit`·`empty`·`not_found` 코드 문자열.
    pub fn chat_send(self: &Arc<Self>, key: &str, text: &str) -> Result<(), String> {
        self.chat_send_run(key, text, None)
    }

    /// `chat_send` + 예약 실행 표식. `run` 이 있으면 이 턴은 무인(결재 카드 없이 거절)이고, 턴 시작과 같은 잠금 안에서 표식을 붙인다.
    pub fn chat_send_run(self: &Arc<Self>, key: &str, text: &str, run: Option<resident::RunTag>) -> Result<(), String> {
        let text = text.trim().to_string();
        if text.is_empty() {
            return Err("empty".into());
        }
        // 오래 쉬어 등록부에서 정리된 세션(PRUNE_AFTER)도 보관함·기록 파일에서 다시 등록한다 — 화면은 열어 둔 채라 chat_open 을 다시 부르지 않는다.
        self.ensure_session(key)?;
        let sn = self.snap(key).ok_or("not_found")?;
        let conflict = if sn.turn_active { None } else { self.judge(&sn) };
        // 상시근로자(본 대화·예약 실행 대화)의 스킬: 에이전트에 보내는 글에만 붙인다(화면 말풍선은 사용자 글 그대로)
        let skill = {
            let g = self.sessions.lock().unwrap();
            let s = g.get(key).ok_or("not_found")?;
            let owner = s.resident.as_ref().or_else(|| s.job_of.as_deref().and_then(|rid| g.values().find_map(|o| o.resident.as_ref().filter(|r| r.rid == rid))));
            owner.and_then(|r| skills::text(&r.skill))
        };

        // init 만 보고 started 가 켜져도 첫 메시지 기록 전에 끊기면 기록 파일이 없다 — 파일이 있을 때만 `--resume`.
        let has_transcript = match sn.service {
            Service::Claude => local::find_transcript(&config::claude_dir(&config::load().config), &sn.id).is_some(),
            Service::Antigravity => runner_agy::has_conversation(&sn.id),
            Service::Codex => false,
        };
        enum Start {
            Claude(runner_claude::Plan),
            Agy(runner_agy::Plan),
            Codex(String, Option<Value>),
        }
        let mut run = run;
        let (acts, start) = {
            let mut g = self.sessions.lock().unwrap();
            let s = g.get_mut(key).ok_or("not_found")?;
            let capacity = self.active.load(Ordering::SeqCst) < MAX_ACTIVE_TURNS;
            let acts = self.apply_in(s, &Trigger::Send { conflict: conflict.is_some(), capacity }, conflict.as_deref());
            let mut start = None;
            if acts.contains(&Action::StartTurn) {
                s.turn_no += 1;
                s.turn = format!("t{}", s.turn_no);
                s.live.clear();
                s.live_bytes = 0;
                s.last_event = Instant::now();
                s.quiet_noted = false;
                s.warned_writer = false;
                s.unattended = run.is_some();
                s.guest = std::mem::take(&mut s.slack_live.guest_send);
                s.denied = 0;
                if run.is_some() {
                    s.run = run.take();
                } else {
                    s.user_at = Some(Instant::now()); // 이어가기 예약의 '대화 중' 판정은 사람이 보낸 시각만 본다
                }
                // 스킬은 이 대화의 첫 턴과 스킬(또는 답 언어)이 바뀐 턴에만 붙인다 — 매 턴 붙이면 기록·토큰이 불어난다
                let agent_text = match &skill {
                    Some(b) if s.skill_sent != skills::stamp(b) => {
                        s.skill_sent = skills::stamp(b);
                        skills::wrap(&text, b)
                    }
                    _ => text.clone(),
                };
                log::debug!("채팅 {} 보내기: 스킬 붙임 {}", key8(key), agent_text.len() != text.len());
                let ctl = if s.service == Service::Antigravity { TurnCtl::with_gate(config::new_token()) } else { TurnCtl::new() };
                s.ctl = Some(ctl.clone());
                self.own(&s.id);
                let user = AgentEvent::UserMessage { id: format!("u{}", s.turn_no), text: text.clone() };
                self.emit_in(s, user);
                start = Some(match s.service {
                    Service::Claude => Start::Claude(runner_claude::Plan {
                        key: s.key.clone(),
                        id: s.id.clone(),
                        cwd: s.cwd.clone(),
                        mode: runner_claude::turn_mode(s.mode, s.unattended || s.guest), // 손님 턴도 사용자 기본 모드(자동 수락일 수 있음) 대신 결재 받기
                        resume: s.fork_src.clone(),
                        fork: s.fork_src.is_some(),
                        started: s.started && has_transcript,
                        trusted: s.trusted,
                        model: s.model.clone(),
                        turn: s.turn.clone(),
                        text: agent_text.clone(),
                        ctl,
                    }),
                    Service::Antigravity => Start::Agy(runner_agy::Plan {
                        key: s.key.clone(),
                        cwd: s.cwd.clone(),
                        mode: s.mode,
                        resume: (s.started && has_transcript).then(|| s.id.clone()), // 대화가 남지 않았으면 새로 시작(init 이 새 id 로 열쇠를 바꿈)
                        model: s.model.clone(),
                        turn: s.turn.clone(),
                        text: agent_text.clone(),
                        ctl,
                    }),
                    // 상시근로자 대화는 턴마다 sandbox 를 정해 보낸다(무인 턴의 읽기 전용이 다음 사람 턴에 남지 않게)
                    Service::Codex => Start::Codex(agent_text, (s.resident.is_some() || s.job_of.is_some()).then(|| runner_codex::turn_sandbox(s.mode, s.unattended)).flatten()),
                });
            }
            (acts, start)
        };
        if acts.contains(&Action::RejectViewOnly) {
            return Err("view_only".into());
        }
        if acts.contains(&Action::RejectBusy) {
            return Err("busy_limit".into());
        }
        if start.is_some() {
            self.persist(key); // 이 앱에서 말을 보냄(열기만 했던 세션도 이제 보관)
        }
        match start {
            Some(Start::Claude(plan)) => {
                // 터미널에서 끝나 떠 있던 "응답 완료" 카드 해소 — 소유 세션은 전역 훅(session_event)이 건너뛰어 UserPromptSubmit 이 닿지 않는다.
                if let Some(app) = self.app.get() {
                    crate::chat_resume_local(app, &plan.id);
                }
                let rt = self.clone();
                std::thread::spawn(move || runner_claude::run_turn(rt, plan));
            }
            Some(Start::Agy(plan)) => {
                let rt = self.clone();
                std::thread::spawn(move || runner_agy::run_turn(rt, plan));
            }
            Some(Start::Codex(agent_text, sandbox)) => {
                let rt = self.clone();
                let key = key.to_string();
                std::thread::spawn(move || runner_codex::send(&rt, &key, &agent_text, sandbox));
            }
            None => return Err("not_allowed".into()),
        }
        Ok(())
    }

    /// `chat_set_model`: 이 대화의 모델을 바꾼다(None = 서비스 설정대로). 다음 턴부터 쓰이고 보관함에도 남는다.
    ///
    /// # 반환
    /// 지금 턴이 도는 중인지(화면이 "다음 턴부터" 안내를 띄운다).
    pub fn chat_set_model(self: &Arc<Self>, key: &str, model: Option<String>) -> Result<bool, String> {
        let model = check_model(model)?;
        let active = {
            let mut g = self.sessions.lock().unwrap();
            let s = g.get_mut(key).ok_or("not_found")?;
            // Codex 스레드는 마지막 모델을 기억한다 — 골랐다가 기본값으로 돌아가면 다음 턴에 기본 모델을 한 번 보내야 한다
            s.model_reset = s.service == Service::Codex && model.is_none() && (s.model.is_some() || s.model_reset);
            log::debug!("채팅 {} 모델 바꾸기: {:?} → {:?} · 기본값 되돌리기 {} · 턴 진행 중 {}", key8(key), s.model, model, s.model_reset, s.state.is_active());
            s.model = model;
            s.state.is_active()
        };
        self.persist(key);
        Ok(active)
    }

    /// `chat_interrupt`: 진행 중 턴을 중단한다.
    pub fn chat_interrupt(self: &Arc<Self>, key: &str) -> Result<(), String> {
        let state = self.sessions.lock().unwrap().get(key).map(|s| s.state).ok_or("not_found")?;
        if !state.is_active() {
            return Err("not_running".into());
        }
        self.apply(key, Trigger::Interrupt, None);
        Ok(())
    }

    /// `chat_takeover`: 사용자가 확인한 "여기서 이어받기"(Codex 의 쉼 구간 `maybe_open` 만).
    pub fn chat_takeover(self: &Arc<Self>, key: &str) -> Result<(), String> {
        let (service, id, why, mode, state) = {
            let g = self.sessions.lock().unwrap();
            let s = g.get(key).ok_or("not_found")?;
            (s.service, s.id.clone(), s.why.clone(), s.mode, s.state)
        };
        if service != Service::Codex || state != ChatState::ViewOnly || why.as_deref() != Some("maybe_open") {
            return Err("not_allowed".into());
        }
        runner_codex::resume_thread(self, &id, mode).map_err(|e| e.as_str().to_string())?;
        let mut g = self.sessions.lock().unwrap();
        if let Some(s) = g.get_mut(key) {
            s.codex_loaded = true;
            self.apply_in(s, &Trigger::Takeover, None);
        }
        Ok(())
    }

    /// `chat_close`: 소유를 푼다. 턴 진행 중이면 거부.
    pub fn chat_close(self: &Arc<Self>, key: &str) -> Result<(), String> {
        let (service, id, loaded) = {
            let mut g = self.sessions.lock().unwrap();
            let Some(s) = g.get(key) else {
                drop(g);
                // 이미 정리된 세션: 보관함에서만 지운다(not_found 로 돌려주면 화면이 '답변 중' 으로 오해한다)
                if self.saved.lock().unwrap().remove(key).is_some() {
                    self.flush();
                }
                return Ok(());
            };
            // 상시근로자: 예약 실행 대화가 일하는 중이어도 해고하지 않는다
            if s.state.is_active() || s.resident.as_ref().is_some_and(|r| g.values().any(|x| x.job_of.as_deref() == Some(r.rid.as_str()) && x.state.is_active())) {
                return Err("turn_running".into());
            }
            let r = (s.service, s.id.clone(), s.codex_loaded);
            if let Some(l) = &s.slack {
                slack::bye(l);
            }
            g.remove(key);
            r
        };
        if self.saved.lock().unwrap().remove(key).is_some() {
            self.flush(); // 닫은 대화는 다시 켜도 되살리지 않는다
        }
        self.owned.lock().unwrap().remove(&id);
        if service == Service::Codex && loaded {
            let rt = self.clone();
            std::thread::spawn(move || runner_codex::unsubscribe(&rt, &id));
        }
        Ok(())
    }

    // ── 감시·정리 ───────────────────────────────────────────────────────────

    /// 1초마다: 시간 초과 처리, 3초마다 다른 창 쓰기 감시, 5초마다 보기만 재판정, 30초마다 정리.
    fn tick(self: &Arc<Self>, n: u64) {
        // 시간 초과 처리
        let mut timeouts: Vec<(String, Trigger)> = Vec::new();
        let mut quiet: Vec<String> = Vec::new();
        {
            let mut g = self.sessions.lock().unwrap();
            for s in g.values_mut() {
                match s.state {
                    ChatState::Sending if s.last_event.elapsed() > SEND_TIMEOUT => timeouts.push((s.key.clone(), Trigger::SendTimeout)),
                    ChatState::Interrupting if s.interrupting_since.is_some_and(|t| t.elapsed() > INTERRUPT_TIMEOUT) => {
                        timeouts.push((s.key.clone(), Trigger::InterruptTimeout))
                    }
                    ChatState::Streaming if !s.quiet_noted && s.last_event.elapsed() > QUIET_NOTICE => {
                        s.quiet_noted = true;
                        quiet.push(s.key.clone());
                    }
                    _ => {}
                }
            }
        }
        for k in quiet {
            self.emit(&k, AgentEvent::Notice { code: "quiet".into() });
        }
        for (k, t) in timeouts {
            let reason = (t == Trigger::SendTimeout).then_some(ErrCode::Timeout.as_str());
            self.apply(&k, t, reason);
        }
        // 다른 창이 같은 대화에 쓰기 시작했는지(Claude) — 경고만
        if n % 3 == 0 {
            self.watch_other_writer();
        }
        // 보기만 → 충돌이 풀렸는지
        if n % 5 == 0 {
            let keys: Vec<String> = self.sessions.lock().unwrap().values().filter(|s| s.state == ChatState::ViewOnly && s.cwd_ok).map(|s| s.key.clone()).collect();
            for k in keys {
                if let Some(sn) = self.snap(&k) {
                    if self.judge(&sn).is_none() {
                        self.apply(&k, Trigger::Recheck { conflict: false }, None);
                    }
                }
            }
        }
        if n % 30 == 0 {
            self.prune();
        }
        // 동시 답변 상한에 걸려 줄 서 있는 슬랙 글: 자리가 났는지 다시 본다
        if n % 5 == 0 {
            let keys: Vec<String> = self.sessions.lock().unwrap().values().filter(|s| !s.slack_live.queue.is_empty() && !s.state.is_active()).map(|s| s.key.clone()).collect();
            for k in keys {
                slack::drain(self, &k);
            }
        }
        // 예약 실행: 끝난 것 닫기·30분 상한(매초), 예정 판정(시작 90초 뒤부터 20초마다)
        resident::finish_runs(self);
        if n >= 90 && n % 20 == 0 {
            resident::sched_tick(self);
        }
    }

    /// 진행 중인 Claude 턴 동안 같은 세션 id 의 다른 pid 세션 파일이 생겼는지 본다(경고만, 자동 종료 없음).
    fn watch_other_writer(self: &Arc<Self>) {
        let cands: Vec<(String, String, Vec<u32>)> = {
            let g = self.sessions.lock().unwrap();
            g.values()
                .filter(|s| s.service == Service::Claude && s.state.is_active() && !s.warned_writer)
                .map(|s| (s.key.clone(), s.id.clone(), s.ctl.as_ref().map(|c| c.pids()).unwrap_or_default()))
                .collect()
        };
        if cands.is_empty() {
            return;
        }
        let dir = config::claude_dir(&config::load().config);
        for (key, id, pids) in cands {
            if pids.is_empty() {
                continue;
            }
            if local::session_owner(&dir, &id, &pids).is_some() {
                if let Some(s) = self.sessions.lock().unwrap().get_mut(&key) {
                    s.warned_writer = true;
                }
                self.emit(&key, AgentEvent::Notice { code: "other_writer".into() });
            }
        }
    }

    /// 오래 조용한 대기·보기만 세션과 끝난 소유 기록을 정리하고, 쓰지 않는 Codex app-server 를 끈다.
    fn prune(self: &Arc<Self>) {
        let (loaded, any_active) = {
            let mut g = self.sessions.lock().unwrap();
            g.retain(|_, s| s.state.is_active() || s.resident.is_some() || s.last_touch.elapsed() < PRUNE_AFTER);
            let loaded = g.values().filter(|s| s.service == Service::Codex && s.codex_loaded && !s.state.is_active() && s.last_touch.elapsed() > CODEX_IDLE).map(|s| (s.key.clone(), s.id.clone())).collect::<Vec<_>>();
            (loaded, g.values().any(|s| s.service == Service::Codex && s.state.is_active()))
        };
        self.owned.lock().unwrap().retain(|_, v| v.is_none_or(|t| t.elapsed() < OWNED_GRACE * 4));
        // 10분 넘게 조용한 Codex 스레드는 구독 해제
        for (key, id) in loaded {
            runner_codex::unsubscribe(self, &id);
            if let Some(s) = self.sessions.lock().unwrap().get_mut(&key) {
                s.codex_loaded = false;
            }
        }
        if !any_active {
            let mut slot = self.codex.lock().unwrap();
            let idle = slot.last_used.is_none_or(|t| t.elapsed() > CODEX_IDLE);
            let owned_threads = self.sessions.lock().unwrap().values().any(|s| s.service == Service::Codex && s.codex_loaded);
            if idle && !owned_threads {
                if let Some(srv) = slot.server.take() {
                    log::info!("Codex app-server 유휴 종료");
                    srv.kill();
                }
            }
        }
    }

    // ── Codex 서버 ──────────────────────────────────────────────────────────

    /// 살아 있는 app-server 를 돌려준다(없으면 시작). 5분 안에 3번 실패했으면 `user_retry` 가 아닌 호출은 시작하지 않는다.
    pub fn codex_server(self: &Arc<Self>, user_retry: bool) -> Result<Arc<AppServer>, ErrCode> {
        // 뮤텍스는 "시작 중" 표식만 잡는 동안 쥔다 — `AppServer::start`(initialize 대기 최대 10초)는 락 밖에서.
        let mut waited = 0;
        loop {
            let mut slot = self.codex.lock().unwrap();
            if let Some(s) = slot.server.clone() {
                if s.alive() {
                    slot.last_used = Some(Instant::now());
                    return Ok(s);
                }
                slot.server = None;
            }
            if slot.starting {
                // 다른 스레드가 시작 중 — 끝나길 기다렸다가 그 결과를 쓴다.
                drop(slot);
                waited += 1;
                if waited > 130 || self.is_stopping() {
                    return Err(ErrCode::AppServerExit);
                }
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            slot.fails.retain(|t| t.elapsed() < Duration::from_secs(300));
            if user_retry {
                slot.fails.clear();
            } else if slot.fails.len() >= 3 {
                return Err(ErrCode::AppServerExit);
            }
            slot.starting = true;
            break;
        }
        let started = self.start_codex_server();
        let mut slot = self.codex.lock().unwrap();
        slot.starting = false;
        match started {
            Ok(s) => {
                if self.is_stopping() {
                    s.kill();
                    return Err(ErrCode::AppServerExit);
                }
                slot.server = Some(s.clone());
                slot.last_used = Some(Instant::now());
                Ok(s)
            }
            Err(e) => {
                slot.fails.push(Instant::now());
                Err(e)
            }
        }
    }

    /// 락 밖에서 app-server 를 띄운다(`codex_server` 전용).
    fn start_codex_server(self: &Arc<Self>) -> Result<Arc<AppServer>, ErrCode> {
        let exe = codex::cli_path().ok_or(ErrCode::NoCli)?;
        let (r1, r2) = (self.clone(), self.clone());
        let on_msg: crate::appserver::OnMessage = Arc::new(move |srv, inc| runner_codex::on_incoming(&r1, srv, inc));
        let on_exit: crate::appserver::OnExit = Arc::new(move |srv| runner_codex::on_exit(&r2, srv));
        AppServer::start(&exe, on_msg, on_exit)
    }

    // ── 종료 ────────────────────────────────────────────────────────────────

    /// 앱 종료 정리(3.7): Claude 자식은 종료, Codex 턴은 `turn/interrupt`(2초 대기) 후 app-server 종료.
    pub fn shutdown(&self) {
        if self.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut codex_turns: Vec<(String, String)> = Vec::new();
        {
            let g = self.sessions.lock().unwrap();
            for s in g.values() {
                if let Some(c) = &s.ctl {
                    c.kill();
                }
                if let (Service::Codex, Some(t)) = (s.service, &s.codex_turn) {
                    codex_turns.push((s.id.clone(), t.clone()));
                }
            }
        }
        let srv = self.codex.lock().unwrap().server.take();
        if let Some(srv) = srv {
            let deadline = Instant::now() + Duration::from_secs(2);
            for (thread, turn) in codex_turns {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                let _ = srv.request("turn/interrupt", json!({ "threadId": thread, "turnId": turn }), left.min(Duration::from_secs(1)));
            }
            srv.kill();
        }
    }
}

// ── Tauri 명령 ──────────────────────────────────────────────────────────────

/// 앱 상태에서 실행기를 꺼낸다.
fn rt(app: &AppHandle) -> Arc<Runner> {
    app.state::<crate::AppState>().runner.clone()
}

/// 설치·로그인 여부 조사 결과(`chat_services`).
#[derive(Serialize)]
pub struct ServiceInfo {
    service: Service,
    installed: bool,
    logged_in: Option<bool>,
    version: Option<String>,
    /// 연동(훅 등록·사무실 표시)이 켜져 있음
    linked: bool,
    /// 온보딩 단계(`onboard::Stage`) — 화면이 지금 보일 단추를 이것으로 정한다
    stage: crate::onboard::Stage,
    /// 자격 증명 파일 수정 시각(ms) — 다시 로그인했는지 알아보는 표식. 파일이 없는 서비스는 None
    stamp: Option<u64>,
}

/// 실행 파일의 `--version` 첫 줄(10분 캐시, 로그에 남기지 않음).
fn cli_version(name: &'static str, exe: &Path) -> Option<String> {
    static CACHE: Mutex<Option<HashMap<&'static str, (Instant, Option<String>)>>> = Mutex::new(None);
    if let Some((at, v)) = CACHE.lock().unwrap().as_ref().and_then(|m| m.get(name)) {
        if at.elapsed() < Duration::from_secs(600) {
            return v.clone();
        }
    }
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--version");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let v = cmd.output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").trim().to_string()).filter(|s| !s.is_empty());
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(name, (Instant::now(), v.clone()));
    v
}

/// 서비스별 설치·로그인·버전·연동과 온보딩 단계.
///
/// # 인자
/// - `fresh`: 캐시 없이 다시 확인(로그인 완료를 기다리는 동안) — Codex 실행 파일 찾기·Antigravity 자격 증명 확인의 캐시를 건너뛴다
///
/// # 반환
/// `[{service, installed, logged_in, version, linked, stage, stamp}]` (Claude·Codex·Antigravity 순). Antigravity 는 macOS 에서 로그인 여부를 알 수 없으면 `logged_in` 이 null.
///
/// # 참조
/// `onboard::stage`, `crate::svc_linked`. UI 의 `invoke('chat_services')`(onboard.js, office/chat.js, office/team.js) 가 호출.
#[tauri::command(async)]
pub fn chat_services(fresh: Option<bool>) -> Vec<ServiceInfo> {
    let fresh = fresh.unwrap_or(false);
    let cfg = config::load().config;
    if fresh {
        codex::forget_cli_path();
    }
    let mtime = |p: PathBuf| std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64);
    let claude_cred = config::claude_dir(&cfg).join(".credentials.json");
    let codex_auth = codex::codex_home().map(|h| h.join("auth.json"));
    // (서비스, 실행 파일, 버전 캐시 이름, 로그인 여부, 자격 증명 표식)
    let found: [(Service, Option<PathBuf>, &'static str, Option<bool>, Option<u64>); 3] = [
        // macOS 는 자격증명을 파일 대신 키체인에 둔다 — 항목이 있는지만 본다(비밀값은 읽지 않음)
        (Service::Claude, runner_claude::claude_exe(), "claude", Some(claude_cred.is_file() || crate::oauth::keychain_item().is_some()), crate::cred_stamp()),
        (Service::Codex, codex::cli_path(), "codex", Some(codex_auth.as_deref().is_some_and(Path::is_file)), codex_auth.and_then(mtime)),
        (Service::Antigravity, runner_agy::agy_exe(), "agy", None, None),
    ];
    let installing = crate::install::installing();
    let out: Vec<ServiceInfo> = found
        .into_iter()
        .map(|(service, exe, name, logged_in, stamp)| {
            // Antigravity 자격 증명 확인은 프로세스를 띄우므로 설치돼 있을 때만
            let logged_in = if service == Service::Antigravity && exe.is_some() { crate::antigravity::cli_logged_in(fresh) } else { logged_in };
            let linked = crate::svc_linked(service, &cfg);
            let stage = crate::onboard::stage(installing == Some(service), exe.is_some(), logged_in, linked, crate::onboard::user_off(&cfg, service));
            ServiceInfo { service, installed: exe.is_some(), logged_in, version: exe.as_deref().and_then(|e| cli_version(name, e)), linked, stage, stamp }
        })
        .collect();
    // 판정이 바뀔 때만 남긴다(로그인 대기 중 3초마다 불린다). 경로·계정은 넣지 않는다
    static LAST: Mutex<String> = Mutex::new(String::new());
    let line = out.iter().map(|s| format!("{}: 설치={} 로그인={:?} 연동={} → {:?}", s.service.provider(), s.installed, s.logged_in, s.linked, s.stage)).collect::<Vec<_>>().join(" · ");
    let mut last = LAST.lock().unwrap();
    if *last != line {
        log::debug!("온보딩 단계 — {line}");
        *last = line;
    }
    out
}

/// 실행기가 아는 세션 목록과 사무실에 띄우지 않을 열쇠(`{sessions, hidden}`).
#[tauri::command(async)]
pub fn chat_sessions(app: AppHandle) -> Value {
    let rt = rt(&app);
    json!({ "sessions": rt.chat_sessions(), "hidden": rt.hidden_keys() })
}

/// 세션을 열어 충돌 판정 결과와 진행 중 턴 이벤트를 받는다.
#[tauri::command(async)]
pub fn chat_open(app: AppHandle, key: String) -> Result<Value, String> {
    rt(&app).chat_open(&key)
}

/// 지난 대화 한 페이지.
#[tauri::command(async)]
pub fn chat_history(app: AppHandle, key: String, cursor: Option<String>, limit: Option<usize>) -> Result<Value, String> {
    rt(&app).chat_history(&key, cursor, limit)
}

/// 새 대화 만들기. `trust_dir` = 사용자가 이 폴더를 신뢰한다고 확인함(기억), `trust_ack` = 신뢰하지 않은 채(폴더 설정 없이) 진행해도 됨.
#[tauri::command(async)]
pub fn chat_new(app: AppHandle, service: Service, cwd: String, mode: Option<Mode>, trust_ack: Option<bool>, trust_dir: Option<bool>, resident: Option<Resident>) -> Result<Value, String> {
    rt(&app).chat_new(service, &cwd, mode.unwrap_or_default(), trust_ack.unwrap_or(false), trust_dir.unwrap_or(false), resident)
}

/// 이 작업 폴더를 사용자가 신뢰한다고 확인했는지(새 대화 창의 신뢰 안내용). 폴더가 쓸 수 없으면 false.
#[tauri::command(async)]
pub fn chat_dir_trusted(cwd: String) -> bool {
    check_cwd_real(&cwd).is_ok_and(|p| folder_trusted(&p, &config::load().config))
}

/// 말 보내기(턴 시작).
#[tauri::command(async)]
pub fn chat_send(app: AppHandle, key: String, text: String) -> Result<(), String> {
    rt(&app).chat_send(&key, &text)
}

/// 이 서비스에서 고를 수 있는 모델 `[{id, name}]`(기본값 항목은 화면이 따로 넣는다). 못 얻으면 빈 목록.
/// 기본 서비스는 CLI 가 목록을 주지 않아 별칭, Codex 는 app-server `model/list`, Antigravity 는 `agy models`.
#[tauri::command(async)]
pub fn chat_models(app: AppHandle, service: Service) -> Vec<Value> {
    let v = match service {
        Service::Claude => ["fable", "opus", "sonnet", "haiku"].iter().map(|m| json!({ "id": m, "name": m })).collect(),
        Service::Codex => runner_codex::models(&rt(&app)),
        Service::Antigravity => runner_agy::models(),
    };
    log::debug!("채팅 모델 목록 {service:?}: {}개", v.len());
    v
}

/// 대화의 모델 바꾸기(다음 턴부터). 반환 = 지금 턴이 도는 중인지.
#[tauri::command(async)]
pub fn chat_set_model(app: AppHandle, key: String, model: Option<String>) -> Result<bool, String> {
    rt(&app).chat_set_model(&key, model)
}

/// 답변 중단.
#[tauri::command(async)]
pub fn chat_interrupt(app: AppHandle, key: String) -> Result<(), String> {
    rt(&app).chat_interrupt(&key)
}

/// 사본으로 이어가기.
#[tauri::command(async)]
pub fn chat_fork(app: AppHandle, key: String) -> Result<Value, String> {
    rt(&app).chat_fork(&key)
}

/// 여기서 이어받기(확인을 거친 뒤).
#[tauri::command(async)]
pub fn chat_takeover(app: AppHandle, key: String) -> Result<(), String> {
    rt(&app).chat_takeover(&key)
}

/// 대화 닫기(소유 해제).
#[tauri::command(async)]
pub fn chat_close(app: AppHandle, key: String) -> Result<(), String> {
    rt(&app).chat_close(&key)
}

/// 작업 폴더 고르기 창(Windows·macOS). 취소하면 None.
#[tauri::command]
pub async fn pick_folder(window: tauri::WebviewWindow) -> Option<String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let f = rfd::AsyncFileDialog::new().set_parent(&window).pick_folder().await;
        return f.map(|f| f.path().to_string_lossy().to_string());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = window;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_model_rules() {
        assert_eq!(check_model(None), Ok(None));
        assert_eq!(check_model(Some("  ".into())), Ok(None));
        assert_eq!(check_model(Some(" gpt-5.6-luna ".into())), Ok(Some("gpt-5.6-luna".into())));
        assert_eq!(check_model(Some("claude-opus-4[1m]".into())), Ok(Some("claude-opus-4[1m]".into())));
        for bad in ["--dangerously-skip-permissions", "a b", "a\"b", &"x".repeat(101)] {
            assert!(check_model(Some(bad.to_string())).is_err(), "{bad}");
        }
    }
    use ChatState as S;

    /// 신뢰 판정: 앱 목록·Claude 신뢰(위 폴더 포함)만, 이름이 비슷한 다른 폴더·확인 안 된 항목은 아님.
    #[test]
    fn dir_trust_rules() {
        let base = std::env::temp_dir().join("meow-trust");
        let (a, a2) = (base.join("my proj"), base.join("my-proj"));
        let mine = vec![a.display().to_string()];
        assert!(dir_trusted(&a, &mine, &Value::Null));
        assert!(dir_trusted(&a.join("sub"), &mine, &Value::Null));
        assert!(!dir_trusted(&a2, &mine, &Value::Null)); // 기록 폴더 이름 규칙으로는 같은 이름이던 폴더
        assert!(!dir_trusted(&base.join("my proj2"), &mine, &Value::Null));
        let cj = |ok: bool| json!({ "projects": { base.to_string_lossy().replace('\\', "/"): { "hasTrustDialogAccepted": ok } } });
        assert!(dir_trusted(&a2, &[], &cj(true)));
        assert!(!dir_trusted(&a2, &[], &cj(false)));
    }

    /// 작업 폴더 안 바로가기(Windows 정션·unix 심볼릭 링크)가 보호 폴더를 가리키면 그 너머는 보호 폴더 안·작업 폴더 밖이고, 아직 없는 파일도 실제 위치로 판정한다.
    #[test]
    fn path_under_follows_links_to_real_place() {
        let root = std::env::temp_dir().join(format!("meow-pu-{}", std::process::id()));
        let (ws, guard) = (root.join("ws"), root.join("guard"));
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(&guard).unwrap();
        let link = ws.join("link");
        #[cfg(windows)]
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&guard).output().map(|o| o.status.success()).unwrap_or(false);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&guard, &link).is_ok();
        assert!(made, "바로가기를 만들지 못함");
        assert!(path_under("a.txt", &ws, &ws), "작업 폴더 안 새 파일");
        assert!(path_under("new/dir/b.txt", &ws, &ws), "없는 하위 폴더도 안");
        assert!(!path_under("../guard/c.txt", &ws, &ws), "글자로 밖");
        assert!(path_under("link/hooks.json", &guard, &ws), "바로가기 너머는 보호 폴더 안");
        assert!(!path_under("link/hooks.json", &ws, &ws), "바로가기 너머는 작업 폴더 밖");
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn ok_send() -> Trigger {
        Trigger::Send { conflict: false, capacity: true }
    }

    /// 그룹으로 띄운 자식을 `kill_pid` 하면 손자(백그라운드 sleep)도 함께 끝난다.
    #[cfg(unix)]
    #[test]
    fn kill_pid_kills_grandchildren() {
        use std::io::BufRead;
        let mut cmd = std::process::Command::new("sh");
        cmd.args(["-c", "sleep 30 & echo $!; wait"]).stdout(std::process::Stdio::piped());
        own_process_group(&mut cmd);
        let mut child = cmd.spawn().unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let grandchild: libc::pid_t = line.trim().parse().unwrap();
        let alive = |p: libc::pid_t| unsafe { libc::kill(p, 0) } == 0;
        assert!(alive(grandchild));
        kill_pid(child.id());
        let _ = child.wait();
        // 손자는 launchd/init 가 거둬 갈 때까지 잠깐 걸릴 수 있다.
        let t0 = Instant::now();
        while alive(grandchild) && t0.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(grandchild), "손자 프로세스가 남아 있음");
    }

    /// 8.1 표의 모든 행.
    #[test]
    fn step_table_rows() {
        // view_only
        assert_eq!(step(S::ViewOnly, &Trigger::Recheck { conflict: false }), (S::Idle, vec![]));
        assert_eq!(step(S::ViewOnly, &Trigger::Recheck { conflict: true }), (S::ViewOnly, vec![]));
        assert_eq!(step(S::ViewOnly, &Trigger::Takeover), (S::Idle, vec![]));
        assert_eq!(step(S::ViewOnly, &ok_send()), (S::ViewOnly, vec![Action::RejectViewOnly]));
        assert_eq!(step(S::ViewOnly, &Trigger::Reopen { conflict: false }), (S::Idle, vec![]));
        assert_eq!(step(S::ViewOnly, &Trigger::Reopen { conflict: true }), (S::ViewOnly, vec![]));
        // idle
        assert_eq!(step(S::Idle, &ok_send()), (S::Sending, vec![Action::StartTurn]));
        assert_eq!(step(S::Idle, &Trigger::Send { conflict: true, capacity: true }), (S::ViewOnly, vec![Action::RejectViewOnly]));
        assert_eq!(step(S::Idle, &Trigger::Send { conflict: false, capacity: false }), (S::Idle, vec![Action::RejectBusy]));
        assert_eq!(step(S::Idle, &Trigger::Reopen { conflict: true }), (S::ViewOnly, vec![]));
        // sending
        assert_eq!(step(S::Sending, &Trigger::FirstEvent), (S::Streaming, vec![]));
        assert_eq!(step(S::Sending, &Trigger::StartFailed), (S::Error, vec![]));
        assert_eq!(step(S::Sending, &Trigger::SendTimeout), (S::Error, vec![Action::KillTurn]));
        // 중단
        assert_eq!(step(S::Sending, &Trigger::Interrupt), (S::Interrupting, vec![Action::KillTurn]));
        assert_eq!(step(S::Streaming, &Trigger::Interrupt), (S::Interrupting, vec![Action::KillTurn]));
        assert_eq!(step(S::AwaitingApproval, &Trigger::Interrupt), (S::Interrupting, vec![Action::CancelApprovals, Action::KillTurn]));
        // streaming
        assert_eq!(step(S::Streaming, &Trigger::ApprovalOpen), (S::AwaitingApproval, vec![]));
        assert_eq!(step(S::Streaming, &Trigger::TurnEnd(Outcome::Done)), (S::Idle, vec![Action::ReportDone]));
        assert_eq!(step(S::Streaming, &Trigger::TurnEnd(Outcome::Failed)), (S::Error, vec![]));
        assert_eq!(step(S::Streaming, &Trigger::ProcessDied), (S::Error, vec![Action::CancelApprovals]));
        // awaiting
        assert_eq!(step(S::AwaitingApproval, &Trigger::ApprovalClosed), (S::Streaming, vec![]));
        assert_eq!(step(S::AwaitingApproval, &Trigger::ApprovalTimeout), (S::Idle, vec![Action::CancelApprovals, Action::NoticeApprovalTimeout]));
        assert_eq!(step(S::AwaitingApproval, &Trigger::ProcessDied), (S::Error, vec![Action::CancelApprovals]));
        // interrupting
        assert_eq!(step(S::Interrupting, &Trigger::TurnEnd(Outcome::Interrupted)), (S::Idle, vec![Action::CancelApprovals]));
        assert_eq!(step(S::Interrupting, &Trigger::ProcessDied), (S::Idle, vec![Action::CancelApprovals]));
        assert_eq!(step(S::Interrupting, &Trigger::InterruptTimeout), (S::Idle, vec![Action::ForceKill, Action::CancelApprovals]));
        // error
        assert_eq!(step(S::Error, &ok_send()), (S::Sending, vec![Action::StartTurn]));
        assert_eq!(step(S::Error, &Trigger::Reopen { conflict: false }), (S::Idle, vec![]));
        assert_eq!(step(S::Error, &Trigger::Reopen { conflict: true }), (S::ViewOnly, vec![]));
    }

    /// 지난 턴 스레드의 늦은 `TurnEnd` 는 새 턴(제어 객체·승인 목록)을 건드리지 못한다.
    #[test]
    fn stale_turn_event_is_dropped() {
        let rt = Runner::new();
        let mut s = Session::new(Service::Claude, "id2", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        s.state = S::Streaming;
        s.turn = "t2".into();
        s.ctl = Some(TurnCtl::new());
        s.approvals.insert("p1".into());
        let key = s.key.clone();
        rt.sessions.lock().unwrap().insert(key.clone(), s);
        rt.active.store(1, Ordering::SeqCst);
        let end = |t: &str| AgentEvent::TurnEnd { turn: t.into(), outcome: Outcome::Done, error: None };
        rt.on_event_turn(&key, Some("t1"), end("t1"));
        {
            let g = rt.sessions.lock().unwrap();
            let s = &g[&key];
            assert_eq!(s.state, S::Streaming);
            assert!(s.ctl.is_some() && s.last_end.is_none() && !s.approvals.is_empty());
        }
        rt.on_event_turn(&key, Some("t2"), end("t2"));
        let g = rt.sessions.lock().unwrap();
        assert_eq!(g[&key].state, S::Idle);
        assert!(g[&key].ctl.is_none() && g[&key].last_end.is_some());
    }

    /// 시간 초과처럼 `TurnEnd` 없이 활성 상태를 벗어나도 소유 표식은 시한부로 바뀐다.
    #[test]
    fn disown_after_timeout_transition() {
        let rt = Runner::new();
        let mut s = Session::new(Service::Codex, "id3", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        for (from, t) in [(S::Interrupting, Trigger::InterruptTimeout), (S::Sending, Trigger::SendTimeout)] {
            rt.own("id3");
            s.state = from;
            rt.active.store(1, Ordering::SeqCst);
            rt.apply_in(&mut s, &t, None);
            assert!(matches!(rt.owned.lock().unwrap().get("id3"), Some(Some(_))), "{t:?}");
        }
    }

    /// 불가능한 전이는 상태를 바꾸지 않고 Ignore.
    #[test]
    fn step_rejects_impossible() {
        assert_eq!(step(S::ViewOnly, &Trigger::FirstEvent), (S::ViewOnly, vec![Action::Ignore]));
        assert_eq!(step(S::Idle, &Trigger::TurnEnd(Outcome::Done)), (S::Idle, vec![Action::Ignore]));
        assert_eq!(step(S::Idle, &Trigger::Interrupt), (S::Idle, vec![Action::Ignore]));
        assert_eq!(step(S::Streaming, &ok_send()), (S::Streaming, vec![Action::Ignore]));
        assert_eq!(step(S::Idle, &Trigger::ApprovalClosed), (S::Idle, vec![Action::Ignore]));
        assert_eq!(step(S::Error, &Trigger::Takeover), (S::Error, vec![Action::Ignore]));
        assert_eq!(step(S::Sending, &Trigger::InterruptTimeout), (S::Sending, vec![Action::Ignore]));
    }

    /// 불변식: 전이 결과의 활성 상태 수가 `Runner::active` 와 같게 유지되고 3 을 넘지 않는다.
    #[test]
    fn active_counter_follows_transitions() {
        let rt = Runner::new();
        let mut s = Session::new(Service::Claude, "id1", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        for (t, expect) in [
            (ok_send(), 1),
            (Trigger::FirstEvent, 1),
            (Trigger::ApprovalOpen, 1),
            (Trigger::Interrupt, 1),
            (Trigger::TurnEnd(Outcome::Interrupted), 0),
            (ok_send(), 1),
            (Trigger::TurnEnd(Outcome::Done), 0),
        ] {
            rt.apply_in(&mut s, &t, None);
            assert_eq!(rt.active_count(), expect, "{t:?}");
        }
    }

    #[test]
    fn check_cwd_rules() {
        let base = std::env::temp_dir().join(format!("meow-cwd-{}", std::process::id()));
        let ok = base.join("proj");
        let cfgdir = base.join("claude-cfg");
        std::fs::create_dir_all(&ok).unwrap();
        std::fs::create_dir_all(cfgdir.join("projects")).unwrap();
        let home = base.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let deny = vec![cfgdir.clone()];
        assert!(check_cwd(&ok, &deny, Some(&home)).is_ok());
        assert_eq!(check_cwd(Path::new("relative/dir"), &deny, None), Err("bad_cwd"));
        assert_eq!(check_cwd(&base.join("missing"), &deny, None), Err("bad_cwd"));
        assert_eq!(check_cwd(&home, &deny, Some(&home)), Err("cwd_home"));
        assert_eq!(check_cwd(&cfgdir, &deny, Some(&home)), Err("cwd_denied"));
        assert_eq!(check_cwd(&cfgdir.join("projects"), &deny, Some(&home)), Err("cwd_denied"));
        // 드라이브 루트
        let root = std::env::temp_dir().ancestors().last().unwrap().to_path_buf();
        assert_eq!(check_cwd(&root, &deny, Some(&home)), Err("cwd_root"));
        // 시스템 폴더(Windows)
        if let Some(win) = std::env::var_os("WINDIR").map(PathBuf::from).filter(|p| p.is_dir()) {
            assert_eq!(check_cwd(&win.join("System32"), &[win.clone()], None), Err("cwd_denied"));
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 본문 표식 문자열이 로그 요약에 새지 않는다.
    #[test]
    fn log_line_has_no_body() {
        let secret = "SECRET_BODY_MARKER";
        let evs = vec![
            AgentEvent::UserMessage { id: "u1".into(), text: secret.into() },
            AgentEvent::Delta { item: "i".into(), text: secret.into() },
            AgentEvent::Message { item: "i".into(), text: secret.into() },
            AgentEvent::ToolStart { item: "t".into(), kind: ToolKind::Command, title: secret.into(), detail: secret.into() },
            AgentEvent::ToolEnd { item: "t".into(), ok: true, summary: secret.into() },
            AgentEvent::Approval { permit: secret.into(), question: false },
            AgentEvent::ApprovalDone { permit: secret.into() },
            AgentEvent::Rekey { to: secret.into() },
            AgentEvent::TurnStart { turn: secret.into() },
            AgentEvent::TurnEnd { turn: secret.into(), outcome: Outcome::Failed, error: Some(ErrCode::Auth) },
            AgentEvent::State { state: ChatState::Error, reason: Some("auth".into()) },
            AgentEvent::Notice { code: "retry".into() },
            AgentEvent::Usage { input: 1, output: 2, cached: 3, cost_usd: Some(0.5), context_pct: None },
        ];
        for ev in evs {
            let l = log_line(&ev);
            assert!(!l.contains(secret), "{l}");
        }
        assert_eq!(log_line(&AgentEvent::Delta { item: "i".into(), text: "가나다".into() }), "delta len=3");
    }

    #[test]
    fn service_keys_roundtrip() {
        for (svc, id) in [(Service::Claude, "abc-1"), (Service::Codex, "0199-xyz"), (Service::Antigravity, "g1")] {
            assert_eq!(Service::parse_key(&svc.key(id)), Some((svc, id.to_string())));
        }
        assert_eq!(Service::parse_key("C:abc"), None);
        assert_eq!(Service::parse_key("L:"), None);
    }

    #[test]
    fn uuid_format() {
        let u = new_uuid();
        let parts: Vec<&str> = u.split('-').collect();
        assert_eq!(parts.iter().map(|p| p.len()).collect::<Vec<_>>(), vec![8, 4, 4, 4, 12]);
        assert!(parts[2].starts_with('4'));
        assert!(matches!(parts[3].chars().next(), Some('8' | '9' | 'a' | 'b')));
        assert_ne!(u, new_uuid());
    }

    #[test]
    fn rekey_is_sent_under_old_key() {
        let rt = Runner::new();
        let s = Session::new(Service::Antigravity, "tmp-1", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        rt.sessions.lock().unwrap().insert(s.key.clone(), s);
        let to = rt.mark_started("P:antigravity:tmp-1", "conv-9");
        assert_eq!(to, "P:antigravity:conv-9");
        rt.emit(&to, AgentEvent::Delta { item: "s1".into(), text: "x".into() });
        let sent = rt.sent.lock().unwrap().clone();
        // 화면은 옛 열쇠로 rekey 를 받아 모델을 옮기고, 그다음 이벤트는 새 열쇠로 온다
        assert_eq!((sent[0]["key"].as_str(), sent[0]["ev"]["t"].as_str(), sent[0]["ev"]["to"].as_str()), (Some("P:antigravity:tmp-1"), Some("rekey"), Some("P:antigravity:conv-9")));
        assert_eq!(sent[1]["key"], "P:antigravity:conv-9");
        assert!(rt.is_owned("conv-9") && rt.sessions.lock().unwrap().get(&to).is_some_and(|s| s.id == "conv-9" && s.started));
    }

    /// 슬랙 스레드 연결은 세션을 따라간다(보관함 왕복·열쇠 바뀜). 연결이 있어도 오피스 창으로 가는 이벤트 열은 그대로다.
    #[test]
    fn slack_link_follows_session() {
        let rt = Runner::new();
        let link = slack::Link { channel: "C1".into(), thread_ts: "1.1".into(), last_ts: "1.1".into(), name: "나비".into(), breed: String::new() };
        let plain = Session::new(Service::Claude, "plain", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        let mut s = Session::new(Service::Antigravity, "tmp-1", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        s.slack = Some(link.clone());
        assert_eq!(session_from_saved(&saved_of(&s).unwrap()).0.slack, Some(link));
        assert_eq!(saved_of(&plain).unwrap().slack, None);
        let (linked, plain_key) = (s.key.clone(), plain.key.clone());
        rt.sessions.lock().unwrap().extend([(linked.clone(), s), (plain_key.clone(), plain)]);
        for key in [&linked, &plain_key] {
            rt.emit(key, AgentEvent::UserMessage { id: "u1".into(), text: "안녕".into() });
            rt.emit(key, AgentEvent::TurnEnd { turn: "t1".into(), outcome: Outcome::Done, error: None });
        }
        let sent = rt.sent.lock().unwrap().clone();
        assert_eq!((&sent[0]["ev"], &sent[1]["ev"]), (&sent[2]["ev"], &sent[3]["ev"]));
        let to = rt.mark_started(&linked, "conv-9");
        assert_eq!(rt.slack_find("C1", "1.1"), Some(to));
        assert_eq!(rt.slack_find("C1", ""), None, "스레드 밖 글");
        assert_eq!(rt.slack_find("C2", "1.1"), None, "다른 PC 세션의 스레드");
        // 채널 모드(스레드 없음) 대화는 그 채널의 스레드 밖 글로 찾는다
        let mut ch = Session::new(Service::Claude, "ch", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        ch.slack = Some(slack::Link { channel: "C1".into(), thread_ts: String::new(), last_ts: String::new(), name: "나비".into(), breed: String::new() });
        let ch_key = ch.key.clone();
        rt.sessions.lock().unwrap().insert(ch_key.clone(), ch);
        assert_eq!(rt.slack_find("C1", ""), Some(ch_key));
        assert_eq!(rt.slack_find("C2", ""), None);
    }

    /// 상시근로자는 조용해도 목록·등록부에 남고, 예약 실행 대화는 목록에서 빠져 주인 줄의 busy 로 합쳐진다.
    #[test]
    fn residents_always_listed_and_runs_fold_into_owner() {
        let rt = Runner::new();
        let mut owner = Session::new(Service::Claude, "own", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        owner.resident = Some(Resident { rid: "r1".into(), name: "나비".into(), position: "office".into(), ..Default::default() });
        owner.last_touch = Instant::now() - PRUNE_AFTER * 2;
        let mut run = Session::new(Service::Claude, "run", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        run.job_of = Some("r1".into());
        run.state = S::Streaming;
        let mut quiet = Session::new(Service::Claude, "quiet", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        quiet.last_touch = Instant::now() - PRUNE_AFTER * 2;
        for s in [owner, run, quiet] {
            rt.sessions.lock().unwrap().insert(s.key.clone(), s);
        }
        let list = rt.chat_sessions();
        assert_eq!(list.len(), 1);
        assert_eq!((list[0]["key"].as_str(), list[0]["busy"].as_bool(), list[0]["resident"]["name"].as_str()), (Some("L:own"), Some(true), Some("나비")));
        assert_eq!(rt.hidden_keys(), vec![("L:own".to_string(), "L:own".to_string()), ("L:run".to_string(), "L:own".to_string())]);
        rt.prune();
        let g = rt.sessions.lock().unwrap();
        assert!(g.contains_key("L:own") && g.contains_key("L:run") && !g.contains_key("L:quiet"));
    }

    #[test]
    fn new_resident_checks_profile() {
        let r = |name: &str, pos: &str, skill: chatstore::Skill| Resident { name: name.into(), position: pos.into(), skill, ..Default::default() };
        let ok = new_resident(r(" 나비 ", "office", chatstore::Skill { preset: Some("status-report".into()), custom: Some("  ".into()) })).unwrap();
        assert_eq!((ok.name.as_str(), ok.skill.custom.is_none(), ok.rid.len()), ("나비", true, 36));
        assert_eq!(new_resident(r("", "office", Default::default())), Err("bad_name".into()));
        assert_eq!(new_resident(r("a", "coder", Default::default())), Err("bad_position".into()));
        assert_eq!(new_resident(r("a", "office", chatstore::Skill { preset: Some("nope".into()), custom: None })), Err("bad_skill".into()));
        assert_eq!(new_resident(r("a", "office", chatstore::Skill { preset: None, custom: Some("x".repeat(skills::CUSTOM_MAX + 1)) })), Err("bad_skill".into()));
    }

    #[test]
    fn live_buffer_compacts_deltas() {
        let mut s = Session::new(Service::Claude, "id1", PathBuf::from("."), true, Mode::Ask, String::new(), true);
        for i in 0..(LIVE_MAX_EVENTS + 10) {
            s.push(AgentEvent::Delta { item: "a".into(), text: format!("{i},") });
        }
        assert!(s.live.len() < LIVE_MAX_EVENTS);
        let AgentEvent::Delta { text, .. } = &s.live[0].1 else { panic!() };
        assert!(text.starts_with("0,1,2,"));
        assert_eq!(s.seq, (LIVE_MAX_EVENTS + 10) as u64);
    }

    #[test]
    fn tool_summary_kinds() {
        assert_eq!(tool_summary("Bash", &json!({"command": "ls -la\nfoo"})).0, ToolKind::Command);
        assert_eq!(tool_summary("Write", &json!({"file_path": "C:\\a\\b.txt"})).1, "Write b.txt");
        assert_eq!(tool_summary("mcp__srv__do", &json!({})).0, ToolKind::Mcp);
        assert_eq!(tool_summary("WebFetch", &json!({"url": "https://x"})).0, ToolKind::Web);
        assert_eq!(tool_summary("Read", &json!({"file_path": "/a/b.rs"})).0, ToolKind::Other);
    }
}

//! Claude Code 권한 요청 → 알림 카드 수락/거절.
//! Claude Code 의 PreToolUse / PermissionRequest HTTP 훅이 요청을 보내면 카드로 띄우고 선택을 응답.
//! 터미널에서 직접 응답해도 Claude Code 는 훅 연결을 끊지 않으므로, 같은 세션의 후속 이벤트
//! (PostToolUse·Stop·UserPromptSubmit → POST <EVENT_PATH>)를 받으면 해당 카드를 닫는다.
//! 카드 형식은 `Permit.kind` 플래그 하나로 구분(알림 창이 같은 카드 안에서 분기):
//! `tool` = 일반 도구 수락/거절, `question` = AskUserQuestion 선택지(단일/복수 선택 + 기타 입력).
//! 질문 답변은 allow + updatedInput.answers 로 돌려줘 Claude Code 가 그 답으로 도구를 완료하게 함.
//! 자동 수락이 켜져 있으면 선택이 필요한 도구(CHOICE_TOOLS)만 카드로 띄우고 나머지는 즉시 수락.
//! 보안: 루프백 바인드 + 설정에 저장된 토큰 헤더(x-muneo-token) 일치 시에만 처리.

use crate::i18n;
use crate::provider_hook::{self, AgyPolicy, Event, Provider};
use crate::runner::{path_under, Mode};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PATH: &str = "/muneo-permission";
/// 권한 요청이 다른 곳(터미널 등)에서 처리됐음을 알리는 후속 이벤트 수신 경로.
pub const EVENT_PATH: &str = "/muneo-event";
/// ChatGPT(Codex)·Antigravity 중계 모드(relay.rs)가 보내는 경로: /muneo-provider/<codex|agy>/<이벤트>.
pub const PROVIDER_PREFIX: &str = "/muneo-provider/";
/// 채팅(runner) 전용 훅 경로: 앱이 `claude -p` 실행 때만 `--settings` 로 붙이는 PermissionRequest 훅(runner_claude.rs).
pub const CHAT_PATH: &str = "/muneo-chat-permission";
/// 앱 채팅 턴의 claude 에만 넣는 환경변수(값 = 그 인스턴스 권한 서버 포트). 전역 훅이 `CHAT_HEADER` 머리글로 옮겨 온다.
pub const CHAT_PORT_ENV: &str = "MEOWFFICE_CHAT_PORT";
/// 전역 훅 요청에 붙는 "앱 채팅 턴" 표시 머리글. 숫자면 채팅 턴 — 결재는 그 턴의 채팅 전용 훅이 맡으므로 전역 훅은 결정 없이 돌려보낸다.
pub const CHAT_HEADER: &str = "x-meow-chat";
/// 사용자 응답 대기 한도. 훅 timeout(hook.rs) 보다 짧아야 빈 응답으로 터미널 확인에 넘길 수 있음.
pub const WAIT: Duration = Duration::from_secs(110);
/// 채팅 승인 대기 한도(30분). 전용 훅 timeout(1800초)보다 짧아야 앱이 먼저 거절+중단 응답을 줄 수 있음.
/// 알림 카드 답장 대기 한도 — 멈춤(Stop) 훅을 이만큼 붙잡아 둔다. `hook.rs` 의 Stop 훅 timeout 은 이보다 길다.
pub const REPLY_WAIT: Duration = Duration::from_secs(120);
/// 답장을 쓰는 동안 `REPLY_WAIT` 가 멈춰도 멈춤 훅을 붙잡는 총 상한(10분) — Claude Code 훅 timeout 기본값(600초)과 같게 잡아, 쓰다 자리를 뜬 카드가 세션을 끝없이 붙잡지 않게 한다.
pub const REPLY_MAX: Duration = Duration::from_secs(600);
pub const CHAT_WAIT: Duration = Duration::from_secs(1740);
const MAX_BODY: usize = 1 << 20;
/// 동시에 붙들 연결 상한(결재 카드 하나가 연결 하나를 최대 30분 붙든다).
const MAX_CONN: usize = 64;
/// 카드 본문 상한(글자). 넘으면 잘렸다는 표시를 붙인다(카드 상자는 스크롤된다).
pub const DETAIL_MAX: usize = 8000;

/// 권한 서버가 실제로 잡은 포트(0 = 못 잡음). 앱 채팅 훅은 설정 포트가 아니라 이 포트로 보낸다 —
/// 설정 포트를 남(다른 Meowffice·다른 프로그램)이 쥐고 있어도 채팅 결재는 이 앱이 받는다. 0 이면 채팅 훅을 붙이지 않는다(runner_claude).
pub static PORT: AtomicU16 = AtomicU16::new(0);

/// 질문형 도구 이름 — 이 도구의 요청은 `question` 형식 카드로 띄움.
const QUESTION_TOOL: &str = "AskUserQuestion";
/// 수락/거절이 아니라 선택이 필요한 도구 — 자동 수락에서 제외(질문 선택지·계획 승인 방식 선택).
const CHOICE_TOOLS: &[&str] = &[QUESTION_TOOL, "ExitPlanMode"];

/// 사용자 선택. 수락 시 바꿔 넣을 도구 입력(질문 답변 등)을 함께 전달.
pub enum Decision {
    Allow(Option<Value>),
    Deny,
}

#[derive(Serialize, Clone)]
pub struct Permit {
    pub id: String,
    /// 카드 형식 플래그: "tool" | "question".
    pub kind: &'static str,
    /// 요청을 보낸 서비스(사무실 고양이 열쇠와 같은 이름): "claude" | "chatgpt" | "antigravity".
    pub provider: &'static str,
    pub project: String,
    pub tool: String,
    /// 카드 본문: Bash 명령 / 파일 경로 / URL 등.
    pub detail: String,
    pub description: String,
    pub created_at: String,
    /// question 형식일 때 tool_input.questions(header·question·options·multiSelect).
    #[serde(skip_serializing_if = "Value::is_null")]
    pub questions: Value,
    /// 후속 이벤트와 대조용 + 오피스에서 어느 고양이(세션)의 요청인지 찾는 데 씀(알림 카드에는 미표시).
    pub session: String,
    #[serde(skip)]
    pub tool_input: Value,
}

#[derive(Default)]
pub struct Permits {
    pending: Vec<(Permit, Sender<Decision>)>,
    seq: u64,
}

impl Permits {
    pub fn visible(&self) -> Vec<Permit> {
        self.pending.iter().map(|(p, _)| p.clone()).collect()
    }

    fn add(&mut self, mut p: Permit, tx: Sender<Decision>) -> String {
        self.seq += 1;
        p.id = format!("p{}", self.seq);
        let id = p.id.clone();
        self.pending.push((p, tx));
        id
    }

    fn remove(&mut self, id: &str) -> bool {
        let n = self.pending.len();
        self.pending.retain(|(p, _)| p.id != id);
        n != self.pending.len()
    }

    /// 같은 세션의 후속 이벤트 → 이미 처리된 요청 제거(대기 스레드는 빈 응답으로 종료). 변경 여부 반환.
    /// 도구 실행 이벤트는 같은 도구·입력만, 그 외(턴 종료·새 입력)는 세션의 모든 요청.
    fn resolve(&mut self, session: &str, tool: Option<(&str, &Value)>) -> bool {
        let n = self.pending.len();
        self.pending.retain(|(p, _)| p.session != session || tool.is_some_and(|(name, input)| p.tool != name || p.tool_input != *input));
        n != self.pending.len()
    }

    /// 이 세션의 대기 요청을 모두 거둔다(대기 스레드는 빈 응답으로 종료). 채팅 중단·종료용. 변경 여부 반환.
    pub fn drop_session(&mut self, session: &str) -> bool {
        self.resolve(session, None)
    }

    /// 사용자 선택 전달. answers(질문 텍스트 → 답) 가 있으면 원래 입력에 합쳐 updatedInput 으로 보냄.
    /// 이미 끝난 요청이면 false.
    pub fn answer(&mut self, id: &str, allow: bool, answers: Option<Value>) -> bool {
        let Some(i) = self.pending.iter().position(|(p, _)| p.id == id) else {
            return false;
        };
        let (p, tx) = self.pending.remove(i);
        let decision = match (allow, answers) {
            (false, _) => Decision::Deny,
            (true, None) => Decision::Allow(None),
            (true, answers) => {
                let mut input = p.tool_input;
                if let (Some(o), Some(a)) = (input.as_object_mut(), answers) {
                    o.insert("answers".into(), a);
                }
                Decision::Allow(Some(input))
            }
        };
        tx.send(decision).is_ok()
    }
}

/// 서버 콜백: 목록 변경 시 호출(알림 창·트레이 갱신).
pub trait Host: Send + Sync + 'static {
    fn permits(&self) -> &Mutex<Permits>;
    fn token(&self) -> Option<String>;
    /// 자동 수락 모드 여부.
    fn auto_allow(&self) -> bool;
    /// 자동 수락된 권한 요청을 사무실 연출에 전달한다.
    fn auto_allowed(&self, permit: &Permit);
    fn changed(&self);
    /// 후속 이벤트 원문(로컬 세션 알림용).
    fn session_event(&self, v: &Value);
    /// Codex·Antigravity 연동이 켜져 있으면 요청 검증 토큰(꺼져 있으면 None → 요청 무시).
    fn provider_token(&self, p: Provider) -> Option<String>;
    /// 그 서비스의 자동 수락 여부.
    fn provider_auto_allow(&self, p: Provider) -> bool;
    /// Antigravity 응답 완료(Stop) 이벤트 → 알림.
    fn provider_stop(&self, p: Provider, v: &Value);
    /// 멈춤(Stop) 훅: 알림 카드에서 답장을 받으면 Some(글) — 그 세션은 멈추지 않고 이 글을 다음 지시로 이어 간다. 기다리지 않거나 답이 없으면 None.
    /// `cancelled` 는 훅 연결이 끊겼는지(세션 화면에서 이어 감·중단).
    fn stop_reply(&self, _v: &Value, _cancelled: &dyn Fn() -> bool) -> Option<String> {
        None
    }
    /// 이 세션이 채팅 실행기(runner)가 소유한 것인지 — 소유 세션의 전역 훅 요청은 카드·알림 이중 발생을 막으려 결정 없이 돌려보냄.
    fn owned(&self, session: &str) -> bool;
    /// 채팅 승인 자동 수락 여부. `provider` = "claude" | "chatgpt". Claude 는 `auto_allow`, Codex 는 `codex_auto_allow` 설정(훅 켜짐과 무관).
    fn chat_auto_allow(&self, provider: &str) -> bool;
    /// 이 서비스 세션 id 의 대화가 읽기 전용(`Mode::ReadOnly`)인지 — 그렇면 자동 수락하지 않고 카드로 사용자에게 묻는다.
    fn chat_readonly(&self, session: &str) -> bool;
    /// 채팅 전용 훅(`CHAT_PATH`) 검증 토큰. 토큰이 비어 있으면 None(요청 무시).
    fn chat_token(&self) -> Option<String>;
    /// 소유 세션의 승인 카드가 열리고 닫힘을 실행기에 알린다(`wait_outcome` 이 호출). `session` = 서비스 세션 id.
    fn chat_approval(&self, session: &str, ev: ChatApproval);
    /// 오피스 채팅 agy 턴의 문지기 토큰 → (서비스 세션 id, 작업 폴더, 승인 방식). 찾으면 그 턴에 "훅이 걸림"을 표시한다. 모르는 토큰이면 None.
    fn agy_gate(&self, gate: &str) -> Option<(String, PathBuf, Mode)>;
    /// 그 턴에 결재 거절을 알린다(`kill` 이면 바로 끝냄 — 시간 초과).
    fn agy_gate_denied(&self, gate: &str, kill: bool);
    /// 이 서비스 세션 id 가 상시근로자 고양이의 대화(본 대화·예약 실행 대화)면 `Some(지금 턴이 무인 예약 실행인지)`.
    /// 상시근로자 대화에도 전역 자동 수락을 적용하되, 무인 예약 실행 턴은 자동 수락하지 않고 카드 없이 바로 거절한다.
    fn chat_resident(&self, _session: &str) -> Option<bool> {
        None
    }
    /// 이 서비스 세션 id 의 지금 턴에 주인이 아닌 사람의 슬랙 글이 들어 있는지 — 그렇면 전역 자동 수락을 쓰지 않고 카드(슬랙 결재 글)로 주인에게 묻는다.
    fn chat_guest(&self, _session: &str) -> bool {
        false
    }
}

/// 채팅 소유 세션의 승인 카드 수명 사건. `wait_outcome` 이 `Host::chat_approval` 로 전달.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatApproval {
    /// 카드가 떴다(`question` = 질문형).
    Open { id: String, question: bool },
    /// 카드가 닫혔다(응답·다른 곳에서 처리·연결 종료). `allow` = 수락·거절(다른 곳에서 처리됐으면 None).
    Closed { id: String, allow: Option<bool> },
    /// 대기 한도를 넘겨 닫혔다.
    TimedOut { id: String },
    /// 무인(예약) 턴이라 카드 없이 바로 거절했다.
    Denied,
}

/// `wait_outcome` 의 종료 사유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waited {
    /// 사용자가 수락·거절함.
    Decided,
    /// 같은 세션의 후속 이벤트로 이미 처리됨(대기 요청이 제거됨).
    Resolved,
    /// 대기 한도 초과.
    TimedOut,
    /// 요청 쪽이 포기함(`cancelled` 가 true).
    Cancelled,
    /// 무인(예약) 턴이라 카드 없이 거절함(선택은 `Deny`).
    Unattended,
}

/// 권한 요청을 목록에 올리고 사용자 선택·시간 초과·취소·다른 곳 처리 중 먼저 오는 것을 기다린다.
///
/// 목록 갱신(`changed`)과 소유 세션의 `chat_approval` 알림, 끝난 뒤 목록에서 제거까지 맡는다.
/// `handle`·`handle_provider`·채팅 훅·Codex 어댑터가 함께 쓰는 단일 대기 루프(500ms 간격으로 취소·한도 확인).
///
/// # 인자
/// - `host`: 서버 콜백
/// - `permit`: 올릴 요청(`session` 이 소유 세션이면 실행기에도 알림)
/// - `wait`: 대기 한도
/// - `cancelled`: true 를 돌려주면 대기 중단(예: HTTP 연결 종료)
///
/// # 반환
/// (선택, 종료 사유). 선택이 없으면(`None`) 호출한 쪽이 사유에 맞게 응답한다.
pub fn wait_outcome<H: Host>(host: &H, permit: Permit, wait: Duration, cancelled: impl Fn() -> bool) -> (Option<Decision>, Waited) {
    let (session, question, what) = (permit.session.clone(), permit.kind == "question", format!("{} · {}", permit.provider, permit.tool));
    // 무인 예약 실행: 볼 사람이 없으니 카드를 띄우지 않고 바로 거절(턴은 이어 가며 막힌 것을 답에 쓰게)
    if !session.is_empty() && host.chat_resident(&session) == Some(true) {
        log::info!("권한 요청 즉시 거절(무인 예약 실행): {what}");
        host.chat_approval(&session, ChatApproval::Denied);
        return (Some(Decision::Deny), Waited::Unattended);
    }
    let (tx, rx) = mpsc::channel();
    let id = host.permits().lock().unwrap().add(permit, tx);
    log::info!("권한 요청 {id} 카드 표시: {what}");
    host.changed();
    let chat = !session.is_empty() && host.owned(&session);
    if chat {
        host.chat_approval(&session, ChatApproval::Open { id: id.clone(), question });
    }
    let started = Instant::now();
    let (decision, why) = loop {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(d) => break (Some(d), Waited::Decided),
            Err(RecvTimeoutError::Disconnected) => {
                log::info!("권한 요청 {id}: 다른 곳에서 처리됨(후속 이벤트)");
                break (None, Waited::Resolved);
            }
            Err(RecvTimeoutError::Timeout) => {
                if started.elapsed() >= wait {
                    log::info!("권한 요청 {id}: {}초 무응답", wait.as_secs());
                    break (None, Waited::TimedOut);
                }
                if cancelled() {
                    log::info!("권한 요청 {id}: 요청 쪽 연결 종료(다른 곳에서 처리·중단)");
                    break (None, Waited::Cancelled);
                }
            }
        }
    };
    if host.permits().lock().unwrap().remove(&id) || decision.is_some() {
        host.changed();
    }
    if chat {
        let allow = decision.as_ref().map(|d| matches!(d, Decision::Allow(_)));
        host.chat_approval(&session, if why == Waited::TimedOut { ChatApproval::TimedOut { id } } else { ChatApproval::Closed { id, allow } });
    }
    (decision, why)
}

/// `wait_outcome` 의 선택만 돌려주는 얇은 판.
///
/// # 반환
/// 수락·거절이면 `Some`, 시간 초과·취소·다른 곳 처리면 `None`.
pub fn wait_decision<H: Host>(host: &H, permit: Permit, wait: Duration, cancelled: impl Fn() -> bool) -> Option<Decision> {
    wait_outcome(host, permit, wait, cancelled).0
}

/// 권한 요청 서버. 설정 포트를 잡았는지를 `bound(true/false)` 로 한 번 알린다. 못 잡으면 아무 빈 포트로 다시 잡는다(앱 채팅 전용이 됨).
/// 잡으면 `PORT` 에 적고 끝없이 받는다 — 돌아오면 둘 다 못 잡은 것.
pub fn serve<H: Host + Clone>(port: u16, host: H, bound: impl FnOnce(bool)) {
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => {
            bound(true);
            l
        }
        Err(e) => {
            log::warn!("권한 요청 서버: 설정 포트 127.0.0.1:{port} 사용 불가({e}) — 다른 Meowffice·다른 프로그램·시스템 예약일 수 있음, 빈 포트로 다시 시도");
            bound(false);
            match TcpListener::bind(("127.0.0.1", 0)) {
                Ok(l) => l,
                Err(e) => {
                    log::error!("권한 요청 서버 시작 실패(빈 포트): {e} — 채팅 훅 사용 중단");
                    return;
                }
            }
        }
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    PORT.store(port, Ordering::SeqCst);
    log::info!("권한 요청 서버 시작: 127.0.0.1:{port}");
    let live = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming().flatten() {
        let n = live.load(Ordering::SeqCst);
        if n >= MAX_CONN {
            log::warn!("권한 요청 연결 거절: 동시 연결 {n}개(상한 {MAX_CONN})");
            continue; // stream 을 버리면 연결이 닫힌다
        }
        live.fetch_add(1, Ordering::SeqCst);
        let (host, live) = (host.clone(), live.clone());
        std::thread::spawn(move || {
            let _live = Live(live); // 처리 중 패닉이 나도 수를 되돌린다
            let _ = handle(stream, &host);
        });
    }
}

/// 동시 연결 수 하나를 쥐고 있다가 놓을 때 줄인다.
struct Live(Arc<AtomicUsize>);

impl Drop for Live {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn handle<H: Host>(mut stream: TcpStream, host: &H) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let Some((head, rest)) = read_head(&mut stream)? else {
        return respond(&mut stream, 400, "");
    };
    let mut lines = head.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split(' ');
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let headers: Vec<(&str, &str)> = lines.filter_map(|l| l.split_once(':')).collect();
    let header = |key: &str| headers.iter().find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim());
    // 본문을 읽기 전에 앱 토큰부터 본다 — 모든 훅이 같은 hook_token 을 쓰고, 경로별 켜짐 여부는 아래에서 다시 확인
    let token_ok = matches!((host.chat_token(), header("x-muneo-token")), (Some(want), Some(got)) if same_secret(&want, got));
    log::debug!("훅 요청 머리 판정: {method} {path} 토큰 일치 {token_ok}");
    if !token_ok {
        log::warn!("훅 요청 무시(본문 읽기 전): 토큰 없음·불일치 ({path}) — 훅 설정의 토큰이 앱 설정과 다를 수 있음");
        return respond(&mut stream, 200, "");
    }
    let Some(body) = read_body(&mut stream, &head, rest)? else {
        return respond(&mut stream, 400, "");
    };
    // 앱 채팅 턴(이 인스턴스든 다른 Meowffice 든)이 부른 전역 훅: 그 턴의 채팅 훅이 결재하므로 카드·알림을 띄우지 않는다
    let chat_turn = header(CHAT_HEADER).filter(|v| v.parse::<u16>().is_ok());
    if (path == PATH || path == EVENT_PATH) && chat_turn.is_some() {
        log::debug!("전역 훅 무시: 앱 채팅 턴({path}, 그 턴의 권한 서버 포트 {})", chat_turn.unwrap_or(""));
        return respond(&mut stream, 200, "");
    }
    if let Some(rest) = path.strip_prefix(PROVIDER_PREFIX) {
        if method != "POST" {
            return respond(&mut stream, 404, "");
        }
        let token = header("x-muneo-token").map(str::to_string);
        let gate = header("x-meow-gate").map(str::to_string);
        return handle_provider(&mut stream, host, rest, token, gate, &body);
    }
    if method != "POST" || (path != PATH && path != EVENT_PATH && path != CHAT_PATH) {
        return respond(&mut stream, 404, "");
    }
    let token = header("x-muneo-token").map(str::to_string);
    // 연동 꺼짐·토큰 불일치 → 결정 없음(평소 흐름). 채팅 전용 훅은 권한 연동 설정과 무관하게 앱 토큰만 본다.
    match (if path == CHAT_PATH { host.chat_token() } else { host.token() }, token) {
        (Some(want), Some(got)) if !want.is_empty() && same_secret(&want, &got) => {}
        (None, _) => {
            log::debug!("훅 요청 무시: 권한 연동 꺼짐 ({path})");
            return respond(&mut stream, 200, "");
        }
        _ => {
            log::warn!("훅 요청 무시: 토큰 불일치 ({path}) — settings.json 훅과 앱 설정의 토큰이 다름");
            return respond(&mut stream, 200, "");
        }
    }
    let Ok(input) = serde_json::from_slice::<Value>(&body) else {
        return respond(&mut stream, 200, "");
    };
    if path == EVENT_PATH {
        on_event(&input, host);
        // 멈춤(Stop): 카드에서 답장이 오면 block + reason — Claude Code 가 멈추지 않고 그 글을 다음 지시로 받는다. 없으면 빈 응답(평소대로 멈춤).
        let body = match host.stop_reply(&input, &|| peer_closed(&stream)) {
            Some(text) => json!({ "decision": "block", "reason": text }).to_string(),
            None => String::new(),
        };
        return respond(&mut stream, 200, &body);
    }
    if path == CHAT_PATH {
        return handle_chat(&mut stream, host, &input);
    }

    let permit = to_permit(&input);
    // 채팅 실행기가 소유한 세션은 전용 훅(CHAT_PATH)이 결정한다 — 전역 훅은 결정 없음(카드 이중 표시 방지).
    if path == PATH && !permit.session.is_empty() && host.owned(&permit.session) {
        log::debug!("전역 권한 훅 무시: 채팅 소유 세션");
        return respond(&mut stream, 200, "");
    }
    // 명령 본문(detail)은 비밀이 섞일 수 있어 기록하지 않음.
    let what = permit.tool.clone(); // 프로젝트(폴더) 이름은 로그에 남기지 않음
    let auto = host.auto_allow() && !CHOICE_TOOLS.contains(&permit.tool.as_str());
    log::debug!("claude 권한 요청 판정: 도구 {} · 자동 수락 설정 {} → {}", permit.tool, host.auto_allow(), if auto { "자동 수락" } else { "카드" });
    if auto {
        log::info!("권한 요청 자동 수락: {what}");
        host.auto_allowed(&permit);
        return respond(&mut stream, 200, &allowed_body(None));
    }

    // 대기: 사용자 선택 / 시간 초과 / Claude Code 쪽 연결 종료(터미널에서 처리·중단).
    let decision = wait_decision(host, permit, WAIT, || peer_closed(&stream));

    let body = match decision {
        Some(Decision::Allow(input)) => allowed_body(input),
        Some(Decision::Deny) => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "deny", "message": i18n::t("permit.deny.tray") }
            }
        })
        .to_string(),
        None => String::new(),
    };
    respond(&mut stream, 200, &body)
}

/// 토큰 두 개를 상수 시간으로 비교한다(응답 시간으로 앞 글자를 맞혀 가는 공격 방지).
///
/// 길이가 다르면 바로 false(길이는 비밀이 아님 — 항상 32자). 같으면 모든 바이트의 XOR 을 누적해 한 번에 판정한다.
///
/// # 반환
/// 두 값이 같으면 true.
fn same_secret(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Codex·Antigravity 중계 요청. 응답 본문 = 서비스에 그대로 출력할 JSON(비어 있으면 중계 모드가 중립 응답).
fn handle_provider<H: Host>(stream: &mut TcpStream, host: &H, rest: &str, token: Option<String>, gate: Option<String>, body: &[u8]) -> std::io::Result<()> {
    let Some((p, e)) = rest.split_once('/').and_then(|(p, e)| {
        let p = Provider::from_arg(p)?;
        Some((p, Event::from_arg(p, e)?))
    }) else {
        return respond(stream, 404, "");
    };
    if e.is_chat() {
        return handle_agy_chat(stream, host, e, token, gate.as_deref().unwrap_or(""), body);
    }
    match (host.provider_token(p), token) {
        (Some(want), Some(got)) if !want.is_empty() && same_secret(&want, &got) => {}
        (None, _) => {
            log::debug!("{} 훅 요청 무시: 연동 꺼짐", p.arg());
            return respond(stream, 200, "");
        }
        _ => {
            log::warn!("{} 훅 요청 무시: 토큰 불일치 — 앱 설정이 바뀐 직후일 수 있음", p.arg());
            return respond(stream, 200, "");
        }
    }
    let Ok(input) = serde_json::from_slice::<Value>(body) else {
        return respond(stream, 200, "");
    };
    if e == Event::Stop {
        host.provider_stop(p, &input);
        return respond(stream, 200, "");
    }
    if p == Provider::Agy {
        // PreToolUse 훅은 Antigravity 가 직접 물을 설정(Card)일 때만 등록된다. 설정이 바뀌어 남은 훅이면 관여하지 않고
        // ask(Antigravity 판단) — allow 는 Antigravity 자체 거부 목록을 건너뛰므로 절대 내보내지 않는다.
        let policy = provider_hook::agy_policy(provider_hook::read_agy_config().as_ref());
        if policy != AgyPolicy::Card {
            log::debug!("antigravity 권한 요청 판정: Antigravity 설정 {policy:?} → 관여 안 함(ask)");
            return respond(stream, 200, provider_hook::fail_open(p, e));
        }
    }
    let permit = to_provider_permit(p, &input);
    // 채팅 실행기가 소유한 스레드(app-server 가 돌리는 Codex 턴)는 어댑터가 승인을 맡는다 — 훅은 결정 없음(카드 이중 표시 방지).
    if !permit.session.is_empty() && host.owned(&permit.session) {
        log::debug!("{} 훅 무시: 채팅 소유 세션", p.key());
        return respond(stream, 200, "");
    }
    let what = format!("{} · {}", p.key(), permit.tool);
    let auto = host.provider_auto_allow(p);
    log::debug!("{} 권한 요청 판정: 도구 {} · 자동 수락 설정 {auto} → {}", p.key(), permit.tool, if auto { "자동 수락" } else { "카드" });
    if auto {
        log::info!("권한 요청 자동 수락: {what}");
        host.auto_allowed(&permit);
        return respond(stream, 200, &provider_hook::allow_body(p, e));
    }
    let decision = wait_decision(host, permit, WAIT, || peer_closed(stream));
    let body = match decision {
        Some(Decision::Allow(_)) => provider_hook::allow_body(p, e),
        Some(Decision::Deny) => provider_hook::deny_body(p, e, i18n::t("permit.deny.card")),
        None => String::new(),
    };
    respond(stream, 200, &body)
}

/// 채팅 전용 훅(`CHAT_PATH`) 요청 — 실행기가 띄운 `claude -p` 의 PermissionRequest.
///
/// 자동 수락(설정 `auto_allow`, 작업 폴더가 홈·드라이브 루트면 제외, 선택형 도구 제외) 아니면 카드를 올려 최대 `CHAT_WAIT` 기다린다.
/// 시간 초과는 빈 응답이 아니라 거절 + `interrupt`(`-p` 는 결정 없음이면 어차피 거절하므로 턴을 멈춘다).
fn handle_chat<H: Host>(stream: &mut TcpStream, host: &H, input: &Value) -> std::io::Result<()> {
    let mut permit = to_permit(input);
    permit.kind = "tool"; // 질문형 도구는 -p 에서 제공되지 않음(1단계) — 항상 수락/거절 카드
    permit.questions = Value::Null;
    let cwd = input.get("cwd").and_then(Value::as_str).unwrap_or("");
    if !CHOICE_TOOLS.contains(&permit.tool.as_str()) && host.chat_auto_allow("claude")
        && crate::runner::auto_allow_cwd_ok(cwd)
        && !host.chat_readonly(&permit.session)
        && host.chat_resident(&permit.session) != Some(true) // 상시 세션 고양이 대화도 자동 수락(사용자 결정 2026-12-09), 무인 예약 실행만 제외
        && !host.chat_guest(&permit.session)
    {
        log::info!("채팅 권한 요청 자동 수락: {}", permit.tool);
        host.auto_allowed(&permit);
        return respond(stream, 200, &allowed_body(None));
    }
    let (decision, why) = wait_outcome(host, permit, CHAT_WAIT, || peer_closed(stream));
    let body = match decision {
        Some(Decision::Allow(input)) => allowed_body(input),
        Some(Decision::Deny) => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "deny", "message": i18n::t(if why == Waited::Unattended { "permit.deny.sched" } else { "permit.deny.app" }) }
            }
        })
        .to_string(),
        None if why == Waited::TimedOut => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "deny", "message": i18n::t("permit.deny.timeout"), "interrupt": true }
            }
        })
        .to_string(),
        None => String::new(),
    };
    respond(stream, 200, &body)
}

/// Antigravity 의 읽기 전용 도구(결재 없이 통과). 이름은 agy 1.5 의 훅·스트림에 실제로 나오는 것 기준.
pub(crate) const AGY_READ_TOOLS: &[&str] = &[
    "view_file", "read_file", "list_dir", "find_by_name", "grep_search", "codebase_search", "view_code_item", "view_file_outline",
    "command_status", "read_resource", "list_resources", "list_permissions", "wait", "wait_5_seconds", "finish",
];
/// Antigravity 의 파일 쓰기 도구("파일 수정은 자동"이 통과시키는 것). 모르는 도구는 여기에 없으면 카드.
const AGY_WRITE_TOOLS: &[&str] = &["write_file", "write_to_file", "replace_file_content", "multi_replace_file_content", "sed_file", "notebook_edit"];
/// 내용을 검사하지 않는 실행 도구 — 자동 수락이어도 늘 카드.
const AGY_NO_AUTO: &[&str] = &["send_command_input", "notebook_execution", "execute_browser_javascript", "run_workflow"];
/// Antigravity 도구 인자 중 파일·폴더 경로가 들어 있는 키.
const AGY_PATH_KEYS: &[&str] = &["Path", "TargetFile", "AbsolutePath", "DirectoryPath", "File", "FilePath", "SearchPath", "Cwd"];

/// 오피스 채팅 agy 턴의 도구 결재 판정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyVerdict {
    /// 바로 실행.
    Allow,
    /// 사용자 결재 카드.
    Card,
    /// 어떤 승인으로도 막음(앱 데이터·Antigravity 설정 폴더 쓰기).
    Deny,
}

/// 오피스 채팅 agy 턴의 도구 하나를 판정한다(순수 함수).
///
/// 읽기 도구는 통과. 그 밖(쓰기·명령·모르는 도구)은: 경로 인자가 지킬 폴더(`guard`) 안이면 거부, 읽기 전용 모드면 카드,
/// 작업 폴더 밖 경로가 있거나 명령 글자에 지킬 폴더·hooks.json 이 보이거나 내용을 보지 않는 실행 도구면 자동 수락이어도 카드,
/// 자동 수락(`auto`)이면 통과, 파일 수정 자동(AcceptEdits)이면 폴더 안 파일 쓰기 도구(`AGY_WRITE_TOOLS`)만 통과, 나머지는 카드.
///
/// # 인자
/// - `tool`·`args`: 훅 입력의 `toolCall.name`·`toolCall.args`
/// - `cwd`: 이 대화의 작업 폴더
/// - `auto`: 자동 수락 설정이 켜져 있고 작업 폴더가 홈·드라이브 루트가 아님
/// - `guard`: 쓰기를 늘 막을 폴더들(`runner::agy_guard_dirs`)
pub fn agy_verdict(tool: &str, args: &Value, cwd: &Path, mode: Mode, auto: bool, guard: &[PathBuf]) -> AgyVerdict {
    if AGY_READ_TOOLS.contains(&tool) {
        return AgyVerdict::Allow;
    }
    let paths: Vec<&str> = AGY_PATH_KEYS.iter().filter_map(|k| args.get(*k).and_then(Value::as_str)).filter(|p| !p.trim().is_empty()).collect();
    if paths.iter().any(|p| guard.iter().any(|g| path_under(p, g, cwd))) {
        return AgyVerdict::Deny;
    }
    let cmd = args.get("CommandLine").and_then(Value::as_str).unwrap_or("").to_lowercase();
    // shortcut: 명령은 글자로만 본다(셸 변수·우회 표기는 못 잡음) — 그래서 거부 근거가 아니라 자동 수락만 막는 근거. 사용자가 카드에서 본다.
    let cmd_hits = cmd.contains("hooks.json") || guard.iter().any(|g| cmd.contains(&g.to_string_lossy().to_lowercase()));
    if mode == Mode::ReadOnly || cmd_hits || AGY_NO_AUTO.contains(&tool) || paths.iter().any(|p| !path_under(p, cwd, cwd)) {
        return AgyVerdict::Card;
    }
    if auto || (mode == Mode::AcceptEdits && AGY_WRITE_TOOLS.contains(&tool) && !paths.is_empty()) {
        AgyVerdict::Allow
    } else {
        AgyVerdict::Card
    }
}

/// 오피스 채팅 agy 턴의 문지기 훅(`--hook agy chat-ping|chat-pretool`) 요청.
///
/// 앱 토큰과 턴 토큰(`x-meow-gate`)이 맞아야 하고, 맞으면 그 턴에 "훅이 걸림"을 표시한다. 핑은 빈 응답(관여 안 함).
/// 결재는 `agy_verdict` 대로: 통과·거부는 바로, 카드는 최대 `CHAT_WAIT` 기다린다. 사용자가 거절하면 그 턴에 알리고(다음 도구에서 끝냄),
/// 시간 초과면 거절과 함께 턴을 끝낸다. 판정할 수 없으면 빈 응답 — 중계 모드가 막는다(`provider_hook::fail_open`).
fn handle_agy_chat<H: Host>(stream: &mut TcpStream, host: &H, e: Event, token: Option<String>, gate: &str, body: &[u8]) -> std::io::Result<()> {
    if !matches!((host.chat_token(), token), (Some(want), Some(got)) if same_secret(&want, &got)) {
        log::warn!("agy 채팅 훅 요청 무시: 토큰 불일치");
        return respond(stream, 200, "");
    }
    let Some((session, cwd, mode)) = host.agy_gate(gate) else {
        log::warn!("agy 채팅 훅 요청 무시: 모르는 턴");
        return respond(stream, 200, "");
    };
    if e == Event::ChatPing {
        return respond(stream, 200, "");
    }
    let Ok(input) = serde_json::from_slice::<Value>(body) else {
        return respond(stream, 200, "");
    };
    let tool = input.pointer("/toolCall/name").and_then(Value::as_str).unwrap_or("").to_string();
    let args = input.pointer("/toolCall/args").cloned().unwrap_or(Value::Null);
    let auto = host.chat_auto_allow("antigravity") && crate::runner::auto_allow_cwd_ok(&cwd.to_string_lossy()) && host.chat_resident(&session) != Some(true) && !host.chat_guest(&session);
    let verdict = agy_verdict(&tool, &args, &cwd, mode, auto, &crate::runner::agy_guard_dirs());
    log::info!("agy 채팅 결재 판정: {tool} → {verdict:?}");
    let mut permit = to_provider_permit(Provider::Agy, &input);
    permit.session = session;
    let deny = |why: &str| provider_hook::deny_body(Provider::Agy, e, why);
    let body = match verdict {
        AgyVerdict::Allow => {
            if !AGY_READ_TOOLS.contains(&tool.as_str()) {
                host.auto_allowed(&permit);
            }
            provider_hook::allow_body(Provider::Agy, e)
        }
        AgyVerdict::Deny => deny(i18n::t("permit.deny.guard")),
        AgyVerdict::Card => match wait_outcome(host, permit, CHAT_WAIT, || peer_closed(stream)) {
            (Some(Decision::Allow(_)), _) => provider_hook::allow_body(Provider::Agy, e),
            (Some(Decision::Deny), why) => {
                // 사람이 거절한 것만 턴 끝냄 표시 — 무인 즉시 거절은 턴을 이어 가며 막힌 것을 답에 쓰게 둔다
                if why != Waited::Unattended {
                    host.agy_gate_denied(gate, false);
                }
                deny(i18n::t(if why == Waited::Unattended { "permit.deny.sched" } else { "permit.deny.app" }))
            }
            (None, Waited::TimedOut) => {
                host.agy_gate_denied(gate, true);
                deny(i18n::t("permit.deny.timeout"))
            }
            (None, _) => deny(i18n::t("permit.deny.app")), // 중단 등으로 카드가 거둬짐
        },
    };
    respond(stream, 200, &body)
}

/// 서비스별 훅 입력 → 카드. Codex 는 Claude 와 같은 필드명(session_id·tool_name·tool_input·cwd), Antigravity 는 camelCase.
fn to_provider_permit(p: Provider, v: &Value) -> Permit {
    let normalized = match p {
        Provider::Codex => v.clone(),
        Provider::Agy => json!({
            "session_id": v.get("conversationId").cloned().unwrap_or(Value::Null),
            "cwd": v.get("cwd").cloned().unwrap_or(Value::Null),
            "tool_name": v.pointer("/toolCall/name").cloned().unwrap_or(Value::Null),
            "tool_input": v.pointer("/toolCall/args").cloned().unwrap_or(Value::Null),
        }),
    };
    let mut permit = to_permit(&normalized);
    permit.kind = "tool"; // 선택지 질문은 훅으로 답할 수 없음 — 항상 수락/거절 카드
    permit.questions = Value::Null;
    permit.provider = p.key();
    if permit.detail.is_empty() && p == Provider::Agy {
        permit.detail = clip_detail(["CommandLine", "TargetFile", "AbsolutePath", "Url"].iter().find_map(|k| permit.tool_input.get(*k).and_then(Value::as_str)).unwrap_or(""));
    }
    permit
}

/// 카드 본문을 `DETAIL_MAX` 글자로 자른다. 잘랐으면 끝에 "잘림(전체 n자)" 표시를 붙여 사용자가 알 수 있게 한다.
pub fn clip_detail(s: &str) -> String {
    let n = s.chars().count();
    if n <= DETAIL_MAX {
        return s.to_string();
    }
    log::debug!("권한 카드 본문 잘림: {n}자 → {DETAIL_MAX}자");
    let head: String = s.chars().take(DETAIL_MAX).collect();
    let cut = i18n::tf("permit.detail.cut", &[("n", &n.to_string()), ("max", &DETAIL_MAX.to_string())]);
    format!("{cut}\n{head}\n\n{cut}") // 작은 상자에서도 바로 보이게 앞에도
}

fn allowed_body(input: Option<Value>) -> String {
    let mut d = json!({ "behavior": "allow" });
    if let Some(input) = input {
        d["updatedInput"] = input;
    }
    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": d } }).to_string()
}

fn on_event<H: Host>(v: &Value, host: &H) {
    let session = v.get("session_id").and_then(Value::as_str).unwrap_or("");
    if session.is_empty() {
        return;
    }
    let event = v.get("hook_event_name").and_then(Value::as_str).unwrap_or("");
    host.session_event(v);
    // Notification 은 권한 확인 창이 뜰 때도 오므로(permission_prompt) 처리 완료 신호가 아님.
    if event == "Notification" {
        return;
    }
    let tool_name = v.get("tool_name").and_then(Value::as_str).unwrap_or("");
    let null = Value::Null;
    let tool = (event == "PostToolUse").then(|| (tool_name, v.get("tool_input").unwrap_or(&null)));
    if host.permits().lock().unwrap().resolve(session, tool) {
        host.changed();
    }
}

/// 헤더(\r\n\r\n 까지) + 본문(시험용 묶음).
#[cfg(test)]
fn read_request(stream: &mut TcpStream) -> std::io::Result<Option<(String, Vec<u8>)>> {
    let Some((head, rest)) = read_head(stream)? else { return Ok(None) };
    Ok(read_body(stream, &head, rest)?.map(|b| (head, b)))
}

/// 헤더(\r\n\r\n 까지)만 읽는다. (헤더 글, 헤더 뒤에 이미 받은 바이트).
fn read_head(stream: &mut TcpStream) -> std::io::Result<Option<(String, Vec<u8>)>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > 64 * 1024 {
            return Ok(None);
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    Ok(Some((head, buf[head_end + 4..].to_vec())))
}

/// 헤더에 맞춰 본문을 읽는다(chunked 또는 Content-Length, `MAX_BODY` 상한). 형식 오류·한도 초과 → None.
fn read_body(stream: &mut TcpStream, head: &str, rest: Vec<u8>) -> std::io::Result<Option<Vec<u8>>> {
    let mut chunk = [0u8; 8192];
    let transfer_encoding = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("transfer-encoding"))
        .map(|(_, v)| v.trim().to_ascii_lowercase());
    if let Some(encoding) = transfer_encoding {
        if encoding != "chunked" {
            return Ok(None);
        }
        return read_chunked_body(stream, rest, MAX_BODY);
    }
    let len = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    if len > MAX_BODY {
        return Ok(None);
    }
    let mut body = rest;
    while body.len() < len {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    Ok(Some(body))
}

/// Transfer-Encoding: chunked 본문 해제(크기 줄 → 데이터 → CRLF, 0 크기 뒤 트레일러·빈 줄). 형식 오류·한도 초과 → None.
fn read_chunked_body(stream: &mut TcpStream, mut buf: Vec<u8>, max: usize) -> std::io::Result<Option<Vec<u8>>> {
    let mut body = Vec::new();
    let mut pos = 0usize;
    // buf[pos..] 에서 다음 CRLF 까지의 줄(끝 위치). 부족하면 더 읽음.
    let next_line = |stream: &mut TcpStream, buf: &mut Vec<u8>, pos: usize| -> std::io::Result<Option<usize>> {
        // 크기 줄·트레일러를 끝없이 보내도 읽은 양(본문 상한 + 64KB)에서 멈춘다
        if pos > max + 64 * 1024 {
            return Ok(None);
        }
        loop {
            if let Some(i) = buf[pos..].windows(2).position(|w| w == b"\r\n") {
                return Ok(Some(pos + i));
            }
            if buf.len() - pos > 64 * 1024 || !fill(stream, buf)? {
                return Ok(None);
            }
        }
    };
    loop {
        let Some(end) = next_line(stream, &mut buf, pos)? else {
            return Ok(None);
        };
        let line = String::from_utf8_lossy(&buf[pos..end]).to_string();
        let Ok(size) = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16) else {
            return Ok(None);
        };
        pos = end + 2;
        if size == 0 {
            // 트레일러 헤더(선택)는 빈 줄로 끝남.
            loop {
                let Some(end) = next_line(stream, &mut buf, pos)? else {
                    return Ok(None);
                };
                if end == pos {
                    return Ok(Some(body));
                }
                pos = end + 2;
            }
        }
        let Some(needed) = body.len().checked_add(size).filter(|n| *n <= max).map(|_| pos + size + 2) else {
            return Ok(None);
        };
        while buf.len() < needed {
            if !fill(stream, &mut buf)? {
                return Ok(None);
            }
        }
        if &buf[pos + size..needed] != b"\r\n" {
            return Ok(None);
        }
        body.extend_from_slice(&buf[pos..pos + size]);
        pos = needed;
    }
}

/// 소켓에서 한 번 더 읽어 buf 에 붙임. 연결 종료면 false.
fn fill(stream: &mut TcpStream, buf: &mut Vec<u8>) -> std::io::Result<bool> {
    let mut chunk = [0u8; 8192];
    let n = stream.read(&mut chunk)?;
    buf.extend_from_slice(&chunk[..n]);
    Ok(n > 0)
}

fn peer_closed(stream: &TcpStream) -> bool {
    if stream.set_nonblocking(true).is_err() {
        return false;
    }
    let mut b = [0u8; 1];
    // FIN(Ok(0)) 뿐 아니라 RST(ConnectionReset 등)도 종료로 판정 — Windows 에선 훅 취소가 RST 로 오는 경우가 있음.
    let closed = match stream.peek(&mut b) {
        Ok(0) => true,
        Ok(_) => false,
        Err(e) => e.kind() != std::io::ErrorKind::WouldBlock,
    };
    let _ = stream.set_nonblocking(false);
    closed
}

fn respond(stream: &mut TcpStream, code: u16, body: &str) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        202 => "Accepted",
        401 => "Unauthorized",
        403 => "Forbidden",
        400 => "Bad Request",
        405 => "Method Not Allowed",
        _ => "Not Found",
    };
    let ctype = if body.is_empty() { "text/plain" } else { "application/json" };
    write!(
        stream,
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

fn to_permit(v: &Value) -> Permit {
    let s = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or("").to_string();
    let tool = s("/tool_name");
    let input = v.get("tool_input").cloned().unwrap_or(Value::Null);
    let question = tool == QUESTION_TOOL;
    let field = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_string);
    let description = field("description").unwrap_or_default();
    // 파일 쓰기·고치기는 경로만으로는 무엇을 쓰는지 몰라 내용도 붙인다(길면 clip_detail 이 자르고 표시)
    let edit = match (tool.as_str(), field("file_path")) {
        ("Write", Some(p)) => Some(format!("{p}\n\n{}", field("content").unwrap_or_default())),
        ("Edit", Some(p)) => Some(format!("{p}\n\n--- old\n{}\n+++ new\n{}", field("old_string").unwrap_or_default(), field("new_string").unwrap_or_default())),
        _ => None,
    };
    let detail = edit
        .or_else(|| field("command"))
        .or_else(|| field("file_path"))
        .or_else(|| field("notebook_path"))
        .or_else(|| field("url"))
        .or_else(|| field("pattern"))
        .or_else(|| field("query"))
        .unwrap_or_else(|| {
            if question {
                return String::new();
            }
            let t = input.to_string();
            if t == "null" || t == "{}" {
                String::new()
            } else {
                t
            }
        });
    let cwd = s("/cwd");
    let project = cwd.rsplit(['\\', '/']).find(|x| !x.is_empty()).unwrap_or("").to_string();
    Permit {
        id: String::new(),
        kind: if question { "question" } else { "tool" },
        provider: "claude",
        project,
        tool,
        detail: clip_detail(&detail),
        description,
        created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        questions: if question { input.get("questions").cloned().unwrap_or(Value::Null) } else { Value::Null },
        session: s("/session_id"),
        tool_input: input,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 상수 시간 비교: 같음·한 글자 다름·길이 다름·빈 값.
    #[test]
    fn same_secret_compares_exactly() {
        let t = crate::config::new_token();
        assert_eq!(t.len(), 32);
        assert!(t.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(t, crate::config::new_token());
        assert!(same_secret(&t, &t.clone()));
        let mut last = t.clone();
        last.replace_range(31.., if t.ends_with('0') { "1" } else { "0" });
        assert!(!same_secret(&t, &last));
        assert!(!same_secret(&t, &t[..31]));
        assert!(!same_secret(&t, ""));
        assert!(same_secret("", ""));
    }

    /// 루프백 소켓으로 raw 요청을 보내고 read_request 결과를 받음.
    fn roundtrip(raw: &'static [u8]) -> Option<(String, Vec<u8>)> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let writer = std::thread::spawn(move || {
            let mut c = TcpStream::connect(addr).unwrap();
            c.write_all(raw).unwrap();
            c
        });
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let res = read_request(&mut stream).unwrap();
        drop(writer.join());
        res
    }

    /// 대기 루프 시험용 서버 콜백(알림 창·트레이 없음).
    struct MockHost {
        permits: Mutex<Permits>,
        owned: bool,
        events: Mutex<Vec<ChatApproval>>,
        resident: Option<bool>,
    }

    impl MockHost {
        fn new(owned: bool) -> Self {
            MockHost { permits: Mutex::new(Permits::default()), owned, events: Mutex::new(vec![]), resident: None }
        }
    }

    impl Host for MockHost {
        fn permits(&self) -> &Mutex<Permits> {
            &self.permits
        }
        fn token(&self) -> Option<String> {
            Some("t".into())
        }
        fn auto_allow(&self) -> bool {
            false
        }
        fn auto_allowed(&self, _permit: &Permit) {}
        fn changed(&self) {}
        fn session_event(&self, _v: &Value) {}
        fn provider_token(&self, _p: Provider) -> Option<String> {
            None
        }
        fn provider_auto_allow(&self, _p: Provider) -> bool {
            false
        }
        fn provider_stop(&self, _p: Provider, _v: &Value) {}
        fn owned(&self, _session: &str) -> bool {
            self.owned
        }
        fn chat_auto_allow(&self, _provider: &str) -> bool {
            false
        }
        fn chat_readonly(&self, _session: &str) -> bool {
            false
        }
        fn chat_token(&self) -> Option<String> {
            Some("t".into())
        }
        fn chat_approval(&self, _session: &str, ev: ChatApproval) {
            self.events.lock().unwrap().push(ev);
        }
        fn agy_gate(&self, gate: &str) -> Option<(String, PathBuf, Mode)> {
            (gate == "g1").then(|| ("conv1".to_string(), std::env::temp_dir(), Mode::Ask))
        }
        fn agy_gate_denied(&self, _gate: &str, kill: bool) {
            self.events.lock().unwrap().push(ChatApproval::Closed { id: format!("denied kill={kill}"), allow: None });
        }
        fn chat_resident(&self, _session: &str) -> Option<bool> {
            self.resident
        }
        fn stop_reply(&self, v: &Value, _cancelled: &dyn Fn() -> bool) -> Option<String> {
            v.get("test_reply").and_then(Value::as_str).map(str::to_string)
        }
    }

    #[test]
    fn agy_verdict_rules() {
        let cwd = std::env::temp_dir().join("meow-agy-proj");
        let inside = cwd.join("a.txt").to_string_lossy().to_string();
        let outside = std::env::temp_dir().join("other").join("a.txt").to_string_lossy().to_string();
        let guard = vec![std::env::temp_dir().join("meow-app-data")];
        let in_guard = guard[0].join("config.toml").to_string_lossy().to_string();
        let w = |p: &str| json!({ "Path": p, "Content": "x" });
        let v = |tool: &str, a: &Value, mode: Mode, auto: bool| agy_verdict(tool, a, &cwd, mode, auto, &guard);
        // 읽기 도구는 늘 통과(폴더 밖이라도)
        assert_eq!(v("view_file", &json!({ "AbsolutePath": outside }), Mode::Ask, false), AgyVerdict::Allow);
        // 쓰기: 폴더 안은 카드 / 자동 수락·파일 자동이면 통과, 폴더 밖은 자동 수락이어도 카드, `..` 로 빠져나가도 밖
        assert_eq!(v("write_file", &w(&inside), Mode::Ask, false), AgyVerdict::Card);
        assert_eq!(v("write_file", &w(&inside), Mode::Ask, true), AgyVerdict::Allow);
        assert_eq!(v("write_file", &w(&inside), Mode::AcceptEdits, false), AgyVerdict::Allow);
        assert_eq!(v("write_file", &w(&outside), Mode::Ask, true), AgyVerdict::Card);
        assert_eq!(v("write_file", &w(&cwd.join("..").join("x.txt").to_string_lossy()), Mode::AcceptEdits, true), AgyVerdict::Card);
        assert_eq!(v("write_file", &w("sub/rel.txt"), Mode::AcceptEdits, false), AgyVerdict::Allow); // 상대 경로는 작업 폴더 기준
        // 지킬 폴더·hooks.json 은 어떤 승인으로도 거부
        assert_eq!(v("write_file", &w(&in_guard), Mode::Ask, true), AgyVerdict::Deny);
        // 명령 글자 검사는 우회할 수 있어 거부하지 않고 자동 수락만 막는다(카드), 내용을 보지 않는 실행 도구도 카드
        assert_eq!(v("run_command", &json!({ "CommandLine": "git add .claude/hooks.json" }), Mode::Ask, true), AgyVerdict::Card);
        assert_eq!(v("run_command", &json!({ "CommandLine": format!("del {}", in_guard) }), Mode::Ask, true), AgyVerdict::Card);
        assert_eq!(v("send_command_input", &json!({ "Input": "y" }), Mode::Ask, true), AgyVerdict::Card);
        // 파일 자동은 알려진 쓰기 도구만: 경로 키(Cwd)만 있는 모르는 도구는 카드
        assert_eq!(v("mystery_tool", &json!({ "Cwd": cwd.to_string_lossy() }), Mode::AcceptEdits, false), AgyVerdict::Card);
        assert_eq!(v("replace_file_content", &json!({ "TargetFile": &inside }), Mode::AcceptEdits, false), AgyVerdict::Allow);
        // 명령·모르는 도구: 카드, 자동 수락이면 통과(파일 자동은 명령에 적용 안 됨), 읽기 전용이면 늘 카드
        assert_eq!(v("run_command", &json!({ "CommandLine": "echo hi" }), Mode::AcceptEdits, false), AgyVerdict::Card);
        assert_eq!(v("run_command", &json!({ "CommandLine": "echo hi" }), Mode::Ask, true), AgyVerdict::Allow);
        assert_eq!(v("browser_click_element", &json!({}), Mode::Ask, false), AgyVerdict::Card);
        assert_eq!(v("write_file", &w(&inside), Mode::ReadOnly, true), AgyVerdict::Card);
    }

    #[test]
    fn agy_chat_hook_gate_and_ping() {
        let host = std::sync::Arc::new(MockHost::new(true));
        // 모르는 턴·핑은 빈 응답(중계 모드가 결재를 막는다), 읽기 도구는 통과
        assert_eq!(post_gate(host.clone(), "chat-pretool", "nope", r#"{"toolCall":{"name":"view_file","args":{}}}"#), "");
        assert_eq!(post_gate(host.clone(), "chat-ping", "g1", "{}"), "");
        let out = post_gate(host.clone(), "chat-pretool", "g1", r#"{"toolCall":{"name":"view_file","args":{}}}"#);
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["decision"], "allow");
        // 카드: 거절하면 deny + 그 턴에 거절 알림
        let t = answer_later(&host, false);
        let out = post_gate(host.clone(), "chat-pretool", "g1", r#"{"conversationId":"conv1","toolCall":{"name":"run_command","args":{"CommandLine":"echo hi"}}}"#);
        t.join().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["decision"], "deny");
        assert!(host.events.lock().unwrap().iter().any(|e| *e == ChatApproval::Closed { id: "denied kill=false".into(), allow: None }));
    }

    /// 문지기 머리글을 붙여 agy 채팅 훅 요청을 `handle` 에 보낸다.
    fn post_gate(host: std::sync::Arc<MockHost>, event: &str, gate: &str, body: &str) -> String {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let h = host.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ = handle(stream, &*h);
        });
        let mut c = TcpStream::connect(addr).unwrap();
        let req = format!("POST /muneo-provider/agy/{event} HTTP/1.1\r\nx-muneo-token: t\r\nx-meow-gate: {gate}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        c.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        server.join().unwrap();
        out.split("\r\n\r\n").nth(1).unwrap_or("").to_string()
    }

    fn sample_permit() -> Permit {
        to_permit(&json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "cwd": "C:/x/proj", "session_id": "s1"}))
    }

    /// 대기 요청이 목록에 뜰 때까지 기다렸다가 선택을 전달한다.
    fn answer_later(host: &std::sync::Arc<MockHost>, allow: bool) -> std::thread::JoinHandle<()> {
        let host = host.clone();
        std::thread::spawn(move || {
            for _ in 0..100 {
                let id = host.permits.lock().unwrap().visible().first().map(|p| p.id.clone());
                if let Some(id) = id {
                    assert!(host.permits.lock().unwrap().answer(&id, allow, None));
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    }

    #[test]
    fn wait_decision_allow_and_deny() {
        let host = std::sync::Arc::new(MockHost::new(false));
        let t = answer_later(&host, true);
        let d = wait_decision(&*host, sample_permit(), Duration::from_secs(5), || false);
        t.join().unwrap();
        assert!(matches!(d, Some(Decision::Allow(None))));
        assert!(host.permits.lock().unwrap().visible().is_empty());
        let t = answer_later(&host, false);
        let d = wait_decision(&*host, sample_permit(), Duration::from_secs(5), || false);
        t.join().unwrap();
        assert!(matches!(d, Some(Decision::Deny)));
    }

    #[test]
    fn wait_decision_timeout_cancel_and_resolved() {
        let host = MockHost::new(false);
        let (d, why) = wait_outcome(&host, sample_permit(), Duration::from_millis(50), || false);
        assert!(d.is_none() && why == Waited::TimedOut);
        let (d, why) = wait_outcome(&host, sample_permit(), Duration::from_secs(5), || true);
        assert!(d.is_none() && why == Waited::Cancelled);
        assert!(host.permits.lock().unwrap().visible().is_empty());
        // 후속 이벤트로 제거되면 보낸 쪽이 사라져 Resolved
        let host = std::sync::Arc::new(MockHost::new(false));
        let h = host.clone();
        let t = std::thread::spawn(move || {
            for _ in 0..100 {
                if !h.permits.lock().unwrap().visible().is_empty() {
                    h.permits.lock().unwrap().resolve("s1", None);
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let (d, why) = wait_outcome(&*host, sample_permit(), Duration::from_secs(5), || false);
        t.join().unwrap();
        assert!(d.is_none() && why == Waited::Resolved);
    }

    /// 상시근로자의 무인 턴은 카드 없이 바로 거절(사람이 대화하는 턴은 평소처럼 카드).
    #[test]
    fn unattended_resident_turn_denies_without_card() {
        let mut host = MockHost::new(true);
        host.resident = Some(true);
        let t0 = Instant::now();
        let (d, why) = wait_outcome(&host, sample_permit(), Duration::from_secs(30), || false);
        assert!(matches!(d, Some(Decision::Deny)) && why == Waited::Unattended && t0.elapsed() < Duration::from_secs(1));
        assert!(host.permits.lock().unwrap().visible().is_empty());
        assert_eq!(host.events.lock().unwrap().clone(), vec![ChatApproval::Denied]);
        host.resident = Some(false);
        let (d, why) = wait_outcome(&host, sample_permit(), Duration::from_millis(50), || false);
        assert!(d.is_none() && why == Waited::TimedOut);
    }

    #[test]
    fn owned_session_reports_approval_lifecycle() {
        let host = MockHost::new(true);
        let _ = wait_decision(&host, sample_permit(), Duration::from_millis(50), || false);
        let ev = host.events.lock().unwrap().clone();
        assert_eq!(ev.len(), 2);
        assert!(matches!(&ev[0], ChatApproval::Open { question: false, .. }));
        assert!(matches!(&ev[1], ChatApproval::TimedOut { .. }));
    }

    /// 루프백으로 raw 훅 요청을 `handle` 에 보내 응답 본문과 호스트 상태를 확인한다.
    fn post(host: std::sync::Arc<MockHost>, path: &str, body: &str) -> String {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let h = host.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ = handle(stream, &*h);
        });
        let mut c = TcpStream::connect(addr).unwrap();
        let req = format!("POST {path} HTTP/1.1\r\nx-muneo-token: t\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        c.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        server.join().unwrap();
        out.split("\r\n\r\n").nth(1).unwrap_or("").to_string()
    }

    #[test]
    fn global_hook_returns_empty_for_owned_session() {
        let host = std::sync::Arc::new(MockHost::new(true));
        let body = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "cwd": "C:/x/proj", "session_id": "s1"}).to_string();
        let out = post(host.clone(), PATH, &body);
        assert_eq!(out, "");
        assert!(host.permits.lock().unwrap().visible().is_empty());
        assert!(host.events.lock().unwrap().is_empty());
    }

    /// 멈춤 훅: 답장이 있으면 block + reason, 없으면 빈 응답.
    #[test]
    fn stop_event_blocks_with_reply() {
        let host = std::sync::Arc::new(MockHost::new(false));
        let out = post(host.clone(), EVENT_PATH, &json!({"hook_event_name": "Stop", "session_id": "s1", "test_reply": "계속해"}).to_string());
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), json!({"decision": "block", "reason": "계속해"}));
        assert_eq!(post(host, EVENT_PATH, &json!({"hook_event_name": "Stop", "session_id": "s1"}).to_string()), "");
    }

    /// 앱 채팅 턴 표시 머리글(숫자)이 붙은 전역 훅은 소유 세션이 아니어도 카드 없이 돌려보낸다. 비었거나 치환 안 된 값이면 평소대로.
    #[test]
    fn global_hook_from_chat_turn_is_ignored() {
        let host = std::sync::Arc::new(MockHost::new(false));
        let body = json!({"tool_name": "Write", "tool_input": {"file_path": "a.txt", "content": "hi"}, "cwd": "C:/x/proj", "session_id": "s9"}).to_string();
        let send = |hv: &str| {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let addr = listener.local_addr().unwrap();
            let h = host.clone();
            std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                let _ = handle(stream, &*h);
            });
            let mut c = TcpStream::connect(addr).unwrap();
            let req = format!("POST {PATH} HTTP/1.1\r\nx-muneo-token: t\r\n{CHAT_HEADER}: {hv}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
            c.write_all(req.as_bytes()).unwrap();
            c
        };
        let mut c = send("51234");
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        assert!(out.ends_with("\r\n\r\n") && host.permits.lock().unwrap().visible().is_empty());
        // 치환되지 않은 값(구버전)·빈 값은 평소 흐름 → 카드가 뜬다(여기선 바로 거절해 끝냄)
        for hv in ["", "$MEOWFFICE_CHAT_PORT"] {
            let t = answer_later(&host, false);
            let mut c = send(hv);
            let mut out = String::new();
            c.read_to_string(&mut out).unwrap();
            t.join().unwrap();
            assert!(out.contains("deny"), "{hv}: {out}");
        }
    }

    #[test]
    fn reads_chunked_body() {
        let raw = b"POST /mcp HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n5;ext=1\r\npedia\r\n0\r\nX-Trailer: 1\r\n\r\n";
        let (_, body) = roundtrip(raw).unwrap();
        assert_eq!(body, b"Wikipedia");
    }

    #[test]
    fn rejects_bad_chunk_and_reads_content_length() {
        assert!(roundtrip(b"POST /mcp HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWikiXX0\r\n\r\n").is_none());
        assert!(roundtrip(b"POST /mcp HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n").is_none());
        let (_, body) = roundtrip(b"POST /mcp HTTP/1.1\r\nContent-Length: 2\r\n\r\n{}").unwrap();
        assert_eq!(body, b"{}");
    }

    /// 0 크기 조각 뒤 트레일러를 끝없이 보내도 상한에서 멈춘다.
    #[test]
    fn chunked_trailers_are_capped() {
        let mut raw = b"POST /x HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n".to_vec();
        raw.extend(b"X: 1\r\n".repeat(MAX_BODY / 6 + 20_000));
        assert!(roundtrip(Box::leak(raw.into_boxed_slice())).is_none());
    }

    /// 토큰이 틀리면 본문을 기다리지 않고 바로 돌려보낸다(본문 없이 Content-Length 만 보내도 즉시 응답).
    #[test]
    fn wrong_token_answers_before_body() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let host = std::sync::Arc::new(MockHost::new(false));
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let _ = handle(stream, &*host);
        });
        let mut c = TcpStream::connect(addr).unwrap();
        c.write_all(format!("POST {CHAT_PATH} HTTP/1.1\r\nx-muneo-token: nope\r\nContent-Length: 1000\r\n\r\n").as_bytes()).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let t0 = Instant::now();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        assert!(out.starts_with("HTTP/1.1 200") && t0.elapsed() < Duration::from_secs(2));
        server.join().unwrap();
    }

    /// 카드 본문: 길면 잘림 표시, Write·Edit 는 경로와 내용을 함께.
    #[test]
    fn detail_clips_and_shows_write_content() {
        let long = "x".repeat(DETAIL_MAX + 5);
        let d = clip_detail(&long);
        assert!(d.contains(&long[..DETAIL_MAX]) && !d.contains(&long) && d.starts_with('[') && d.contains(&(DETAIL_MAX + 5).to_string()));
        assert_eq!(clip_detail("ls"), "ls");
        let w = to_permit(&json!({"tool_name": "Write", "tool_input": {"file_path": "C:/p/a.txt", "content": "hello"}}));
        assert_eq!(w.detail, "C:/p/a.txt\n\nhello");
        let e = to_permit(&json!({"tool_name": "Edit", "tool_input": {"file_path": "a.rs", "old_string": "x", "new_string": "y"}}));
        assert!(e.detail.starts_with("a.rs") && e.detail.contains("x") && e.detail.contains("+++ new\ny"));
        let r = to_permit(&json!({"tool_name": "Read", "tool_input": {"file_path": "a.rs"}}));
        assert_eq!(r.detail, "a.rs");
    }
}

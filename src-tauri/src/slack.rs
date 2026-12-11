//! 슬랙 연동 — 이 PC 의 대화 세션(서비스 무관)을 슬랙 스레드 하나와 잇는다. 세션 기록이 원본이고 스레드는 그 대화를 비추는 창이다.
//!
//! - 저장하는 것은 세션마다 `Link`(채널·스레드·마지막으로 세션에 넣은 글 ts·게시 이름)뿐이다(`chatstore::SavedChat::slack`).
//!   대기 줄·상태 메시지·밀린 글 목록은 메모리(`Live`)에만 두고, 다시 켜면 `conversations.replies(oldest = last_ts)` 로 다시 읽는다.
//! - 상태 머신: 연결(`ConnSm::on`, 순수), 턴마다의 상태 메시지(`outs`, 순수), 들어온 글 거르기(`accept`, 순수).
//! - 스레드 둘: 소켓(읽고 바로 ack → `inbound`), 보내기(`Out` 줄을 차례로, 실패하면 기다렸다 다시 — 늦게 도착해도 된다).
//!   세션 잠금을 쥔 채 네트워크를 부르지 않는다(`Runner::emit_in` 은 `enqueue` 만 한다).
//! - 같은 슬랙 앱을 PC 여러 대가 쓴다: 이 PC 세션의 스레드가 아니면 ack 만 하고 버린다. 놓친 글은 주인 PC 가 `catch_up` 으로 읽는다.
//! - 로그 규칙: 글 본문·채널·사람 이름·토큰·`wss://` 주소(접속 티켓)를 남기지 않는다. 종류·개수·오류 코드만.

use crate::permit::{ChatApproval, Permit};
use crate::runner::{AgentEvent, Outcome, Runner};
use crate::{config, i18n};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use tauri::{AppHandle, Emitter, Manager};

/// 상태 메시지를 고쳐 쓰는 최소 간격.
const STATUS_EVERY: Duration = Duration::from_secs(3);
/// 답 한 조각의 글자 수(`markdown_text` 한도 12,000 아래).
const CHUNK: usize = 11_000;
/// 답변 중에 받아 두는 슬랙 글 수 상한.
const QUEUE_MAX: usize = 5;
/// 보내기 줄 상한(넘으면 가장 오래된 것부터 버린다).
const OUT_MAX: usize = 200;
/// 소켓이 이 시간 동안 조용하면 끊긴 것으로 본다(절전에서 깨어난 뒤 등).
const SILENT: Duration = Duration::from_secs(60);
/// 첨부 파일 하나의 상한.
const FILE_MAX: u64 = 20 * 1024 * 1024;
/// 한 턴에 올리는 만든 파일 수.
const UP_MAX: usize = 5;
/// 만든 파일을 찾을 때 훑는 항목 수 상한.
const SCAN_MAX: usize = 20_000;
/// 이 말이 들어 있으면 채널의 앞 대화를 읽어 붙인다(`history`).
const ABOVE: &[&str] = &["위 대화", "앞 대화", "윗 대화", "above", "上の会話", "前の会話"];

// ── 저장 구조 ───────────────────────────────────────────────────────────────

/// 세션-스레드 연결(보관함에 남는 전부).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Link {
    pub channel: String,
    /// 비면 채널 모드(@멘션으로 부른 채널 대화 — 답을 스레드가 아니라 채널 본문에 올린다).
    pub thread_ts: String,
    /// 세션에 넣은(또는 무시하기로 한) 마지막 슬랙 글의 ts. 이보다 새 글만 받는다.
    #[serde(default)]
    pub last_ts: String,
    /// 게시 이름에 쓰는 고양이 이름.
    #[serde(default)]
    pub name: String,
    /// 슬랙에서 불러 상시 고양이 모습을 빌린 대화면 그 품종(사무실에도 같은 이름·품종으로 보인다). 빈 값 = 대화 자신의 고양이.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub breed: String,
}

/// 메모리에만 두는 스레드 사정(다시 켜면 비어서 시작).
#[derive(Default)]
pub struct Live {
    tools: u32,
    turn_at: Option<Instant>,
    status_at: Option<Instant>,
    answer: Option<String>,
    /// 슬랙에서 받아 방금 세션에 넣은 글 — 같은 글의 `UserMessage` 는 스레드에 다시 올리지 않는다.
    pub echo: Option<String>,
    /// 답변 중에 받은 글 (ts, 글). 턴이 끝나면 한 턴으로 묶어 보낸다.
    pub queue: Vec<(String, String)>,
    /// 자리를 비운 사이 온 글 (ts, 글). 사용자가 [이어서 처리]·[무시] 를 고를 때까지 둔다.
    pub missed: Vec<(String, String)>,
    /// 스레드·채널에 닿지 않음.
    pub lost: bool,
    /// 밀린 글을 마지막으로 확인한 시각(대화 창이 상태를 5초마다 다시 읽어도 슬랙은 드물게 부른다).
    checked: Option<Instant>,
    wait_said: bool,
    /// 떠 있는 질문형 결재(permit id) — 그동안 스레드 답글은 그 질문의 '기타' 답이 된다.
    ask: Option<String>,
    /// 대기 줄·밀린 글에 주인이 아닌 사람의 글이 있음(`drain` 이 `guest_send` 로 넘긴다).
    pub guest: bool,
    /// 지금 보내는 묶음에 주인이 아닌 사람의 글이 있음 — `chat_send` 가 턴을 시작하며 `Session::guest` 로 가져간다.
    pub guest_send: bool,
    /// 이번 턴의 시작 시각(파일 생성 시각과 비교 — `uploads`).
    since: Option<SystemTime>,
}

/// 슬랙으로 보낼 것 하나.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// 새 글(`thread_ts` 가 비면 스레드 밖). `md` 면 마크다운 본문.
    Say { channel: String, thread_ts: String, name: String, text: String, md: bool },
    /// 턴의 상태 메시지: `First` 는 새로 올리고, 그 뒤는 같은 글을 고쳐 쓴다.
    Status { channel: String, thread_ts: String, name: String, text: String, step: Step },
    /// 결재 글(본문 + 버튼). 올린 글의 ts 는 보내기 스레드가 permit id 로 기억한다.
    Ask { channel: String, thread_ts: String, name: String, permit: String, text: String, blocks: Value },
    /// 결재가 닫힘: 결재 글의 버튼을 지우고 결과 한 줄을 붙인다(올린 적 없는 결재면 아무것도 안 한다).
    Done { channel: String, permit: String, text: String },
    /// 그 사람에게만 보이는 글.
    Whisper { channel: String, thread_ts: String, user: String, text: String },
    /// 턴 동안 `dir` 안에 새로 생긴 파일(생성 시각 ≥ `since`)을 올린다. 훑기는 보내기 스레드가 한다(세션 잠금 밖).
    Files { channel: String, thread_ts: String, name: String, dir: PathBuf, since: SystemTime },
}

/// 상태 메시지의 단계(5.5).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    First,
    Mid,
    Last,
}

// ── 연결 상태 머신(5.1) ─────────────────────────────────────────────────────

/// 슬랙 연결 상태.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "snake_case")]
pub enum Conn {
    #[default]
    Off,
    Connecting,
    Online,
    /// 재연결 대기.
    Waiting,
    /// 사용자에게 묻는 유일한 상태(토큰을 다시 넣어야 한다).
    AuthFailed,
}

/// 연결 상태를 바꾸는 사건.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ConnEv {
    /// 토큰이 있고 연결하기로 함.
    Start,
    Hello,
    /// 네트워크 오류·5xx·한도·소켓 끊김·60초 무소식.
    NetErr,
    AuthErr,
    /// `disconnect`(`warning`·`refresh_requested`): 대기 없이 새 연결.
    Refresh,
    /// `disconnect`(`link_disabled`): Socket Mode 가 꺼짐.
    LinkDisabled,
    WaitDone,
    /// 연결 끊기·토큰 바뀜.
    Stop,
}

/// 연결 상태 머신. 전이는 `on` 하나로만 한다.
#[derive(Default, Debug, PartialEq)]
pub struct ConnSm {
    pub state: Conn,
    /// 다음 재연결까지 기다릴 초.
    pub wait: u64,
    pub auth_fails: u8,
}

impl ConnSm {
    /// 사건 하나를 반영한다(순수). 표에 없는 조합은 그대로 둔다.
    pub fn on(&mut self, ev: ConnEv) {
        use Conn::*;
        use ConnEv as E;
        let next = match (self.state, ev) {
            (_, E::Stop) => {
                *self = ConnSm::default();
                Off
            }
            (Off | AuthFailed, E::Start) => {
                *self = ConnSm::default();
                Connecting
            }
            (Connecting, E::Hello) => {
                self.wait = 0;
                self.auth_fails = 0;
                Online
            }
            (Connecting | Online, E::NetErr) => {
                self.wait = (self.wait * 2).clamp(1, 60);
                Waiting
            }
            // 인증 오류는 1분에 걸쳐 3번 확인한 뒤에만 사용자에게 묻는다
            (Connecting, E::AuthErr) => {
                self.auth_fails += 1;
                self.wait = 20;
                if self.auth_fails >= 3 { AuthFailed } else { Waiting }
            }
            (Online, E::Refresh) => Connecting,
            (Connecting | Online, E::LinkDisabled) => AuthFailed,
            (Waiting, E::WaitDone) => Connecting,
            (s, _) => s,
        };
        log::debug!("슬랙 연결: {:?} + {:?} → {:?} (대기 {}초, 인증 실패 {})", self.state, ev, next, self.wait, self.auth_fails);
        self.state = next;
    }
}

// ── 세션 이벤트 → 슬랙 글(5.5) ──────────────────────────────────────────────

/// 걸린 시간 `분:초`.
fn clock(d: Duration) -> String {
    format!("{}:{:02}", d.as_secs() / 60, d.as_secs() % 60)
}

/// 긴 글을 `max` 글자 이하 조각으로 나눈다(되도록 줄바꿈에서).
/// 답 안의 이 PC 파일 링크(`[이름](file:///…)`)는 슬랙에서 열리지 않으니 이름만 남긴다(경로에 사용자 이름도 들어 있다).
pub fn local_links(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(i) = rest.find("](file:") {
        let (Some(open), Some(close)) = (rest[..i].rfind('['), rest[i..].find(')')) else { break };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..i]);
        rest = &rest[i + close + 1..];
    }
    out.push_str(rest);
    out
}

pub fn chunks(text: &str, max: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest: Vec<char> = text.chars().collect();
    while rest.len() > max {
        let cut = rest[..max].iter().rposition(|c| *c == '\n').filter(|i| *i > max / 2).map_or(max, |i| i + 1);
        out.push(rest.drain(..cut).collect());
    }
    if !rest.is_empty() {
        out.push(rest.into_iter().collect());
    }
    out
}

/// 세션 이벤트 하나가 스레드에 만들 글들(순수 — 시각은 인자로). 서비스와 무관하게 공통 이벤트만 본다.
/// 중간 글·도구는 상태 메시지 하나에 접고, 마지막 답만 새 글로 올린다. `Delta` 는 보내지 않는다.
pub fn outs(l: &Link, v: &mut Live, ev: &AgentEvent, now: Instant) -> Vec<Out> {
    let say = |text: String, md: bool| Out::Say { channel: l.channel.clone(), thread_ts: l.thread_ts.clone(), name: l.name.clone(), text, md };
    let status = |text: String, step: Step| Out::Status { channel: l.channel.clone(), thread_ts: l.thread_ts.clone(), name: l.name.clone(), text, step };
    match ev {
        // 턴의 시작: 어느 서비스든 `chat_send` 가 사용자 글을 먼저 낸다
        AgentEvent::UserMessage { text, .. } => {
            v.tools = 0;
            v.answer = None;
            v.turn_at = Some(now);
            v.status_at = Some(now);
            v.wait_said = false;
            let mut o = Vec::new();
            if v.echo.take().as_deref() != Some(text.as_str()) {
                o.push(say(i18n::tf("slack.post.from_desktop", &[("text", text)]), false));
            }
            o.push(status(i18n::t("slack.post.working").into(), Step::First));
            o
        }
        AgentEvent::ToolStart { .. } => {
            v.tools += 1;
            if v.status_at.is_some_and(|t| now.duration_since(t) < STATUS_EVERY) {
                return vec![];
            }
            v.status_at = Some(now);
            vec![status(i18n::tf("slack.post.working_n", &[("n", &v.tools.to_string())]), Step::Mid)]
        }
        AgentEvent::Message { text, .. } => {
            v.answer = Some(text.clone());
            vec![]
        }
        AgentEvent::Approval { .. } => vec![status(i18n::t("slack.post.approval").into(), Step::Mid)],
        AgentEvent::ApprovalDone { .. } => vec![status(i18n::t("slack.post.working").into(), Step::Mid)],
        AgentEvent::TurnEnd { outcome, error, .. } => {
            let took = clock(v.turn_at.take().map(|t| now.duration_since(t)).unwrap_or_default());
            let answer = v.answer.take();
            match outcome {
                Outcome::Done => {
                    let mut o = vec![status(i18n::tf("slack.post.done", &[("time", &took)]), Step::Last)];
                    o.extend(chunks(&local_links(answer.as_deref().unwrap_or("")), CHUNK).into_iter().map(|c| say(c, true)));
                    o
                }
                Outcome::Failed => vec![status(i18n::tf("slack.post.failed", &[("reason", error.map_or("unknown", |e| e.as_str()))]), Step::Last)],
                Outcome::Interrupted => vec![status(i18n::t("slack.post.interrupted").into(), Step::Last)],
            }
        }
        _ => vec![],
    }
}

/// 턴이 끝나면 그 턴에 작업 폴더에 새로 생긴 파일을 올리는 일 하나(성공·실패·중단 모두). 턴 시작은 사용자 글에서 잡는다.
pub fn uploads(l: &Link, v: &mut Live, dir: &Path, ev: &AgentEvent) -> Option<Out> {
    match ev {
        AgentEvent::UserMessage { .. } => {
            v.since = Some(SystemTime::now());
            None
        }
        AgentEvent::TurnEnd { .. } => Some(Out::Files { channel: l.channel.clone(), thread_ts: l.thread_ts.clone(), name: l.name.clone(), dir: dir.to_path_buf(), since: v.since.take()? }),
        _ => None,
    }
}

/// `dir` 안에서 생성 시각이 `since` 이후인 파일을 찾는다: 최근 `UP_MAX` 개와 나머지 개수.
/// 건너뜀: 점으로 시작하는 것(숨김 폴더·`.env` 같은 파일), `node_modules`·`target`·`slack-files`(받은 첨부), 심볼릭 링크, 깊이 6 아래.
/// shortcut: 생성 시각만 본다 — 임시 파일을 만들어 바꿔 끼우는 식으로 고친 파일(macOS 일부 도구)은 새 파일로 보인다. 문제가 되면 턴 시작 때 목록을 떠 둔다.
pub fn new_files(dir: &Path, since: SystemTime) -> (Vec<PathBuf>, usize) {
    let (mut found, mut seen, mut stack) = (Vec::new(), 0, vec![(dir.to_path_buf(), 0)]);
    'walk: while let Some((d, depth)) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            seen += 1;
            if seen > SCAN_MAX {
                log::debug!("슬랙 만든 파일 찾기: {SCAN_MAX}개를 넘어 멈춤");
                break 'walk;
            }
            let n = e.file_name();
            let n = n.to_string_lossy();
            if n.starts_with('.') || ["node_modules", "target", "slack-files"].contains(&n.as_ref()) {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() && depth < 6 => stack.push((e.path(), depth + 1)),
                Ok(t) if t.is_file() => {
                    if let Some(c) = e.metadata().and_then(|m| m.created()).ok().filter(|c| *c >= since) {
                        found.push((c, e.path()));
                    }
                }
                _ => {}
            }
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let more = found.len().saturating_sub(UP_MAX);
    (found.into_iter().take(UP_MAX).map(|f| f.1).collect(), more)
}

/// 결재 본문 상한(전체는 데스크톱 카드에서 본다).
const ASK_MAX: usize = 600;

/// 결재 카드 사건 하나가 스레드에 만들 글(5.4, 순수). `p` = 열린 결재의 내용(`Open` 일 때만 쓴다).
/// 수락/거절은 버튼, 질문형은 버튼 없이 '스레드 답글이 답' 안내(선택지 버튼은 아직 없다).
pub fn approval(l: &Link, v: &mut Live, ev: &ChatApproval, p: Option<&Permit>) -> Vec<Out> {
    let done = |id: &str, key: &'static str| vec![Out::Done { channel: l.channel.clone(), permit: id.into(), text: i18n::t(key).into() }];
    match ev {
        ChatApproval::Open { id, question } => {
            let Some(p) = p else { return vec![] };
            let body = if *question {
                p.questions.as_array().into_iter().flatten().filter_map(|q| q["question"].as_str()).collect::<Vec<_>>().join("\n")
            } else {
                p.detail.clone()
            };
            // 홈 경로에는 사용자 이름이 들어 있어 채널 사람들에게 보이지 않게 ~ 로 줄인다
            // (JSON 본문에서는 Windows 경로의 \ 가 두 겹이라 그 꼴도 같이)
            let body = match directories::BaseDirs::new() {
                Some(b) => {
                    let h = b.home_dir().to_string_lossy().into_owned();
                    body.replace(&h.replace('\\', "\\\\"), "~").replace(&h, "~")
                }
                None => body,
            };
            let body = if body.chars().count() > ASK_MAX { format!("{}…", body.chars().take(ASK_MAX).collect::<String>()) } else { body };
            let text = if *question {
                v.ask = Some(id.clone());
                i18n::tf("slack.post.ask_question", &[("body", &body)])
            } else {
                i18n::tf("slack.post.ask", &[("tool", &p.tool), ("body", &body)])
            };
            let btn = |label: &'static str, act: &str, style: &str| json!({ "type": "button", "text": { "type": "plain_text", "text": i18n::t(label) }, "style": style, "action_id": act, "value": button_value(id) });
            let mut blocks = vec![json!({ "type": "section", "text": { "type": "plain_text", "text": text } })];
            if !*question {
                blocks.push(json!({ "type": "actions", "elements": [btn("slack.btn.allow", "allow", "primary"), btn("slack.btn.deny", "deny", "danger")] }));
            }
            vec![Out::Ask { channel: l.channel.clone(), thread_ts: l.thread_ts.clone(), name: l.name.clone(), permit: id.clone(), text, blocks: Value::Array(blocks) }]
        }
        ChatApproval::Closed { id, allow } => {
            if v.ask.as_ref() == Some(id) {
                v.ask = None;
            }
            done(id, match allow {
                Some(true) => "slack.post.allowed",
                Some(false) => "slack.post.denied",
                None => "slack.post.elsewhere",
            })
        }
        ChatApproval::TimedOut { id } => {
            if v.ask.as_ref() == Some(id) {
                v.ask = None;
            }
            done(id, "slack.post.timeout")
        }
        ChatApproval::Denied => vec![],
    }
}

// ── 들어온 글 거르기(5.3) ───────────────────────────────────────────────────

/// 슬랙 ts(`초.일련`)를 비교할 수 있는 값으로. 꼴이 다르면 None.
fn ts_key(ts: &str) -> Option<(u64, u64)> {
    let (a, b) = ts.split_once('.')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// `ts` 가 `last` 보다 새 글인지(`last` 가 비었으면 항상 새 글).
pub fn newer(ts: &str, last: &str) -> bool {
    match (ts_key(ts), ts_key(last)) {
        (Some(a), Some(b)) => a > b,
        (Some(_), None) => true,
        _ => false,
    }
}

/// 슬랙 메시지 하나를 세션 입력으로 받을지(순수). 받으면 (ts, 글).
/// 버리는 것: 봇 글(자기 글 포함), 수정·삭제·입장 같은 `subtype`, 이미 처리한 ts, 빈 글(파일만 있는 글은 받는다 — 글은 빈 값),
/// DM 의 주인 아닌 사람(채널은 채널 사람 누구나). 스레드 첫 글은 봇 인사라 봇 글로 걸러진다(DM 으로 부른 대화는 사람 글이 첫 글).
pub fn accept(m: &Value, l: &Link, owner: &str) -> Option<(String, String)> {
    let s = |k: &str| m[k].as_str().unwrap_or("");
    if !m["bot_id"].is_null() || !matches!(s("subtype"), "" | "file_share") {
        return None;
    }
    let dm = l.channel.starts_with('D');
    if dm && (owner.is_empty() || s("user") != owner) {
        return None;
    }
    let text = plain(s("text"));
    let files = m["files"].as_array().is_some_and(|f| !f.is_empty());
    (newer(s("ts"), &l.last_ts) && (!text.is_empty() || files)).then(|| (s("ts").to_string(), text))
}

/// 슬랙 글의 HTML 엔티티를 풀고 앞뒤 공백을 지운다.
fn plain(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&").trim().to_string()
}

/// 주인이 아닌 사람의 글인지(주인을 아직 안 정했으면 모두).
fn is_guest(m: &Value, owner: &str) -> bool {
    owner.is_empty() || m["user"].as_str() != Some(owner)
}

/// 들어온 메시지 이벤트의 갈래.
#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Call {
    /// 스레드 답글 — 이 PC 대화의 스레드면 그 대화로.
    Thread,
    /// 주인이 DM 에 스레드 밖 새 글 — 새 대화를 만들고 그 글에 스레드를 단다.
    Dm,
    /// 주인이 아닌 사람의 DM 새 글 — 안내 한 줄.
    NotOwner,
    /// 채널 @멘션 — 그 채널의 대화로(없으면 새로).
    Channel,
    /// 그 밖(채널 일반 글·봇 글·수정 등·스레드 안 멘션 — 스레드 답글은 `message` 이벤트로 따로 온다).
    Ignore,
}

/// 메시지 이벤트를 가른다(순수). 채널 멘션은 `message` 글의 `<@봇id>` 로 본다 — `app_mention` 구독이 없는 앱(예전 매니페스트)에서도 되게.
/// 구독이 있으면 같은 글이 `app_mention` 으로도 한 번 더 오므로 그쪽은 버린다.
pub fn call(ev: &Value, owner: &str, bot: &str) -> Call {
    let s = |k: &str| ev[k].as_str().unwrap_or("");
    let thread = !s("thread_ts").is_empty();
    if s("type") == "message" && thread {
        return Call::Thread;
    }
    if !ev["bot_id"].is_null() || !matches!(s("subtype"), "" | "file_share") || thread {
        return Call::Ignore;
    }
    match (s("type"), s("channel").starts_with('D')) {
        ("message", true) if !is_guest(ev, owner) => Call::Dm,
        ("message", true) => Call::NotOwner,
        ("message", false) if !bot.is_empty() && !owner.is_empty() && s("text").contains(&format!("<@{bot}>")) => Call::Channel, // 주인 확인 전에는 부르기를 받지 않는다
        _ => Call::Ignore,
    }
}

/// 멘션 글에서 봇 멘션(`<@봇id>`)을 지운다.
pub fn strip_mention(text: &str, bot: &str) -> String {
    if bot.is_empty() {
        return text.trim().to_string();
    }
    text.replace(&format!("<@{bot}>"), "").trim().to_string()
}

/// 부를 상시 고양이: 글에 이름이 들어 있으면 그 고양이(여럿이면 긴 이름), 아니면 목록 첫 고양이. 없으면 None.
pub fn pick(names: &[&str], text: &str) -> Option<usize> {
    if names.is_empty() {
        return None;
    }
    let t = text.to_lowercase();
    let hit = names.iter().enumerate().filter(|(_, n)| !n.is_empty() && t.contains(&n.to_lowercase())).max_by_key(|(i, n)| (n.chars().count(), std::cmp::Reverse(*i)));
    Some(hit.map_or(0, |(i, _)| i))
}

/// 앞 대화를 읽어 달라는 글인지.
pub fn wants_history(text: &str) -> bool {
    let t = text.to_lowercase();
    ABOVE.iter().any(|k| t.contains(k))
}

/// 앞 대화 (이름, 글) → 인용 블록.
pub fn quote(lines: &[(String, String)]) -> String {
    lines.iter().flat_map(|(who, text)| text.lines().map(move |l| format!("> {who}: {l}"))).collect::<Vec<_>>().join("\n")
}

/// 파일 이름에서 경로 문자·제어 문자·`..` 를 지운다(빈 이름은 `file`).
pub fn safe_name(name: &str) -> String {
    let n: String = name.chars().filter(|c| !c.is_control() && !r#"/\:*?"<>|"#.contains(*c)).collect();
    let n = n.replace("..", "");
    let n = n.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if n.is_empty() { "file".into() } else { n.chars().take(120).collect() }
}

/// 받은 첨부 파일(작업 폴더 기준 상대 경로) → 턴 글 끝에 붙일 줄들.
pub fn attach_lines(paths: &[String]) -> String {
    paths.iter().map(|p| format!("\n{}", i18n::tf("slack.files.line", &[("path", p)]))).collect()
}

/// 소켓으로 온 글 하나의 뜻.
#[derive(Debug, PartialEq)]
pub enum Env {
    Hello { connections: u64 },
    Disconnect { link_disabled: bool },
    /// ack 가 필요한 것(`kind` = `events_api`·`interactive` 등).
    Event { id: String, kind: String, event: Value },
    Other,
}

/// 소켓 글을 해석한다(순수).
pub fn envelope(text: &str) -> Env {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return Env::Other };
    let kind = v["type"].as_str().unwrap_or("");
    match (kind, v["envelope_id"].as_str()) {
        ("hello", _) => Env::Hello { connections: v["num_connections"].as_u64().unwrap_or(1) },
        ("disconnect", _) => Env::Disconnect { link_disabled: v["reason"] == "link_disabled" },
        // 버튼(`interactive`)은 payload 자체가 내용이다
        ("interactive", Some(id)) => Env::Event { id: id.into(), kind: kind.into(), event: v["payload"].clone() },
        (_, Some(id)) => Env::Event { id: id.into(), kind: kind.into(), event: v["payload"]["event"].clone() },
        _ => Env::Other,
    }
}

/// 결재 버튼 값: `{실행 회차 표식}:{permit id}`. permit id 는 앱을 다시 켜면 `p1` 부터 다시 매겨지므로
/// 표식이 다른(지난 실행의) 버튼은 받지 않는다 — 옛 버튼이 오늘의 같은 번호 결재를 수락시키지 못하게.
pub fn button_value(permit: &str) -> String {
    format!("{}:{permit}", hub().boot)
}

/// `button_value` 의 반대. 이번 실행의 값이 아니면 None.
pub fn button_permit(value: &str) -> Option<&str> {
    value.strip_prefix(hub().boot.as_str())?.strip_prefix(':')
}

/// 결재 버튼 누름의 처리(5.4).
#[derive(Debug, PartialEq)]
pub enum Press<'a> {
    /// 이 PC 세션의 스레드가 아님(다른 PC 의 결재) — ack 만.
    Ignore,
    /// 주인이 아닌 사람 — 그 사람에게만 안내.
    NotOwner,
    /// 지난 실행의 버튼 — "이미 처리된 요청".
    Stale,
    /// 이 결재에 수락(true)·거절로 답한다(이미 끝났으면 "이미 처리된 요청").
    Answer(&'a str, bool),
}

/// 버튼 누름(`block_actions`)을 해석한다(순수). `ours` = 누른 글이 이 PC 세션의 스레드에 있는지.
pub fn press<'a>(p: &'a Value, ours: bool, owner: &str) -> Press<'a> {
    if !ours {
        return Press::Ignore;
    }
    if owner.is_empty() || p["user"]["id"].as_str() != Some(owner) {
        return Press::NotOwner;
    }
    let a = &p["actions"][0];
    match button_permit(a["value"].as_str().unwrap_or("")) {
        Some(id) => Press::Answer(id, a["action_id"] == "allow"),
        None => Press::Stale,
    }
}

// ── 공용 상태 ───────────────────────────────────────────────────────────────

/// 설정 화면·상태 바에 보이는 연결 사정.
#[derive(Serialize, Clone, Default, PartialEq)]
pub struct Status {
    pub state: Conn,
    /// 토큰이 저장돼 있는지.
    pub tokens: bool,
    /// 개발 빌드라 이번 실행에서는 아직 연결하지 않음.
    pub hold: bool,
    pub team: String,
    /// 연결된 슬랙 앱 봇의 보이는 이름과 @이름(여러 사람이 각자 앱을 쓸 때 어느 앱인지 알아보게).
    pub bot: String,
    /// 워크스페이스 주소(`https://이름.slack.com/`) — 스레드 열기 링크용.
    #[serde(skip)]
    url: String,
    /// 봇 사용자 id(멘션 글에서 `<@봇id>` 를 지울 때).
    #[serde(skip)]
    bot_user: String,
    pub owner: String,
    pub owner_name: String,
    /// 같은 슬랙 앱이 다른 곳(PC)에서도 연결돼 있음.
    pub multi: bool,
    /// 주인 확인 코드(기다리는 동안만).
    pub pair: Option<String>,
    /// 2분 넘게 끊겨 있음(상태 바 표시).
    pub late: bool,
}

struct Hub {
    out: Mutex<VecDeque<Out>>,
    cv: Condvar,
    /// 토큰 저장·연결 끊기·연결 요청마다 +1 — 소켓 스레드가 설정을 다시 읽는다.
    gen: AtomicU64,
    /// 이번 실행에서 연결할지(개발 빌드는 사용자가 켜기 전까지 false).
    on: AtomicBool,
    /// (봇 토큰, 앱 토큰) — 연결하기로 한 동안만.
    tok: Mutex<Option<(String, String)>>,
    st: Mutex<Status>,
    app: OnceLock<AppHandle>,
    /// 이번 실행의 표식(`button_value`).
    boot: String,
}

fn hub() -> &'static Hub {
    static HUB: OnceLock<Hub> = OnceLock::new();
    HUB.get_or_init(|| Hub {
        out: Mutex::new(VecDeque::new()),
        cv: Condvar::new(),
        gen: AtomicU64::new(1),
        on: AtomicBool::new(false),
        tok: Mutex::new(None),
        st: Mutex::new(Status::default()),
        app: OnceLock::new(),
        boot: config::new_token(),
    })
}

fn bot() -> Option<String> {
    hub().tok.lock().unwrap().as_ref().map(|t| t.0.clone())
}

/// 지금 연결 사정(설정 화면용).
pub fn status() -> Status {
    let mut s = hub().st.lock().unwrap().clone();
    // 주인은 다른 실행(개발 빌드·다시 정하기 전의 다른 창)이 설정 파일에 정했을 수 있다 — 비어 있는 동안은 파일을 다시 본다
    if s.owner.is_empty() && s.tokens {
        let owner = config::load().config.slack_owner;
        if !owner.is_empty() {
            log::debug!("슬랙 주인: 설정 파일에서 다시 읽음 → 확인 코드 대기 끝");
            set(|st| {
                st.owner = owner.clone();
                st.pair = None;
            });
            s.owner = owner;
            s.pair = None;
        }
    }
    s
}

/// 주인 확인 코드처럼 보이는 글(숫자 6자리).
pub fn looks_code(text: &str) -> bool {
    let t = text.trim();
    t.len() == 6 && t.bytes().all(|b| b.is_ascii_digit())
}

/// 연결 사정을 고치고, 바뀌었으면 화면에 알린다(`slack` 이벤트).
fn set(f: impl FnOnce(&mut Status)) {
    let h = hub();
    let (now, changed) = {
        let mut st = h.st.lock().unwrap();
        let before = st.clone();
        f(&mut st);
        (st.clone(), *st != before)
    };
    if let (true, Some(app)) = (changed, h.app.get()) {
        let _ = app.emit("slack", now);
    }
}

/// 보낼 것을 줄에 넣는다(세션 잠금을 쥔 채 불러도 된다 — 네트워크를 부르지 않는다). 연결하지 않기로 한 동안은 버린다.
pub fn enqueue(o: Out) {
    let h = hub();
    if h.tok.lock().unwrap().is_none() {
        return;
    }
    let mut q = h.out.lock().unwrap();
    if q.len() >= OUT_MAX {
        q.pop_front();
        log::debug!("슬랙 보내기 줄이 가득 차 가장 오래된 것을 버림");
    }
    q.push_back(o);
    h.cv.notify_all();
}

fn say(l: &Link, text: String) {
    enqueue(Out::Say { channel: l.channel.clone(), thread_ts: l.thread_ts.clone(), name: l.name.clone(), text, md: false });
}

/// 스레드에 퇴근 인사를 올린다(세션을 닫거나 연동을 끊을 때).
pub fn bye(l: &Link) {
    say(l, i18n::t("slack.post.bye").into());
}

// ── Web API ─────────────────────────────────────────────────────────────────

/// Web API 실패 분류.
#[derive(Debug, PartialEq)]
pub enum ApiErr {
    /// 토큰이 폐기됨·틀림.
    Auth,
    /// 네트워크·5xx — 기다렸다 다시.
    Net,
    /// 호출 한도 — 이 초만큼 기다렸다 다시.
    Rate(u64),
    /// 그 밖의 오류 코드(`channel_not_found` 등) — 다시 해도 같다.
    Other(String),
}

/// 응답 본문을 분류한다(순수).
pub fn classify(v: Value) -> Result<Value, ApiErr> {
    if v["ok"] == true {
        return Ok(v);
    }
    Err(match v["error"].as_str().unwrap_or("") {
        "invalid_auth" | "not_authed" | "token_revoked" | "token_expired" | "account_inactive" => ApiErr::Auth,
        "ratelimited" => ApiErr::Rate(5),
        "" | "internal_error" | "fatal_error" | "service_unavailable" | "request_timeout" => ApiErr::Net,
        e => ApiErr::Other(e.to_string()),
    })
}

/// Web API 한 번 호출(폼 인코딩, 토큰은 `Authorization` 머리글로만).
fn api(token: &str, method: &str, form: &[(&str, &str)]) -> Result<Value, ApiErr> {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).build().into());
    let r = agent.post(format!("https://slack.com/api/{method}")).header("Authorization", format!("Bearer {token}")).send_form(form.iter().copied());
    let r = r.and_then(|mut resp| {
        if resp.status() == 429 {
            let secs = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(5);
            return Ok(Err(ApiErr::Rate(secs)));
        }
        resp.body_mut().read_json::<Value>().map(classify)
    });
    let r = r.unwrap_or(Err(ApiErr::Net));
    if let Err(e) = &r {
        log::debug!("슬랙 API {method} 실패: {e:?}");
    }
    r
}

/// 글 하나를 올린다(게시 이름 = 고양이 이름, 링크 미리보기 끔). `blocks` 가 비지 않으면 Block Kit(그때 `text` 는 알림용). 반환: (채널 id, 글 ts).
fn post(token: &str, channel: &str, thread_ts: &str, name: &str, text: &str, md: bool, blocks: &str) -> Result<(String, String), ApiErr> {
    // 게시 이름: 고양이 글은 고양이 이름만(머리말은 헷갈린다 — 사용자 결정, 슬랙이 '앱' 배지를 붙인다), 안내 글은 슬랙 앱에 정한 이름·아이콘 그대로
    let mut form = vec![("channel", channel), ("unfurl_links", "false"), ("unfurl_media", "false")];
    if !name.is_empty() {
        form.extend([("username", name), ("icon_emoji", ":cat:")]);
    }
    form.push((if md { "markdown_text" } else { "text" }, text));
    if !blocks.is_empty() {
        form.push(("blocks", blocks));
    }
    if !thread_ts.is_empty() {
        form.push(("thread_ts", thread_ts));
    }
    let v = api(token, "chat.postMessage", &form)?;
    Ok((v["channel"].as_str().unwrap_or(channel).to_string(), v["ts"].as_str().unwrap_or("").to_string()))
}

/// 보내기 스레드: 줄 맨 앞을 보내고, 성공하거나 다시 해도 소용없을 때만 줄에서 뺀다.
fn run_sender() {
    let h = hub();
    let mut status: HashMap<String, String> = HashMap::new(); // 스레드 → 이번 턴 상태 메시지 ts
    let mut asks: HashMap<String, (String, String, String)> = HashMap::new(); // permit id → 결재 글 (채널, ts, 본문). 재시작하면 결재도 사라진다
    let mut wait = 1;
    loop {
        let (job, tok) = {
            let mut q = h.out.lock().unwrap();
            loop {
                if let (Some(j), Some(t)) = (q.front().cloned(), bot()) {
                    break (j, t);
                }
                q = h.cv.wait_timeout(q, Duration::from_secs(5)).unwrap().0;
            }
        };
        let r = match &job {
            Out::Say { channel, thread_ts, name, text, md } => post(&tok, channel, thread_ts, name, text, *md, "").map(|_| ()),
            // 채널 모드는 스레드가 비므로 채널과 함께 열쇠로 쓴다
            Out::Status { channel, thread_ts, name, text, step } => match status.get(&format!("{channel} {thread_ts}")).filter(|_| *step != Step::First) {
                Some(ts) => api(&tok, "chat.update", &[("channel", channel), ("ts", ts), ("text", text)]).map(|_| ()),
                None => post(&tok, channel, thread_ts, name, text, false, "").map(|(_, ts)| {
                    status.insert(format!("{channel} {thread_ts}"), ts);
                }),
            },
            Out::Ask { channel, thread_ts, name, permit, text, blocks } => post(&tok, channel, thread_ts, name, text, false, &blocks.to_string()).map(|(ch, ts)| {
                asks.insert(permit.clone(), (ch, ts, text.clone()));
            }),
            Out::Done { permit, text, .. } => match asks.get(permit).cloned() {
                // 버튼을 지우고 결과 한 줄 + 원래 본문으로 바꾼다(plain_text 라 본문의 특수 문자를 그대로 보인다)
                Some((ch, ts, body)) => {
                    let all = format!("{text}\n{body}");
                    let blocks = json!([{ "type": "section", "text": { "type": "plain_text", "text": all } }]).to_string();
                    let r = api(&tok, "chat.update", &[("channel", &ch), ("ts", &ts), ("text", &all), ("blocks", &blocks)]).map(|_| ());
                    if !matches!(r, Err(ApiErr::Net | ApiErr::Auth | ApiErr::Rate(_))) {
                        asks.remove(permit);
                    }
                    r
                }
                None => Ok(()),
            },
            Out::Whisper { channel, thread_ts, user, text } => {
                let mut form = vec![("channel", channel.as_str()), ("user", user), ("text", text)];
                if !thread_ts.is_empty() {
                    form.push(("thread_ts", thread_ts));
                }
                api(&tok, "chat.postEphemeral", &form).map(|_| ())
            }
            Out::Files { channel, thread_ts, name, dir, since } => upload(&tok, channel, thread_ts, name, dir, *since),
        };
        let pause = match r {
            Ok(()) => {
                wait = 1;
                1 // 슬랙 게시 한도: 채널당 대략 초당 1건
            }
            Err(ApiErr::Rate(s)) => s,
            Err(ApiErr::Net | ApiErr::Auth) => {
                wait = (wait * 2).min(60);
                std::thread::sleep(Duration::from_secs(wait));
                continue;
            }
            Err(ApiErr::Other(ref code)) => {
                // 채널·스레드가 사라졌으면 그 채널에 이어진 대화의 연동을 끊는다(계속 실패하며 쌓이지 않게)
                let ch = match &job {
                    Out::Say { channel, .. } | Out::Status { channel, .. } | Out::Ask { channel, .. } | Out::Files { channel, .. } => Some(channel.clone()),
                    _ => None,
                };
                if let (true, Some(ch), Some(app)) = (GONE.contains(&code.as_str()), ch, h.app.get()) {
                    drop_links(&rt(app), code, |x| x.channel == ch);
                }
                1
            }
        };
        if !matches!(r, Err(ApiErr::Rate(_))) {
            if let Out::Status { channel, thread_ts, step: Step::Last, .. } = &job {
                status.remove(&format!("{channel} {thread_ts}"));
            }
            let mut q = h.out.lock().unwrap();
            if q.front() == Some(&job) {
                q.pop_front();
            }
        }
        std::thread::sleep(Duration::from_secs(pause));
    }
}

// ── 소켓(Socket Mode) ───────────────────────────────────────────────────────

type Ws = tungstenite::WebSocket<rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream>>;

/// 토큰을 확인하고 소켓을 연다: `auth.test` → `apps.connections.open` → 웹소켓(이미 쓰는 rustls·webpki-roots).
fn open(bot_tok: &str, app_tok: &str) -> Result<Ws, ConnEv> {
    let ev = |e: ApiErr| if e == ApiErr::Auth { ConnEv::AuthErr } else { ConnEv::NetErr };
    let me = api(bot_tok, "auth.test", &[]).map_err(ev)?;
    let url = api(app_tok, "apps.connections.open", &[]).map_err(ev)?["url"].as_str().unwrap_or("").to_string();
    let owner = status().owner;
    let owner_name = if owner.is_empty() { String::new() } else { user_name(bot_tok, &owner) };
    let shown = user_name(bot_tok, me["user_id"].as_str().unwrap_or(""));
    let handle = me["user"].as_str().unwrap_or("");
    let bot = if shown.is_empty() || shown == handle { format!("@{handle}") } else { format!("{shown} (@{handle})") };
    set(|s| {
        s.bot = bot;
        s.team = me["team"].as_str().unwrap_or("").into();
        s.url = me["url"].as_str().unwrap_or("").into();
        s.bot_user = me["user_id"].as_str().unwrap_or("").into();
        s.owner_name = owner_name;
    });
    let net = |what: &str| {
        log::debug!("슬랙 소켓 열기 실패: {what}");
        ConnEv::NetErr
    };
    use tungstenite::client::IntoClientRequest;
    let req = url.as_str().into_client_request().map_err(|_| net("주소"))?;
    let host = req.uri().host().ok_or_else(|| net("주소"))?.to_string();
    use std::net::ToSocketAddrs;
    let addr = (host.as_str(), 443).to_socket_addrs().ok().and_then(|mut a| a.next()).ok_or_else(|| net("이름 풀이"))?;
    let sock = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(15)).map_err(|_| net("접속"))?;
    let _ = sock.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(15)));
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|_| net("TLS"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host).map_err(|_| net("주소"))?;
    let conn = rustls::ClientConnection::new(Arc::new(tls), name).map_err(|_| net("TLS"))?;
    let (ws, _) = tungstenite::client(req, rustls::StreamOwned::new(conn, sock)).map_err(|_| net("핸드셰이크"))?;
    Ok(ws)
}

/// 소켓을 읽는다: 받는 즉시 ack 하고 이벤트를 넘긴다. 돌려주는 값 = 연결이 끝난 사유(None = 설정이 바뀜).
fn pump(ws: &mut Ws, rt: &Arc<Runner>, seen: u64, sm: &mut ConnSm) -> Option<ConnEv> {
    let h = hub();
    let mut last = Instant::now();
    loop {
        if h.gen.load(Ordering::SeqCst) != seen {
            let _ = ws.close(None);
            return None;
        }
        let text = match ws.read() {
            Ok(tungstenite::Message::Text(t)) => t,
            Ok(tungstenite::Message::Close(_)) => return Some(ConnEv::NetErr),
            Ok(_) => {
                last = Instant::now();
                continue;
            }
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                // 연결 중(hello 전)이면 15초, 연결된 뒤에는 60초 무소식을 끊김으로 본다
                if last.elapsed() > if sm.state == Conn::Online { SILENT } else { Duration::from_secs(15) } {
                    return Some(ConnEv::NetErr);
                }
                continue;
            }
            Err(_) => return Some(ConnEv::NetErr),
        };
        last = Instant::now();
        match envelope(text.as_str()) {
            Env::Hello { connections } => {
                sm.on(ConnEv::Hello);
                set(|s| {
                    s.state = Conn::Online;
                    s.multi = connections > 1;
                    s.late = false;
                });
                let rt = rt.clone();
                std::thread::spawn(move || {
                    for key in rt.slack_keys() {
                        catch_up(&rt, &key);
                    }
                });
            }
            Env::Disconnect { link_disabled } => return Some(if link_disabled { ConnEv::LinkDisabled } else { ConnEv::Refresh }),
            Env::Event { id, kind, event } => {
                // 같은 슬랙 앱을 PC 여러 대가 쓰면 글은 한 곳에만 온다. 코드를 기다리지 않는 PC 로 온 확인 코드 DM 은 ack 하지 않아
                // 슬랙이 몇 초 뒤 다른 연결로 다시 보내게 한다(0단계 실측). 보통 글은 그대로 ack(늘 거절하면 슬랙이 연결을 문제로 본다)
                if kind == "events_api" && event["type"] == "message" && event["channel_type"] == "im" && event["bot_id"].is_null() && looks_code(event["text"].as_str().unwrap_or("")) && status().pair.is_none() {
                    log::debug!("슬랙 확인 코드 꼴 DM: 이 PC 는 기다리는 코드 없음 → ack 안 함(다른 연결로 다시 감)");
                    continue;
                }
                if ws.send(tungstenite::Message::text(json!({ "envelope_id": id }).to_string())).is_err() {
                    return Some(ConnEv::NetErr);
                }
                if kind == "events_api" && matches!(event["type"].as_str(), Some("message" | "app_mention")) {
                    if event["files"].is_array() {
                        // 첨부 내려받기가 소켓 읽기를 막지 않게(늦게 끝나면 다음 글보다 늦게 들어갈 수 있다)
                        let rt = rt.clone();
                        std::thread::spawn(move || inbound(&rt, &event));
                    } else {
                        inbound(rt, &event);
                    }
                } else if kind == "interactive" && event["type"] == "block_actions" {
                    action(rt, &event);
                } else {
                    log::debug!("슬랙 이벤트 무시: 종류 {kind}");
                }
            }
            Env::Other => {}
        }
    }
}

/// 소켓 스레드: 연결 상태 머신을 돌린다. 끊기면 조용히 다시 잇고, 인증 오류가 3번 이어질 때만 알림 카드로 묻는다.
fn run_conn(rt: Arc<Runner>) {
    let h = hub();
    let mut sm = ConnSm::default();
    let mut seen = 0;
    let mut down: Option<Instant> = None;
    loop {
        let gen = h.gen.load(Ordering::SeqCst);
        if gen != seen {
            seen = gen;
            sm.on(ConnEv::Stop);
            let saved = config::slack_tokens(&config::load().config);
            let tok = saved.clone().filter(|_| h.on.load(Ordering::SeqCst));
            if tok.is_none() {
                h.out.lock().unwrap().clear();
            }
            *h.tok.lock().unwrap() = tok.clone();
            down = None;
            if tok.is_some() {
                sm.on(ConnEv::Start);
            }
            let owner = config::load().config.slack_owner;
            set(|s| *s = Status { state: sm.state, tokens: saved.is_some(), hold: saved.is_some() && tok.is_none(), owner, pair: s.pair.clone().filter(|_| tok.is_some()), ..Status::default() });
            h.cv.notify_all();
        }
        match sm.state {
            Conn::Off | Conn::AuthFailed => std::thread::sleep(Duration::from_secs(1)),
            Conn::Waiting => {
                let until = Instant::now() + Duration::from_secs(sm.wait);
                while Instant::now() < until && h.gen.load(Ordering::SeqCst) == seen {
                    std::thread::sleep(Duration::from_millis(500));
                }
                sm.on(ConnEv::WaitDone);
            }
            Conn::Connecting | Conn::Online => {
                let tok = h.tok.lock().unwrap().clone().unwrap_or_default();
                let end = match open(&tok.0, &tok.1) {
                    Ok(mut ws) => pump(&mut ws, &rt, seen, &mut sm),
                    Err(e) => Some(e),
                };
                let Some(ev) = end else { continue };
                sm.on(ev);
                if sm.state == Conn::AuthFailed {
                    if let Some(app) = h.app.get() {
                        crate::slack_auth_alert(app);
                    }
                }
            }
        }
        if sm.state != Conn::Online {
            let since = *down.get_or_insert_with(Instant::now);
            set(|s| {
                s.state = sm.state;
                s.late = sm.state != Conn::Off && since.elapsed() > Duration::from_secs(120);
            });
        } else {
            down = None;
        }
    }
}

/// 슬랙 연동을 시작한다(setup 에서 1회). 개발 빌드(`dev`)는 사용자가 설정에서 켜기 전까지 연결하지 않는다 —
/// 설치본과 데이터 폴더(토큰)를 같이 써서 같은 앱에 두 번 접속하게 되기 때문.
pub fn start(app: AppHandle, rt: Arc<Runner>, dev: bool) {
    let h = hub();
    let _ = h.app.set(app);
    h.on.store(!dev, Ordering::SeqCst);
    log::debug!("슬랙 연동 시작: 개발 빌드 {dev} → 자동 연결 {}", !dev);
    std::thread::spawn(move || run_conn(rt));
    std::thread::spawn(run_sender);
}

/// 설정이 바뀌었으니 다시 읽고 연결하라고 알린다. `on` 이 있으면 이번 실행의 연결 여부도 바꾼다.
fn reload(on: Option<bool>) {
    let h = hub();
    if let Some(on) = on {
        h.on.store(on, Ordering::SeqCst);
    }
    h.gen.fetch_add(1, Ordering::SeqCst);
}

// ── 설정 화면 명령 ──────────────────────────────────────────────────────────

/// 설정을 읽어 고친 뒤 저장한다. 설정 파일을 못 읽은 상태면 저장하지 않는다(다른 설정을 기본값으로 덮지 않게).
fn edit_config(f: impl FnOnce(&mut config::Config) -> Result<(), String>) -> Result<(), String> {
    let l = config::load();
    if l.note.is_some() {
        return Err("config_unreadable".into());
    }
    let mut c = l.config;
    f(&mut c)?;
    config::save(&l.path, &c).map_err(|e| {
        log::error!("설정 파일 저장 실패: {}", e.kind());
        "save_failed".to_string()
    })
}

/// 토큰 두 개를 확인하고 저장한다. 칸이 뒤바뀌어도 접두(`xoxb-`·`xapp-`)로 맞춘다. 실패 코드: `bad_token`·`network` 등.
pub fn save_tokens(a: &str, b: &str) -> Result<(), String> {
    let (a, b) = (a.trim(), b.trim());
    let (bot_tok, app_tok) = if a.starts_with("xapp-") { (b, a) } else { (a, b) };
    let shape = bot_tok.starts_with("xoxb-") && app_tok.starts_with("xapp-");
    log::debug!("슬랙 토큰 저장: 접두 확인 {shape}");
    if !shape {
        return Err("bad_token".into());
    }
    let code = |e: ApiErr| if matches!(e, ApiErr::Net | ApiErr::Rate(_)) { "network".to_string() } else { "bad_token".to_string() };
    let team = api(bot_tok, "auth.test", &[]).map_err(code)?["team_id"].as_str().unwrap_or("").to_string();
    api(app_tok, "apps.connections.open", &[]).map_err(code)?;
    edit_config(|c| {
        // 다른 워크스페이스의 토큰이면 주인을 다시 정해야 한다(사용자 id 는 워크스페이스마다 다르다)
        if c.slack_team != team {
            c.slack_owner.clear();
            if let Some(app) = hub().app.get().filter(|_| !c.slack_team.is_empty()) {
                drop_links(&rt(app), "다른 워크스페이스 토큰", |_| true); // 채널·스레드 id 는 워크스페이스마다 달라 이어 쓸 수 없다
            }
        }
        c.slack_team = team;
        config::set_slack_tokens(c, bot_tok, app_tok)
    })?;
    reload(Some(true));
    Ok(())
}

/// 연결을 끊고 토큰·주인을 지우고, 고양이들의 슬랙 연동도 끊는다(대화는 남는다).
pub fn disconnect() -> Result<(), String> {
    edit_config(|c| {
        c.slack_owner.clear();
        c.slack_team.clear();
        config::set_slack_tokens(c, "", "")
    })?;
    log::info!("슬랙 연결 끊음(토큰 삭제)");
    // 이어져 있던 고양이들의 연동도 함께 끊는다(다시 연결하는 앱·워크스페이스가 다르면 이어 쓸 수 없다)
    if let Some(app) = hub().app.get() {
        drop_links(&rt(app), "연결 끊기", |_| true);
    }
    reload(None);
    Ok(())
}

/// 개발 빌드: 이번 실행에서 연결한다.
pub fn connect() {
    reload(Some(true));
}

/// 주인 확인 코드(6자리)를 만들어 돌려준다. 슬랙에서 봇에게 이 코드를 DM 하면 보낸 사람이 주인이 된다(`inbound`).
pub fn pair() -> Result<String, String> {
    let mut b = [0u8; 4];
    getrandom::fill(&mut b).map_err(|_| "random".to_string())?;
    let code = format!("{:06}", u32::from_le_bytes(b) % 1_000_000);
    set(|s| s.pair = Some(code.clone()));
    Ok(code)
}

/// 사람 이름(표시 이름 → 실명 → 빈 값).
fn user_name(token: &str, user: &str) -> String {
    let v = api(token, "users.info", &[("user", user)]).unwrap_or_default();
    let p = &v["user"]["profile"];
    [&p["display_name"], &p["real_name"], &v["user"]["name"]].iter().find_map(|x| x.as_str().filter(|s| !s.is_empty())).unwrap_or("").to_string()
}

/// 봇이 들어가 있는 채널 목록 `[{id, name}]`(새 대화 창의 채널 고르기).
pub fn channels() -> Result<Value, String> {
    let tok = bot().ok_or("slack_off")?;
    let v = api(&tok, "users.conversations", &[("types", "public_channel,private_channel"), ("exclude_archived", "true"), ("limit", "200")]).map_err(|e| format!("{e:?}"))?;
    Ok(v["channels"].as_array().into_iter().flatten().map(|c| json!({ "id": c["id"], "name": c["name"] })).collect())
}

/// 슬랙 앱 매니페스트(권한·이벤트·Socket Mode 를 다 채움). 나중에 권한을 더하면 다시 설치해야 하므로 결재 버튼(3단계) 몫까지 넣는다.
/// 슬랙 봇 표시 이름으로 쓸 수 있는 글자인지(영문·숫자·공백·. - _, 80자까지).
pub fn bot_name_ok(s: &str) -> bool {
    s.len() <= 80 && s.chars().all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c))
}

/// `name` = 앱 이름, `bot` = 봇 이름(@멘션에 보이는 이름, 비면 앱 이름). 둘 다 비면 Meowffice.
/// 한 워크스페이스에 여러 사람이 각자 앱을 만들면 구별되게 사람마다 다른 이름을 쓴다.
fn manifest(name: &str, bot: &str) -> Value {
    let name = match name.trim() { "" => "Meowffice", n => n };
    // 슬랙 봇 표시 이름은 영문·숫자·공백·. - _ 만 된다(입력 칸도 거른다). 어긋나면(한글 앱 이름을 빌릴 때 등) Meowffice
    let bot = [bot.trim(), name].into_iter().find(|b| !b.is_empty() && bot_name_ok(b)).unwrap_or("Meowffice");
    json!({
        "display_information": { "name": name },
        "features": {
            "app_home": { "messages_tab_enabled": true, "messages_tab_read_only_enabled": false },
            "bot_user": { "display_name": bot, "always_online": true } // 소켓 모드 봇은 이걸 켜야 슬랙에 온라인으로 보인다
        },
        "oauth_config": { "scopes": { "bot": ["chat:write", "chat:write.customize", "im:history", "im:write", "app_mentions:read", "channels:history", "groups:history", "channels:read", "groups:read", "users:read", "files:read", "files:write"] } },
        "settings": {
            "event_subscriptions": { "bot_events": ["app_mention", "message.im", "message.channels", "message.groups"] },
            "interactivity": { "is_enabled": true },
            "org_deploy_enabled": false,
            "socket_mode_enabled": true,
            "token_rotation_enabled": false
        }
    })
}

/// JSON 값을 YAML 로(매니페스트에 나오는 꼴만: 맵·문자열 목록·참거짓·문자열).
fn yaml(v: &Value, pad: usize, out: &mut String) {
    for (k, x) in v.as_object().into_iter().flatten() {
        out.push_str(&format!("{:pad$}{k}:", ""));
        match x {
            Value::Object(_) => {
                out.push('\n');
                yaml(x, pad + 2, out);
            }
            Value::Array(a) => {
                out.push('\n');
                for i in a {
                    out.push_str(&format!("{:pad$}  - {}\n", "", i.as_str().unwrap_or("")));
                }
            }
            Value::String(s) => out.push_str(&format!(" {s}\n")),
            other => out.push_str(&format!(" {other}\n")),
        }
    }
}

/// 매니페스트 글: `json` 이면 JSON, 아니면 YAML(슬랙의 'Paste a manifest' 편집기는 둘 다 받는다).
pub fn manifest_text(json: bool, name: &str, bot: &str) -> String {
    if json {
        return serde_json::to_string_pretty(&manifest(name, bot)).unwrap_or_default();
    }
    let mut out = String::new();
    yaml(&manifest(name, bot), 0, &mut out);
    out
}

/// 열 주소: `create` = 매니페스트가 채워진 슬랙 앱 만들기, `tokens` = 내 슬랙 앱 목록(토큰 만드는 곳), 그 밖 = 그 세션(열쇠)의 스레드.
pub fn link_url(rt: &Arc<Runner>, what: &str, name: &str, bot: &str) -> Option<String> {
    match what {
        "create" => {
            let enc: String = manifest_text(false, name, bot).bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
            Some(format!("https://api.slack.com/apps?new_app=1&manifest_yaml={enc}"))
        }
        "tokens" => Some("https://api.slack.com/apps".into()),
        key => {
            let l = rt.sessions.lock().unwrap().get(key)?.slack.clone()?;
            let base = status().url;
            let thread = if l.thread_ts.is_empty() { String::new() } else { format!("/p{}", l.thread_ts.replace('.', "")) }; // 채널 모드는 채널로
            (base.starts_with("https://") && base.ends_with(".slack.com/")).then(|| format!("{base}archives/{}{thread}", l.channel))
        }
    }
}

// ── 세션 ↔ 스레드 ───────────────────────────────────────────────────────────

/// 세션에 슬랙 스레드를 열어 잇는다. `channel` 이 비면 주인과의 DM. 실패 코드: `slack_off`·`slack_no_owner`·`not_found`·슬랙 오류 코드.
pub fn link(rt: &Arc<Runner>, key: &str, channel: &str, name: &str) -> Result<(), String> {
    let tok = bot().ok_or("slack_off")?;
    let code = |e: ApiErr| match e {
        ApiErr::Other(c) => c,
        e => format!("{e:?}").to_lowercase(),
    };
    // 주인 확인 전에는 어디에도 잇지 않는다(결재·DM 이 주인 기준이라, 주인 없이 이으면 아무도 결재할 수 없는 대화가 된다)
    let owner = status().owner;
    log::debug!("슬랙 잇기: 채널 {} · 주인 정함 {}", !channel.is_empty(), !owner.is_empty());
    if owner.is_empty() {
        return Err("slack_no_owner".into());
    }
    // 채널 하나에 고양이 하나: 이미 그 채널에서 대화 중인 고양이가 있으면 막는다(둘이면 누가 받을지 헷갈린다)
    if !channel.is_empty() && rt.slack_find(channel, "").is_some_and(|k| k != key) {
        log::debug!("슬랙 잇기: 그 채널에 이미 다른 고양이 → 막음");
        return Err("slack_channel_taken".into());
    }
    // DM: 주인과의 DM 채널을 연다(이미 있으면 그 채널). 사용자 id 로 바로 올리면 돌아온 채널 id 로는 스레드를 읽고 쓸 수 없었다(실측)
    let target = if channel.is_empty() {
        api(&tok, "conversations.open", &[("users", &owner)]).map_err(code)?["channel"]["id"].as_str().unwrap_or("").to_string()
    } else {
        channel.to_string()
    };
    let (svc, folder) = {
        let g = rt.sessions.lock().unwrap();
        let s = g.get(key).ok_or("not_found")?;
        (s.service.provider(), crate::runner::project_of(&s.cwd)) // 폴더는 마지막 이름만(전체 경로에는 사용자 이름이 들어간다)
    };
    let name: String = name.trim().chars().take(40).collect();
    // 채널은 채널 모드(스레드에 묶이지 않음): 인사 글도 "멘션하거나 이 글에 답글" 로 안내
    let bot = format!("<@{}>", hub().st.lock().unwrap().bot_user);
    let text = if channel.is_empty() { i18n::tf("slack.post.hello", &[("name", &name), ("svc", svc), ("folder", &folder)]) } else { i18n::tf("slack.post.hello_ch", &[("name", &name), ("svc", svc), ("folder", &folder), ("bot", &bot)]) };
    let (channel, ts) = post(&tok, &target, "", &name, &text, false, "").map_err(code)?;
    log::debug!("슬랙 스레드 열림: DM {}", channel.starts_with('D'));
    if let Some(s) = rt.sessions.lock().unwrap().get_mut(key) {
        // 채널은 스레드에 묶지 않고 채널 본문에서 대화한다(멘션과 같은 채널 모드). DM 만 인사 글의 스레드
        let thread = if channel.starts_with('D') { ts.clone() } else { String::new() };
        s.slack = Some(Link { channel, thread_ts: thread, last_ts: ts, name, breed: String::new() });
    }
    rt.persist(key);
    Ok(())
}

/// 세션의 스레드 연결을 끊는다(스레드에 인사를 남긴다).
pub fn unlink(rt: &Arc<Runner>, key: &str) {
    if let Some(l) = rt.sessions.lock().unwrap().get_mut(key).and_then(|s| {
        s.slack_live = Live::default();
        s.slack.take()
    }) {
        bye(&l);
    }
    rt.persist(key);
}

/// 슬랙 쪽에서 사라졌거나 닿지 않는 연결을 끊는다(채널 삭제·보관, 봇이 빠짐, 스레드 삭제, 다른 워크스페이스·앱의 토큰).
/// 인사 글은 올리지 않는다(올릴 수 없다). 대화는 그대로 남고 데스크톱에서 이어서 쓸 수 있다.
fn drop_links(rt: &Arc<Runner>, why: &str, pick: impl Fn(&Link) -> bool) {
    let mut g = rt.sessions.lock().unwrap();
    let keys: Vec<String> = g.values().filter(|s| s.slack.as_ref().is_some_and(&pick)).map(|s| s.key.clone()).collect();
    for k in &keys {
        if let Some(s) = g.get_mut(k) {
            s.slack = None;
            s.slack_live = Live::default();
            rt.emit_in(s, AgentEvent::Notice { code: "slack_dropped".into() }); // 대화에 안내 한 줄 + 화면의 슬랙 표시를 바로 뺀다
        }
    }
    drop(g);
    for k in &keys {
        rt.persist(k);
    }
    let stored = rt.unlink_saved(&pick); // 지금 떠 있지 않고 보관함에만 있는 대화도(열거나 다시 연결할 때 옛 스레드로 이어지지 않게)
    if keys.is_empty() && stored == 0 {
        return; // 같은 채널로 줄에 남아 있던 글이 또 실패한 것 — 이미 끊었다
    }
    log::info!("슬랙 연동 자동 끊음: {} · 떠 있던 대화 {}개 · 보관함 {}개", why, keys.len(), stored);
}

/// 이 오류면 그 채널(스레드)은 다시 닿을 수 없다.
const GONE: &[&str] = &["channel_not_found", "not_in_channel", "thread_not_found", "is_archived"];

/// 소켓으로 온 메시지 이벤트: 주인 확인 코드면 주인을 정하고, 이 PC 세션의 스레드 답글이면 세션에 넣는다.
/// 이 PC 세션의 스레드가 아니면 버린다(다른 PC 의 세션일 수 있다 — 그 PC 가 `catch_up` 으로 읽는다).
fn inbound(rt: &Arc<Runner>, ev: &Value) {
    let s = |k: &str| ev[k].as_str().unwrap_or("");
    if s("channel_type") == "im" && ev["bot_id"].is_null() && status().pair.as_deref().is_some_and(|c| c == s("text").trim()) {
        let user = s("user").to_string();
        let saved = edit_config(|c| {
            c.slack_owner = user.clone();
            Ok(())
        });
        log::info!("슬랙 주인 확인: 저장 {}", saved.is_ok());
        if saved.is_ok() {
            let name = bot().map(|t| user_name(&t, &user)).unwrap_or_default();
            set(|st| {
                st.owner = user;
                st.owner_name = name;
                st.pair = None;
            });
            enqueue(Out::Say { channel: s("channel").into(), thread_ts: String::new(), name: String::new(), text: i18n::t("slack.post.paired").into(), md: false });
        }
        return;
    }
    let owner = status().owner;
    let bot = hub().st.lock().unwrap().bot_user.clone();
    let got = call(ev, &owner, &bot);
    log::debug!("슬랙 글 갈래: 이벤트 {} · DM {} · 스레드 답글 {} · 주인 정함 {} → {got:?}", s("type"), s("channel").starts_with('D'), !s("thread_ts").is_empty(), !owner.is_empty());
    match got {
        Call::Thread => {}
        Call::Dm | Call::Channel => return summon(rt, ev, &owner, got == Call::Dm),
        Call::NotOwner => return enqueue(Out::Say { channel: s("channel").into(), thread_ts: String::new(), name: String::new(), text: i18n::t("slack.post.dm_owner_only").into(), md: false }),
        Call::Ignore => return,
    }
    // 채널 대화(채널 모드)는 스레드에 묶이지 않는다: 봇 글에 단 답글도 그 채널 대화로 받는다(출근 인사에 답글을 다는 게 자연스럽다)
    let bot = hub().st.lock().unwrap().bot_user.clone();
    let to_bot = !bot.is_empty() && s("parent_user_id") == bot && !s("channel").starts_with('D');
    let found = rt.slack_find(s("channel"), s("thread_ts")).or_else(|| to_bot.then(|| rt.slack_find(s("channel"), "")).flatten());
    let Some(key) = found else {
        log::debug!("슬랙 글 버림: 이 PC 세션의 스레드가 아님");
        return;
    };
    push(rt, &key, ev, &owner);
}

/// 스레드 밖에서 고양이를 불렀다: DM 이면 새 대화를 만들어 그 글에 스레드를 달고, 채널 멘션이면 그 채널의 대화로(없으면 새로) 보낸다.
fn summon(rt: &Arc<Runner>, ev: &Value, owner: &str, dm: bool) {
    let channel = ev["channel"].as_str().unwrap_or("");
    let mut ev = ev.clone();
    let mut text = plain(ev["text"].as_str().unwrap_or(""));
    if !dm {
        text = strip_mention(&text, &hub().st.lock().unwrap().bot_user);
        let above = wants_history(&text);
        log::debug!("슬랙 멘션: 앞 대화 요청 {above}");
        if let Some(q) = above.then(|| history(channel, ev["ts"].as_str().unwrap_or(""))).flatten() {
            text = format!("{text}\n\n{q}");
        }
        ev["text"] = json!(text);
    }
    if text.is_empty() && !ev["files"].as_array().is_some_and(|f| !f.is_empty()) {
        log::debug!("슬랙 부르기: 빈 글 → 무시");
        return;
    }
    let found = if dm { None } else { rt.slack_find(channel, "") };
    log::debug!("슬랙 부르기: DM {dm} · 이 채널의 대화 있음 {} → {}", found.is_some(), if found.is_some() { "그 대화로" } else { "새 대화" });
    let key = match found {
        Some(k) => k,
        None => match hire(rt, &text, channel, if dm { ev["ts"].as_str().unwrap_or("") } else { "" }) {
            Ok(k) => k,
            Err(e) => {
                let text = i18n::tf("slack.post.failed", &[("reason", &e)]);
                enqueue(Out::Say { channel: channel.into(), thread_ts: if dm { ev["ts"].as_str().unwrap_or("").into() } else { String::new() }, name: String::new(), text, md: false });
                return;
            }
        },
    };
    push(rt, &key, &ev, owner);
}

/// 상시 고양이 설정(서비스·작업 폴더·승인 방식·이름)으로 새 대화를 만들고 슬랙에 잇는다(`thread_ts` 가 비면 채널 모드).
/// 상시 고양이가 없으면 최근 대화의 서비스·승인 방식으로 홈/Meowffice/slack 폴더에 일반 고양이를 만든다.
fn hire(rt: &Arc<Runner>, text: &str, channel: &str, thread_ts: &str) -> Result<String, String> {
    let mut cats: Vec<_> = rt.sessions.lock().unwrap().values().filter_map(|s| { let r = s.resident.as_ref()?; Some((s.started_at.clone(), r.name.clone(), s.service, s.cwd.to_string_lossy().into_owned(), s.mode, s.trusted, r.breed.clone())) }).collect();
    cats.sort_by(|a, b| a.0.cmp(&b.0)); // 고용한 순서
    let (name, service, cwd, mode, trusted, breed) = match pick(&cats.iter().map(|c| c.1.as_str()).collect::<Vec<_>>(), text) {
        Some(i) => {
            log::debug!("슬랙 부르기: 상시 고양이 {}명 중 {}번째", cats.len(), i + 1);
            let (_, name, service, cwd, mode, trusted, breed) = cats.swap_remove(i);
            (name, service, cwd, mode, trusted, breed)
        }
        // 상시 고양이가 없으면 일반 고양이를 새로 뽑아 답한다(사용자 결정). 서비스·승인 방식은 가장 최근 대화(없으면 Claude · 결재 받기).
        None => {
            // 서비스·승인 방식만 최근 대화를 따르고, 폴더는 늘 홈/Meowffice/slack — 문서·바탕화면 같은 macOS 보호 폴더는
            // 업데이트(임시 서명)마다 접근 허락 창이 다시 떠 첫 턴이 멈춘다(맥 실측)
            let recent = rt.sessions.lock().unwrap().values().filter(|s| s.resident.is_none() && s.job_of.is_none()).max_by(|a, b| a.last_at.cmp(&b.last_at)).map(|s| (s.service, s.mode));
            log::debug!("슬랙 부르기: 상시 고양이 없음 → 새 고양이(최근 대화 설정 {})", recent.is_some());
            let (service, mode) = recent.unwrap_or((crate::runner::Service::Claude, crate::runner::Mode::Ask));
            let dir = directories::BaseDirs::new().ok_or("no_folder")?.home_dir().join("Meowffice").join("slack");
            std::fs::create_dir_all(&dir).map_err(|_| "no_folder")?;
            let (cwd, trusted) = (dir.to_string_lossy().into_owned(), false);
            // 품종은 오늘 시각으로 고르고 이름은 그 품종 이름 — 사무실 창이 닫혀 있어도 슬랙 게시 이름과 사무실 고양이가 같게
            let (breed, label) = BREEDS[std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos() as usize) % BREEDS.len()];
            (i18n::t(label).to_string(), service, cwd, mode, trusted, breed.to_string())
        }
    };
    let key = rt.chat_new(service, &cwd, mode, true, false, None)?["key"].as_str().unwrap_or_default().to_string();
    if let Some(s) = rt.sessions.lock().unwrap().get_mut(&key) {
        s.trusted |= trusted; // 예약 임시 대화와 같은 규칙: 상시 고양이 대화의 신뢰를 물려받는다
        s.slack = Some(Link { channel: channel.into(), thread_ts: thread_ts.into(), last_ts: String::new(), name, breed }); // 슬랙 이름과 사무실 모습이 같은 고양이로
    }
    rt.persist(&key);
    Ok(key)
}

/// 상시 고양이 없이 부를 때 뽑는 품종(사무실 모델 키, 이름 문구 키). 대표(boss)는 빼고.
const BREEDS: &[(&str, &str)] = &[
    ("siamese", "cat.breed.siamese"),
    ("russian_blue", "cat.breed.russian_blue"),
    ("persian", "cat.breed.persian"),
    ("scottish_fold", "cat.breed.scottish_fold"),
    ("munchkin", "cat.breed.munchkin"),
    ("maine_coon", "cat.breed.maine_coon"),
    ("bengal", "cat.breed.bengal"),
    ("sphynx", "cat.breed.sphynx"),
    ("ragdoll", "cat.breed.ragdoll"),
    ("norwegian_forest", "cat.breed.norwegian_forest"),
    ("turkish_angora", "cat.breed.turkish_angora"),
    ("korean_cheese", "cat.breed.korean_cheese"),
    ("korean_tabby", "cat.breed.korean_tabby"),
    ("korean_calico", "cat.breed.korean_calico"),
    ("korean_tuxedo", "cat.breed.korean_tuxedo"),
    ("american_shorthair", "cat.breed.american_shorthair"),
];

/// 채널의 앞 대화(최근 30개, 봇 글 제외)를 인용 블록으로. `before` 보다 앞 글만.
fn history(channel: &str, before: &str) -> Option<String> {
    let tok = bot()?;
    let v = api(&tok, "conversations.history", &[("channel", channel), ("latest", before), ("limit", "30")]).ok()?;
    let mut names: HashMap<String, String> = HashMap::new();
    let lines: Vec<(String, String)> = v["messages"]
        .as_array()?
        .iter()
        .rev()
        .filter(|m| m["bot_id"].is_null() && matches!(m["subtype"].as_str().unwrap_or(""), "" | "file_share"))
        .map(|m| {
            let user = m["user"].as_str().unwrap_or("").to_string();
            let who = names.entry(user.clone()).or_insert_with(|| user_name(&tok, &user)).clone();
            (who, plain(m["text"].as_str().unwrap_or("")))
        })
        .collect();
    log::debug!("슬랙 앞 대화 읽음: {}개", lines.len());
    (!lines.is_empty()).then(|| quote(&lines))
}

/// 첨부 파일을 작업 폴더의 `slack-files/` 에 받고, 글 끝에 받은 파일 줄을 붙인 이벤트를 돌려준다. 받지 않을 글이면 그대로.
/// 실패하면 대화에 안내 한 줄(글 본문은 그대로 넘긴다).
fn attach(rt: &Arc<Runner>, key: &str, ev: &Value, owner: &str) -> Value {
    let files = ev["files"].as_array().cloned().unwrap_or_default();
    let target = {
        let g = rt.sessions.lock().unwrap();
        g.get(key).and_then(|s| Some((s.cwd.clone(), s.slack.clone().filter(|l| accept(ev, l, owner).is_some())?)))
    };
    let (Some((cwd, l)), Some(tok), false) = (target, bot(), files.is_empty()) else { return ev.clone() };
    let (mut paths, mut bytes, mut fails) = (Vec::new(), 0u64, Vec::new());
    for f in &files {
        match download(&tok, f, &cwd.join("slack-files")) {
            Ok((p, n)) => {
                paths.push(p);
                bytes += n;
            }
            Err(e) => fails.push(e),
        }
    }
    log::debug!("슬랙 첨부: {}개 중 {}개 받음, {}바이트, 실패 {fails:?}", files.len(), paths.len(), bytes);
    if !fails.is_empty() {
        say(&l, i18n::t(if fails.contains(&"no_scope") { "slack.post.file_scope" } else { "slack.post.file_failed" }).into());
    }
    let mut ev = ev.clone();
    ev["text"] = json!(format!("{}{}", ev["text"].as_str().unwrap_or(""), attach_lines(&paths)));
    ev
}

/// 파일을 주고받는 HTTP(큰 본문이라 제한 시간이 길다).
fn file_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(120)))
            .http_status_as_error(false)
            .redirect_auth_headers(ureq::config::RedirectAuthHeaders::SameHost)
            .build()
            .into()
    })
}

/// 파일 하나를 올려 둔다(새 업로드 API 의 앞 두 단계: 주소 받기 → 바이트 보내기). 반환: (파일 id, 바이트). 게시는 `upload` 가 한 번에.
fn put(tok: &str, p: &Path) -> Result<(String, u64), ApiErr> {
    let len = std::fs::metadata(p).map_err(|_| ApiErr::Other("read".into()))?.len();
    if len > FILE_MAX {
        return Err(ApiErr::Other("too_big".into()));
    }
    let body = std::fs::read(p).map_err(|_| ApiErr::Other("read".into()))?;
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let v = api(tok, "files.getUploadURLExternal", &[("filename", &name), ("length", &body.len().to_string())])?;
    let (Some(url), Some(id)) = (v["upload_url"].as_str().filter(|u| u.starts_with("https://")), v["file_id"].as_str()) else { return Err(ApiErr::Other("no_url".into())) };
    match file_agent().post(url).send(&body[..]) {
        Ok(r) if r.status().is_success() => Ok((id.to_string(), body.len() as u64)),
        Ok(r) => Err(ApiErr::Other(format!("http_{}", r.status().as_u16()))),
        Err(_) => Err(ApiErr::Net),
    }
}

/// 턴 동안 만든 파일을 그 스레드(채널 모드면 채널 본문)에 한 글로 올린다. 네트워크·인증·한도 오류는 그대로 돌려 보내기 스레드가 다시 하게 한다
/// (게시는 마지막 한 번이라 다시 해도 두 번 올라가지 않는다). 그 밖의 실패는 안내 한 줄(권한 없음은 따로)만 남기고 끝낸다.
fn upload(tok: &str, channel: &str, thread_ts: &str, name: &str, dir: &Path, since: SystemTime) -> Result<(), ApiErr> {
    let (files, more) = new_files(dir, since);
    if files.is_empty() {
        return Ok(());
    }
    let (mut ids, mut bytes, mut fails) = (Vec::new(), 0, Vec::new());
    for p in &files {
        match put(tok, p) {
            Ok((id, n)) => {
                ids.push(json!({ "id": id, "title": p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default() }));
                bytes += n;
            }
            Err(ApiErr::Other(e)) => {
                let stop = e == "missing_scope";
                fails.push(e);
                if stop {
                    break;
                }
            }
            Err(e) => return Err(e),
        }
    }
    if !ids.is_empty() {
        let (list, more_line) = (Value::Array(ids.clone()).to_string(), i18n::tf("slack.post.upload_more", &[("n", &more.to_string())]));
        let mut form = vec![("files", list.as_str()), ("channel_id", channel)];
        if !thread_ts.is_empty() {
            form.push(("thread_ts", thread_ts));
        }
        if more > 0 {
            form.push(("initial_comment", &more_line));
        }
        match api(tok, "files.completeUploadExternal", &form) {
            Err(ApiErr::Other(e)) => fails.push(e),
            r => r.map(|_| ())?,
        }
    }
    log::debug!("슬랙 만든 파일 올리기: {}개 골라 {}개 올림, {bytes}바이트, 더 있음 {more}, 실패 {fails:?}", files.len(), ids.len());
    if !fails.is_empty() {
        let key = if fails.iter().any(|e| e == "missing_scope") { "slack.post.upload_scope" } else { "slack.post.upload_failed" };
        let _ = post(tok, channel, thread_ts, name, i18n::t(key), false, "");
    }
    Ok(())
}

/// 파일 하나를 봇 토큰으로 내려받아 `dir` 에 쓴다. 반환: (작업 폴더 기준 상대 경로, 바이트). 실패 코드: `no_scope`·`too_big`·`no_url`·`http`·`net`·`write`.
fn download(tok: &str, f: &Value, dir: &std::path::Path) -> Result<(String, u64), &'static str> {
    let agent = file_agent();
    let url = f["url_private_download"].as_str().filter(|u| u.starts_with("https://")).ok_or("no_url")?;
    if f["size"].as_u64().unwrap_or(0) > FILE_MAX {
        return Err("too_big");
    }
    let mut r = agent.get(url).header("Authorization", format!("Bearer {tok}")).call().map_err(|_| "net")?;
    // 권한(files:read)이 없으면 403 이나 로그인 HTML 이 온다
    let html = r.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("text/html"));
    match r.status().as_u16() {
        401 | 403 => return Err("no_scope"),
        200..=299 if html => return Err("no_scope"),
        200..=299 => {}
        _ => return Err("http"),
    }
    let body = r.body_mut().with_config().limit(FILE_MAX).read_to_vec().map_err(|e| if matches!(e, ureq::Error::BodyExceedsLimit(_)) { "too_big" } else { "net" })?;
    let name = format!("{}_{}", chrono::Local::now().format("%Y%m%d-%H%M%S"), safe_name(f["name"].as_str().unwrap_or("")));
    std::fs::create_dir_all(dir).and_then(|_| std::fs::write(dir.join(&name), &body)).map_err(|_| "write")?;
    Ok((format!("slack-files/{name}"), body.len() as u64))
}

/// 이 PC 대화로 온 글 하나를 대기 줄에 넣는다(질문형 결재가 떠 있으면 그 답으로). 첨부 파일은 먼저 받아 글 끝에 붙인다.
fn push(rt: &Arc<Runner>, key: &str, ev: &Value, owner: &str) {
    let s = |k: &str| ev[k].as_str().unwrap_or("");
    let key = key.to_string();
    if rt.ensure_session(&key).is_err() {
        return;
    }
    let ev = &attach(rt, &key, ev, owner);
    let owner = owner.to_string();
    // 질문형 결재가 떠 있으면 주인의 답글이 그 질문의 '기타' 답이 된다(결재는 주인만). 그 사이 닫혔으면 보통 글로 받는다
    let ask = {
        let g = rt.sessions.lock().unwrap();
        g.get(&key).and_then(|ses| Some((ses.slack_live.ask.clone()?, accept(ev, ses.slack.as_ref()?, &owner)?)))
    };
    if let Some((id, (ts, text))) = ask.filter(|(_, (_, t))| !t.is_empty() && !owner.is_empty() && s("user") == owner) {
        let ok = decide(&id, true, Some(&text));
        log::debug!("슬랙 답글 → 질문 결재 {id} 의 답: 전달 {ok}");
        if ok {
            if let Some(l) = rt.sessions.lock().unwrap().get_mut(&key).and_then(|ses| ses.slack.as_mut()) {
                if newer(&ts, &l.last_ts) {
                    l.last_ts = ts;
                }
            }
            rt.persist(&key);
            return;
        }
    }
    {
        let mut g = rt.sessions.lock().unwrap();
        let Some(ses) = g.get_mut(&key) else { return };
        let Some(l) = ses.slack.clone() else { return };
        let v = &mut ses.slack_live;
        // 파일만 있던 글은 받은 파일이 없으면 빈 글로 남는다
        let got = accept(ev, &l, &owner).filter(|(ts, text)| !text.is_empty() && !v.queue.iter().chain(&v.missed).any(|q| q.0 == *ts));
        let Some(msg) = got else {
            log::debug!("슬랙 글 버림: 봇 글·수정·중복·권한 없음·빈 글 중 하나");
            return;
        };
        if is_guest(ev, &owner) {
            v.guest = true; // 이 글이 들어간 턴은 전역 자동 수락 없이 주인에게 묻는다
        }
        log::debug!("슬랙 글 받음: {}자, 대화 상태 {:?}, 줄 {}", msg.1.chars().count(), ses.state, v.queue.len());
        if v.queue.len() >= QUEUE_MAX {
            say(&l, i18n::t("slack.post.full").into());
            return;
        }
        // 밀린 글을 아직 안 고른 채 새 글이 왔으면 함께 이어서 처리한다(지금 스레드에 사람이 있다 — 새 글만 넣으면 last_ts 가 밀린 글을 지나쳐 말없이 사라진다)
        let missed = std::mem::take(&mut v.missed);
        v.queue.extend(missed);
        v.queue.push(msg);
        if ses.state.is_active() && !v.wait_said {
            v.wait_said = true;
            say(&l, i18n::t("slack.post.wait").into());
        }
    }
    drain(rt, &key);
}

/// 떠 있는 결재 하나의 내용(결재 글을 만들 때).
pub fn permit(id: &str) -> Option<Permit> {
    hub().app.get()?.state::<crate::AppState>().permits.lock().unwrap().visible().into_iter().find(|p| p.id == id)
}

/// 결재에 답한다(카드의 `answer_permit` 과 같은 길 — 대기 쪽이 깨어나 카드도 닫힌다). `reply` 가 있으면 질문마다 그 글을 '기타' 답으로.
/// 이미 끝난 결재면 false.
fn decide(id: &str, allow: bool, reply: Option<&str>) -> bool {
    let Some(app) = hub().app.get() else { return false };
    let answers = reply.and_then(|r| {
        let p = permit(id)?;
        Some(Value::Object(p.questions.as_array()?.iter().filter_map(|q| q["question"].as_str()).map(|q| (q.to_string(), json!(r))).collect()))
    });
    app.state::<crate::AppState>().permits.lock().unwrap().answer(id, allow, answers)
}

/// 소켓으로 온 결재 버튼 누름(`block_actions`). ack 는 이미 했다.
fn action(rt: &Arc<Runner>, p: &Value) {
    let channel = p["channel"]["id"].as_str().unwrap_or("");
    let thread = p["message"]["thread_ts"].as_str().unwrap_or("");
    let ours = rt.slack_find(channel, thread).is_some();
    let owner = status().owner;
    let whisper = |key: &'static str| enqueue(Out::Whisper { channel: channel.into(), thread_ts: thread.into(), user: p["user"]["id"].as_str().unwrap_or("").into(), text: i18n::t(key).into() });
    let got = press(p, ours, &owner);
    log::debug!("슬랙 결재 버튼: 이 PC 스레드 {ours}, 주인 정함 {} → {got:?}", !owner.is_empty());
    match got {
        Press::Ignore => {}
        Press::NotOwner => whisper("slack.post.owner_only"),
        Press::Stale => whisper("slack.post.stale"),
        Press::Answer(id, allow) => {
            let ok = decide(id, allow, None);
            log::info!("권한 요청 {id}: 슬랙에서 {} ({})", if allow { "수락" } else { "거절" }, if ok { "전달됨" } else { "이미 끝난 요청" });
            if !ok {
                whisper("slack.post.stale");
            }
        }
    }
}

/// 대기 줄의 글을 한 턴으로 묶어 세션에 넣는다(대화가 쉬고 있을 때만). 턴이 끝날 때와 5초마다 다시 부른다.
/// 넣는 데 성공해야 `last_ts` 를 올린다 — 그 전에 앱이 꺼지면 다음에 `catch_up` 이 다시 읽는다.
pub fn drain(rt: &Arc<Runner>, key: &str) {
    let (l, batch) = {
        let mut g = rt.sessions.lock().unwrap();
        let Some(s) = g.get_mut(key) else { return };
        let Some(l) = s.slack.clone() else { return };
        if s.state.is_active() || s.slack_live.queue.is_empty() {
            return;
        }
        let batch = std::mem::take(&mut s.slack_live.queue);
        s.slack_live.guest_send = std::mem::take(&mut s.slack_live.guest);
        s.slack_live.echo =Some(batch.iter().map(|m| m.1.as_str()).collect::<Vec<_>>().join("\n"));
        (l, batch)
    };
    let text = batch.iter().map(|m| m.1.as_str()).collect::<Vec<_>>().join("\n");
    let r = rt.chat_send(key, &text);
    log::debug!("슬랙 글 {}개를 세션에 넣음: {}", batch.len(), r.as_ref().err().map_or("성공", |e| e.as_str()));
    let mut g = rt.sessions.lock().unwrap();
    let Some(s) = g.get_mut(key) else { return };
    match r.as_ref().err().map(|e| e.as_str()) {
        // 동시 답변 상한: 줄에 되돌려 두고 자리가 나면 다시 보낸다
        Some("busy_limit") => {
            s.slack_live.echo = None;
            s.slack_live.guest |= std::mem::take(&mut s.slack_live.guest_send);
            s.slack_live.queue.splice(0..0, batch);
            if !s.slack_live.wait_said {
                s.slack_live.wait_said = true;
                say(&l, i18n::t("slack.post.queued").into());
            }
            return;
        }
        Some(e) => {
            s.slack_live.echo = None;
            s.slack_live.guest_send = false;
            say(&l, if e == "view_only" { i18n::t("slack.post.view_only").into() } else { i18n::tf("slack.post.failed", &[("reason", e)]) });
        }
        None => {}
    }
    // 밀린 글을 나중에 이어서 처리해도 last_ts 는 앞으로만 간다(되돌아가면 이미 넣은 글을 다시 읽는다)
    if let (Some(link), Some(last)) = (s.slack.as_mut(), batch.last()) {
        if newer(&last.0, &link.last_ts) {
            link.last_ts = last.0.clone();
        }
    }
    drop(g);
    rt.persist(key);
}

/// 스레드에서 아직 세션에 넣지 않은 글을 읽어 온다(앱 시작·재연결·대화를 열 때). 자동으로 실행하지 않고
/// `missed` 에 두어 화면이 [이어서 처리]를 묻게 한다(`resume`). 앱이 꺼져 있던 동안의 글과 다른 PC 로 간 글이 같은 길로 온다.
pub fn catch_up(rt: &Arc<Runner>, key: &str) {
    let Some(tok) = bot() else { return };
    let l = {
        let mut g = rt.sessions.lock().unwrap();
        let Some(s) = g.get_mut(key) else { return };
        let Some(l) = s.slack.clone() else { return };
        // 채널 모드는 스레드가 없다 — 늦은 멘션은 놓쳐도 된다(사용자 결정)
        if l.thread_ts.is_empty() || s.slack_live.checked.is_some_and(|t| t.elapsed() < Duration::from_secs(20)) {
            return;
        }
        s.slack_live.checked = Some(Instant::now());
        l
    };
    let oldest = if l.last_ts.is_empty() { &l.thread_ts } else { &l.last_ts };
    let r = api(&tok, "conversations.replies", &[("channel", &l.channel), ("ts", &l.thread_ts), ("oldest", oldest), ("limit", "100")]);
    let x = match r {
        Ok(x) => x,
        // 스레드·채널이 사라졌으면 연동을 끊는다(대화는 남는다)
        Err(ApiErr::Other(code)) if GONE.contains(&code.as_str()) => return drop_links(rt, &code, |x| x.channel == l.channel && x.thread_ts == l.thread_ts),
        Err(_) => return,
    };
    let owner = status().owner;
    let mut g = rt.sessions.lock().unwrap();
    let Some(s) = g.get_mut(key) else { return };
    let Some(l) = s.slack.clone() else { return }; // 읽는 사이 실시간으로 받은 글이 있으면 last_ts 가 올라가 있다
    let v = &mut s.slack_live;
    // 파일은 실시간으로 받은 글만 내려받는다 — 여기서는 글만(파일만 있던 글은 뺀다)
    let msgs: Vec<&Value> = x["messages"].as_array().into_iter().flatten().filter(|m| accept(m, &l, &owner).is_some_and(|a| !a.1.is_empty())).collect();
    v.guest |= msgs.iter().any(|m| is_guest(m, &owner));
    let found: Vec<_> = msgs.into_iter().filter_map(|m| accept(m, &l, &owner)).filter(|m| !v.queue.iter().any(|q| q.0 == m.0)).collect();
    let lost = false;
    log::debug!("슬랙 밀린 글 확인: {}개, 스레드 닿음 {}", found.len(), !lost);
    if found == v.missed && lost == v.lost {
        return;
    }
    let more = found.len() > v.missed.len();
    v.missed = found;
    v.lost = lost;
    if more {
        say(&l, i18n::tf("slack.post.missed", &[("n", &v.missed.len().to_string())]));
    }
    rt.emit_in(s, AgentEvent::Notice { code: "slack_thread".into() });
}

/// 밀린 글을 이어서 처리하거나(`go`) 무시한다.
pub fn resume(rt: &Arc<Runner>, key: &str, go: bool) {
    {
        let mut g = rt.sessions.lock().unwrap();
        let Some(s) = g.get_mut(key) else { return };
        let missed = std::mem::take(&mut s.slack_live.missed);
        log::debug!("슬랙 밀린 글 {}개: {}", missed.len(), if go { "이어서 처리" } else { "무시" });
        if go {
            s.slack_live.queue.splice(0..0, missed);
        } else if let (Some(l), Some(last)) = (s.slack.as_mut(), missed.last()) {
            if newer(&last.0, &l.last_ts) {
                l.last_ts = last.0.clone();
            }
        }
    }
    rt.persist(key);
    drain(rt, key);
}

// ── Tauri 명령 ──────────────────────────────────────────────────────────────

fn rt(app: &AppHandle) -> Arc<Runner> {
    app.state::<crate::AppState>().runner.clone()
}

/// 네트워크를 부르는 일은 화면을 막지 않게 따로 돌린다.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// 연결 사정(설정 › 연동 › Slack, 새 대화 창, 상태 바). 바뀔 때마다 `slack` 이벤트로도 온다.
#[tauri::command]
pub fn slack_status() -> Status {
    status()
}

/// 토큰 두 개를 확인하고 저장한 뒤 연결한다.
#[tauri::command]
pub async fn slack_save_tokens(a: String, b: String) -> Result<(), String> {
    blocking(move || save_tokens(&a, &b)).await
}

/// 연결을 끊고 토큰을 지운다(화면이 먼저 확인을 받는다).
#[tauri::command]
pub fn slack_disconnect() -> Result<(), String> {
    disconnect()
}

/// 개발 빌드: 이번 실행에서 연결한다.
#[tauri::command]
pub fn slack_connect() {
    connect()
}

/// 주인 확인 코드를 새로 만든다.
#[tauri::command]
pub fn slack_pair() -> Result<String, String> {
    pair()
}

/// 봇이 들어가 있는 채널 목록.
#[tauri::command]
pub async fn slack_channels() -> Result<Value, String> {
    blocking(channels).await
}

/// 매니페스트 글(복사용).
#[tauri::command]
pub fn slack_manifest(json: bool, name: Option<String>, bot: Option<String>) -> String {
    manifest_text(json, name.as_deref().unwrap_or(""), bot.as_deref().unwrap_or(""))
}

/// 브라우저로 연다: `create`(슬랙 앱 만들기)·`tokens`(내 슬랙 앱)·세션 열쇠(그 스레드). 주소는 여기서만 만든다.
#[tauri::command]
pub fn slack_open(app: AppHandle, what: String, name: Option<String>, bot: Option<String>) -> Result<(), String> {
    crate::open_link(&link_url(&rt(&app), &what, name.as_deref().unwrap_or(""), bot.as_deref().unwrap_or("")).ok_or("not_found")?)
}

/// 대화에 슬랙 스레드를 열어 잇는다(`channel` 이 비면 주인과의 DM, `name` = 게시 이름에 쓸 고양이 이름).
#[tauri::command]
pub async fn chat_slack_link(app: AppHandle, key: String, channel: String, name: String) -> Result<(), String> {
    let rt = rt(&app);
    blocking(move || link(&rt, &key, &channel, &name)).await
}


/// 대화의 슬랙 연동을 끊는다.
#[tauri::command]
pub fn chat_slack_unlink(app: AppHandle, key: String) {
    unlink(&rt(&app), &key)
}

/// 밀린 슬랙 글: 이어서 처리(`go`)하거나 무시한다.
#[tauri::command]
pub fn chat_slack_resume(app: AppHandle, key: String, go: bool) {
    resume(&rt(&app), &key, go)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{ErrCode, ToolKind};

    fn link() -> Link {
        Link { channel: "D1".into(), thread_ts: "100.000100".into(), last_ts: "100.000100".into(), name: "나비".into(), breed: String::new() }
    }

    /// 5.1 표: 연결 상태 전이.
    #[test]
    fn conn_table() {
        use Conn::*;
        use ConnEv as E;
        let run = |evs: &[ConnEv]| {
            let mut sm = ConnSm::default();
            evs.iter().for_each(|e| sm.on(*e));
            sm
        };
        assert_eq!(run(&[E::Hello, E::NetErr, E::WaitDone]).state, Off, "꺼진 동안의 사건은 무시");
        assert_eq!(run(&[E::Start]).state, Connecting);
        assert_eq!(run(&[E::Start, E::Hello]).state, Online);
        // 재연결 대기는 1초부터 2배씩, 최대 60초
        let mut sm = run(&[E::Start, E::NetErr]);
        assert_eq!((sm.state, sm.wait), (Waiting, 1));
        for want in [2, 4, 8, 16, 32, 60, 60] {
            sm.on(E::WaitDone);
            assert_eq!(sm.state, Connecting);
            sm.on(E::NetErr);
            assert_eq!(sm.wait, want);
        }
        // 연결되면 대기 시간이 처음으로 돌아간다
        sm.on(E::WaitDone);
        sm.on(E::Hello);
        sm.on(E::NetErr);
        assert_eq!((sm.state, sm.wait), (Waiting, 1));
        // 갱신 요청은 대기 없이 바로, Socket Mode 꺼짐은 바로 묻는다
        assert_eq!(run(&[E::Start, E::Hello, E::Refresh]).state, Connecting);
        assert_eq!(run(&[E::Start, E::Hello, E::LinkDisabled]).state, AuthFailed);
        // 인증 오류는 3번 이어져야 묻는다. 그 사이 한 번이라도 연결되면 다시 센다
        assert_eq!(run(&[E::Start, E::AuthErr, E::WaitDone, E::AuthErr]).state, Waiting);
        assert_eq!(run(&[E::Start, E::AuthErr, E::WaitDone, E::AuthErr, E::WaitDone, E::AuthErr]).state, AuthFailed);
        assert_eq!(run(&[E::Start, E::AuthErr, E::WaitDone, E::AuthErr, E::WaitDone, E::Hello, E::Refresh, E::AuthErr]).state, Waiting);
        // 인증 실패에서는 토큰을 다시 저장해야(Stop → Start) 움직인다
        assert_eq!(run(&[E::Start, E::Hello, E::LinkDisabled, E::WaitDone, E::Hello]).state, AuthFailed);
        assert_eq!(run(&[E::Start, E::Hello, E::LinkDisabled, E::Stop, E::Start]), ConnSm { state: Connecting, wait: 0, auth_fails: 0 });
        assert_eq!(run(&[E::Start, E::Hello, E::Stop]).state, Off);
    }

    /// 5.5: 한 턴의 이벤트 열 → 슬랙 글. 중간 글·도구는 상태 메시지에 접히고 마지막 답만 새 글.
    #[test]
    fn turn_events_to_posts() {
        i18n::set(i18n::Lang::Ko);
        let (l, mut v, t0) = (link(), Live::default(), Instant::now());
        let at = |s: u64| t0 + Duration::from_secs(s);
        let tool = AgentEvent::ToolStart { item: "i".into(), kind: ToolKind::Command, title: "npm test".into(), detail: "비밀 경로".into() };
        let kinds = |o: &[Out]| o.iter().map(|x| match x { Out::Say { md, .. } => if *md { "answer" } else { "say" }, Out::Status { step, .. } => match step { Step::First => "first", Step::Mid => "mid", Step::Last => "last" }, _ => "other" }).collect::<Vec<_>>();

        // 데스크톱에서 친 글: 스레드에 따라 올리고 상태 메시지를 새로 올린다
        let o = outs(&l, &mut v, &AgentEvent::UserMessage { id: "u1".into(), text: "빌드해 줘".into() }, at(0));
        assert_eq!(kinds(&o), ["say", "first"]);
        assert!(matches!(&o[0], Out::Say { text, name, thread_ts, .. } if text.contains("빌드해 줘") && name == "나비" && thread_ts == "100.000100"));
        assert!(outs(&l, &mut v, &AgentEvent::TurnStart { turn: "t1".into() }, at(0)).is_empty());
        assert!(outs(&l, &mut v, &AgentEvent::Delta { item: "a".into(), text: "조각".into() }, at(1)).is_empty());
        // 상태 메시지는 3초에 한 번만 고친다. 도구 제목·상세는 올리지 않는다(개수만)
        assert!(outs(&l, &mut v, &tool, at(1)).is_empty());
        let o = outs(&l, &mut v, &tool, at(4));
        assert_eq!(kinds(&o), ["mid"]);
        assert!(matches!(&o[0], Out::Status { text, .. } if text.contains('2') && !text.contains("npm") && !text.contains("비밀")));
        assert!(outs(&l, &mut v, &AgentEvent::Message { item: "a".into(), text: "이제 빌드를 보겠습니다".into() }, at(5)).is_empty());
        assert_eq!(kinds(&outs(&l, &mut v, &AgentEvent::Approval { permit: "p1".into(), question: false }, at(5))), ["mid"]);
        assert_eq!(kinds(&outs(&l, &mut v, &AgentEvent::ApprovalDone { permit: "p1".into() }, at(6))), ["mid"]);
        outs(&l, &mut v, &AgentEvent::Message { item: "b".into(), text: "끝났어요".into() }, at(130));
        let o = outs(&l, &mut v, &AgentEvent::TurnEnd { turn: "t1".into(), outcome: Outcome::Done, error: None }, at(130));
        assert_eq!(kinds(&o), ["last", "answer"]);
        assert!(matches!(&o[0], Out::Status { text, .. } if text.contains("2:10")));
        assert!(matches!(&o[1], Out::Say { text, .. } if text == "끝났어요"));

        // 슬랙에서 받은 글은 스레드에 다시 올리지 않는다
        v.echo = Some("슬랙에서 온 글".into());
        assert_eq!(kinds(&outs(&l, &mut v, &AgentEvent::UserMessage { id: "u2".into(), text: "슬랙에서 온 글".into() }, at(200))), ["first"]);
        // 실패·중단: 답 없이 상태 메시지만 마감
        let o = outs(&l, &mut v, &AgentEvent::TurnEnd { turn: "t2".into(), outcome: Outcome::Failed, error: Some(ErrCode::Auth) }, at(201));
        assert!(matches!(&o[..], [Out::Status { text, step: Step::Last, .. }] if text.contains("auth")));
        outs(&l, &mut v, &AgentEvent::UserMessage { id: "u3".into(), text: "다시".into() }, at(300));
        outs(&l, &mut v, &AgentEvent::Message { item: "c".into(), text: "하다 만 글".into() }, at(301));
        assert_eq!(kinds(&outs(&l, &mut v, &AgentEvent::TurnEnd { turn: "t3".into(), outcome: Outcome::Interrupted, error: None }, at(302))), ["last"]);
    }

    #[test]
    fn long_answer_is_split() {
        let text = format!("{}\n{}", "가".repeat(9_000), "나".repeat(21_000));
        let c = chunks(&text, CHUNK);
        assert_eq!(c.len(), 3);
        assert!(c.iter().all(|x| x.chars().count() <= CHUNK));
        assert_eq!(c[0], format!("{}\n", "가".repeat(9_000)), "되도록 줄바꿈에서 나눈다");
        assert_eq!(c.concat(), text);
        assert!(chunks("", CHUNK).is_empty());
    }

    /// 5.3: 들어온 글 고정 자료별 결과.
    #[test]
    fn inbound_filter() {
        let l = link();
        let msg = |extra: Value| {
            let mut m = json!({ "type": "message", "user": "U1", "text": "안녕 &lt;b&gt; &amp; 끝", "ts": "100.000200", "thread_ts": "100.000100", "channel": "D1" });
            m.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            m
        };
        assert_eq!(accept(&msg(json!({})), &l, "U1"), Some(("100.000200".into(), "안녕 <b> & 끝".into())));
        assert_eq!(accept(&msg(json!({ "bot_id": "B1" })), &l, "U1"), None, "봇 글(자기 글 포함)");
        assert_eq!(accept(&msg(json!({ "subtype": "message_changed" })), &l, "U1"), None, "수정");
        assert!(accept(&msg(json!({ "subtype": "file_share" })), &l, "U1").is_some(), "파일 첨부는 글만 받는다");
        assert_eq!(accept(&msg(json!({ "user": "U2" })), &l, "U1"), None, "DM 은 주인만");
        assert_eq!(accept(&msg(json!({})), &l, ""), None, "주인을 아직 안 정함");
        assert_eq!(accept(&msg(json!({ "ts": "100.000100" })), &l, "U1"), None, "같은 이벤트 두 번(이미 처리한 ts)");
        assert_eq!(accept(&msg(json!({ "ts": "99.999999" })), &l, "U1"), None, "더 오래된 글");
        assert_eq!(accept(&msg(json!({ "text": "  " })), &l, "U1"), None, "빈 글");
        assert_eq!(accept(&msg(json!({ "text": "", "subtype": "file_share", "files": [{ "id": "F1" }] })), &l, "U1"), Some(("100.000200".into(), String::new())), "파일만 있는 글");
        // DM 으로 부른 대화: 첫 글(사람 글)도 받는다
        let dm = Link { thread_ts: "100.000200".into(), last_ts: String::new(), ..link() };
        assert!(accept(&msg(json!({})), &dm, "U1").is_some());
        // 채널 스레드는 채널 사람 누구나
        let ch = Link { channel: "C1".into(), ..link() };
        assert!(accept(&msg(json!({ "user": "U2" })), &ch, "U1").is_some());
        // ts 는 숫자로 비교한다(자릿수가 달라도)
        assert!(newer("1000.000001", "999.999999") && !newer("100.000100", "100.000100") && newer("1.1", ""));
    }

    /// 스레드 밖 부르기: DM 새 글(주인만)·채널 멘션만, 채널 일반 글·봇 글·스레드 안 멘션은 무시.
    #[test]
    fn summon_calls() {
        let ev = |v: Value| call(&v, "U1", "B9");
        assert_eq!(ev(json!({ "type": "message", "channel": "D1", "user": "U1", "text": "빌드" })), Call::Dm);
        assert_eq!(ev(json!({ "type": "message", "channel": "D1", "user": "U2", "text": "빌드" })), Call::NotOwner);
        assert_eq!(call(&json!({ "type": "message", "channel": "D1", "user": "U1" }), "", "B9"), Call::NotOwner, "주인을 아직 안 정함");
        assert_eq!(ev(json!({ "type": "message", "channel": "D1", "bot_id": "B1" })), Call::Ignore, "봇 자신의 DM 글");
        assert_eq!(ev(json!({ "type": "message", "channel": "D1", "user": "U1", "subtype": "message_changed" })), Call::Ignore);
        assert_eq!(ev(json!({ "type": "message", "channel": "D1", "user": "U1", "subtype": "file_share" })), Call::Dm);
        assert_eq!(ev(json!({ "type": "message", "channel": "C1", "user": "U2" })), Call::Ignore, "채널 일반 글(멘션 글의 message 이벤트 포함)");
        assert_eq!(ev(json!({ "type": "message", "channel": "C1", "user": "U2", "text": "<@B9> 안녕" })), Call::Channel, "채널 멘션은 누구나");
        assert_eq!(ev(json!({ "type": "message", "channel": "C1", "user": "U2", "text": "<@U3> 안녕" })), Call::Ignore, "다른 사람 멘션");
        assert_eq!(ev(json!({ "type": "app_mention", "channel": "C1", "user": "U2", "text": "<@B9> 안녕" })), Call::Ignore, "같은 글이 app_mention 으로도 옴 — 한 번만");
        assert_eq!(ev(json!({ "type": "message", "channel": "C1", "user": "U2", "text": "<@B9> 안녕", "thread_ts": "1.1" })), Call::Thread, "스레드 안 멘션은 스레드 답글로");
        assert_eq!(call(&json!({ "type": "message", "channel": "C1", "user": "U2", "text": "<@B9> 안녕" }), "U1", ""), Call::Ignore, "봇 id 를 아직 모름");
        assert_eq!(call(&json!({ "type": "message", "channel": "C1", "user": "U2", "text": "<@B9> 안녕" }), "", "B9"), Call::Ignore, "주인 확인 전");
        assert_eq!(ev(json!({ "type": "message", "channel": "C1", "user": "U2", "thread_ts": "1.1" })), Call::Thread);
        assert_eq!(strip_mention("<@B9> 빌드해 줘 <@U2>", "B9"), "빌드해 줘 <@U2>");
    }

    #[test]
    fn pick_resident() {
        assert_eq!(pick(&[], "나비"), None);
        assert_eq!(pick(&["나비", "치즈"], "빌드해 줘"), Some(0), "이름이 없으면 첫 고양이");
        assert_eq!(pick(&["나비", "치즈"], "치즈야 빌드"), Some(1));
        assert_eq!(pick(&["나비", "나비2"], "나비2 부탁"), Some(1), "긴 이름 우선");
        assert_eq!(pick(&["Tom", "Kit"], "hey kit"), Some(1), "대소문자 무시");
    }

    #[test]
    fn history_request() {
        assert!(wants_history("위 대화 읽고 정리해줘") && wants_history("summarize the conversation ABOVE") && wants_history("上の会話をまとめて"));
        assert!(!wants_history("빌드해 줘"));
        assert_eq!(quote(&[("민수".into(), "안녕\n둘째 줄".into()), ("지수".into(), "응".into())]), "> 민수: 안녕\n> 민수: 둘째 줄\n> 지수: 응");
    }

    #[test]
    fn file_names_and_lines() {
        assert_eq!(safe_name("../../etc/passwd"), "etcpasswd");
        assert_eq!(safe_name("C:\\a\\b.txt"), "Cab.txt");
        assert_eq!(safe_name("보고서 v2.pdf"), "보고서 v2.pdf");
        assert_eq!(safe_name(".."), "file");
        assert_eq!(safe_name(""), "file");
        assert_eq!(safe_name("a\u{0}b"), "ab");
        i18n::set(i18n::Lang::Ko);
        assert_eq!(attach_lines(&["slack-files/1_a.png".into()]), "\n첨부 파일: slack-files/1_a.png");
        assert_eq!(attach_lines(&[]), "");
    }

    /// 만든 파일 올리기: 턴 시작(사용자 글)~끝 사이 새로 생긴 파일만, 숨김·node_modules·받은 첨부는 빼고, 최근 5개 + 나머지 개수.
    #[test]
    fn made_files() {
        let dir = std::env::temp_dir().join(format!("meow-up-{}", config::new_token()));
        let w = |p: &str| {
            let p = dir.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        };
        w("old.txt");
        std::thread::sleep(Duration::from_millis(50));
        let (l, mut v) = (link(), Live::default());
        let end = AgentEvent::TurnEnd { turn: "t".into(), outcome: Outcome::Failed, error: None };
        assert!(uploads(&l, &mut v, &dir, &end).is_none(), "턴 시작을 못 봤으면 올리지 않는다");
        assert!(uploads(&l, &mut v, &dir, &AgentEvent::UserMessage { id: "u".into(), text: "x".into() }).is_none());
        let since = v.since.unwrap();
        std::thread::sleep(Duration::from_millis(50));
        for p in [".env", ".git/a", "node_modules/a", "slack-files/a", "a/b/c/d/e/f/g/deep.txt"] {
            w(p);
        }
        for i in 0..6 {
            w(&format!("sub/n{i}.txt"));
            std::thread::sleep(Duration::from_millis(20));
        }
        let o = uploads(&l, &mut v, &dir, &end);
        assert!(matches!(&o, Some(Out::Files { thread_ts, since: s, .. }) if thread_ts == "100.000100" && *s == since), "실패한 턴도 올린다");
        assert!(uploads(&l, &mut v, &dir, &end).is_none(), "한 턴에 한 번");
        let (files, more) = new_files(&dir, since);
        let names: Vec<_> = files.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!((names, more), (vec!["n5.txt".to_string(), "n4.txt".into(), "n3.txt".into(), "n2.txt".into(), "n1.txt".into()], 1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn envelopes() {
        assert_eq!(envelope(r#"{"type":"hello","num_connections":2}"#), Env::Hello { connections: 2 });
        assert_eq!(envelope(r#"{"type":"disconnect","reason":"refresh_requested"}"#), Env::Disconnect { link_disabled: false });
        assert_eq!(envelope(r#"{"type":"disconnect","reason":"link_disabled"}"#), Env::Disconnect { link_disabled: true });
        let e = envelope(r#"{"type":"events_api","envelope_id":"e1","payload":{"event":{"type":"message","text":"x"}}}"#);
        assert_eq!(e, Env::Event { id: "e1".into(), kind: "events_api".into(), event: json!({ "type": "message", "text": "x" }) });
        let e = envelope(r#"{"type":"interactive","envelope_id":"e2","payload":{"type":"block_actions"}}"#);
        assert_eq!(e, Env::Event { id: "e2".into(), kind: "interactive".into(), event: json!({ "type": "block_actions" }) });
        assert_eq!(envelope("깨진 글"), Env::Other);
    }

    #[test]
    fn api_errors_are_classified() {
        assert!(classify(json!({ "ok": true, "ts": "1.1" })).is_ok());
        assert_eq!(classify(json!({ "ok": false, "error": "token_revoked" })), Err(ApiErr::Auth));
        assert_eq!(classify(json!({ "ok": false, "error": "ratelimited" })), Err(ApiErr::Rate(5)));
        assert_eq!(classify(json!({ "ok": false, "error": "channel_not_found" })), Err(ApiErr::Other("channel_not_found".into())));
        assert_eq!(classify(json!({})), Err(ApiErr::Net));
    }

    /// 결재 버튼 값은 이번 실행의 표식이 붙은 것만 받는다(옛 버튼이 새 결재를 수락시키지 못하게).
    #[test]
    fn button_value_is_bound_to_this_run() {
        assert_eq!(button_permit(&button_value("p3")), Some("p3"));
        assert_eq!(button_permit("p3"), None);
        assert_eq!(button_permit("0123456789abcdef:p3"), None);
    }

    /// 5.4: 버튼 누름 — 다른 PC 스레드·주인 아님·옛 버튼·수락/거절.
    #[test]
    fn local_file_links() {
        assert_eq!(local_links("만들었어요: [a.txt](file:///Users/me/a.txt) 와 [웹](https://x.io)"), "만들었어요: a.txt 와 [웹](https://x.io)");
        assert_eq!(local_links("[x](file:///C:/u/x.png)[y](file:///y)"), "xy");
        assert_eq!(local_links("깨진 ](file: 링크"), "깨진 ](file: 링크");
    }

    #[test]
    fn code_shape() {
        assert!(looks_code(" 001100
"));
        assert!(!looks_code("00110"));
        assert!(!looks_code("코드 001100"));
        assert!(!looks_code("０01100"));
    }

    #[test]
    fn button_press() {
        let p = |user: &str, value: &str, act: &str| json!({ "type": "block_actions", "user": { "id": user }, "actions": [{ "action_id": act, "value": value }] });
        let now = button_value("p2");
        assert_eq!(press(&p("U1", &now, "allow"), false, "U1"), Press::Ignore, "이 PC 세션의 스레드가 아님");
        assert_eq!(press(&p("U2", &now, "allow"), true, "U1"), Press::NotOwner);
        assert_eq!(press(&p("U1", &now, "allow"), true, ""), Press::NotOwner, "주인을 아직 안 정함");
        assert_eq!(press(&p("U1", "oldrun:p2", "allow"), true, "U1"), Press::Stale, "지난 실행의 버튼");
        assert_eq!(press(&p("U1", &now, "allow"), true, "U1"), Press::Answer("p2", true));
        assert_eq!(press(&p("U1", &now, "deny"), true, "U1"), Press::Answer("p2", false));
    }

    /// 5.4: 결재 카드 사건 → 결재 글(버튼·600자) → 닫힘 결과.
    #[test]
    fn approval_posts() {
        i18n::set(i18n::Lang::Ko);
        let (l, mut v) = (link(), Live::default());
        let permit = |kind: &'static str, detail: String, questions: Value| Permit { id: "p1".into(), kind, provider: "claude", project: String::new(), tool: "Bash".into(), detail, description: String::new(), created_at: String::new(), questions, session: "s".into(), tool_input: Value::Null };
        let open = |q| ChatApproval::Open { id: "p1".into(), question: q };
        assert!(approval(&l, &mut v, &open(false), None).is_empty(), "결재가 이미 사라짐");

        let o = approval(&l, &mut v, &open(false), Some(&permit("tool", "가".repeat(700), Value::Null)));
        let Out::Ask { text, blocks, permit: id, thread_ts, .. } = &o[0] else { panic!("{o:?}") };
        assert_eq!((id.as_str(), thread_ts.as_str()), ("p1", "100.000100"));
        assert!(text.contains("Bash") && text.contains(&format!("{}…", "가".repeat(600))) && !text.contains(&"가".repeat(601)));
        let btns = blocks[1]["elements"].as_array().unwrap();
        assert_eq!(btns.iter().map(|b| (b["action_id"].as_str().unwrap(), button_permit(b["value"].as_str().unwrap()))).collect::<Vec<_>>(), [("allow", Some("p1")), ("deny", Some("p1"))]);
        assert!(v.ask.is_none());
        let done = |o: Vec<Out>| match &o[..] { [Out::Done { permit, text, .. }] if permit == "p1" => text.clone(), x => panic!("{x:?}") };
        assert!(done(approval(&l, &mut v, &ChatApproval::Closed { id: "p1".into(), allow: Some(true) }, None)).contains("수락"));
        assert!(done(approval(&l, &mut v, &ChatApproval::Closed { id: "p1".into(), allow: Some(false) }, None)).contains("거절"));
        assert!(done(approval(&l, &mut v, &ChatApproval::Closed { id: "p1".into(), allow: None }, None)).contains("다른 곳"));
        assert!(done(approval(&l, &mut v, &ChatApproval::TimedOut { id: "p1".into() }, None)).contains("시간"));

        // 질문형: 버튼 없이 질문을 올리고, 닫힐 때까지 스레드 답글을 답으로 받는다
        let o = approval(&l, &mut v, &open(true), Some(&permit("question", String::new(), json!([{ "question": "어디까지?" }]))));
        assert!(matches!(&o[..], [Out::Ask { text, blocks, .. }] if text.contains("어디까지?") && blocks.as_array().unwrap().len() == 1));
        assert_eq!(v.ask.as_deref(), Some("p1"));
        approval(&l, &mut v, &ChatApproval::Closed { id: "p1".into(), allow: Some(true) }, None);
        assert!(v.ask.is_none());
        assert!(approval(&l, &mut v, &ChatApproval::Denied, None).is_empty());
    }

    #[test]
    fn manifest_has_both_forms() {
        let y = manifest_text(false, "", "");
        assert!(y.contains("socket_mode_enabled: true\n") && y.contains("      - chat:write.customize\n") && y.contains("      - files:read\n") && y.contains("      - files:write\n") && y.contains("  interactivity:\n    is_enabled: true\n"));
        assert_eq!(serde_json::from_str::<Value>(&manifest_text(true, "", "")).unwrap(), manifest("", ""));
        let m = manifest(" 춘기 오피스 ", "");
        assert_eq!((m["display_information"]["name"].as_str(), m["features"]["bot_user"]["display_name"].as_str()), (Some("춘기 오피스"), Some("Meowffice")), "봇 이름이 비고 앱 이름이 한글이면 Meowffice");
        assert_eq!(manifest("춘기 오피스", "chungi")["features"]["bot_user"]["display_name"], "chungi");
        assert_eq!(manifest("춘기 오피스", "")["features"]["bot_user"]["display_name"], "Meowffice", "한글 앱 이름은 봇 이름으로 못 쓴다");
        assert_eq!(manifest("Chungi Office", "춘기냥")["features"]["bot_user"]["display_name"], "Chungi Office", "봇 이름이 어긋나면 앱 이름");
        assert!(bot_name_ok("cat-bot_1.2 x") && !bot_name_ok("냥") && !bot_name_ok(&"a".repeat(81)));
    }
}

//! Claude 어댑터 — 턴마다 `claude -p` 한 개를 띄우고 stream-json 출력을 공통 이벤트(`AgentEvent`)로 바꾼다(설계서 3.4).
//! - 프롬프트는 stdin 으로 쓰고 닫는다(인자로 넘기지 않음: 길이·인용 문제, 명령줄 노출).
//! - 승인: 실행 때만 `--settings chat-hooks.json` 으로 PermissionRequest HTTP 훅(`/muneo-chat-permission`)을 붙인다. 사용자 settings.json 은 건드리지 않는다.
//! - 중단: 프로세스 트리 강제 종료(Job Object). 재개는 `--resume` 이 안전하다(미완 턴은 다음 입력이 이어받음).
//! - 규칙: 대화 본문·도구 입출력·stderr 내용·경로 전체는 로그에 넣지 않는다(`runner::log_line` 요약만).

use crate::jobobj::Job;
use crate::runner::{tool_summary, AgentEvent, ErrCode, Mode, Outcome, Runner, TurnCtl};
use crate::{chatlog, config};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 한 턴을 돌리는 데 필요한 값(세션에서 복사).
pub struct Plan {
    /// 고양이 열쇠
    pub key: String,
    /// 서비스 세션 id (`--session-id`/`--resume` 대상)
    pub id: String,
    /// 작업 폴더
    pub cwd: PathBuf,
    pub mode: Mode,
    /// 갈라지기 원본 세션 id (`fork` 일 때만 의미)
    pub resume: Option<String>,
    /// 첫 턴이 원본에서 갈라져 나옴(`--resume <원본> --fork-session --session-id <새 id>`)
    pub fork: bool,
    /// 기록이 이미 있음(이후 턴은 `--resume <id>`)
    pub started: bool,
    /// 폴더 안 설정·MCP 를 불러도 되는지(10.3). false 면 `--setting-sources user --strict-mcp-config`
    pub trusted: bool,
    /// 고른 모델(`--model`). None = 서비스 설정대로
    pub model: Option<String>,
    pub turn: String,
    pub text: String,
    pub ctl: Arc<TurnCtl>,
}

/// claude 실행 파일(Windows: `main::find_claude`, 그 밖: PATH 의 `claude`, 없으면 공식 설치 위치 `~/.local/bin`).
pub fn claude_exe() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        crate::find_claude()
    }
    #[cfg(not(windows))]
    {
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        if let Some(b) = directories::BaseDirs::new() {
            dirs.push(b.home_dir().join(".local").join("bin"));
        }
        dirs.iter().map(|d| d.join("claude")).find(|p| p.is_file())
    }
}

/// 채팅 전용 훅 설정 파일 경로(앱 데이터 폴더). 데이터 폴더를 같이 쓰는 개발 빌드·설치본이 서로 다른 포트를 덮어쓰지 않게 포트별 파일.
pub fn hooks_path(port: u16) -> PathBuf {
    crate::applog::dir().with_file_name(format!("chat-hooks-{port}.json"))
}

/// `claude -p` 인자 목록(설계서 3.4). 프롬프트는 포함하지 않는다(stdin).
///
/// # 인자
/// - `p`: 턴 계획
/// - `settings`: 채팅 전용 훅 설정 파일 경로
///
/// # 반환
/// 인자 배열. 새 세션 `--session-id`, 이어가기 `--resume`, 갈라지기 `--resume <원본> --fork-session --session-id <새 id>`.
/// 모드 `Ask`=manual · `AcceptEdits`=acceptEdits · `ReadOnly`=plan · `UserDefault`=생략. 미신뢰 폴더는 `--setting-sources user --strict-mcp-config`.
pub fn args_for(p: &Plan, settings: &Path) -> Vec<String> {
    let mut a: Vec<String> = ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"].iter().map(|s| s.to_string()).collect();
    if p.fork {
        a.extend(["--resume".into(), p.resume.clone().unwrap_or_default(), "--fork-session".into(), "--session-id".into(), p.id.clone()]);
    } else if p.started {
        a.extend(["--resume".into(), p.id.clone()]);
    } else {
        a.extend(["--session-id".into(), p.id.clone()]);
    }
    let mode = match p.mode {
        Mode::Ask => Some("manual"),
        Mode::AcceptEdits => Some("acceptEdits"),
        Mode::ReadOnly => Some("plan"),
        Mode::UserDefault => None,
    };
    if let Some(m) = mode {
        a.extend(["--permission-mode".into(), m.into()]);
    }
    if let Some(m) = &p.model {
        a.extend(["--model".into(), m.clone()]);
    }
    log::debug!("claude 턴 모델 인자: {}", p.model.as_deref().unwrap_or("(없음 — 서비스 설정)"));
    a.extend(["--settings".into(), settings.to_string_lossy().to_string()]);
    if !p.trusted {
        a.extend(["--setting-sources".into(), "user".into(), "--strict-mcp-config".into()]);
    }
    a
}

/// 이번 턴의 승인 방식. 무인(예약) 턴의 `UserDefault` 는 플래그를 빼면 사용자 settings.json 의 기본 모드(자동 수락 등)를 따라
/// 화면 안내(resident.job.scope.ask)보다 넓어질 수 있어 결재 받기(`Ask`)로 내린다 — 미리 허용한 도구만 쓰이고 나머지는 무인 거절.
pub fn turn_mode(mode: Mode, unattended: bool) -> Mode {
    let m = if unattended && mode == Mode::UserDefault { Mode::Ask } else { mode };
    log::debug!("claude 턴 승인 방식: 설정 {mode:?} · 무인 {unattended} → {m:?}");
    m
}

/// 채팅 전용 훅 설정을 쓴다: PermissionRequest → `http://127.0.0.1:<port>/muneo-chat-permission`(헤더 `x-muneo-token`, timeout 1800초).
///
/// # 인자
/// - `path`: 쓸 파일
/// - `port`: 앱 로컬 서버 포트
/// - `token`: 검증 토큰(파일에 들어가지만 로그에는 남기지 않음)
pub fn write_chat_hooks(path: &Path, port: u16, token: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let v = json!({
        "hooks": {
            "PermissionRequest": [{
                "hooks": [{
                    "type": "http",
                    "url": format!("http://127.0.0.1:{port}{}", crate::permit::CHAT_PATH),
                    "headers": { "x-muneo-token": token },
                    "timeout": 1800
                }]
            }]
        }
    });
    std::fs::write(path, serde_json::to_string_pretty(&v).unwrap_or_default())
}

/// 앱 토큰을 돌려준다(비어 있으면 만들어 설정에 저장 — 설정 파일을 못 읽은 상태면 저장하지 않고 빈 값).
pub fn ensure_token() -> String {
    let l = config::load();
    let mut c = l.config;
    if c.hook_token.is_empty() && l.note.is_none() {
        c.hook_token = config::new_token();
        if let Err(e) = config::save(&l.path, &c) {
            log::warn!("채팅 훅 토큰 저장 실패: {e}");
            return String::new();
        }
    }
    c.hook_token
}

/// 오류 문구·분류 문자열에서 인증·한도 오류를 알아본다(내용은 로그에 남기지 않음).
///
/// # 반환
/// 인증 만료면 `Auth`, 사용 한도면 `Limit`, 모르면 None.
pub fn classify_error(s: &str) -> Option<ErrCode> {
    let t = s.to_lowercase();
    if ["authentication", "unauthorized", "invalid api key", "please run /login", "oauth token has expired", "not logged in"].iter().any(|k| t.contains(k)) {
        Some(ErrCode::Auth)
    } else if ["usage limit", "rate limit", "rate_limit", "limit reached", "credit balance", "quota"].iter().any(|k| t.contains(k)) {
        Some(ErrCode::Limit)
    } else {
        None
    }
}

/// stream-json 줄 해석기. 조각(`stream_event`)의 항목 id 를 나중의 확정 본문(`assistant`)과 맞추려고 약간의 상태를 가진다.
pub struct LineParser {
    turn: String,
    /// 지금 메시지 id(`message_start`·`assistant` 에서 갱신)
    msg: String,
    /// 조각을 보낸 텍스트 항목 id 들(확정 본문이 같은 항목으로 대체되도록 순서대로 소비)
    pending: Vec<String>,
    /// 재시도·오류 줄에서 본 오류 분류 문자열(최종 결과 분류에 합침)
    retry_err: String,
    /// `system/init` 에서 읽은 세션 id(실행기가 꺼내 `mark_started` 에 씀)
    pub init_session: Option<String>,
}

impl LineParser {
    /// 해석기. `turn` 은 `TurnStart`/`TurnEnd` 에 넣을 턴 id.
    pub fn new(turn: &str) -> LineParser {
        LineParser { turn: turn.to_string(), msg: "m".into(), pending: vec![], retry_err: String::new(), init_session: None }
    }

    /// 한 줄을 공통 이벤트들로 바꾼다. 깨진 JSON·모르는 줄은 빈 목록(종류 이름만 debug 로그).
    pub fn feed(&mut self, line: &str) -> Vec<AgentEvent> {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return vec![] };
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("");
        let sub = v.get("subtype").and_then(Value::as_str).unwrap_or("");
        // 하위 에이전트 줄은 표시하지 않는다(부모 도구 항목이 대표)
        if v.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) {
            return vec![];
        }
        match (kind, sub) {
            ("system", "init") => {
                self.init_session = v.get("session_id").and_then(Value::as_str).map(str::to_string);
                vec![AgentEvent::TurnStart { turn: self.turn.clone() }]
            }
            ("system", "api_retry") => {
                if let Some(e) = v.get("error").and_then(Value::as_str) {
                    self.retry_err = e.to_string();
                }
                vec![AgentEvent::Notice { code: "retry".into() }]
            }
            ("system", "permission_denied") => vec![AgentEvent::Notice { code: "denied".into() }],
            ("stream_event", _) => self.stream_event(&v),
            ("assistant", _) => self.assistant(&v),
            ("user", _) => v
                .pointer("/message/content")
                .and_then(Value::as_array)
                .map(|blocks| {
                    blocks
                        .iter()
                        .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
                        .map(|b| AgentEvent::ToolEnd {
                            item: b.get("tool_use_id").and_then(Value::as_str).unwrap_or("").to_string(),
                            ok: !b.get("is_error").and_then(Value::as_bool).unwrap_or(false),
                            summary: chatlog::result_text(b.get("content").unwrap_or(&Value::Null)),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            ("result", _) => self.result(&v),
            _ => {
                log::debug!("claude 알 수 없는 줄: {kind}/{sub}");
                vec![]
            }
        }
    }

    /// 조각 줄: `message_start` 로 메시지 id 를 기억하고 `text_delta` 만 `Delta` 로.
    fn stream_event(&mut self, v: &Value) -> Vec<AgentEvent> {
        let e = v.get("event").unwrap_or(&Value::Null);
        match e.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                if let Some(id) = e.pointer("/message/id").and_then(Value::as_str) {
                    self.msg = id.to_string();
                }
                vec![]
            }
            Some("content_block_delta") if e.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta") => {
                let text = e.pointer("/delta/text").and_then(Value::as_str).unwrap_or("");
                if text.is_empty() {
                    return vec![];
                }
                let item = format!("{}:{}", self.msg, e.get("index").and_then(Value::as_u64).unwrap_or(0));
                if !self.pending.contains(&item) {
                    self.pending.push(item.clone());
                }
                vec![AgentEvent::Delta { item, text: text.to_string() }]
            }
            _ => vec![],
        }
    }

    /// 확정 줄: `text` 블록 → `Message`(조각 항목과 같은 id 로 대체), `tool_use` 블록 → `ToolStart`.
    fn assistant(&mut self, v: &Value) -> Vec<AgentEvent> {
        if let Some(e) = v.get("error").and_then(Value::as_str) {
            self.retry_err = e.to_string();
        }
        if let Some(id) = v.pointer("/message/id").and_then(Value::as_str) {
            self.msg = id.to_string();
        }
        let mut out = vec![];
        let Some(blocks) = v.pointer("/message/content").and_then(Value::as_array) else { return out };
        for (i, b) in blocks.iter().enumerate() {
            match b.get("type").and_then(Value::as_str) {
                Some("text") => {
                    let text = b.get("text").and_then(Value::as_str).unwrap_or("");
                    if text.trim().is_empty() {
                        continue;
                    }
                    let item = if self.pending.is_empty() { format!("{}:{i}", self.msg) } else { self.pending.remove(0) };
                    out.push(AgentEvent::Message { item, text: text.to_string() });
                }
                Some("tool_use") => {
                    let (kind, title, detail) = tool_summary(b.get("name").and_then(Value::as_str).unwrap_or(""), b.get("input").unwrap_or(&Value::Null));
                    out.push(AgentEvent::ToolStart { item: b.get("id").and_then(Value::as_str).unwrap_or("").to_string(), kind, title, detail });
                }
                _ => {}
            }
        }
        out
    }

    /// 마지막 줄: `Usage` + `TurnEnd`. `subtype=="success"` 이고 오류가 아니면 done, 아니면 failed(인증·한도는 분류).
    fn result(&mut self, v: &Value) -> Vec<AgentEvent> {
        let mut out = vec![];
        if v.get("permission_denials").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
            out.push(AgentEvent::Notice { code: "denied".into() });
        }
        let u = v.get("usage").unwrap_or(&Value::Null);
        let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
        let (input, cached) = (n("input_tokens") + n("cache_creation_input_tokens"), n("cache_read_input_tokens"));
        let window = v.get("modelUsage").and_then(Value::as_object).and_then(|m| m.values().find_map(|x| x.get("contextWindow").and_then(Value::as_f64))).filter(|w| *w > 0.0);
        out.push(AgentEvent::Usage {
            input,
            output: n("output_tokens"),
            cached,
            cost_usd: v.get("total_cost_usd").and_then(Value::as_f64),
            context_pct: window.map(|w| ((input + cached) as f64 / w * 100.0).min(100.0)),
        });
        let failed = v.get("is_error").and_then(Value::as_bool).unwrap_or(false) || v.get("subtype").and_then(Value::as_str).unwrap_or("success") != "success";
        let error = failed.then(|| {
            let hay = format!("{} {} {}", v.get("result").and_then(Value::as_str).unwrap_or(""), v.get("subtype").and_then(Value::as_str).unwrap_or(""), self.retry_err);
            classify_error(&hay).unwrap_or(ErrCode::Unknown)
        });
        out.push(AgentEvent::TurnEnd { turn: self.turn.clone(), outcome: if failed { Outcome::Failed } else { Outcome::Done }, error });
        out
    }
}

/// 한 줄을 상태 없이 해석한다(시험·단순 용도).
#[cfg(test)]
pub fn parse_line(line: &str) -> Vec<AgentEvent> {
    LineParser::new("t").feed(line)
}

/// 턴 하나를 실행한다(별도 스레드). 시작 실패는 `Runner::fail_start`, 그 밖의 결과는 이벤트로 올린다.
///
/// # 인자
/// - `rt`: 실행기
/// - `p`: 턴 계획
pub fn run_turn(rt: Arc<Runner>, mut p: Plan) {
    let Some(exe) = claude_exe() else {
        rt.fail_start(&p.key, ErrCode::NoCli);
        return;
    };
    // 결재 훅은 이 앱의 권한 서버가 실제로 잡은 포트로만 — 못 잡았으면 훅을 붙이지 않고 멈춘다
    let port = crate::permit::PORT.load(Ordering::SeqCst);
    log::debug!("claude 턴 시작 판정: 권한 서버 포트 {port} → {}", if port == 0 { "멈춤" } else { "진행" });
    if port == 0 {
        rt.fail_start(&p.key, ErrCode::HookPort);
        return;
    }
    let cfg = config::load().config;
    // 대화를 만든 뒤에 폴더를 신뢰했으면(이 폴더 신뢰 체크·상시근로자 기본 폴더) 그 뒤 턴부터 폴더 설정을 불러온다
    let folder = !p.trusted && crate::runner::folder_trusted(&p.cwd, &cfg);
    log::debug!("claude 턴 신뢰 판정: 대화 {} · 지금 폴더 신뢰 {folder}", p.trusted);
    p.trusted |= folder;
    let token = ensure_token();
    let hooks = hooks_path(port);
    if token.is_empty() || write_chat_hooks(&hooks, port, &token).is_err() {
        rt.fail_start(&p.key, ErrCode::Spawn);
        return;
    }
    let mut cmd = launcher(&exe);
    // 사용자 전역 훅(settings.json)이 이 값을 머리글로 실어 보내 받는 인스턴스가 카드를 또 띄우지 않게 한다(permit::CHAT_HEADER)
    cmd.args(args_for(&p, &hooks)).current_dir(&p.cwd).env(crate::permit::CHAT_PORT_ENV, port.to_string());
    if !cfg.claude_dir.trim().is_empty() {
        cmd.env("CLAUDE_CONFIG_DIR", cfg.claude_dir.trim());
    }
    let mut parser = LineParser::new(&p.turn);
    drive(&rt, p.key.clone(), &p.turn, &p.ctl, cmd, p.text.into_bytes(), "Claude", classify_error, |line| {
        let ev = parser.feed(line);
        (ev, parser.init_session.take())
    });
}

/// claude 실행 명령(인자 전). npm 설치본(claude.cmd)은 shim 을 풀어 node + cli.js(또는 실행 파일)를 바로 띄운다 —
/// cmd.exe 를 거치면 작업 폴더의 node.exe·node.cmd 가 먼저 잡힐 수 있어서. 풀 수 없는 shim 만 cmd.exe 로 돌리되,
/// 그때는 NoDefaultCurrentDirectoryInExePath=1 로 막는다(자손 프로세스까지 물려받는 부작용은 이 경우에만).
pub(crate) fn launcher(exe: &Path) -> Command {
    #[cfg(windows)]
    if exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd")) {
        let shim = unwrap_npm_shim(exe, &std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default());
        log::debug!("claude 실행 방식: npm shim → {}", if shim.is_some() { "직접 실행" } else { "cmd.exe(현재 폴더 검색 끔)" });
        return match shim {
            Some((prog, script)) => {
                let mut c = Command::new(prog);
                c.args(script);
                c
            }
            None => {
                let mut c = Command::new(exe);
                c.env("NoDefaultCurrentDirectoryInExePath", "1");
                c
            }
        };
    }
    Command::new(exe)
}

/// npm(cmd-shim) 이 만든 .cmd 를 풀어 (실행할 프로그램, 앞에 붙일 인자) 를 돌려준다.
/// 대상이 .js 면 (node.exe, [cli.js]) — node 는 shim 옆, 없으면 PATH 의 절대 경로 폴더에서만 찾는다(현재 폴더 제외). .exe 면 (그 파일, []).
#[cfg(windows)]
fn unwrap_npm_shim(cmd: &Path, path_dirs: &[PathBuf]) -> Option<(PathBuf, Vec<PathBuf>)> {
    let text = std::fs::read_to_string(cmd).ok()?;
    let dir = cmd.parent()?;
    // 형식: ... "%_prog%"  "%dp0%\node_modules\<패키지>\cli.js" %*
    let rel = text.split("\"%dp0%\\").skip(1).filter_map(|s| s.split('"').next()).find(|s| {
        let s = s.to_ascii_lowercase();
        s.starts_with("node_modules\\") && (s.ends_with(".js") || s.ends_with(".exe"))
    })?;
    let target = dir.join(rel);
    if !target.is_file() {
        return None;
    }
    if rel.to_ascii_lowercase().ends_with(".exe") {
        return Some((target, vec![]));
    }
    let node = std::iter::once(dir.to_path_buf()).chain(path_dirs.iter().filter(|d| d.is_absolute()).cloned()).map(|d| d.join("node.exe")).find(|p| p.is_file())?;
    Some((node, vec![target]))
}

/// 자식 프로세스로 턴 하나를 끝까지 돌린다(Claude·Antigravity 공용). 시작 실패는 `Runner::fail_start`, 그 밖의 결과는 이벤트로 올린다.
///
/// 입력을 stdin 에 쓰고 닫은 뒤 stdout 줄마다 `feed` 로 이벤트를 얻는다. `feed` 가 세션 id 를 주면 `mark_started`(열쇠가 바뀔 수 있음).
/// 자식은 Job 에 넣어 앱이 비정상 종료해도 남지 않게 하고, `TurnEnd` 뒤 10초 안에 안 끝나면 강제 종료한다.
/// `TurnEnd` 없이 끝나면 우리가 죽였으면 interrupted, 아니면 failed(stderr 꼬리를 `classify` 로 분류, 아니면 ProcessExit).
///
/// # 인자
/// - `cmd`: 인자·작업 폴더·환경변수를 채운 명령(표준 입출력·창 숨김·프로세스 그룹은 여기서 맞춤)
/// - `name`: 로그에 쓸 서비스 이름
#[allow(clippy::too_many_arguments)]
pub fn drive(
    rt: &Arc<Runner>,
    mut key: String,
    turn: &str,
    ctl: &Arc<TurnCtl>,
    mut cmd: Command,
    input: Vec<u8>,
    name: &str,
    classify: fn(&str) -> Option<ErrCode>,
    mut feed: impl FnMut(&str) -> (Vec<AgentEvent>, Option<String>),
) {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    crate::runner::own_process_group(&mut cmd);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => {
            rt.fail_start(&key, ErrCode::Spawn);
            return;
        }
    };
    let job = Job::new();
    if let Some(j) = &job {
        if !j.assign(&child) {
            log::warn!("{name} 자식 Job 등록 실패 — 종료는 pid 로");
        }
    }
    ctl.attach(child.id(), job);
    let (Some(mut stdin), Some(stdout), Some(mut stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
        ctl.kill();
        rt.fail_start(&key, ErrCode::Spawn);
        return;
    };
    // 프롬프트는 stdin 으로(큰 입력이 출력 읽기를 막지 않게 별도 스레드), 쓴 뒤 닫음.
    std::thread::spawn(move || {
        let _ = stdin.write_all(&input);
    });
    // stderr 는 읽어서 버리되 마지막 2KB 만 보관(오류 분류용, 로그 금지).
    let tail: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let t2 = tail.clone();
    let err_thread = std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stderr.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut t = t2.lock().unwrap();
            t.extend_from_slice(&buf[..n]);
            let over = t.len().saturating_sub(2048);
            t.drain(..over);
        }
    });

    let finished = Arc::new(AtomicBool::new(false));
    let mut ended = false;
    let mut rd = BufReader::new(stdout);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match rd.read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let (events, sid) = feed(&String::from_utf8_lossy(&buf));
        if let Some(sid) = sid {
            key = rt.mark_started(&key, &sid);
        }
        for ev in events {
            if matches!(ev, AgentEvent::TurnEnd { .. }) && !ended {
                ended = true;
                // result 뒤 10초 안에 프로세스가 안 끝나면 강제 종료
                let (ctl, fin) = (ctl.clone(), finished.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(10));
                    if !fin.load(Ordering::SeqCst) {
                        ctl.kill();
                    }
                });
            }
            rt.on_event_turn(&key, Some(turn), ev);
        }
    }
    let code = child.wait().ok().and_then(|s| s.code());
    finished.store(true, Ordering::SeqCst);
    let _ = err_thread.join();
    log::info!("채팅 {} {name} 프로세스 종료 code={}", key.chars().take(8).collect::<String>(), code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()));
    if !ended {
        let (outcome, error) = if ctl.killed.load(Ordering::SeqCst) {
            (Outcome::Interrupted, None)
        } else {
            let stderr_tail = String::from_utf8_lossy(&tail.lock().unwrap()).to_string();
            (Outcome::Failed, Some(classify(&stderr_tail).unwrap_or(ErrCode::ProcessExit)))
        };
        rt.on_event_turn(&key, Some(turn), AgentEvent::TurnEnd { turn: turn.to_string(), outcome, error });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::ToolKind;

    fn plan(mode: Mode, started: bool, fork: bool, trusted: bool) -> Plan {
        Plan {
            key: "L:new-id".into(),
            id: "new-id".into(),
            cwd: PathBuf::from("."),
            mode,
            resume: fork.then(|| "orig-id".to_string()),
            fork,
            started,
            trusted,
            model: None,
            turn: "t1".into(),
            text: "hi".into(),
            ctl: TurnCtl::new(),
        }
    }

    fn pos(a: &[String], s: &str) -> Option<usize> {
        a.iter().position(|x| x == s)
    }

    #[test]
    fn args_new_resume_fork() {
        let st = Path::new("C:/d/chat-hooks.json");
        let a = args_for(&plan(Mode::Ask, false, false, true), st);
        assert_eq!(&a[..5], ["-p", "--output-format", "stream-json", "--verbose", "--include-partial-messages"]);
        assert_eq!(a[pos(&a, "--session-id").unwrap() + 1], "new-id");
        assert!(pos(&a, "--resume").is_none() && pos(&a, "--fork-session").is_none());
        assert_eq!(a[pos(&a, "--permission-mode").unwrap() + 1], "manual");
        assert_eq!(a[pos(&a, "--settings").unwrap() + 1], "C:/d/chat-hooks.json");
        assert!(pos(&a, "--setting-sources").is_none());
        // 이어가기
        let a = args_for(&plan(Mode::Ask, true, false, true), st);
        assert_eq!(a[pos(&a, "--resume").unwrap() + 1], "new-id");
        assert!(pos(&a, "--session-id").is_none());
        // 갈라지기: 원본을 resume, 새 id 를 session-id
        let a = args_for(&plan(Mode::Ask, false, true, true), st);
        assert_eq!(a[pos(&a, "--resume").unwrap() + 1], "orig-id");
        assert!(pos(&a, "--fork-session").is_some());
        assert_eq!(a[pos(&a, "--session-id").unwrap() + 1], "new-id");
        // 프롬프트는 인자에 없다
        assert!(!a.iter().any(|x| x == "hi"));
    }

    #[test]
    fn args_model() {
        let st = Path::new("s.json");
        assert!(pos(&args_for(&plan(Mode::Ask, true, false, true), st), "--model").is_none());
        let a = args_for(&Plan { model: Some("sonnet".into()), ..plan(Mode::Ask, true, false, true) }, st);
        assert_eq!(a[pos(&a, "--model").unwrap() + 1], "sonnet");
    }

    #[test]
    fn args_modes_and_untrusted() {
        let st = Path::new("s.json");
        let mode_of = |m| {
            let a = args_for(&plan(m, true, false, true), st);
            pos(&a, "--permission-mode").map(|i| a[i + 1].clone())
        };
        assert_eq!(mode_of(Mode::Ask).as_deref(), Some("manual"));
        assert_eq!(mode_of(Mode::AcceptEdits).as_deref(), Some("acceptEdits"));
        assert_eq!(mode_of(Mode::ReadOnly).as_deref(), Some("plan"));
        assert_eq!(mode_of(Mode::UserDefault), None);
        // 무인 턴의 사용자 기본은 결재 받기로, 다른 방식·사람 턴은 그대로
        assert_eq!(turn_mode(Mode::UserDefault, true), Mode::Ask);
        assert_eq!(turn_mode(Mode::UserDefault, false), Mode::UserDefault);
        assert_eq!(turn_mode(Mode::AcceptEdits, true), Mode::AcceptEdits);
        let a = args_for(&plan(Mode::Ask, true, false, false), st);
        let i = pos(&a, "--setting-sources").unwrap();
        assert_eq!(a[i + 1], "user");
        assert!(pos(&a, "--strict-mcp-config").is_some());
    }

    #[test]
    fn hooks_file_has_chat_permission_hook() {
        let p = std::env::temp_dir().join(format!("meow-chathooks-{}.json", std::process::id()));
        write_chat_hooks(&p, 47821, "tok").unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        let h = v.pointer("/hooks/PermissionRequest/0/hooks/0").unwrap();
        assert_eq!(h["type"], "http");
        assert_eq!(h["url"], "http://127.0.0.1:47821/muneo-chat-permission");
        assert_eq!(h["headers"]["x-muneo-token"], "tok");
        assert_eq!(h["timeout"], 1800);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn parse_init_delta_text_tool_result() {
        let mut p = LineParser::new("t1");
        let ev = p.feed(r#"{"type":"system","subtype":"init","session_id":"sid-1","cwd":"C:/x"}"#);
        assert_eq!(ev, vec![AgentEvent::TurnStart { turn: "t1".into() }]);
        assert_eq!(p.init_session.as_deref(), Some("sid-1"));
        assert!(p.feed(r#"{"type":"stream_event","event":{"type":"message_start","message":{"id":"msg_1"}}}"#).is_empty());
        let ev = p.feed(r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"안녕"}}}"#);
        assert_eq!(ev, vec![AgentEvent::Delta { item: "msg_1:0".into(), text: "안녕".into() }]);
        // 확정 본문은 조각과 같은 항목 id 로 대체
        let ev = p.feed(r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"text","text":"안녕하세요"}]}}"#);
        assert_eq!(ev, vec![AgentEvent::Message { item: "msg_1:0".into(), text: "안녕하세요".into() }]);
        let ev = p.feed(r#"{"type":"assistant","message":{"id":"msg_2","content":[{"type":"thinking","thinking":"x"},{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"ls -la","description":"목록"}}]}}"#);
        assert_eq!(ev.len(), 1);
        match &ev[0] {
            AgentEvent::ToolStart { item, kind, title, detail } => {
                assert_eq!((item.as_str(), *kind, title.as_str(), detail.as_str()), ("tu1", ToolKind::Command, "목록", "ls -la"));
            }
            e => panic!("{e:?}"),
        }
        let ev = p.feed(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu1","content":"a\nb","is_error":false}]}}"#);
        assert_eq!(ev, vec![AgentEvent::ToolEnd { item: "tu1".into(), ok: true, summary: "a\nb".into() }]);
        let ev = p.feed(r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu2","content":[{"type":"text","text":"boom"}],"is_error":true}]}}"#);
        assert_eq!(ev, vec![AgentEvent::ToolEnd { item: "tu2".into(), ok: false, summary: "boom".into() }]);
    }

    #[test]
    fn parse_result_success_and_failure() {
        let ev = parse_line(r#"{"type":"result","subtype":"success","is_error":false,"total_cost_usd":0.0123,"usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100,"cache_creation_input_tokens":2},"modelUsage":{"m":{"contextWindow":200000}},"permission_denials":[]}"#);
        assert_eq!(ev.len(), 2);
        match &ev[0] {
            AgentEvent::Usage { input, output, cached, cost_usd, context_pct } => {
                assert_eq!((*input, *output, *cached), (12, 5, 100));
                assert_eq!(*cost_usd, Some(0.0123));
                assert!(context_pct.unwrap() > 0.05 && context_pct.unwrap() < 0.1);
            }
            e => panic!("{e:?}"),
        }
        assert_eq!(ev[1], AgentEvent::TurnEnd { turn: "t".into(), outcome: Outcome::Done, error: None });
        let ev = parse_line(r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"Invalid API key · Please run /login","usage":{}}"#);
        assert_eq!(ev.last().unwrap(), &AgentEvent::TurnEnd { turn: "t".into(), outcome: Outcome::Failed, error: Some(ErrCode::Auth) });
        let ev = parse_line(r#"{"type":"result","subtype":"success","is_error":true,"result":"Claude usage limit reached","usage":{}}"#);
        assert_eq!(ev.last().unwrap(), &AgentEvent::TurnEnd { turn: "t".into(), outcome: Outcome::Failed, error: Some(ErrCode::Limit) });
        let ev = parse_line(r#"{"type":"result","subtype":"error_max_turns","usage":{}}"#);
        assert_eq!(ev.last().unwrap(), &AgentEvent::TurnEnd { turn: "t".into(), outcome: Outcome::Failed, error: Some(ErrCode::Unknown) });
        let ev = parse_line(r#"{"type":"result","subtype":"success","usage":{},"permission_denials":[{"tool_name":"Bash"}]}"#);
        assert_eq!(ev[0], AgentEvent::Notice { code: "denied".into() });
    }

    #[test]
    fn parse_notices_subagent_unknown_and_broken() {
        assert_eq!(parse_line(r#"{"type":"system","subtype":"api_retry","error":"rate_limit"}"#), vec![AgentEvent::Notice { code: "retry".into() }]);
        assert_eq!(parse_line(r#"{"type":"system","subtype":"permission_denied"}"#), vec![AgentEvent::Notice { code: "denied".into() }]);
        // 하위 에이전트 줄은 무시
        assert!(parse_line(r#"{"type":"assistant","parent_tool_use_id":"tu9","message":{"id":"x","content":[{"type":"text","text":"하위"}]}}"#).is_empty());
        assert!(parse_line(r#"{"type":"stream_event","parent_tool_use_id":"tu9","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"x"}}}"#).is_empty());
        // 모르는 줄·깨진 JSON
        assert!(parse_line(r#"{"type":"something_new","x":1}"#).is_empty());
        assert!(parse_line("{not json").is_empty());
        assert!(parse_line("").is_empty());
        // input_json_delta 같은 조각은 무시
        assert!(parse_line(r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{"}}}"#).is_empty());
    }

    /// V9: npm 설치(`claude.cmd`) 경로 — `Command` 로 .cmd 가 실행되고 stdin 프롬프트·공백 있는 인자를 받는지(Windows).
    #[cfg(windows)]
    #[test]
    fn cmd_wrapper_runs_via_command() {
        use std::os::windows::process::CommandExt;
        let d = std::env::temp_dir().join(format!("meow cmd {}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("claude.cmd");
        std::fs::write(&f, "@echo off\r\nif \"%1\"==\"--version\" (echo 9.9.9) else (more)\r\n").unwrap();
        let out = Command::new(&f).arg("--version").creation_flags(0x0800_0000).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "9.9.9");
        let mut child = Command::new(&f).args(["-p", "--settings", "C:/a b/s.json"]).stdin(Stdio::piped()).stdout(Stdio::piped()).creation_flags(0x0800_0000).spawn().unwrap();
        child.stdin.take().unwrap().write_all("안녕 hello".as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("hello"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `launcher` 의 cmd.exe 대체 경로가 주는 NoDefaultCurrentDirectoryInExePath 가 있으면 .cmd 안에서 작업 폴더의 같은 이름 프로그램을 찾지 않는다(Windows).
    #[cfg(windows)]
    #[test]
    fn cmd_wrapper_skips_programs_in_cwd() {
        use std::os::windows::process::CommandExt;
        let base = std::env::temp_dir().join(format!("meow-cwd-{}", std::process::id()));
        let (bin, work) = (base.join("bin"), base.join("work"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(bin.join("claude.cmd"), "@echo off\r\nmeowplanted 2>nul\r\n").unwrap();
        std::fs::write(work.join("meowplanted.cmd"), "@echo PLANTED\r\n").unwrap();
        let planted = |guard: bool| {
            let mut c = Command::new(bin.join("claude.cmd"));
            c.current_dir(&work).creation_flags(0x0800_0000);
            if guard {
                c.env("NoDefaultCurrentDirectoryInExePath", "1");
            } else {
                c.env_remove("NoDefaultCurrentDirectoryInExePath"); // 시험을 돌리는 셸이 이미 켜 두었을 수 있음
            }
            String::from_utf8_lossy(&c.output().unwrap().stdout).contains("PLANTED")
        };
        assert!(planted(false));
        assert!(!planted(true));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// npm shim 풀기: node 는 shim 옆 → PATH 의 절대 경로 폴더 순, 상대 경로(현재 폴더) 는 보지 않음, 형식이 다르면 None.
    #[cfg(windows)]
    #[test]
    fn unwrap_npm_shim_finds_node_and_script() {
        let base = std::env::temp_dir().join(format!("meow-shim-{}", std::process::id()));
        let (bin, other) = (base.join("npm"), base.join("nodejs"));
        let js = bin.join("node_modules").join("@x").join("cc").join("cli.js");
        std::fs::create_dir_all(js.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(&js, "").unwrap();
        std::fs::write(other.join("node.exe"), "").unwrap();
        let shim = bin.join("claude.cmd");
        std::fs::write(&shim, "@ECHO off\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n)\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@x\\cc\\cli.js\" %*\r\n").unwrap();
        assert_eq!(unwrap_npm_shim(&shim, &[PathBuf::from("."), other.clone()]), Some((other.join("node.exe"), vec![js.clone()])));
        assert_eq!(unwrap_npm_shim(&shim, &[PathBuf::from(".")]), None); // 현재 폴더의 node 는 찾지 않음
        std::fs::write(bin.join("node.exe"), "").unwrap();
        assert_eq!(unwrap_npm_shim(&shim, &[other.clone()]).unwrap().0, bin.join("node.exe")); // shim 옆이 먼저
        std::fs::write(&shim, "@echo off\r\nsomething else %*\r\n").unwrap();
        assert_eq!(unwrap_npm_shim(&shim, &[other]), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn classify_error_cases() {
        assert_eq!(classify_error("authentication_failed"), Some(ErrCode::Auth));
        assert_eq!(classify_error("Rate limit exceeded"), Some(ErrCode::Limit));
        assert_eq!(classify_error("something else"), None);
    }
}

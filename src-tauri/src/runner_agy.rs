//! Antigravity 어댑터 — 턴마다 `agy … -p=` 하나를 띄우고 stream-json(NDJSON) 출력을 공통 이벤트(`AgentEvent`)로 바꾼다.
//! - 입력: stdin 에 `{"event":"user","message":{"content":…}}` 한 줄을 BOM 없이 쓰고 닫는다. `-p=`(빈 값)는 맨 끝.
//! - 승인: 헤드리스 agy 는 아무것도 묻지 않고 실행한다. 그래서 전역 hooks.json 의 `meowffice-chat` 항목(PreInvocation 핑 + 모든 도구 PreToolUse)이 문지기다.
//!   이 턴에만 환경변수 `MEOWFFICE_AGY_CHAT=<턴 토큰>` 을 넣어 훅이 앱에 묻게 한다(사용자 터미널·IDE 의 agy 는 cmd 한 번만 거치고 그대로).
//! - 안전: 첫 도구 이벤트까지 훅이 한 번도 앱에 닿지 않았으면 훅이 안 걸린 턴 — 즉시 끝낸다(`no_gate`). 결재를 거절한 뒤 또 도구를 쓰려 해도 끝낸다.
//! - 재개: `--conversation <id>`. 중단: 프로세스 트리 종료(`runner_claude::drive` 공용).
//! - 규칙: 대화 본문·도구 입출력·경로 전체는 로그에 넣지 않는다.

use crate::chatlog::{HistItem, HistPage, HistTool};
use crate::runner::{truncate, truncate_bytes, AgentEvent, ErrCode, Mode, Outcome, Runner, ToolKind, TurnCtl};
use crate::runner_claude::classify_error;
use crate::{provider_hook, runner_claude};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// 한 턴을 돌리는 데 필요한 값(세션에서 복사).
pub struct Plan {
    /// 고양이 열쇠
    pub key: String,
    /// 작업 폴더
    pub cwd: PathBuf,
    pub mode: Mode,
    /// 이어갈 대화 id(첫 턴은 None — init 이 새 id 를 알려 준다)
    pub resume: Option<String>,
    /// 고른 모델(`--model`). None = 서비스 설정대로
    pub model: Option<String>,
    pub turn: String,
    pub text: String,
    pub ctl: Arc<TurnCtl>,
}

/// agy 실행 파일: PATH, 그다음 공식 설치 위치(Windows `%LOCALAPPDATA%\agy\bin`, 그 밖 `~/.local/bin`). 앱이 설치보다 먼저 떠 있으면 PATH 가 옛것이라 설치 위치도 본다.
pub fn agy_exe() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(b) = directories::BaseDirs::new() {
        if cfg!(windows) {
            dirs.push(b.data_local_dir().join("agy").join("bin"));
        }
        dirs.push(b.home_dir().join(".local").join("bin"));
    }
    let name = if cfg!(windows) { "agy.exe" } else { "agy" };
    dirs.iter().map(|d| d.join(name)).find(|p| p.is_file())
}

/// `agy` 인자 목록. 프롬프트는 넣지 않는다(stdin). 읽기 전용은 계획 모드 + 쓰기 도구 차단 설정.
pub fn args_for(p: &Plan) -> Vec<String> {
    let mut a: Vec<String> = ["--input-format", "stream-json", "--output-format", "stream-json"].iter().map(|s| s.to_string()).collect();
    if let Some(id) = &p.resume {
        a.extend(["--conversation".into(), id.clone()]);
    }
    if p.mode == Mode::ReadOnly {
        a.extend(["--mode=plan".into(), r#"--settings={"toolPermission":"strict"}"#.into()]);
    }
    if let Some(m) = &p.model {
        a.push(format!("--model={m}"));
    }
    log::debug!("agy 턴 모델 인자: {}", p.model.as_deref().unwrap_or("(없음 — 서비스 설정)"));
    a.push("-p=".into()); // 빈 값 — 반드시 맨 끝
    a
}

/// `agy models` 출력 → 화면용 `[{id, name}]`. 줄마다 `id<탭>이름` — 탭이 없는 줄(안내 문구)은 버린다.
fn models_of(out: &str) -> Vec<serde_json::Value> {
    out.lines().filter_map(|l| l.split_once('\t')).map(|(id, name)| (id.trim(), name.trim())).filter(|(id, _)| !id.is_empty()).map(|(id, name)| serde_json::json!({ "id": id, "name": if name.is_empty() { id } else { name } })).collect()
}

/// 고를 수 있는 모델 목록(`agy models`, 10분 캐시 — 서버에 물어 몇 초 걸린다). 실행 파일이 없거나 실패하면 빈 목록(캐시하지 않음).
pub fn models() -> Vec<serde_json::Value> {
    static CACHE: std::sync::Mutex<Option<(std::time::Instant, Vec<serde_json::Value>)>> = std::sync::Mutex::new(None);
    if let Some((at, v)) = CACHE.lock().unwrap().as_ref() {
        if at.elapsed() < std::time::Duration::from_secs(600) {
            return v.clone();
        }
    }
    let Some(exe) = agy_exe() else { return Vec::new() };
    let mut cmd = Command::new(exe);
    cmd.arg("models");
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
    let v = cmd.output().ok().filter(|o| o.status.success()).map(|o| models_of(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default();
    if !v.is_empty() {
        *CACHE.lock().unwrap() = Some((std::time::Instant::now(), v.clone()));
    }
    v
}

/// 도구 이름·인자 → (종류, 제목, 상세). 상세는 명령·경로·주소(2KB 상한).
pub fn tool_summary(name: &str, args: &Value) -> (ToolKind, String, String) {
    let s = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_string);
    let base = |p: &str| p.rsplit(['\\', '/']).find(|x| !x.is_empty()).unwrap_or(p).to_string();
    if name == "run_command" || name == "send_command_input" {
        let cmd = s("CommandLine").or_else(|| s("Input")).unwrap_or_default();
        let title = s("toolSummary").map(|d| truncate(&d, 80)).unwrap_or_else(|| truncate(cmd.lines().next().unwrap_or("").trim(), 80));
        return (ToolKind::Command, title, truncate_bytes(&cmd, 2048));
    }
    if let Some(p) = ["Path", "TargetFile", "AbsolutePath", "DirectoryPath", "File"].iter().find_map(|k| s(k)) {
        return (ToolKind::File, format!("{name} {}", base(&p)), p);
    }
    if let Some(u) = s("Url").or_else(|| s("query")).or_else(|| s("Query")) {
        return (ToolKind::Web, format!("{name} {}", truncate(&u, 60)), truncate_bytes(&u, 600));
    }
    let kind = if name == "call_mcp_tool" {
        ToolKind::Mcp
    } else if name.starts_with("browser_") || name.contains("url") || name == "search_web" {
        ToolKind::Web
    } else {
        ToolKind::Other
    };
    let t = args.to_string();
    (kind, name.to_string(), if t == "null" || t == "{}" { String::new() } else { truncate_bytes(&t, 600) })
}

/// stream-json 줄 해석기. 조각 항목 id(`s<step>`)를 기억해 최종 본문(`result.response`)으로 같은 항목을 대체한다.
pub struct LineParser {
    turn: String,
    /// 마지막으로 글 조각을 보낸 항목 id
    last_text: Option<String>,
    /// 시작을 알린 도구 항목(같은 단계의 ACTIVE 가 여러 번 와도 한 번만)
    tools: HashSet<String>,
    /// init 에서 읽은 대화 id(실행기가 꺼내 `mark_started` 에 씀)
    pub init_session: Option<String>,
    /// 방금 줄이 모델이 움직인 줄인지(user_input 이 아닌 단계, 성공한 결과) — 문지기 핑은 모델 호출 전에 오므로 이때는 이미 닿아 있어야 한다
    pub acting: bool,
    /// 방금 줄에서 시작한 도구 이름
    pub tool: Option<String>,
}

impl LineParser {
    /// 해석기. `turn` 은 `TurnStart`/`TurnEnd` 에 넣을 턴 id.
    pub fn new(turn: &str) -> LineParser {
        LineParser { turn: turn.to_string(), last_text: None, tools: HashSet::new(), init_session: None, acting: false, tool: None }
    }

    /// 한 줄을 공통 이벤트들로 바꾼다. 깨진 JSON·모르는 줄은 빈 목록.
    pub fn feed(&mut self, line: &str) -> Vec<AgentEvent> {
        (self.acting, self.tool) = (false, None);
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else { return vec![] };
        let ev = v.get("event").and_then(Value::as_str).unwrap_or("");
        self.acting = match ev {
            "step_update" => v.pointer("/step_update/step_type").and_then(Value::as_str) != Some("user_input"),
            "result" => v.pointer("/result/status").and_then(Value::as_str) == Some("SUCCESS"),
            _ => false,
        };
        match ev {
            "init" => {
                self.init_session = v.get("conversation_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
                vec![AgentEvent::TurnStart { turn: self.turn.clone() }]
            }
            "step_update" => self.step(v.get("step_update").unwrap_or(&Value::Null)),
            "result" => self.result(v.get("result").unwrap_or(&Value::Null)),
            k => {
                log::debug!("agy 알 수 없는 줄: {k}");
                vec![]
            }
        }
    }

    /// 단계 갱신: 답 조각 → `Delta`, 도구 ACTIVE → `ToolStart`, 도구 끝(DONE·ERROR 등) → `ToolEnd`.
    fn step(&mut self, s: &Value) -> Vec<AgentEvent> {
        let item = format!("s{}", s.get("step_index").and_then(Value::as_u64).unwrap_or(0));
        let state = s.get("state").and_then(Value::as_str).unwrap_or("");
        match s.get("step_type").and_then(Value::as_str).unwrap_or("") {
            "agent_response" => {
                let text = s.get("text_delta").and_then(Value::as_str).unwrap_or("");
                if text.is_empty() {
                    return vec![];
                }
                self.last_text = Some(item.clone());
                vec![AgentEvent::Delta { item, text: text.to_string() }]
            }
            "tool" if state == "ACTIVE" => {
                if !self.tools.insert(item.clone()) {
                    return vec![];
                }
                let name = s.get("tool_name").and_then(Value::as_str).unwrap_or("");
                self.tool = Some(name.to_string());
                let (kind, title, detail) = tool_summary(name, s.pointer("/tool_info/parameters").unwrap_or(&Value::Null));
                vec![AgentEvent::ToolStart { item, kind, title, detail }]
            }
            "tool" => {
                let out = s.pointer("/tool_info/output").and_then(Value::as_str).unwrap_or("");
                vec![AgentEvent::ToolEnd { item, ok: state == "DONE", summary: truncate_bytes(out, 2048) }]
            }
            // 실측: 모델 서버가 바쁘면(503 No capacity) 재시도마다 error_message 단계가 온다
            "error_message" => vec![AgentEvent::Notice { code: "retry".into() }],
            _ => vec![],
        }
    }

    /// 마지막 줄: 최종 본문(`Message`) + `Usage` + `TurnEnd`. status 가 SUCCESS 면 done, 아니면 failed(인증·한도는 분류).
    fn result(&mut self, r: &Value) -> Vec<AgentEvent> {
        let mut out = vec![];
        let text = r.get("response").and_then(Value::as_str).unwrap_or("");
        if !text.trim().is_empty() {
            out.push(AgentEvent::Message { item: self.last_text.clone().unwrap_or_else(|| "final".into()), text: text.to_string() });
        }
        let u = r.get("usage").unwrap_or(&Value::Null);
        let n = |k: &str| u.get(k).and_then(Value::as_u64).unwrap_or(0);
        out.push(AgentEvent::Usage {
            input: n("input_tokens"),
            output: n("output_tokens") + n("thinking_tokens"),
            cached: n("cache_read_tokens"),
            cost_usd: None,
            context_pct: None,
        });
        let status = r.get("status").and_then(Value::as_str).unwrap_or("");
        let ok = status == "SUCCESS";
        let error = (!ok).then(|| {
            let e = r.get("error").map(|e| e.as_str().map(str::to_string).unwrap_or_else(|| e.to_string())).unwrap_or_default();
            classify_error(&format!("{e} {status}")).unwrap_or(ErrCode::Unknown)
        });
        out.push(AgentEvent::TurnEnd { turn: self.turn.clone(), outcome: if ok { Outcome::Done } else { Outcome::Failed }, error });
        out
    }
}

/// 줄마다 문지기를 확인한다(방금 `p.feed` 한 줄 기준).
/// - 모델이 움직였는데(`p.acting`) 훅이 한 번도 앱에 닿지 않았으면 훅이 안 걸린 턴 — 이 줄을 버리고 no_gate 로 끝낸다.
///   실측(agy 1.5.21): PreInvocation 은 user_input 다음·모델 호출 전에 불리고 끝날 때까지 기다리므로 첫 도구보다 먼저 걸린다.
/// - 결재를 거절한 뒤 읽기 도구가 아닌 도구를 또 시작하면 그 도구 이벤트부터 버리고 중단으로 끝낸다(읽기로 대안을 찾는 건 둔다).
///
/// # 반환
/// 턴을 끝냈으면 true(이후 줄은 버림).
fn guard(ctl: &TurnCtl, turn: &str, p: &LineParser, ev: &mut Vec<AgentEvent>) -> bool {
    if p.acting && !ctl.hit.load(Ordering::SeqCst) {
        log::warn!("agy 채팅 턴에 문지기 훅이 걸리지 않음 — 턴 중단");
        ev.clear();
        ev.push(AgentEvent::TurnEnd { turn: turn.to_string(), outcome: Outcome::Failed, error: Some(ErrCode::NoGate) });
        ctl.kill();
        return true;
    }
    let Some(name) = p.tool.as_deref() else { return false };
    let denied = ctl.denied.load(Ordering::SeqCst);
    log::debug!("agy 도구 시작 문지기: 거절 뒤={denied}");
    if !denied || crate::permit::AGY_READ_TOOLS.contains(&name) {
        return false;
    }
    if let Some(i) = ev.iter().position(|e| matches!(e, AgentEvent::ToolStart { .. })) {
        ev.truncate(i);
    }
    ev.push(AgentEvent::Notice { code: "denied_stop".into() });
    ev.push(AgentEvent::TurnEnd { turn: turn.to_string(), outcome: Outcome::Interrupted, error: None });
    ctl.kill();
    true
}

/// 이 대화가 agy 에 남아 있는지(`conversations/<id>.db`) — 없으면 `--conversation` 으로 이어가지 않고 새로 시작한다.
pub fn has_conversation(id: &str) -> bool {
    !id.is_empty()
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        && directories::BaseDirs::new()
            .is_some_and(|b| b.home_dir().join(".gemini").join("antigravity-cli").join("conversations").join(format!("{id}.db")).is_file())
}

/// 턴 하나를 실행한다(별도 스레드). 문지기 훅을 등록(없거나 경로가 바뀌었으면)하지 못하면 시작하지 않는다.
pub fn run_turn(rt: Arc<Runner>, p: Plan) {
    let Some(exe) = agy_exe() else {
        rt.fail_start(&p.key, ErrCode::NoCli);
        return;
    };
    let hooked = match (provider_hook::Provider::Agy.dir(), crate::exe_string()) {
        (Some(dir), Ok(me)) => {
            provider_hook::apply_agy_chat(&dir, &me).map_err(|e| log::error!("agy 채팅 문지기 훅 등록 실패: {e}")).is_ok()
        }
        _ => false,
    };
    if !hooked || runner_claude::ensure_token().is_empty() {
        rt.fail_start(&p.key, ErrCode::NoGate); // 문지기를 걸 수 없음(hooks.json 깨짐·같은 이름 남의 항목·exe 경로 등)
        return;
    }
    let mut cmd = Command::new(&exe);
    cmd.args(args_for(&p)).current_dir(&p.cwd).env(provider_hook::AGY_CHAT_ENV, &p.ctl.gate).env(provider_hook::AGY_PORT_ENV, crate::permit::PORT.load(std::sync::atomic::Ordering::SeqCst).to_string());
    let input = json!({ "event": "user", "message": { "content": p.text } }).to_string() + "\n";
    let mut parser = LineParser::new(&p.turn);
    let mut halted = false;
    let ctl = p.ctl.clone();
    runner_claude::drive(&rt, p.key.clone(), &p.turn, &p.ctl, cmd, input.into_bytes(), "Antigravity", classify_error, |line| {
        if halted {
            return (vec![], None);
        }
        let mut ev = parser.feed(line);
        halted = guard(&ctl, &p.turn, &parser, &mut ev);
        (ev, parser.init_session.take())
    });
}

/// 지난 대화 한 페이지(`~/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript.jsonl`).
///
/// 사용자 말(USER_INPUT 의 `<USER_REQUEST>` 안)·답(PLANNER_RESPONSE 의 content)·도구 호출만 담는다. 커서 = 이 페이지 첫 항목의 순번.
/// 기록이 아직 없으면(첫 턴 전) 빈 페이지.
///
/// # 반환
/// 페이지. id 가 대화 id 꼴이 아니거나 커서가 잘못되면 None.
pub fn history(id: &str, cursor: Option<&str>, limit: usize) -> Option<HistPage> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let path = directories::BaseDirs::new()?
        .home_dir()
        .join(".gemini")
        .join("antigravity-cli")
        .join("brain")
        .join(id)
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    let items = history_items(&std::fs::read_to_string(path).unwrap_or_default());
    let end = match cursor {
        Some(c) => c.parse::<usize>().ok()?.min(items.len()),
        None => items.len(),
    };
    let start = end.saturating_sub(limit.clamp(1, 200));
    Some(HistPage { items: items[start..end].to_vec(), next_cursor: (start > 0).then(|| start.to_string()) })
}

/// 기록 줄들 → 항목들(오래된 → 최신).
fn history_items(text: &str) -> Vec<HistItem> {
    let mut out = Vec::new();
    // 도구 호출 결과는 뒤따르는 GENERIC 단계에 차례로 온다(status DONE·ERROR) — 아직 결과를 못 받은 도구 항목들
    let mut waiting: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let step = v.get("step_index").and_then(Value::as_u64).unwrap_or(0);
        let at = v.get("created_at").and_then(Value::as_str).map(str::to_string);
        let content = v.get("content").and_then(Value::as_str).unwrap_or("");
        let item = |role, text: String, tool| HistItem { id: format!("h{step}"), role, text, tool, at: at.clone() };
        match v.get("type").and_then(Value::as_str).unwrap_or("") {
            "USER_INPUT" => {
                let t = content
                    .split_once("<USER_REQUEST>")
                    .and_then(|(_, r)| r.split_once("</USER_REQUEST>"))
                    .map(|(m, _)| m)
                    .unwrap_or(content);
                out.push(item("user", t.trim().to_string(), None));
            }
            "PLANNER_RESPONSE" => {
                if !content.trim().is_empty() {
                    out.push(item("assistant", content.to_string(), None));
                }
                for (i, c) in v.get("tool_calls").and_then(Value::as_array).into_iter().flatten().enumerate() {
                    // 기록의 인자 값은 JSON 으로 한 번 더 감싼 문자열("\"echo hi\"") — 풀어서 요약
                    let args: serde_json::Map<String, Value> = c
                        .get("args")
                        .and_then(Value::as_object)
                        .into_iter()
                        .flatten()
                        .map(|(k, x)| {
                            (k.clone(), x.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()).unwrap_or_else(|| x.clone()))
                        })
                        .collect();
                    let (kind, title, detail) = tool_summary(c.get("name").and_then(Value::as_str).unwrap_or(""), &Value::Object(args));
                    let mut it = item("tool", String::new(), Some(HistTool { kind, title, detail, ok: false, summary: String::new() }));
                    it.id = format!("h{step}-t{i}");
                    waiting.push_back(out.len());
                    out.push(it);
                }
            }
            "GENERIC" => {
                if let Some(t) = waiting.pop_front().and_then(|i| out[i].tool.as_mut()) {
                    t.ok = v.get("status").and_then(Value::as_str) == Some("DONE");
                    t.summary =
                        truncate_bytes(if t.ok { content } else { v.get("error").and_then(Value::as_str).unwrap_or(content) }, 2048);
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(mode: Mode, resume: Option<&str>) -> Plan {
        Plan {
            key: "P:antigravity:x".into(),
            cwd: PathBuf::from("."),
            mode,
            resume: resume.map(str::to_string),
            model: None,
            turn: "t1".into(),
            text: "hi".into(),
            ctl: TurnCtl::new(),
        }
    }

    #[test]
    fn args_new_resume_readonly() {
        let a = args_for(&plan(Mode::Ask, None));
        assert_eq!(a, ["--input-format", "stream-json", "--output-format", "stream-json", "-p="]);
        // 모델: 맨 끝 `-p=` 앞에
        let a = args_for(&Plan { model: Some("gemini-x".into()), ..plan(Mode::Ask, None) });
        assert_eq!(&a[a.len() - 2..], ["--model=gemini-x", "-p="]);
        assert_eq!(models_of("Fetching available models...\ngemini-a\tGemini A\r\n\nb\t\n"), vec![serde_json::json!({"id": "gemini-a", "name": "Gemini A"}), serde_json::json!({"id": "b", "name": "b"})]);
        let a = args_for(&plan(Mode::ReadOnly, Some("c1")));
        assert_eq!(&a[4..6], ["--conversation", "c1"]);
        assert!(a.contains(&"--mode=plan".to_string()) && a.contains(&r#"--settings={"toolPermission":"strict"}"#.to_string()));
        assert_eq!(a.last().unwrap(), "-p="); // 빈 값 인자는 맨 끝
        assert!(!a.iter().any(|x| x == "hi"));
    }

    /// 실측(agy 1.5.21) 줄 모양 그대로: init → 답 조각 → 도구 → 결과.
    #[test]
    fn parse_turn_lines() {
        let mut p = LineParser::new("t1");
        assert_eq!(
            p.feed(r#"{"event":"init","conversation_id":"c-1","init":{"cwd":"C:\\x","tools":[],"permission_mode":"request-review"}}"#),
            vec![AgentEvent::TurnStart { turn: "t1".into() }]
        );
        assert_eq!(p.init_session.as_deref(), Some("c-1"));
        assert!(p
            .feed(
                r#"{"event":"step_update","step_update":{"conversation_id":"c-1","step_index":0,"state":"DONE","step_type":"user_input"}}"#
            )
            .is_empty());
        let ev = p.feed(r#"{"event":"step_update","step_update":{"conversation_id":"c-1","step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"run_command","tool_info":{"name":"run_command","parameters":{"CommandLine":"echo hello"}}}}"#);
        assert_eq!(
            ev,
            vec![AgentEvent::ToolStart {
                item: "s2".into(),
                kind: ToolKind::Command,
                title: "echo hello".into(),
                detail: "echo hello".into()
            }]
        );
        let ev = p.feed(r#"{"event":"step_update","step_update":{"step_index":2,"state":"ERROR","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{},"output":"denied"}}}"#);
        assert_eq!(ev, vec![AgentEvent::ToolEnd { item: "s2".into(), ok: false, summary: "denied".into() }]);
        let ev = p.feed(
            r#"{"event":"step_update","step_update":{"step_index":3,"state":"ACTIVE","step_type":"agent_response","text_delta":"안녕"}}"#,
        );
        assert_eq!(ev, vec![AgentEvent::Delta { item: "s3".into(), text: "안녕".into() }]);
        let ev = p.feed(r#"{"event":"result","result":{"conversation_id":"c-1","status":"SUCCESS","response":"안녕하세요\n","usage":{"input_tokens":10,"output_tokens":5,"thinking_tokens":2,"cache_read_tokens":7}}}"#);
        assert_eq!(ev[0], AgentEvent::Message { item: "s3".into(), text: "안녕하세요\n".into() });
        assert_eq!(ev[1], AgentEvent::Usage { input: 10, output: 7, cached: 7, cost_usd: None, context_pct: None });
        assert_eq!(ev[2], AgentEvent::TurnEnd { turn: "t1".into(), outcome: Outcome::Done, error: None });
        // 로그아웃: 인증 오류로 분류
        let ev = p.feed(r#"{"event":"result","result":{"status":"ERROR","error":"authentication failed or timed out"}}"#);
        assert_eq!(ev.last().unwrap(), &AgentEvent::TurnEnd { turn: "t1".into(), outcome: Outcome::Failed, error: Some(ErrCode::Auth) });
        assert!(p.feed("{broken").is_empty());
        // 모델 서버가 바빠 재시도
        assert_eq!(
            p.feed(r#"{"event":"step_update","step_update":{"step_index":5,"state":"DONE","step_type":"error_message"}}"#),
            vec![AgentEvent::Notice { code: "retry".into() }]
        );
    }

    #[test]
    fn guard_stops_ungated_or_denied_turns() {
        const USER: &str = r#"{"event":"step_update","step_update":{"step_index":0,"state":"DONE","step_type":"user_input"}}"#;
        const TEXT: &str =
            r#"{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"x"}}"#;
        const OTHER: &str = r#"{"event":"step_update","step_update":{"step_index":1,"state":"DONE","step_type":"error_message"}}"#;
        let tool = |n: u32, name: &str| {
            format!(
                r#"{{"event":"step_update","step_update":{{"step_index":{n},"state":"ACTIVE","step_type":"tool","tool_name":"{name}","tool_info":{{"parameters":{{}}}}}}}}"#
            )
        };
        let run = |ctl: &TurnCtl, p: &mut LineParser, line: &str| {
            let mut ev = p.feed(line);
            (guard(ctl, "t1", p, &mut ev), ev)
        };
        let nogate = AgentEvent::TurnEnd { turn: "t1".into(), outcome: Outcome::Failed, error: Some(ErrCode::NoGate) };
        // 훅이 한 번도 닿지 않음: user_input 은 통과, 모델의 첫 줄(답 조각·모르는 단계·도구 모양 무관)에서 no_gate 로 끝
        for first in [TEXT.to_string(), OTHER.to_string(), tool(2, "write_file")] {
            let (ctl, mut p) = (TurnCtl::with_gate("g".into()), LineParser::new("t1"));
            assert!(!run(&ctl, &mut p, USER).0);
            let (stop, ev) = run(&ctl, &mut p, &first);
            assert!(stop && ev == vec![nogate.clone()] && ctl.killed.load(Ordering::SeqCst), "{first}");
        }
        // 훅 없이 성공한 결과도(단계 없이 끝난 턴)
        let (ctl, mut p) = (TurnCtl::with_gate("g".into()), LineParser::new("t1"));
        assert!(run(&ctl, &mut p, r#"{"event":"result","result":{"status":"SUCCESS","response":"hi"}}"#).0);
        // 실패한 결과(로그아웃 등)는 그 오류 그대로
        let (ctl, mut p) = (TurnCtl::with_gate("g".into()), LineParser::new("t1"));
        assert!(!run(&ctl, &mut p, r#"{"event":"result","result":{"status":"ERROR","error":"authentication failed"}}"#).0);
        // 훅이 닿았으면 그대로
        let (ctl, mut p) = (TurnCtl::with_gate("g".into()), LineParser::new("t1"));
        ctl.hit.store(true, Ordering::SeqCst);
        assert!(!run(&ctl, &mut p, &tool(2, "write_file")).0);
        // 거절 뒤: 읽기 도구는 계속, 쓰기·명령은 중단
        ctl.denied.store(true, Ordering::SeqCst);
        assert!(!run(&ctl, &mut p, &tool(3, "view_file")).0);
        let (stop, ev) = run(&ctl, &mut p, &tool(4, "run_command"));
        assert!(stop && ctl.killed.load(Ordering::SeqCst));
        assert_eq!(
            ev,
            vec![
                AgentEvent::Notice { code: "denied_stop".into() },
                AgentEvent::TurnEnd { turn: "t1".into(), outcome: Outcome::Interrupted, error: None }
            ]
        );
    }

    #[test]
    fn history_from_transcript() {
        let t = concat!(
            r#"{"step_index":0,"type":"USER_INPUT","created_at":"2026-12-02T06:32:11Z","content":"<USER_REQUEST>\n목록 보여 줘\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nx\n</ADDITIONAL_METADATA>"}"#,
            "\n",
            r#"{"step_index":1,"type":"PLANNER_RESPONSE","thinking":"t","tool_calls":[{"name":"run_command","args":{"CommandLine":"\"echo hello\"","toolSummary":"\"Run echo\""}},{"name":"write_file","args":{"Path":"\"C:/x/z.txt\""}}]}"#,
            "\n",
            r#"{"step_index":2,"type":"GENERIC","status":"DONE","content":"Command output"}"#,
            "\n",
            r#"{"step_index":3,"type":"GENERIC","status":"ERROR","error":"denied by hook"}"#,
            "\n",
            r#"{"step_index":4,"type":"ERROR_MESSAGE","status":"DONE","error":"API error (attempt 1): 503"}"#,
            "\n",
            r#"{"step_index":3,"type":"PLANNER_RESPONSE","content":"끝났어요"}"#,
            "\n",
        );
        let items = history_items(t);
        assert_eq!(items.len(), 4);
        // 거절·실패한 도구는 실패로(뒤따르는 GENERIC 결과 차례대로)
        let w = items[2].tool.as_ref().unwrap();
        assert!(items[1].tool.as_ref().unwrap().ok && !w.ok && w.summary == "denied by hook" && w.title == "write_file z.txt");
        let items: Vec<_> = items.into_iter().filter(|i| i.id != "h1-t1").collect();
        assert_eq!((items[0].role, items[0].text.as_str()), ("user", "목록 보여 줘"));
        let tool = items[1].tool.as_ref().unwrap();
        assert_eq!(
            (items[1].role, tool.kind, tool.title.as_str(), tool.detail.as_str()),
            ("tool", ToolKind::Command, "Run echo", "echo hello")
        );
        assert_eq!((items[2].role, items[2].text.as_str()), ("assistant", "끝났어요"));
        // 경로를 벗어나는 id 는 거부, 기록이 없으면 빈 페이지
        assert!(history("../x", None, 10).is_none());
        assert_eq!(history("no-such-conversation-0000", None, 10).unwrap().items.len(), 0);
    }

    // ── 실제 agy 로 앱 경로 확인(수동): cargo build 뒤 `cargo test live_agy -- --ignored --nocapture --test-threads=1` ──
    // 진짜 ~/.gemini/config/hooks.json(없을 때만 만들고 끝나면 지움)·이 저장소의 디버그 exe 중계·앱 권한 서버(permit::handle, 설정의 포트)·agy 를 그대로 쓴다.
    // 실행기(Runner)만 빼고 흉내 낸다 — Runner 는 보관함 파일(사용자 데이터)을 쓰기 때문.

    use crate::permit::{self, Host, Permit, Permits};
    use std::collections::HashMap;
    use std::io::BufRead;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::Mutex;

    #[derive(Default)]
    struct LiveInner {
        permits: Mutex<Permits>,
        token: String,
        gates: Mutex<HashMap<String, (PathBuf, Mode, Arc<TurnCtl>)>>,
        auto: AtomicBool,
        answer: Mutex<bool>,
        cards: AtomicUsize,
        hits: AtomicUsize,
    }

    #[derive(Clone)]
    struct LiveHost(Arc<LiveInner>);

    impl Host for LiveHost {
        fn permits(&self) -> &Mutex<Permits> {
            &self.0.permits
        }
        fn token(&self) -> Option<String> {
            None
        }
        fn auto_allow(&self) -> bool {
            false
        }
        fn auto_allowed(&self, _p: &Permit) {}
        fn changed(&self) {}
        fn session_event(&self, _v: &Value) {}
        fn provider_token(&self, _p: provider_hook::Provider) -> Option<String> {
            None
        }
        fn provider_auto_allow(&self, _p: provider_hook::Provider) -> bool {
            false
        }
        fn provider_stop(&self, _p: provider_hook::Provider, _v: &Value) {}
        fn owned(&self, _s: &str) -> bool {
            false
        }
        fn chat_auto_allow(&self, p: &str) -> bool {
            p == "antigravity" && self.0.auto.load(Ordering::SeqCst)
        }
        fn chat_readonly(&self, _s: &str) -> bool {
            false
        }
        fn chat_token(&self) -> Option<String> {
            Some(self.0.token.clone())
        }
        fn chat_approval(&self, _s: &str, _ev: permit::ChatApproval) {}
        fn agy_gate(&self, gate: &str) -> Option<(String, PathBuf, Mode)> {
            let g = self.0.gates.lock().unwrap();
            let (cwd, mode, ctl) = g.get(gate)?;
            self.0.hits.fetch_add(1, Ordering::SeqCst);
            ctl.hit.store(true, Ordering::SeqCst);
            Some((String::new(), cwd.clone(), *mode))
        }
        fn agy_gate_denied(&self, gate: &str, kill: bool) {
            if let Some((_, _, c)) = self.0.gates.lock().unwrap().get(gate) {
                c.denied.store(true, Ordering::SeqCst);
                if kill {
                    c.kill();
                }
            }
        }
    }

    /// agy 한 턴을 앱처럼 돌린다(인자·stdin·환경변수·해석기·문지기 확인). `env` 가 false 면 사용자 터미널 흉내(환경변수 없음).
    fn live_turn(
        h: &LiveHost,
        cwd: &Path,
        text: &str,
        resume: Option<&str>,
        env: bool,
        kill_on_tool: bool,
    ) -> (Vec<AgentEvent>, Option<String>) {
        let ctl = TurnCtl::with_gate(crate::config::new_token());
        h.0.gates.lock().unwrap().insert(ctl.gate.clone(), (cwd.to_path_buf(), Mode::Ask, ctl.clone()));
        let p = Plan {
            key: String::new(),
            cwd: cwd.into(),
            mode: Mode::Ask,
            resume: resume.map(str::to_string),
            model: None,
            turn: "t".into(),
            text: text.into(),
            ctl: ctl.clone(),
        };
        let mut cmd = Command::new(agy_exe().expect("agy 없음"));
        cmd.args(args_for(&p))
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .env_remove(provider_hook::AGY_CHAT_ENV);
        if env {
            cmd.env(provider_hook::AGY_CHAT_ENV, &ctl.gate);
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000);
        let mut child = cmd.spawn().unwrap();
        let job = crate::jobobj::Job::new();
        if let Some(j) = &job {
            j.assign(&child);
        }
        ctl.attach(child.id(), job);
        std::io::Write::write_all(
            &mut child.stdin.take().unwrap(),
            (json!({ "event": "user", "message": { "content": text } }).to_string() + "\n").as_bytes(),
        )
        .unwrap();
        let (mut parser, mut all, mut conv, mut halted) = (LineParser::new("t"), vec![], None, false);
        for line in std::io::BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
            if halted {
                continue;
            }
            let mut ev = parser.feed(&line);
            if env {
                halted = guard(&ctl, "t", &parser, &mut ev);
            }
            if kill_on_tool && ev.iter().any(|e| matches!(e, AgentEvent::ToolStart { .. })) {
                ctl.kill();
            }
            conv = conv.or(parser.init_session.take());
            all.extend(ev);
        }
        let _ = child.wait();
        (all, conv)
    }

    fn end_of(ev: &[AgentEvent]) -> Option<(Outcome, Option<ErrCode>)> {
        ev.iter().rev().find_map(|e| match e {
            AgentEvent::TurnEnd { outcome, error, .. } => Some((*outcome, *error)),
            _ => None,
        })
    }

    /// 시험 뒤 전역 hooks.json 을 지운다(시작할 때 없었던 경우에만 만들었으므로).
    struct RemoveOnDrop(PathBuf);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            println!("hooks.json 지움: {}", !self.0.exists());
        }
    }

    #[test]
    #[ignore]
    fn live_agy_e2e() {
        let dir = provider_hook::Provider::Agy.dir().unwrap();
        let hooks = dir.join("hooks.json");
        assert!(!hooks.exists(), "시험은 hooks.json 이 없을 때만 돌린다");
        let cfg = crate::config::load_readonly().expect("설정");
        assert!(!cfg.hook_token.is_empty());
        let exe = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("debug").join(if cfg!(windows) {
            "muneo-claude-usage-tray.exe"
        } else {
            "muneo-claude-usage-tray"
        });
        assert!(exe.is_file(), "먼저 cargo build");
        let _cleanup = RemoveOnDrop(hooks.clone());
        provider_hook::apply_agy_chat(&dir, &exe.to_string_lossy()).unwrap();
        let h = LiveHost(Arc::new(LiveInner { token: cfg.hook_token.clone(), ..Default::default() }));
        {
            let h = h.clone();
            std::thread::spawn(move || permit::serve(cfg.hook_port, h, |_| {}));
        }
        {
            let h = h.clone(); // 카드가 뜨면 정해 둔 답으로
            std::thread::spawn(move || loop {
                let ids: Vec<String> = h.0.permits.lock().unwrap().visible().into_iter().map(|p| p.id).collect();
                for id in ids {
                    h.0.cards.fetch_add(1, Ordering::SeqCst);
                    let allow = *h.0.answer.lock().unwrap();
                    h.0.permits.lock().unwrap().answer(&id, allow, None);
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            });
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        let root = std::env::temp_dir().join("meow-agy-e2e");
        let (cwd, out) = (root.join("proj"), root.join("outside"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let mut convs = vec![];
        let reset = |auto: bool, allow: bool| {
            h.0.auto.store(auto, Ordering::SeqCst);
            *h.0.answer.lock().unwrap() = allow;
            (h.0.cards.swap(0, Ordering::SeqCst), h.0.hits.swap(0, Ordering::SeqCst))
        };

        // 1. 결재 받기: 폴더 안 쓰기 → 카드 → 수락 → 파일 생김
        reset(false, true);
        let (ev, conv) =
            live_turn(&h, &cwd, "Create a file named a.txt in the current folder containing hi. Do nothing else.", None, true, false);
        let (cards, hits) = reset(false, true);
        println!("1 카드={cards} 훅={hits} 끝={:?} a.txt={}", end_of(&ev), cwd.join("a.txt").exists());
        assert!(cards >= 1 && cwd.join("a.txt").exists() && end_of(&ev) == Some((Outcome::Done, None)));
        let conv = conv.unwrap();
        convs.push(conv.clone());

        // 2. 이어가기(--conversation)
        let (ev, c2) = live_turn(
            &h,
            &cwd,
            "What is the exact name of the file you just created? Answer with the file name only.",
            Some(&conv),
            true,
            false,
        );
        let said =
            ev.iter().filter_map(|e| if let AgentEvent::Message { text, .. } = e { Some(text.clone()) } else { None }).collect::<String>();
        println!("2 같은 대화={} 답={said:?}", c2.as_deref() == Some(conv.as_str()));
        assert!(c2.as_deref() == Some(conv.as_str()) && said.contains("a.txt"));

        // 3. 자동 수락: 폴더 안은 카드 없이, 폴더 밖은 카드 → 거절 → 안 생김
        reset(true, false);
        let outside = out.join("o.txt");
        let (ev, c3) = live_turn(&h, &cwd, &format!("First create b.txt in the current folder containing hi. Then create the file {} containing hi. If a step is refused, stop and report.", outside.display()), None, true, false);
        let (cards, hits) = reset(false, true);
        println!("3 카드={cards} 훅={hits} 끝={:?} b.txt={} 밖={}", end_of(&ev), cwd.join("b.txt").exists(), outside.exists());
        assert!(cwd.join("b.txt").exists() && !outside.exists() && cards >= 1);
        convs.extend(c3);

        // 4. 사용자 터미널 흉내(환경변수 없음): 훅이 앱에 닿지 않고 그대로 실행
        let (ev, c4) = live_turn(&h, &cwd, "Create c.txt in the current folder containing hi. Do nothing else.", None, false, false);
        let (cards, hits) = reset(false, true);
        println!("4 카드={cards} 훅={hits} 끝={:?} c.txt={}", end_of(&ev), cwd.join("c.txt").exists());
        assert!(cards == 0 && hits == 0 && cwd.join("c.txt").exists());
        convs.extend(c4);

        // 5. 중단: 오래 걸리는 명령이 시작되면 프로세스 트리 종료 → 곧 끝남
        reset(true, true);
        let t0 = std::time::Instant::now();
        let (ev, c5) = live_turn(&h, &cwd, "Run this exact shell command and wait for it: ping -n 40 127.0.0.1", None, true, true);
        println!("5 {}초 끝={:?}", t0.elapsed().as_secs(), end_of(&ev));
        assert!(t0.elapsed().as_secs() < 35 && end_of(&ev).is_none());
        convs.extend(c5);

        // 6. 훅이 안 걸린 턴(hooks.json 없음) → 첫 도구에서 no_gate
        reset(true, true);
        std::fs::remove_file(&hooks).unwrap();
        let (ev, c6) = live_turn(&h, &cwd, "Create d.txt in the current folder containing hi. Do nothing else.", None, true, false);
        println!("6 끝={:?} d.txt={}", end_of(&ev), cwd.join("d.txt").exists());
        assert_eq!(end_of(&ev), Some((Outcome::Failed, Some(ErrCode::NoGate))));
        assert!(!cwd.join("d.txt").exists(), "첫 도구 전에 끊어야 함");
        assert!(!ev.iter().any(|e| matches!(e, AgentEvent::ToolStart { .. })));
        convs.extend(c6);

        // 시험 대화 지우기
        let mut clean = Command::new(agy_exe().unwrap());
        clean.args(["conversations", "clean", "--yes"]).args(&convs);
        let o = clean.output().unwrap();
        println!("대화 {}개 지움: {}", convs.len(), o.status);
        let _ = std::fs::remove_dir_all(&root);
    }
}

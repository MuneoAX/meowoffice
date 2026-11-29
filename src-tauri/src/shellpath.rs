//! macOS 로그인 셸 PATH 가져오기.
//!
//! Finder·LaunchAgent 로 뜬 앱은 PATH 가 `/usr/bin:/bin:/usr/sbin:/sbin` 뿐이라 `~/.local/bin`·`/opt/homebrew/bin`·nvm 에 설치된
//! claude·codex·gemini 를 못 찾고, 찾더라도 자식(`#!/usr/bin/env node`, git, MCP 서버)이 실패한다.
//! tauri-apps/fix-path-env-rs·sindresorhus/shell-env 처럼 시작할 때 로그인 셸(`$SHELL -ilc`)에서 PATH 를 한 번 읽어 프로세스 PATH 에 합친다.
//! 다른 환경변수는 건드리지 않는다(PATH 만 필요, 셸 rc 의 비밀값을 앱에 들이지 않음).

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// 셸 출력에서 PATH 를 골라낼 표시(rc 가 찍는 배너·ANSI 문자와 섞이지 않게).
const MARK: &str = "_MEOWFFICE_PATH_";
/// 셸 rc 가 고장 나 멈춰도 앱 시작을 막지 않도록 기다리는 최대 시간.
const TIMEOUT: Duration = Duration::from_secs(5);

/// 로그인 셸 PATH 를 프로세스 PATH 에 합친다. main 시작 직후, 자식 프로세스를 띄우는 스레드가 생기기 전에 1회 호출.
///
/// # 참조
/// `login_path`, `merge`. `main` 이 호출.
pub fn fix() {
    let cur = std::env::var("PATH").unwrap_or_default();
    let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/zsh".into());
    let t = Instant::now();
    match login_path(&shell) {
        Ok(p) => {
            let merged = merge(&p, &cur);
            let changed = merged != cur;
            if changed {
                std::env::set_var("PATH", &merged);
            }
            let home = std::env::var("HOME").unwrap_or_default();
            let hide = |s: &str| if home.is_empty() { s.to_string() } else { s.replace(&home, "~") }; // 로그에 사용자 이름 남기지 않음
            log::debug!("로그인 셸 PATH: {shell} {}ms · 변경 {changed} · 이전 {} → {}", t.elapsed().as_millis(), hide(&cur), hide(&merged));
        }
        Err(e) => log::warn!("로그인 셸 PATH 읽기 실패({shell}, {}ms): {e} — 기존 PATH 유지", t.elapsed().as_millis()),
    }
}

/// `$SHELL -ilc` 로 PATH 를 읽는다. `TIMEOUT` 안에 표시가 안 나오면 셸을 죽이고 Err.
///
/// 새 세션(setsid)에서 실행해 터미널(`tauri dev`)을 붙잡지 못하게 하고, 끝나면 그 프로세스 그룹을 정리한다.
///
/// # 인자
/// - `shell`: 셸 실행 파일 경로
///
/// # 반환
/// 셸의 PATH 문자열, 실행·시간 초과·표시 없음은 Err(사유).
fn login_path(shell: &str) -> Result<String, String> {
    let mut cmd = Command::new(shell);
    cmd.arg("-ilc")
        .arg(format!("printf '{MARK}%s{MARK}' \"$PATH\""))
        .env("DISABLE_AUTO_UPDATE", "true") // oh-my-zsh 자동 업데이트 질문 막기(shell-env 와 같음)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: setsid 는 async-signal-safe — fork 뒤 exec 전에 불러도 된다.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut out = child.stdout.take().ok_or("stdout 없음")?;
    let (tx, rx) = mpsc::channel();
    // rc 가 띄운 백그라운드 프로세스가 파이프를 쥐고 있어도 EOF 를 기다리지 않게, 닫는 표시가 보이면 바로 돌려준다.
    std::thread::spawn(move || {
        let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
        while let Ok(n @ 1..) = out.read(&mut chunk) {
            buf.extend_from_slice(&chunk[..n]);
            if let Some(p) = parse(&String::from_utf8_lossy(&buf)) {
                let _ = tx.send(p);
                return;
            }
        }
    });
    let got = rx.recv_timeout(TIMEOUT);
    // 셸(과 같은 그룹의 남은 자식)을 정리 — 아직 wait 전이라 pid 가 재사용되지 않았다.
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    let _ = child.wait();
    match got {
        Ok(p) => Ok(p),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(format!("{}초 시간 초과", TIMEOUT.as_secs())),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("출력에 PATH 표시 없음".into()),
    }
}

/// 셸 출력에서 두 `MARK` 사이 값을 꺼낸다.
fn parse(text: &str) -> Option<String> {
    let rest = &text[text.find(MARK)? + MARK.len()..];
    Some(rest[..rest.find(MARK)?].to_string())
}

/// 로그인 셸 PATH 를 앞에, 기존 PATH 를 뒤에 두고 빈 항목·중복을 뺀다(터미널과 같은 우선순위, 기존 항목은 잃지 않음).
fn merge(login: &str, cur: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for d in login.split(':').chain(cur.split(':')) {
        if !d.is_empty() && !out.contains(&d) {
            out.push(d);
        }
    }
    out.join(":")
}

/// Terminal.app 새 창에서 셸 명령줄을 실행한다. 인자는 이미 셸 인용된 명령줄이어야 한다.
///
/// AppleScript 문자열로 이스케이프해 `osascript` 로 넘기고 끝날 때까지 기다린다 — 자동화 권한(시스템 설정 › 개인정보 보호 및 보안 › 자동화)이
/// 거부되면 osascript 가 실패하므로 그 stderr 를 오류로 돌려준다. 처음엔 권한 묻는 창이 뜰 때까지 기다리므로 메인 스레드에서 부르지 않는다.
///
/// # 인자
/// - `sh`: Terminal 에서 실행할 셸 명령줄
///
/// # 반환
/// 성공하면 `Ok(())`, 실행 실패·osascript 오류는 `err.terminal` 문구.
///
/// # 참조
/// `main::open_local_session`·`main::claude_login`·`codex::spawn_login`(macOS) 이 호출.
pub fn run_in_terminal(sh: &str) -> Result<(), String> {
    let osa = sh.replace('\\', r"\\").replace('"', r#"\""#);
    let out = Command::new("osascript")
        .args(["-e", &format!("tell application \"Terminal\" to do script \"{osa}\""), "-e", "tell application \"Terminal\" to activate"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| crate::i18n::tf("err.terminal", &[("e", &e.to_string())]))?;
    // stderr 는 명령줄(사용자 경로)을 담을 수 있어 로그엔 종료 코드만
    log::debug!("Terminal 실행(osascript): 종료 코드 {:?}", out.status.code());
    if out.status.success() {
        return Ok(());
    }
    Err(crate::i18n::tf("err.terminal", &[("e", String::from_utf8_lossy(&out.stderr).trim())]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_skips_banner() {
        let out = format!("\x1b[1mWelcome\x1b[0m\n{MARK}/opt/homebrew/bin:/usr/bin{MARK}");
        assert_eq!(parse(&out).as_deref(), Some("/opt/homebrew/bin:/usr/bin"));
        assert_eq!(parse(&format!("{MARK}/usr/bin")), None); // 닫는 표시 전(읽는 중)
        assert_eq!(parse("no mark"), None);
    }

    #[test]
    fn merge_login_first_no_dups() {
        let m = merge("/Users/a/.local/bin:/opt/homebrew/bin:/usr/bin::/bin", "/usr/bin:/bin:/usr/sbin:/sbin");
        assert_eq!(m, "/Users/a/.local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin");
        assert_eq!(merge("", "/usr/bin:/bin"), "/usr/bin:/bin");
    }

    /// 실제 로그인 셸에서 PATH 를 읽는다(이 맥의 셸 rc 에 따라 다름).
    #[test]
    fn real_login_shell() {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let p = login_path(&shell).expect("로그인 셸 PATH");
        assert!(p.contains("/usr/bin"), "{p}");
    }
}

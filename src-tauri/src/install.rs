//! 대화 서비스(Antigravity·Claude Code·Codex) 설치 — 새 대화 창의 [설치] 단추.
//! 각 서비스의 공식 설치 명령(코드에 고정, 사용자 입력 없음)을 창 없이 실행하고, 끝나면 실행 파일을 다시 찾아 성공을 판정한다.
//! 공식 스크립트는 모두 받은 파일의 해시를 확인한 뒤 설치한다. 출력 꼬리는 실패 안내에만 쓰고 로그에는 넣지 않는다.

use crate::runner::{self, Service};
use serde::Serialize;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 설치 한 번의 시간 한도.
const LIMIT: Duration = Duration::from_secs(600);
/// 실패 안내에 보여 줄 출력 꼬리(바이트).
const TAIL: usize = 2048;
/// 지금 설치 중인 서비스(한 번에 하나만).
static BUSY: Mutex<Option<Service>> = Mutex::new(None);

/// 지금 설치 중인 서비스(없으면 None) — 화면 여러 곳이 같은 진행 상태를 보게 한다.
pub fn installing() -> Option<Service> {
    *BUSY.lock().unwrap()
}

/// 서비스별 공식 설치 명령(Windows: PowerShell, 그 밖: bash).
fn script(svc: Service) -> &'static str {
    #[cfg(windows)]
    match svc {
        Service::Antigravity => "irm https://antigravity.google/cli/install.ps1 | iex",
        Service::Claude => "irm https://claude.ai/install.ps1 | iex",
        Service::Codex => "irm https://chatgpt.com/codex/install.ps1 | iex",
    }
    #[cfg(not(windows))]
    match svc {
        Service::Antigravity => "curl -fsSL https://antigravity.google/cli/install.sh | bash",
        Service::Claude => "curl -fsSL https://claude.ai/install.sh | bash",
        Service::Codex => "curl -fsSL https://chatgpt.com/codex/install.sh | bash",
    }
}

/// 설치한 실행 파일을 지금 찾을 수 있는지(PATH 와 공식 설치 위치).
fn found(svc: Service) -> bool {
    match svc {
        Service::Antigravity => crate::runner_agy::agy_exe().is_some(),
        Service::Claude => crate::runner_claude::claude_exe().is_some(),
        Service::Codex => {
            crate::codex::forget_cli_path();
            crate::codex::cli_path().is_some()
        }
    }
}

/// 설치 결과. `tail` = 출력 끝부분(실패 안내용).
#[derive(Serialize)]
pub struct Installed {
    ok: bool,
    tail: String,
}

/// 서비스를 공식 설치 명령으로 설치한다(최대 10분). 끝나면 실행 파일을 다시 찾아 `ok` 를 정한다.
///
/// # 반환
/// `{ok, tail}`. 이미 다른 설치가 진행 중이면 `Err("busy")`, 실행 자체를 못 하면 오류 문자열.
///
/// # 참조
/// UI 의 `invoke('svc_install')`(office/chat.js) 가 호출.
#[tauri::command(async)]
pub fn svc_install(service: Service) -> Result<Installed, String> {
    {
        let mut b = BUSY.lock().unwrap();
        if b.is_some() {
            return Err("busy".into());
        }
        *b = Some(service);
    }
    let r = run(service);
    *BUSY.lock().unwrap() = None;
    r
}

/// 설치 명령을 띄우고 끝(또는 한도)까지 기다린다.
fn run(svc: Service) -> Result<Installed, String> {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("powershell");
        // 진행 막대를 끄면 내려받기가 빨라지고, 출력은 UTF-8 로. Codex 설치는 묻는 대신 기본값(묻기 = 끝나지 않음)
        c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command"])
            .arg(format!("$ProgressPreference='SilentlyContinue'; [Console]::OutputEncoding=[Text.Encoding]::UTF8; {}", script(svc)))
            .env("CODEX_NON_INTERACTIVE", "1")
            .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("/bin/bash");
        c.args(["-c", script(svc)]).env("CODEX_NON_INTERACTIVE", "1");
        c
    };
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    runner::own_process_group(&mut cmd);
    let t0 = Instant::now();
    log::info!("{} 설치 시작", svc.provider());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    // 출력은 두 갈래를 한 꼬리로 모은다. 설치기가 띄운 상주 프로세스가 파이프를 물고 있을 수 있어 읽기 스레드는 기다리지 않는다.
    let tail: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let pipes: [Option<Box<dyn Read + Send>>; 2] =
        [child.stdout.take().map(|p| Box::new(p) as _), child.stderr.take().map(|p| Box::new(p) as _)];
    for mut p in pipes.into_iter().flatten() {
        let t = tail.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = p.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let mut t = t.lock().unwrap();
                t.extend_from_slice(&buf[..n]);
                let over = t.len().saturating_sub(TAIL);
                t.drain(..over);
            }
        });
    }
    let code = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s.code();
        }
        if t0.elapsed() > LIMIT {
            log::warn!("{} 설치 시간 초과 — 종료", svc.provider());
            runner::kill_pid(child.id());
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(300));
    };
    std::thread::sleep(Duration::from_millis(200)); // 마지막 출력이 꼬리에 들어오게
    let ok = t0.elapsed() <= LIMIT && found(svc);
    log::info!("{} 설치 끝: 찾음={ok} code={code:?} {}초", svc.provider(), t0.elapsed().as_secs());
    let tail = String::from_utf8_lossy(&tail.lock().unwrap()).trim().to_string();
    Ok(Installed { ok, tail })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 실제 설치 명령(수동): 이미 설치된 Antigravity 로 창 없이 끝까지 도는지·중복 실행 거절. `cargo test live_install -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_install_agy() {
        let t = std::thread::spawn(|| svc_install(Service::Antigravity));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(svc_install(Service::Codex).err().as_deref(), Some("busy"));
        let r = t.join().unwrap().unwrap();
        println!("ok={} tail={}", r.ok, r.tail);
        assert!(r.ok);
    }
}

//! AI CLI 3종(Claude Code·Codex·Antigravity)의 설치 → 로그인 → 연동 단계 판정을 한 곳에 둔다.
//!
//! 단계(`Stage`, 위에서 먼저 맞는 것): installing(설치 중) → not_installed(실행 파일 없음) → logged_out(로그인 안 됨)
//! → linked(연동됨) → user_off(사용자가 직접 끔) → link_off(아직 연동 안 함 — 로그인 뒤 자동으로 켠다).
//! 로그인 중·연동 중·실패는 화면(`ui/onboard.js`)이 한 번의 누름 동안만 갖는 진행 상태라 여기 없다.
//! 로그인 여부를 알 수 없으면(`None`) 로그인된 것으로 보고 다음 단계로 넘긴다(화면이 따로 [로그인] 을 곁들인다).

use crate::config::Config;
use crate::runner::Service;
use serde::Serialize;

/// 서비스 하나의 온보딩 단계.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Installing,
    NotInstalled,
    LoggedOut,
    Linked,
    UserOff,
    LinkOff,
}

/// 입력 다섯 개를 단계 하나로.
///
/// # 인자
/// - `installing`: 지금 이 서비스를 설치하는 중
/// - `installed`: 실행 파일을 찾음
/// - `logged_in`: 로그인 여부(알 수 없으면 None)
/// - `linked`: 연동(훅 등록·사무실 표시)이 켜져 있음
/// - `user_off`: 사용자가 직접 연동을 끈 적이 있음
pub fn stage(installing: bool, installed: bool, logged_in: Option<bool>, linked: bool, user_off: bool) -> Stage {
    if installing {
        Stage::Installing
    } else if !installed {
        Stage::NotInstalled
    } else if logged_in == Some(false) {
        Stage::LoggedOut
    } else if linked {
        Stage::Linked
    } else if user_off {
        Stage::UserOff
    } else {
        Stage::LinkOff
    }
}

/// 사용자가 이 서비스 연동을 직접 끈 적이 있는지 — 자동 연동이 다시 켜지 않게.
///
/// `link_off` 목록에 있거나, 이 필드가 생기기 전 기록으로는 "기본 켬을 한 번 적용했는데 지금 꺼져 있음"(Claude·Antigravity)이면 끈 것으로 본다.
pub fn user_off(c: &Config, svc: Service) -> bool {
    c.link_off.iter().any(|n| n == svc.provider())
        || match svc {
            Service::Claude => c.perm_hook_defaulted && !c.permission_hook,
            Service::Codex => false,
            Service::Antigravity => c.agy_hook_defaulted && !c.agy_hook,
        }
}

/// 사용자가 연동을 껐는지(`off`)를 설정에 적는다(켜면 지움).
pub fn mark(c: &mut Config, svc: Service, off: bool) {
    c.link_off.retain(|n| n != svc.provider());
    if off {
        c.link_off.push(svc.provider().into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_order() {
        assert_eq!(stage(true, false, None, false, false), Stage::Installing);
        assert_eq!(stage(false, false, Some(true), true, false), Stage::NotInstalled);
        assert_eq!(stage(false, true, Some(false), true, false), Stage::LoggedOut);
        assert_eq!(stage(false, true, Some(true), true, true), Stage::Linked);
        assert_eq!(stage(false, true, Some(true), false, true), Stage::UserOff);
        assert_eq!(stage(false, true, Some(true), false, false), Stage::LinkOff);
        assert_eq!(stage(false, true, None, false, false), Stage::LinkOff); // 로그인 여부를 모르면 다음 단계로
        assert_eq!(serde_json::to_string(&Stage::NotInstalled).unwrap(), "\"not_installed\"");
    }

    #[test]
    fn user_off_remembers() {
        let mut c = Config::default();
        c.agy_hook = true;
        for s in [Service::Claude, Service::Codex, Service::Antigravity] {
            assert!(!user_off(&c, s), "{s:?}"); // 새 설치: 아무것도 끈 적 없음
        }
        mark(&mut c, Service::Codex, true);
        mark(&mut c, Service::Codex, true);
        assert_eq!(c.link_off, ["chatgpt"]);
        assert!(user_off(&c, Service::Codex));
        mark(&mut c, Service::Codex, false);
        assert!(!user_off(&c, Service::Codex));
        // 예전 기록: 기본 켬을 적용한 뒤 꺼져 있으면 사용자가 끈 것
        c.perm_hook_defaulted = true;
        c.agy_hook_defaulted = true;
        c.agy_hook = false;
        assert!(user_off(&c, Service::Claude) && user_off(&c, Service::Antigravity));
        c.permission_hook = true;
        assert!(!user_off(&c, Service::Claude));
    }

    /// 이 PC 의 실제 단계(수동, 읽기만): `cargo test live_stages -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_stages() {
        for s in crate::runner::chat_services(Some(true)) {
            println!("{}", serde_json::to_string(&s).unwrap());
        }
    }
}

//! 상시근로자 고양이 스킬 프리셋 — 저장소 `skills/meow-<id>/SKILL.md`(출처·라이선스는 `skills/VENDOR.json`)를 앱에 내장한다.
//!
//! 고른 스킬은 그 고양이에게 보내는 턴에서 **에이전트에 보내는 글에만** 사용자 글 뒤에 표식 블록으로 붙인다(`wrap`).
//! 화면 말풍선은 사용자 글 그대로 보이고, 기록을 다시 읽을 때는 `strip` 이 블록을 떼어 낸다. 세 실행기 공통(설치·재시작 없음).
//! 규칙: 스킬·사용자 글 본문은 로그에 남기지 않는다.

use crate::chatstore::Skill;
use serde_json::{json, Value};

/// 내장 프리셋(id, SKILL.md 원문). id 는 폴더 이름에서 `meow-` 를 뗀 것.
const PRESETS: &[(&str, &str)] = &[
    ("status-report", include_str!("../../skills/meow-status-report/SKILL.md")),
    ("stakeholder-update", include_str!("../../skills/meow-stakeholder-update/SKILL.md")),
    ("process-doc", include_str!("../../skills/meow-process-doc/SKILL.md")),
    ("copywriting", include_str!("../../skills/meow-copywriting/SKILL.md")),
    ("content-strategy", include_str!("../../skills/meow-content-strategy/SKILL.md")),
    ("write-spec", include_str!("../../skills/meow-write-spec/SKILL.md")),
    ("pre-mortem", include_str!("../../skills/meow-pre-mortem/SKILL.md")),
    ("svg-diagram", include_str!("../../skills/meow-svg-diagram/SKILL.md")),
    ("draft-response", include_str!("../../skills/meow-draft-response/SKILL.md")),
    ("ticket-triage", include_str!("../../skills/meow-ticket-triage/SKILL.md")),
    ("kb-article", include_str!("../../skills/meow-kb-article/SKILL.md")),
    ("variance-analysis", include_str!("../../skills/meow-variance-analysis/SKILL.md")),
    ("close-management", include_str!("../../skills/meow-close-management/SKILL.md")),
    ("reconciliation", include_str!("../../skills/meow-reconciliation/SKILL.md")),
    ("onboarding", include_str!("../../skills/meow-onboarding/SKILL.md")),
    ("performance-review", include_str!("../../skills/meow-performance-review/SKILL.md")),
    ("interview-prep", include_str!("../../skills/meow-interview-prep/SKILL.md")),
    ("review-contract", include_str!("../../skills/meow-review-contract/SKILL.md")),
    ("triage-nda", include_str!("../../skills/meow-triage-nda/SKILL.md")),
    ("legal-risk-assessment", include_str!("../../skills/meow-legal-risk-assessment/SKILL.md")),
    ("summarize-meeting", include_str!("../../skills/meow-summarize-meeting/SKILL.md")),
    ("brainstorm-okrs", include_str!("../../skills/meow-brainstorm-okrs/SKILL.md")),
    ("risk-assessment", include_str!("../../skills/meow-risk-assessment/SKILL.md")),
];

/// 직접 입력 스킬 길이 상한(바이트).
pub const CUSTOM_MAX: usize = 8 * 1024;
/// 스킬 블록 표식(사용자 글 뒤에 붙고, 기록을 다시 읽을 때 이 줄부터 떼어 낸다).
const OPEN: &str = "<meowffice-skill>";
const CLOSE: &str = "</meowffice-skill>";

/// frontmatter(`---` 로 둘러싼 머리)를 뗀 본문.
fn body(raw: &str) -> &str {
    let t = raw.trim_start_matches('\u{feff}');
    let Some(rest) = t.strip_prefix("---").filter(|r| r.starts_with('\n') || r.starts_with("\r\n")) else { return t.trim() };
    match rest.find("\n---") {
        Some(i) => rest[i + 4..].trim(),
        None => t.trim(),
    }
}

/// 프리셋 id 가 있는지.
pub fn known(id: &str) -> bool {
    PRESETS.iter().any(|(k, _)| *k == id)
}

/// 고른 스킬의 본문(프리셋이 우선, 없으면 직접 입력). 없거나 모르는 프리셋이면 None.
pub fn text(s: &Skill) -> Option<String> {
    if let Some(id) = s.preset.as_deref() {
        return PRESETS.iter().find(|(k, _)| *k == id).map(|(_, raw)| body(raw).to_string());
    }
    s.custom.as_deref().map(str::trim).filter(|c| !c.is_empty()).map(str::to_string)
}

/// 에이전트에 보낼 글: 사용자 글 + 스킬 블록(스킬 본문 + 답 언어 한 줄).
pub fn wrap(user: &str, skill: &str) -> String {
    format!(
        "{user}\n\n{OPEN}\nApply the following skill instructions to the request above. Work only from what the user gives you in this conversation.\n\n{skill}\n\n{}\n{CLOSE}",
        crate::i18n::t("skill.reply_lang")
    )
}

/// 보낸 스킬의 표식(본문 + 지금 답 언어). 대화에 이미 보낸 것과 같으면 다시 붙이지 않는다.
pub fn stamp(skill: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (skill, crate::i18n::t("skill.reply_lang")).hash(&mut h);
    h.finish().max(1)
}

/// 제목용: 스킬 표식 앞까지만(미리보기처럼 잘려 닫는 표식이 없어도).
pub fn title_part(text: &str) -> &str {
    text.find(OPEN).map_or(text, |i| text[..i].trim_end())
}

/// 기록의 사용자 글에서 스킬 블록을 뗀다(블록이 없으면 그대로).
pub fn strip(text: &str) -> &str {
    match text.find(&format!("\n\n{OPEN}")) {
        Some(i) if text.trim_end().ends_with(CLOSE) => &text[..i],
        _ => text,
    }
}

/// 프리셋 목록(id·본문). 이름은 화면 사전(`resident.skill.<id>`)에서.
///
/// # 참조
/// UI 의 `invoke('skill_presets')`(office/chat.js 새 대화 창·office/resident.js) 가 호출.
#[tauri::command]
pub fn skill_presets() -> Vec<Value> {
    PRESETS.iter().map(|(id, raw)| json!({ "id": id, "body": body(raw) })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 내장 프리셋 검사(scripts 대신): 글만, 허용 frontmatter 필드, 로드 때 실행 줄 없음, 크기 상한, 참조 파일 부름 없음.
    #[test]
    fn presets_are_plain_and_small() {
        for (id, raw) in PRESETS {
            assert!(raw.len() <= 16 * 1024, "{id} 크기");
            let raw = raw.replace("\r\n", "\n");
            let fm = raw.strip_prefix("---\n").and_then(|r| r.split_once("\n---\n")).map(|(f, _)| f).expect("frontmatter");
            for line in fm.lines().filter(|l| !l.starts_with(' ')) {
                let k = line.split(':').next().unwrap();
                assert!(["name", "description", "license", "metadata"].contains(&k), "{id}: {k}");
            }
            assert!(fm.contains(&format!("name: meow-{id}")), "{id} 이름");
            assert!(fm.contains("license: MIT") || fm.contains("license: Apache-2.0") || fm.contains("license: Complete terms in LICENSE.txt"), "{id} 라이선스"); // 우리 스킬은 개인 무료 사용 허락(LICENSE.txt)
            let b = body(&raw);
            assert!(!b.is_empty() && !b.starts_with("---"));
            assert!(!b.lines().any(|l| l.trim_start().starts_with("!`")), "{id}: 로드 때 실행 줄");
            assert!(!b.contains("references/") && !b.contains("$ARGUMENTS") && !b.contains("~~"), "{id}: 없는 참조");
        }
    }

    #[test]
    fn wrap_then_strip_returns_user_text() {
        let w = wrap("주간 보고 써 줘", "Do X.");
        assert!(w.starts_with("주간 보고 써 줘\n\n<meowffice-skill>") && w.contains("Do X.") && w.contains(crate::i18n::t("skill.reply_lang")));
        assert_eq!(strip(&w), "주간 보고 써 줘");
        assert_eq!(strip(&format!("{w}\n")), "주간 보고 써 줘");
        assert_eq!(strip("그냥 글\n\n<meowffice-skill> 만 있음"), "그냥 글\n\n<meowffice-skill> 만 있음");
    }

    #[test]
    fn title_part_cuts_truncated_block_and_stamp_differs() {
        let w = wrap("주간 보고 써 줘", "Do X.");
        assert_eq!(title_part(&w), "주간 보고 써 줘");
        assert_eq!(title_part(&w[..w.len() - 30]), "주간 보고 써 줘"); // 미리보기처럼 잘림
        assert_eq!(title_part("그냥 제목"), "그냥 제목");
        assert!(stamp("a") != stamp("b") && stamp("a") == stamp("a") && stamp("a") != 0);
    }

    #[test]
    fn text_prefers_preset_and_skips_unknown() {
        let p = |s: &str| Skill { preset: Some(s.into()), custom: Some("c".into()) };
        assert!(text(&p("status-report")).is_some_and(|t| t.contains("Status Report") && !t.contains("license:")));
        assert_eq!(text(&p("nope")), None);
        assert_eq!(text(&Skill { preset: None, custom: Some("  내 지시  ".into()) }).as_deref(), Some("내 지시"));
        assert_eq!(text(&Skill { preset: None, custom: Some("  ".into()) }), None);
        assert_eq!(text(&Skill::default()), None);
        assert!(known("pre-mortem") && !known("x"));
    }
}

# NOTICE

## 상표 (Trademarks)

Meowffice 는 비공식 앱이며 아래 회사들과 제휴하거나 승인·후원을 받지 않았습니다.
Meowffice is an unofficial app, not affiliated with, endorsed or sponsored by the companies below.

| 이름·로고 | 권리자 | 앱에서 쓰는 곳 |
|---|---|---|
| Claude, Claude Code, Anthropic | Anthropic PBC | 사용량·세션이 어느 서비스 것인지 표시 (`ui/office/models/logos/claude.svg` 등) |
| ChatGPT, Codex, OpenAI | OpenAI | 같음 (`chatgpt.svg`) |
| Gemini, Antigravity, Google | Google LLC | 같음 (`gemini.svg`, `antigravity.png`) |

이 이름과 로고는 해당 서비스를 가리키는 용도로만 쓰며, MIT 라이선스는 이 상표들에 어떤 권리도 주지 않습니다.
The MIT license of this repository grants no rights to these trademarks.

## AI 로 만든 자산

| 자산 | 만든 방법 | 조건 |
|---|---|---|
| 고양이 3D 모델 (`ui/office/models/cats/cat_*.glb`, 동작 `anims_*.glb`) | Hi3D 로 생성한 모델을 Blender 로 다듬고 뼈대·동작을 붙임 | **Generated with Hi3D** — Hi3D 무료 이용 조건에 따라 상업 이용 시 표기 ([출처](assets/licenses/hi3d/SOURCE.md)) |
| 품종 털 무늬 일부 (`ui/office/models/cats/skins/*.webp`) | Google Gemini 이미지 생성 결과를 참고해 제작 | Google 은 생성물의 소유권을 주장하지 않음(Gemini API 추가 약관). [출처](assets/licenses/gemini/SOURCE.md) |

## 그 밖의 외부 자산

- Kenney 모델(가구·자연·생존·배) — CC0, [assets/licenses/](assets/licenses/)
- Poly Haven 텍스처, OpenGameArt 소리 — CC0, [assets/licenses/](assets/licenses/)
- Babylon.js — Apache-2.0, [ui/vendor/babylon/license.md](ui/vendor/babylon/license.md)

## 스킬 프리셋 (`skills/`)

상시근로자 고양이의 스킬 프리셋은 아래 공개 저장소의 글 스킬을 고정 커밋에서 받아 다듬은 것입니다. 각 폴더에 원본 라이선스(`LICENSE.txt`)를 함께 두었고, 저장소·커밋·원본 경로·바꾼 내용은 [skills/VENDOR.json](skills/VENDOR.json) 에 적었습니다.

| 프리셋 | 원본 | 라이선스 |
|---|---|---|
| meow-status-report, meow-process-doc, meow-stakeholder-update, meow-write-spec | [anthropics/knowledge-work-plugins](https://github.com/anthropics/knowledge-work-plugins) @ `93a4bd1e3f6d` | Apache-2.0 — 수정함(커넥터·명령 절 제거, frontmatter 교체) |
| meow-draft-response, meow-ticket-triage, meow-kb-article, meow-variance-analysis, meow-close-management, meow-reconciliation, meow-onboarding, meow-performance-review, meow-interview-prep, meow-review-contract, meow-triage-nda, meow-legal-risk-assessment, meow-risk-assessment | [anthropics/knowledge-work-plugins](https://github.com/anthropics/knowledge-work-plugins) @ `93a4bd1e3f6d` | Apache-2.0 — 수정함(frontmatter 교체, 일부는 명령·커넥터·로컬 설정 파일 절 제거) |
| meow-copywriting, meow-content-strategy | [coreyhaines31/marketingskills](https://github.com/coreyhaines31/marketingskills) @ `68882ca594fc` | MIT, Copyright (c) 2025 Corey Haines |
| meow-pre-mortem, meow-summarize-meeting, meow-brainstorm-okrs | [phuryn/pm-skills](https://github.com/phuryn/pm-skills) @ `9af7bfd0bc47` | MIT, Copyright (c) 2026 Pawel Huryn |
| meow-svg-diagram | 이 저장소에서 직접 작성(맞는 공개 스킬 없음) | MIT (이 저장소 LICENSE) |

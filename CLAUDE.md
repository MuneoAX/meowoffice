# Meowffice 작업 원칙

Tauri v2 트레이 앱(Rust `src-tauri/`, 바닐라 JS `ui/`, Babylon.js 3D `ui/office/`). Windows 10/11 · macOS 지원.

## 빌드·실행

```sh
npm ci
cd src-tauri && cargo build && cargo test   # 개발 빌드·테스트
npm run dev                                 # tauri dev (식별자 co.kr.muneo.usage-tray.dev — src-tauri/tauri.dev.conf.json)
node scripts/i18n-check.mjs                 # 번역 누락·하드코딩 문구 검사
```

- `npm run dev` 는 식별자를 `co.kr.muneo.usage-tray.dev` 로 바꿔 띄워(single-instance 가 식별자로 구분) 설치본이 떠 있어도 따로 뜬다. `npx tauri dev`·`cargo run` 처럼 덮어쓰기 없이 띄우면 식별자가 설치본과 같아 설치본에 넘어가니 설치본을 먼저 종료한다.
- 데이터 폴더(설정·로그, `co.kr.muneo.muneo-claude-usage-tray`)와 자동 시작 LaunchAgent(`co.kr.muneo.usage-tray`)는 식별자와 무관하게 설치본과 같이 쓴다.

## 진행 방식

- 작업을 끝까지 완료하기 전에는 멈추지 않는다. "계속할까요?"라고 묻지 말고 그냥 계속 진행한다.
- 무언가를 삭제하기 전에만 사용자에게 묻는다.
- 분석이나 감사(audit)를 요청받으면 보고서부터 먼저 제출하고, 코드는 아무것도 수정하지 않는다.
- 마지막에는 작업 과정을 전혀 보지 못한 사람도 이해할 수 있도록 핵심 요점을 먼저, 쉬운 말로 요약해서 마무리한다.

## 설계와 구현

- 앱에 숨어 있는 암묵적 상태 머신(implicit state machines)을 모두 찾아낸다. 기존 기능을 망가뜨리지 않는 선에서 사용자 경험(UX), 개발자 경험(DX), 에이전트 경험(AX) 세 가지를 모두 향상시키는 최선의 결정을 내린다.
- 익숙하지 않은 기능을 처음부터 맨땅에 구현하지 않는다. GitHub 에서 관련 오픈소스 프로젝트들을 검색해 각 프로젝트의 접근 방식을 비교한 다음 작업을 시작한다.
- 큰 변경을 하기 전에 먼저 따진다: 오늘 똑같은 목표로 처음부터 다시 시작한다면, 지금 코드에서 여전히 남겨 두어야 할 것은 무엇인가?

## 버그 처리

- 각 버그의 발생 빈도와 심각도를 1~10점으로 매긴다. 두 점수의 곱이 5 미만이면 코드는 건드리지 않고 비공개 목록(`~/dev/.claude/mac-backlog.md`)에만 적는다.
- GitHub 이슈·토론 등 공개된 곳에 버그·감사 내용을 올리지 않는다(저장소가 공개라 누구나 본다).
- 커밋·PR·태그 메시지에 AI 도구 문구(Co-Authored-By 트레일러, "Generated with …", 도구·회사 이름)를 넣지 않는다. push 전에 `git log <원격>..HEAD --format=%B` 를 훑어 0건인지 확인한다.
- 아무도 요청하지 않은 드문 사례나 미래의 상황까지 대비해 설계하지 않는다.
- 리팩토링을 적용할 때는 버그가 생길 가능성을 줄인다. 현재 버그 유입 확률을 먼저 분석한 다음, 설계를 개선하고 목표치([목표 %])에 도달할 때까지 다시 측정하는 과정을 반복한다.

## 디버그 로그

- 원인을 추측하기 전에 디버그 로그로 확인한다. 판단 분기(창 열기·닫기, 포커스, 알림 창 표시 등)에는 입력값과 결론을 `log::debug!` 로 남긴다.
- 로그 위치: macOS `~/Library/Application Support/co.kr.muneo.muneo-claude-usage-tray/logs/YYYY-MM-DD.log`, Windows `%LOCALAPPDATA%\muneo\muneo-claude-usage-tray\data\logs\`.
- 개인정보(토큰, 사용자 경로의 이름 등)는 로그에 남기지 않는다(`remotelog.rs` 의 마스킹 규칙을 따른다).

## CI 감사 — 요청할 때만

- `gh` 로 최근 150번의 CI 실행 기록을 가져온 뒤, 각 작업의 소요 시간을 세 단계로 나누어 분석한다: 1) 머신 할당 대기 시간, 2) 셋업 시간(체크아웃, 의존성 설치, 캐시 복원), 3) 실제 작업 실행 시간.
- 가장 느린 5개 작업과 각 단계별 소요 시간(초)을 나열한다.

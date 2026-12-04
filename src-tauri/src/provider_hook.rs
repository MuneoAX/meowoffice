//! ChatGPT(Codex)·Antigravity 공식 훅 연동 — 설치/제거 + 응답 형식.
//! 두 서비스 모두 HTTP 훅이 없어 command 훅만 가능 → 이 앱 exe 의 `--hook <codex|agy> <이벤트>` 중계 모드(relay.rs)를 등록한다.
//! 쓰는 파일은 정확히 둘뿐: `~/.codex/hooks.json`(CODEX_HOME 우선), `~/.gemini/config/hooks.json`. 그 밖의 파일·키(notify 등)는 건드리지 않는다.
//! 정책은 hook.rs 와 같다: Codex 는 사용자가 켤 때만 설치, Antigravity 는 기본 켬(config.rs `agy_hook`, 0.5.2 부터) · 최초 수정 전 백업(`hooks.json.muneo-bak`) · 기존 내용과 병합(키 순서 보존) ·
//! 끄면 우리 항목만 제거 · 임시 파일에 쓴 뒤 이름 바꾸기.
//! 훅 명령 문자열은 고정(포트·토큰은 중계 모드가 설정 파일에서 읽음) — Codex 의 신뢰(trust)가 명령 문자열에 묶이기 때문.

use crate::i18n;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// 권한 요청 훅 timeout(초).
///
/// `permit::WAIT`(110) 보다 길어야 앱이 먼저 빈 응답으로 넘겨줄 수 있음.
///
/// # 참조
/// `codex_entry`, `agy_entry`(PreToolUse)가 사용.
pub const HOOK_TIMEOUT: u64 = 120;
/// 응답 완료(Stop) 훅 timeout(초) — 앱이 즉시 응답.
///
/// # 참조
/// `agy_entry` 가 Stop 항목에 사용.
const STOP_TIMEOUT: u64 = 10;
/// Antigravity hooks.json 의 최상위 키(훅 이름).
///
/// # 참조
/// `strip_agy`, `agy_entry`, `apply`, `installed_command` 가 사용.
const AGY_NAME: &str = "meowffice";
/// 오피스 채팅(앱이 띄운 agy 턴) 문지기 항목의 최상위 키. IDE 연동 항목(`AGY_NAME`)과 같은 파일에 따로 둔다.
const AGY_CHAT_NAME: &str = "meowffice-chat";
/// 앱이 띄운 agy 턴에만 넣는 환경변수(값 = 턴 토큰). 이 값이 없으면 채팅 훅은 아무것도 하지 않고 끝난다(사용자 터미널·IDE 의 agy).
pub const AGY_CHAT_ENV: &str = "MEOWFFICE_AGY_CHAT";
/// 앱이 띄운 agy 턴에 넣는 이 앱 권한 서버의 실제 포트(설정 포트를 다른 인스턴스가 쥐었을 때도 채팅 결재가 이 앱으로 오게).
pub const AGY_PORT_ENV: &str = "MEOWFFICE_AGY_PORT";
/// 채팅 결재 훅 timeout(초) — 앱의 결재 대기(`permit::CHAT_WAIT` 29분)보다 길어야 앱이 먼저 거절로 답한다.
const CHAT_HOOK_TIMEOUT: u64 = 1800;
/// 채팅 핑(PreInvocation) 훅 timeout(초) — 앱이 바로 답한다.
const CHAT_PING_TIMEOUT: u64 = 10;

/// 훅을 연동하는 외부 AI 서비스 종류.
///
/// # 참조
/// 설치(`apply`)·중계(`relay.rs`)·응답 형식 함수가 구분 기준으로 사용.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provider {
    /// ChatGPT Codex (설정·사무실 키 "chatgpt").
    Codex,
    /// Antigravity (키 "antigravity").
    Agy,
}

/// `Provider` 의 인자·키·훅 파일 위치 조회 메서드.
impl Provider {
    /// `--hook` 명령줄 인자로 쓰는 서비스 이름.
    ///
    /// # 반환
    /// Codex 는 "codex", Antigravity 는 "agy".
    ///
    /// # 참조
    /// `marker`, `command_line`, `dir` 이 사용. `Provider::from_arg` 의 역.
    pub fn arg(self) -> &'static str {
        match self {
            Provider::Codex => "codex",
            Provider::Agy => "agy",
        }
    }
    /// 사무실·카드에서 쓰는 서비스 키.
    ///
    /// # 반환
    /// Codex 는 "chatgpt", Antigravity 는 "antigravity".
    pub fn key(self) -> &'static str {
        match self {
            Provider::Codex => "chatgpt",
            Provider::Agy => "antigravity",
        }
    }
    /// `--hook` 인자를 서비스로 해석한다.
    ///
    /// # 인자
    /// - `s`: 명령줄 인자 문자열
    ///
    /// # 반환
    /// "codex" → Codex, "agy" → Agy, 그 밖은 None.
    ///
    /// # 참조
    /// `relay::run` 이 호출.
    pub fn from_arg(s: &str) -> Option<Self> {
        match s {
            "codex" => Some(Provider::Codex),
            "agy" => Some(Provider::Agy),
            _ => None,
        }
    }
    /// 훅 명령 문자열 안에서 이 앱의 항목임을 알아보는 표식.
    ///
    /// # 반환
    /// `--hook <인자>` 문자열.
    ///
    /// # 참조
    /// `is_ours_command`, `agy_entry_ours` 가 사용.
    fn marker(self) -> String {
        format!("--hook {}", self.arg())
    }
    /// 서비스의 훅 파일이 있는 디렉터리.
    ///
    /// debug 빌드에서는 환경변수 MUNEO_PROVIDER_HOOK_DIR(시험용)이 비어 있지 않으면 그 아래 `<인자>` 폴더를 쓴다 — 실제 ~/.codex·~/.gemini 를 건드리지 않고 확인하려고.
    /// 그 밖에 Codex 는 `codex::codex_home()`(CODEX_HOME 우선), Antigravity 는 홈 아래 `.gemini/config`.
    ///
    /// # 반환
    /// 디렉터리 경로. 홈 등을 알 수 없으면 None.
    ///
    /// # 참조
    /// `codex::codex_home` 호출. `read_agy_config` 가 호출.
    pub fn dir(self) -> Option<PathBuf> {
        #[cfg(debug_assertions)]
        if let Some(d) = std::env::var_os("MUNEO_PROVIDER_HOOK_DIR").filter(|v| !v.is_empty()) {
            return Some(PathBuf::from(d).join(self.arg()));
        }
        match self {
            Provider::Codex => crate::codex::codex_home(),
            Provider::Agy => directories::BaseDirs::new().map(|b| b.home_dir().join(".gemini").join("config")),
        }
    }
}

/// 훅 명령줄에서 따옴표 없이 안전하지 않은 문자(공백·cmd 특수문자).
///
/// Codex·Antigravity 가 문자열을 `cmd /c` 로 넘기는 방식이 확인되지 않았고 표준 인자 이스케이프는 따옴표 경로를 깨뜨리므로,
/// Windows 에서는 이런 문자가 없는 경로만 등록한다.
///
/// # 참조
/// `has_unsafe` 가 사용.
const UNSAFE_CHARS: &[char] = &[' ', '&', '^', '%', '(', ')', '!', ';', ',', '=', '\''];

/// 경로에 `UNSAFE_CHARS` 가 하나라도 들어 있는지 확인한다.
///
/// # 인자
/// - `path`: 검사할 exe 경로
///
/// # 반환
/// 위험 문자가 있으면 true.
///
/// # 참조
/// `hook_exe_with` 가 호출.
fn has_unsafe(path: &str) -> bool {
    path.contains(UNSAFE_CHARS)
}

/// 훅에 등록할 exe 경로를 정한다(순수 함수).
///
/// 위험 문자가 없으면 그대로 쓴다. 있으면 `resolve`(8.3 짧은 경로)로 바꾼 값을 쓰되,
/// 짧은 경로를 못 얻거나 비어 있거나 여전히 위험 문자가 있으면 오류를 낸다(연동을 켜지 않음).
///
/// # 인자
/// - `path`: 이 앱 exe 경로
/// - `resolve`: 짧은 경로로 바꾸는 함수(실패 시 None)
///
/// # 반환
/// 등록할 경로. 위험 문자를 없앨 수 없으면 설치 폴더를 옮기라는 안내가 담긴 `Err`.
///
/// # 참조
/// `has_unsafe` 호출. `hook_exe` 와 시험이 호출.
pub fn hook_exe_with(path: &str, resolve: impl Fn(&str) -> Option<String>) -> Result<String, String> {
    if !has_unsafe(path) {
        return Ok(path.to_string());
    }
    match resolve(path) {
        Some(s) if !s.is_empty() && !has_unsafe(&s) => Ok(s),
        _ => Err(i18n::tf("hookfile.unsafe_path", &[("path", path)])),
    }
}

/// macOS 가 앱을 다음 실행 때 사라지는 경로에서 띄웠는지 판정한다(순수 함수).
///
/// 격리 속성이 붙은 앱(브라우저로 받은 DMG 에서 바로 연 경우 포함)은 App Translocation 으로 `/private/var/folders/…/AppTranslocation/<uuid>/d/…` 의
/// 읽기 전용 사본에서 실행된다. 이 경로를 훅·자동시작에 적으면 다음 실행부터 깨진다. `/Volumes/…` 는 외장 디스크 설치일 수 있어 막지 않는다.
///
/// # 인자
/// - `path`: 이 앱 exe 경로
///
/// # 반환
/// 임시 위치면 true.
///
/// # 참조
/// `hook_exe`(비 Windows), `autostart::apply`(macOS) 가 호출.
pub fn temp_location(path: &str) -> bool {
    path.contains("/AppTranslocation/")
}

/// 이 PC 에서 훅에 쓸 exe 경로를 정한다.
///
/// Windows 는 `hook_exe_with` 로 위험 문자가 있으면 짧은 경로로 바꾸고, 그 외 OS 는 그대로 쓰되(특수문자는 `command_line` 이 작은따옴표로 감쌈)
/// 앱이 임시 위치(`temp_location`)에서 실행 중이면 등록하지 않는다.
///
/// # 인자
/// - `path`: 이 앱 exe 경로
///
/// # 반환
/// 등록할 경로. Windows 에서 안전한 경로를 얻지 못하거나, 그 밖의 OS 에서 임시 위치면 `Err`(문자열).
///
/// # 참조
/// `hook_exe_with`, `short_path`(Windows), `temp_location` 호출.
pub fn hook_exe(path: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        hook_exe_with(path, short_path)
    }
    #[cfg(not(windows))]
    {
        let temp = temp_location(path);
        log::debug!("훅 exe 경로 검사: 임시 위치 {temp}");
        if temp {
            return Err(i18n::t("app.temp_location").into());
        }
        Ok(path.to_string())
    }
}

/// Windows 8.3 짧은 경로를 구한다.
///
/// `\\?\` 접두를 떼고 `GetShortPathNameW`(버퍼 1024 글자)를 호출한다.
///
/// # 인자
/// - `path`: 원래 경로
///
/// # 반환
/// 짧은 경로. 호출 실패이거나 버퍼에 담기지 않으면 None.
///
/// # 참조
/// `hook_exe` 가 `hook_exe_with` 의 `resolve` 로 넘긴다.
#[cfg(windows)]
fn short_path(path: &str) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    let p = path.strip_prefix(r"\\?\").unwrap_or(path);
    let wide: Vec<u16> = std::ffi::OsStr::new(p).encode_wide().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u16; 1024];
    // SAFETY: wide 는 NUL 로 끝나는 유효한 버퍼, buf 는 길이를 함께 넘김.
    let n = unsafe { windows_sys::Win32::Storage::FileSystem::GetShortPathNameW(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } as usize;
    (n > 0 && n < buf.len()).then(|| String::from_utf16_lossy(&buf[..n]))
}

/// 훅 명령 문자열을 만든다.
///
/// Windows 는 `hook_exe` 로 안전한 경로만 들어오므로 따옴표 없이 쓰고(공백이 남으면 큰따옴표), 그 밖의 OS 는 `sh_quote` 로 셸 인용한다.
/// 형식은 `<exe> --hook <서비스> <이벤트>`. 포트·토큰은 넣지 않는다(중계 모드가 설정 파일에서 읽음).
///
/// # 인자
/// - `exe`: 훅에 쓸 exe 경로(`hook_exe` 결과)
/// - `p`: 서비스
/// - `event`: 이벤트 인자 문자열("permission", "pretool", "stop")
///
/// # 반환
/// 명령 문자열.
///
/// # 참조
/// `codex_entry`, `agy_entry`, `apply` 가 사용.
pub fn command_line(exe: &str, p: Provider, event: &str) -> String {
    #[cfg(windows)]
    let quoted = if exe.contains(' ') { format!("\"{exe}\"") } else { exe.to_string() };
    #[cfg(not(windows))]
    let quoted = sh_quote(exe);
    format!("{quoted} --hook {} {event}", p.arg())
}

/// POSIX 셸용으로 인용한다 — Codex·Antigravity 가 훅 명령을 셸로 실행하므로 `$` `` ` `` `"` `'` `(` `&` `;` 등이 든 경로가 깨지거나 주입되지 않게.
///
/// 안전한 문자만 있으면 그대로 둔다(이미 등록된 명령이 바뀌면 Codex 가 다시 신뢰를 요구하므로). 그 밖은 작은따옴표로 감싸고 안의 `'` 는 `'\''` 로 바꾼다.
///
/// # 인자
/// - `s`: 인용할 문자열
///
/// # 반환
/// 셸에 그대로 넣을 수 있는 문자열.
///
/// # 참조
/// `command_line`(비 Windows) 이 호출.
#[cfg(not(windows))]
fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+:@%,=".contains(c)) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// 훅 파일 경로를 구한다.
///
/// # 인자
/// - `dir`: `Provider::dir` 결과
///
/// # 반환
/// `<dir>/hooks.json`.
fn file_of(dir: &Path) -> PathBuf {
    dir.join("hooks.json")
}

/// hooks.json 을 읽는다.
///
/// 파일이 없거나 비어 있으면 빈 객체. 있으면 JSON 으로 해석한다.
///
/// # 인자
/// - `path`: hooks.json 경로
///
/// # 반환
/// JSON 값. 해석 실패나 NotFound 가 아닌 읽기 오류는 `Err`(문자열).
///
/// # 참조
/// `apply`, `installed_command` 가 호출. 파일: `hooks.json` 읽기.
fn load(path: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(t) if !t.trim().is_empty() => serde_json::from_str(&t).map_err(|e| i18n::tf("hookfile.parse", &[("file", "hooks.json"), ("e", &e.to_string())])),
        Ok(_) => Ok(json!({})),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.to_string()),
    }
}

/// hooks.json 을 쓴다. 백업(최초 1회) 후 임시 파일에 쓰고 이름을 바꾼다.
///
/// 원본이 있고 `hooks.json.muneo-bak` 이 아직 없으면 먼저 복사한다. 상위 폴더를 만들고, 프로세스 id·시각이 든 임시 파일에 쓰고 `sync_all` 한 뒤
/// `rename` 으로 교체한다. 쓰기나 교체에 실패하면 임시 파일을 지운다.
///
/// # 인자
/// - `path`: hooks.json 경로
/// - `v`: 쓸 JSON
///
/// # 반환
/// 성공하면 `Ok(())`. 백업·폴더 생성·직렬화·쓰기·이름 바꾸기 실패 시 `Err`(문자열).
///
/// # 참조
/// `apply` 가 호출. 파일: `hooks.json`, `hooks.json.muneo-bak`, `hooks.json.muneo-tmp-*`.
fn save(path: &Path, v: &Value) -> Result<(), String> {
    let bak = path.with_extension("json.muneo-bak");
    if path.exists() && !bak.exists() {
        std::fs::copy(path, &bak).map_err(|e| i18n::tf("hookfile.backup", &[("e", &e.to_string())]))?;
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(v).map_err(|e| e.to_string())? + "\n";
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = path.with_extension(format!("json.muneo-tmp-{}-{nanos}", std::process::id()));
    let write = || -> std::io::Result<()> {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// 명령이 이 앱의 것인지 판정한다.
///
/// 명령에서 `--hook <서비스>` 표식 앞부분을 잘라 실행 파일 이름(따옴표·경로 제거, 소문자)을 구하고, 그 이름이 "muneo" 로 시작하고 ".exe" 로 끝나는지 본다
/// (8.3 짧은 이름 MUNEO-~1.EXE 포함). macOS 실행 파일은 확장자가 없으므로 이름이 이 앱 실행 파일 이름(`muneo-claude-usage-tray`)과 같아도 우리 것으로 본다.
///
/// # 인자
/// - `c`: 훅 명령 문자열
/// - `p`: 서비스
///
/// # 반환
/// 이 앱의 명령이면 true. 표식이 없으면 false.
///
/// # 참조
/// `Provider::marker` 사용. `is_ours_handler` 가 호출.
fn is_ours_command(c: &str, p: Provider) -> bool {
    let Some((head, _)) = c.split_once(&p.marker()) else { return false };
    let name = head.trim().trim_matches(['"', '\'']).rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    // macOS 는 실행 파일에 .exe 가 없음 — 정확히 이 앱 이름일 때만 허용해 Windows 판정은 그대로 둠.
    name.starts_with("muneo") && (name.ends_with(".exe") || name == env!("CARGO_PKG_NAME"))
}

/// 훅 핸들러가 이 앱의 것인지 판정한다.
///
/// 핸들러의 `command` 또는 `commandWindows` 문자열 중 하나라도 `is_ours_command` 이면 true.
///
/// # 인자
/// - `h`: hooks.json 의 핸들러 JSON
/// - `p`: 서비스
///
/// # 반환
/// 이 앱의 핸들러이면 true.
///
/// # 참조
/// `strip_codex`, `codex_ours_count`, `installed_command` 가 호출.
fn is_ours_handler(h: &Value, p: Provider) -> bool {
    ["command", "commandWindows"].iter().any(|k| h.get(k).and_then(Value::as_str).is_some_and(|c| is_ours_command(c, p)))
}

/// Codex hooks.json 에서 이 앱의 항목을 제거한다(빈 그룹·배열·hooks 객체 정리).
///
/// 모든 이벤트 그룹에서 이 앱의 핸들러만 지운다. 지워서 비게 된 그룹만 없애고(원래 비어 있던 그룹·배열은 그대로),
/// 지워서 비게 된 이벤트 배열과 `hooks` 객체를 정리한다.
///
/// # 인자
/// - `root`: hooks.json 최상위 JSON(제자리 수정)
///
/// # 참조
/// `is_ours_handler` 호출. `apply` 가 호출.
fn strip_codex(root: &mut Value) {
    let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) else { return };
    let events: Vec<String> = hooks.keys().cloned().collect();
    let mut any_removed = false;
    for event in events {
        let Some(groups) = hooks.get_mut(&event).and_then(Value::as_array_mut) else { continue };
        // 우리 항목만 지우고, 그래서 비게 된 그룹만 정리(원래 비어 있던 그룹·배열은 그대로).
        let mut emptied = Vec::with_capacity(groups.len());
        let mut removed = false;
        for g in groups.iter_mut() {
            let Some(list) = g.get_mut("hooks").and_then(Value::as_array_mut) else {
                emptied.push(false);
                continue;
            };
            let n = list.len();
            list.retain(|h| !is_ours_handler(h, Provider::Codex));
            removed |= list.len() != n;
            emptied.push(list.len() != n && list.is_empty());
        }
        let mut i = 0;
        groups.retain(|_| {
            i += 1;
            !emptied[i - 1]
        });
        any_removed |= removed;
        if removed && groups.is_empty() {
            hooks.remove(&event);
        }
    }
    // 우리가 항목을 지워서 비게 된 hooks 만 정리(원래 있던 빈 "hooks": {} 는 그대로)
    if any_removed && hooks.is_empty() {
        root.as_object_mut().map(|o| o.remove("hooks"));
    }
}

/// Antigravity 훅 항목이 이 앱의 것인지 판정한다.
///
/// 값 안의 문자열(배열·객체를 재귀로 훑음) 중 하나라도 `--hook agy` 표식을 포함하면 우리 것이다.
///
/// # 인자
/// - `v`: 최상위 `AGY_NAME` 키의 값
///
/// # 반환
/// 이 앱의 항목이면 true.
///
/// # 참조
/// `strip_agy`, `apply`, `installed_command` 가 호출.
fn agy_entry_ours(v: &Value) -> bool {
    /// JSON 값 안에 표식 문자열 `m` 이 들어 있는 문자열이 있는지 재귀로 찾는다.
    ///
    /// # 인자
    /// - `v`: 훑을 JSON 값
    /// - `m`: 찾을 표식
    ///
    /// # 반환
    /// 포함하는 문자열이 있으면 true.
    fn walk(v: &Value, m: &str) -> bool {
        match v {
            Value::String(s) => s.contains(m),
            Value::Array(a) => a.iter().any(|x| walk(x, m)),
            Value::Object(o) => o.values().any(|x| walk(x, m)),
            _ => false,
        }
    }
    walk(v, &Provider::Agy.marker())
}

/// Antigravity hooks.json 에서 이 앱의 항목을 제거한다. 남의 것이면 건드리지 않는다.
///
/// 최상위 `AGY_NAME` 키의 값이 우리 것(`agy_entry_ours`)일 때만 그 키를 지운다.
///
/// # 인자
/// - `root`: hooks.json 최상위 JSON(제자리 수정)
///
/// # 참조
/// `apply` 가 호출.
fn strip_agy(root: &mut Value) {
    if root.get(AGY_NAME).is_some_and(agy_entry_ours) {
        root.as_object_mut().map(|o| o.remove(AGY_NAME));
    }
}

/// Codex PermissionRequest 훅 그룹 JSON 을 만든다.
///
/// `command` 와 `commandWindows` 에 같은 명령(`permission` 이벤트)을 넣고 timeout 은 `HOOK_TIMEOUT`, 상태 메시지를 붙인다.
///
/// # 인자
/// - `exe`: 훅에 쓸 exe 경로
/// - `event`: 이벤트 인자 문자열
///
/// # 반환
/// `{"hooks":[{...}]}` 형태의 JSON.
///
/// # 참조
/// `command_line` 호출. `apply` 가 호출.
/// Codex 훅 상태 문구. 번역하지 않는다 — Codex 는 statusMessage 까지 훅 신뢰 해시에 넣어서,
/// 문구가 바뀌면(언어 변경 포함) 훅이 "수정됨"으로 신뢰가 풀려 권한 카드가 조용히 멈춘다. 0.6.7 까지와 같은 문자열.
const HOOK_STATUS_MESSAGE: &str = "Meowffice 권한 카드 확인 중";

fn codex_entry(exe: &str, event: &str) -> Value {
    let c = command_line(exe, Provider::Codex, event);
    json!({ "hooks": [{ "type": "command", "command": c, "commandWindows": c, "timeout": HOOK_TIMEOUT, "statusMessage": HOOK_STATUS_MESSAGE }] })
}

/// Antigravity 훅 객체(최상위 `AGY_NAME` 키의 값)를 만든다.
///
/// pretool 이 true 면 `run_command` 매처의 PreToolUse(권한 카드, timeout `HOOK_TIMEOUT`) 항목을 넣고, Stop(timeout `STOP_TIMEOUT`) 항목은 항상 넣는다.
///
/// # 인자
/// - `exe`: 훅에 쓸 exe 경로
/// - `pretool`: PreToolUse(권한 카드) 항목도 넣을지
///
/// # 반환
/// JSON 객체.
///
/// # 참조
/// `command_line` 호출. `apply` 가 호출.
fn agy_entry(exe: &str, pretool: bool) -> Value {
    let cmd = |event: &str, timeout: u64| json!({ "type": "command", "command": command_line(exe, Provider::Agy, event), "timeout": timeout });
    let mut o = Map::new();
    if pretool {
        o.insert("PreToolUse".into(), json!([{ "matcher": "run_command", "hooks": [cmd("pretool", HOOK_TIMEOUT)] }]));
    }
    o.insert("Stop".into(), json!([cmd("stop", STOP_TIMEOUT)]));
    Value::Object(o)
}

/// 환경변수(`AGY_CHAT_ENV`)가 있을 때만 이 앱 중계를 부르는 명령 — 없으면 출력 없이 종료 코드 0(agy 는 평소대로 진행).
/// Windows 는 `cmd /c`, 그 밖은 `sh -c` 로 실행된다.
fn agy_chat_command(exe: &str, event: &str) -> String {
    let c = command_line(exe, Provider::Agy, event);
    if cfg!(windows) {
        format!("if defined {AGY_CHAT_ENV} {c}")
    } else {
        format!("[ -n \"${AGY_CHAT_ENV}\" ] || exit 0; {c}")
    }
}

/// hooks.json 읽고-고쳐-쓰기를 한 줄로 세운다(IDE 연동 `apply` 와 채팅 `apply_agy_chat` 이 같은 파일을 동시에 고치면 한쪽이 사라짐).
static FILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 오피스 채팅 문지기 항목(`AGY_CHAT_NAME` 키의 값): PreInvocation 핑 + 모든 도구의 PreToolUse 결재.
fn agy_chat_entry(exe: &str) -> Value {
    json!({
        "PreInvocation": [{ "type": "command", "command": agy_chat_command(exe, "chat-ping"), "timeout": CHAT_PING_TIMEOUT }],
        "PreToolUse": [{ "matcher": "*", "hooks": [{ "type": "command", "command": agy_chat_command(exe, "chat-pretool"), "timeout": CHAT_HOOK_TIMEOUT }] }]
    })
}

/// 오피스 채팅 문지기 항목을 hooks.json 에 둔다(상시 등록 — 환경변수가 없는 agy 에는 영향 없음). 이미 같으면 파일을 건드리지 않는다.
/// IDE 연동 항목(`meowffice`)과 다른 키라 서로 건드리지 않는다. 같은 키에 남의 훅이 있으면 오류.
///
/// # 인자
/// - `dir`: Antigravity 훅 파일 디렉터리(`Provider::Agy.dir()`)
/// - `exe`: 훅에 쓸 이 앱 exe 경로(`hook_exe` 결과)
pub fn apply_agy_chat(dir: &Path, exe: &str) -> Result<(), String> {
    let _one = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = file_of(dir);
    let mut root = load(&path)?;
    let Some(obj) = root.as_object_mut() else { return Err(i18n::tf("hookfile.not_object", &[("file", "hooks.json")])) };
    let want = agy_chat_entry(exe);
    match obj.get(AGY_CHAT_NAME) {
        Some(v) if *v == want => return Ok(()),
        Some(v) if !agy_entry_ours(v) => return Err(i18n::tf("hookfile.agy_exists", &[("name", AGY_CHAT_NAME)])),
        _ => {}
    }
    obj.insert(AGY_CHAT_NAME.into(), want);
    log::info!("Antigravity 채팅 문지기 훅 등록");
    save(&path, &root)
}

/// Codex hooks.json 안의 이 앱 핸들러 개수를 센다.
///
/// 모든 이벤트의 모든 그룹을 훑어 `is_ours_handler` 인 핸들러를 센다. 그중 `command`·`commandWindows` 가 모두 `want` 와 같은 것도 센다.
///
/// # 인자
/// - `root`: hooks.json JSON
/// - `want`: 지금 등록하려는 명령 문자열
///
/// # 반환
/// (우리 핸들러 전체 개수, 원하는 명령과 같은 개수).
///
/// # 참조
/// `apply` 가 이미 같은 설정인지(1, 1) 확인하는 데 사용.
fn codex_ours_count(root: &Value, want: &str) -> (usize, usize) {
    let mut total = 0;
    let mut same = 0;
    let groups = root.get("hooks").and_then(Value::as_object).into_iter().flat_map(|o| o.values()).filter_map(Value::as_array).flatten();
    for h in groups.filter_map(|g| g.get("hooks")?.as_array()).flatten() {
        if is_ours_handler(h, Provider::Codex) {
            total += 1;
            let eq = |k: &str| h.get(k).and_then(Value::as_str) == Some(want);
            if eq("command") && eq("commandWindows") {
                same += 1;
            }
        }
    }
    (total, same)
}

/// 서비스의 훅 파일을 `enabled` 상태로 맞춘다. 이미 같은 설정이면 파일을 건드리지 않는다.
///
/// `<dir>/hooks.json` 을 읽는다. Codex: 이미 같은 명령 하나만 등록돼 있으면 그대로 끝내고, 아니면 우리 항목을 지운 뒤 `enabled` 면 `hooks.PermissionRequest` 에 항목을 추가한다.
/// Antigravity: 최상위 `meowffice` 키에 남의 훅이 있으면 오류로 건드리지 않고, 아니면 우리 항목을 지운 뒤 `enabled` 면 새로 넣는다.
/// 결과가 원본과 같으면 쓰지 않는다. 파일이 없는 채로 끄는 경우에도 만들지 않는다.
///
/// # 인자
/// - `dir`: 훅 파일 디렉터리(`Provider::dir`)
/// - `p`: 서비스
/// - `enabled`: true 면 설치, false 면 제거
/// - `exe`: 훅에 쓸 이 앱 exe 경로(`hook_exe` 결과)
/// - `agy_card`: Antigravity PreToolUse(권한 카드) 항목을 둘지(= `agy_policy` 가 Card). 아니면 Stop 항목만 둠. Codex 는 무시
///
/// # 반환
/// 성공하면 `Ok(())`. 파싱 실패, 최상위·`hooks`·`hooks.PermissionRequest` 가 예상한 형식이 아님, Antigravity 의 같은 이름 남의 훅, 백업·쓰기 실패 시 `Err`(문자열).
///
/// # 참조
/// `load`, `strip_codex`, `strip_agy`, `codex_ours_count`, `codex_entry`, `agy_entry`, `save` 호출. 파일: `hooks.json`.
pub fn apply(dir: &Path, p: Provider, enabled: bool, exe: &str, agy_card: bool) -> Result<(), String> {
    let _one = FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = file_of(dir);
    let mut root = load(&path)?;
    if !root.is_object() {
        return Err(i18n::tf("hookfile.not_object", &[("file", "hooks.json")]));
    }
    let original = root.clone();
    match p {
        Provider::Codex => {
            let count = codex_ours_count(&root, &command_line(exe, p, "permission"));
            // (우리 항목 수, 같은 명령 수) — 중복 등록·자가 치유 동작 확인용(경로는 개인정보라 남기지 않음)
            log::debug!("Codex 훅 적용: enabled={enabled}, 우리 항목 {}개, 같은 명령 {}개", count.0, count.1);
            if enabled && count == (1, 1) {
                return Ok(()); // 이미 같은 명령 하나만 등록됨 — 파일을 다시 쓰지 않음(순서 보존)
            }
            strip_codex(&mut root);
            if enabled {
                let obj = root.as_object_mut().unwrap();
                let Some(hooks) = obj.entry("hooks").or_insert_with(|| Value::Object(Map::new())).as_object_mut() else {
                    return Err(i18n::tf("hookfile.hooks_not_object", &[("file", "hooks.json")]));
                };
                match hooks.entry("PermissionRequest").or_insert_with(|| Value::Array(vec![])).as_array_mut() {
                    Some(a) => a.push(codex_entry(exe, "permission")),
                    None => return Err(i18n::tf("hookfile.event_not_array", &[("file", "hooks.json"), ("path", "hooks.PermissionRequest")])),
                }
            }
        }
        Provider::Agy => {
            if enabled && root.get(AGY_NAME).is_some_and(|v| !agy_entry_ours(v)) {
                return Err(i18n::tf("hookfile.agy_exists", &[("name", AGY_NAME)]));
            }
            strip_agy(&mut root);
            if enabled {
                root.as_object_mut().unwrap().insert(AGY_NAME.into(), agy_entry(exe, agy_card));
            }
        }
    }
    if root == original {
        return Ok(());
    }
    // 파일이 없는데 끄는 경우엔 만들지 않음(위에서 root == original 로 이미 반환).
    save(&path, &root)
}

/// 현재 hooks.json 에 등록된 이 앱의 명령을 꺼낸다(설정 화면의 설치 상태·경로 변경 감지용).
///
/// Codex: 첫 번째 우리 핸들러의 명령(Windows 는 `commandWindows`, 그 외는 `command`). Antigravity: 우리 항목의 `Stop[0].command`.
///
/// # 인자
/// - `dir`: 훅 파일 디렉터리
/// - `p`: 서비스
///
/// # 반환
/// 등록된 명령 문자열. 파일을 읽지 못하거나 우리 항목이 없으면 None.
///
/// # 참조
/// `load`, `is_ours_handler`, `agy_entry_ours` 호출. 파일: `hooks.json` 읽기.
pub fn installed_command(dir: &Path, p: Provider) -> Option<String> {
    let root = load(&file_of(dir)).ok()?;
    match p {
        Provider::Codex => root.get("hooks")?.as_object()?.values().filter_map(Value::as_array).flatten().filter_map(|g| g.get("hooks")?.as_array()).flatten().find_map(|h| {
            is_ours_handler(h, p).then(|| h.get(if cfg!(windows) { "commandWindows" } else { "command" }).or_else(|| h.get("command")).and_then(Value::as_str).unwrap_or("").to_string())
        }),
        Provider::Agy => {
            let e = root.get(AGY_NAME).filter(|v| agy_entry_ours(v))?;
            e.pointer("/Stop/0/command").and_then(Value::as_str).map(str::to_string)
        }
    }
}

// ── 응답 형식(relay.rs 와 permit.rs 가 공유) ──────────────────────────────────

/// 훅 이벤트 종류.
///
/// # 참조
/// `relay.rs`, `permit.rs` 가 응답 형식을 맞추는 데 공유한다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    /// Codex PermissionRequest.
    Permission,
    /// Antigravity PreToolUse.
    PreTool,
    /// Antigravity Stop.
    Stop,
    /// 오피스 채팅 agy 턴의 PreInvocation(문지기 핑, 앱이 바로 빈 응답).
    ChatPing,
    /// 오피스 채팅 agy 턴의 PreToolUse(앱이 결재).
    ChatPreTool,
}

/// `Event` 의 인자 변환 메서드.
impl Event {
    /// 이벤트의 `--hook` 명령줄 인자 문자열.
    ///
    /// # 반환
    /// "permission" · "pretool" · "stop".
    pub fn arg(self) -> &'static str {
        match self {
            Event::Permission => "permission",
            Event::PreTool => "pretool",
            Event::Stop => "stop",
            Event::ChatPing => "chat-ping",
            Event::ChatPreTool => "chat-pretool",
        }
    }
    /// 오피스 채팅 문지기 이벤트인지(앱 소유 턴 — 실패 시 열림이 아니라 닫힘).
    pub fn is_chat(self) -> bool {
        matches!(self, Event::ChatPing | Event::ChatPreTool)
    }
    /// 서비스와 인자 문자열을 이벤트로 해석한다.
    ///
    /// # 인자
    /// - `p`: 서비스
    /// - `s`: 이벤트 인자 문자열
    ///
    /// # 반환
    /// (Codex, "permission") → Permission, (Agy, "pretool") → PreTool, (Agy, "stop") → Stop. 그 밖의 조합은 None.
    ///
    /// # 참조
    /// `relay::run` 이 호출.
    pub fn from_arg(p: Provider, s: &str) -> Option<Self> {
        match (p, s) {
            (Provider::Codex, "permission") => Some(Event::Permission),
            (Provider::Agy, "pretool") => Some(Event::PreTool),
            (Provider::Agy, "stop") => Some(Event::Stop),
            (Provider::Agy, "chat-ping") => Some(Event::ChatPing),
            (Provider::Agy, "chat-pretool") => Some(Event::ChatPreTool),
            _ => None,
        }
    }
}

/// 앱에 닿지 않을 때 서비스에 돌려줄 중립 응답(실패 시 열림): 서비스가 원래 하던 대로 진행·질문하게 함.
/// Codex 권한 요청: 출력 없음 → Codex 자체 승인창. Antigravity PreToolUse: ask. Stop: 계속 막지 않는 `{}`.
///
/// # 인자
/// - `p`: 서비스
/// - `e`: 이벤트
///
/// # 반환
/// 출력할 문자열(Codex 권한 요청은 빈 문자열, Antigravity PreToolUse 는 `{"decision":"ask"}`, 그 밖은 `{}`).
///
/// # 참조
/// `relay::relay` 가 호출.
pub fn fail_open(p: Provider, e: Event) -> &'static str {
    match (p, e) {
        (Provider::Codex, Event::Permission) => "",
        (Provider::Agy, Event::PreTool) => r#"{"decision":"ask"}"#,
        (_, Event::ChatPing) => "",
        // 앱 소유 턴인데 앱에 닿지 못함 — 열지 않고 막는다(헤드리스 agy 는 묻지 않고 실행하므로)
        (_, Event::ChatPreTool) => r#"{"decision":"deny","reason":"Meowffice: the app could not approve this tool call"}"#,
        _ => "{}",
    }
}

/// 권한 요청을 수락하는 응답 본문을 만든다.
///
/// Codex 는 `hookSpecificOutput.decision.behavior = "allow"` 형식, 그 밖은 `{"decision":"allow"}`.
///
/// # 인자
/// - `p`: 서비스
/// - `e`: 이벤트(Codex 는 무시)
///
/// # 반환
/// JSON 문자열.
///
/// # 참조
/// 시험(`relay.rs`)이 호출. 응답 형식은 `permit.rs` 와 공유.
pub fn allow_body(p: Provider, e: Event) -> String {
    match (p, e) {
        (Provider::Codex, _) => json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": { "behavior": "allow" } } }).to_string(),
        _ => json!({ "decision": "allow" }).to_string(),
    }
}

/// 권한 요청을 거절하는 응답 본문을 만든다.
///
/// Codex 는 `hookSpecificOutput.decision.behavior = "deny"` 와 `message`, 그 밖은 `{"decision":"deny","reason":...}`.
///
/// # 인자
/// - `p`: 서비스
/// - `e`: 이벤트(Codex 는 무시)
/// - `message`: 거절 사유 문구
///
/// # 반환
/// JSON 문자열.
///
/// # 참조
/// 응답 형식은 `permit.rs` 와 공유.
pub fn deny_body(p: Provider, e: Event, message: &str) -> String {
    match (p, e) {
        (Provider::Codex, _) => json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": { "behavior": "deny", "message": message } } }).to_string(),
        _ => json!({ "decision": "deny", "reason": message }).to_string(),
    }
}

// ── Antigravity: 우리 카드를 띄울지 ─────────────────────────────────────────

/// Antigravity PreToolUse(run_command)에서 우리 카드를 띄울지에 대한 정책.
///
/// # 참조
/// `agy_policy` 가 판정. `main.rs`·`permit.rs` 가 사용.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AgyPolicy {
    /// Antigravity 가 자기 창에서 물었을 요청 → 우리 카드.
    Card,
    /// Antigravity 가 묻지 않고 실행하는 설정(Turbo) → PreToolUse 훅을 등록하지 않음.
    Allow,
    /// 샌드박스 안에서 알아서 실행되는 설정 → PreToolUse 훅을 등록하지 않음.
    Pass,
}

/// Antigravity 설정(`~/.gemini/config/config.json` 의 userSettings, 읽기 전용)으로 카드 정책을 판단한다.
/// Turbo → Allow · 항상 확인(Request Review) → Card · Default/Auto → 터미널 샌드박스가 꺼져 있을 때만 Card · 읽지 못하면 Card.
///
/// `permissionPreset`·`autoExecutionPolicy` 를 대문자로 바꿔 TURBO(또는 `_EAGER` 로 끝남)면 Allow, REQUEST_REVIEW·OFF 면 Card 로 한다.
/// 그 밖에는 `enableTerminalSandbox` 가 true 면 Pass, 아니면 Card.
///
/// # 인자
/// - `config`: `read_agy_config` 결과(None 이거나 userSettings 가 없으면 Card)
///
/// # 반환
/// `AgyPolicy`.
///
/// # 참조
/// `main.rs`, `permit.rs` 가 `read_agy_config` 결과와 함께 호출.
pub fn agy_policy(config: Option<&Value>) -> AgyPolicy {
    let Some(us) = config.and_then(|c| c.get("userSettings")) else { return AgyPolicy::Card };
    let preset = us.get("permissionPreset").and_then(Value::as_str).unwrap_or("").to_ascii_uppercase();
    let exec = us.get("autoExecutionPolicy").and_then(Value::as_str).unwrap_or("").to_ascii_uppercase();
    if preset.contains("TURBO") || exec.contains("TURBO") || exec.ends_with("_EAGER") {
        return AgyPolicy::Allow;
    }
    if preset.contains("REQUEST_REVIEW") || exec.contains("OFF") {
        return AgyPolicy::Card;
    }
    if us.get("enableTerminalSandbox").and_then(Value::as_bool).unwrap_or(false) {
        AgyPolicy::Pass
    } else {
        AgyPolicy::Card
    }
}

/// Antigravity 설정 파일을 읽는다.
///
/// # 반환
/// `<Antigravity 디렉터리>/config.json` 의 JSON. 경로를 모르거나 파일이 없거나 깨지면 None.
///
/// # 참조
/// `Provider::Agy.dir()` 호출. 파일: `config.json` 읽기 전용.
pub fn read_agy_config() -> Option<Value> {
    let path = Provider::Agy.dir()?.join("config.json");
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// 훅 병합·제거·백업과 정책·응답 형식을 검증하는 시험 모음.
#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("muneo-phook-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const EXE: &str = r"C:\Apps\Meowoffice\muneo-claude-usage-tray.exe";

    #[test]
    fn codex_merge_remove_backup() {
        let dir = tmp("codex");
        let original = r#"{"description":"mine","hooks":{"PermissionRequest":[{"matcher":"Bash","hooks":[{"type":"command","command":"x"}]}],"Stop":[{"hooks":[{"type":"command","command":"y"}]}]},"other":1}"#;
        std::fs::write(dir.join("hooks.json"), original).unwrap();
        apply(&dir, Provider::Codex, true, EXE, true).unwrap();
        let v = load(&dir.join("hooks.json")).unwrap();
        let pr = v.pointer("/hooks/PermissionRequest").unwrap().as_array().unwrap();
        assert_eq!(pr.len(), 2);
        assert_eq!(pr[0]["matcher"], "Bash");
        assert!(pr[1]["hooks"][0]["command"].as_str().unwrap().contains("--hook codex permission"));
        assert_eq!(pr[1]["hooks"][0]["timeout"], HOOK_TIMEOUT);
        assert_eq!(v["description"], "mine");
        assert_eq!(v["other"], 1);
        assert!(dir.join("hooks.json.muneo-bak").exists());
        assert_eq!(std::fs::read_to_string(dir.join("hooks.json.muneo-bak")).unwrap(), original);
        assert!(std::fs::read_dir(&dir).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains("muneo-tmp")));
        assert!(installed_command(&dir, Provider::Codex).is_some());
        // 두 번 설치해도 중복 없음, 파일 그대로
        let before = std::fs::read_to_string(dir.join("hooks.json")).unwrap();
        apply(&dir, Provider::Codex, true, EXE, true).unwrap();
        assert_eq!(before, std::fs::read_to_string(dir.join("hooks.json")).unwrap());
        // 경로가 바뀌면 명령만 교체
        apply(&dir, Provider::Codex, true, r"D:\new\muneo-claude-usage-tray.exe", true).unwrap();
        let cmd = installed_command(&dir, Provider::Codex).unwrap();
        assert_eq!(cmd, command_line(r"D:\new\muneo-claude-usage-tray.exe", Provider::Codex, "permission"));
        assert_eq!(load(&dir.join("hooks.json")).unwrap().pointer("/hooks/PermissionRequest").unwrap().as_array().unwrap().len(), 2);
        // 제거 → 원본과 같음
        apply(&dir, Provider::Codex, false, EXE, true).unwrap();
        assert!(installed_command(&dir, Provider::Codex).is_none());
        assert_eq!(load(&dir.join("hooks.json")).unwrap(), serde_json::from_str::<Value>(original).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_creates_file_and_cleans_up() {
        let dir = tmp("codex-new");
        apply(&dir, Provider::Codex, false, EXE, true).unwrap(); // 없는 파일을 끄기 → 만들지 않음
        assert!(!dir.join("hooks.json").exists());
        apply(&dir, Provider::Codex, true, EXE, true).unwrap();
        assert!(!dir.join("hooks.json.muneo-bak").exists()); // 원본이 없었으니 백업 없음
        apply(&dir, Provider::Codex, false, EXE, true).unwrap();
        assert_eq!(load(&dir.join("hooks.json")).unwrap(), json!({}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agy_merge_remove_backup_and_collision() {
        let dir = tmp("agy");
        let original = r#"{"lint":{"PostToolUse":[{"matcher":"run_command","hooks":[{"command":"./l.sh"}]}]}}"#;
        std::fs::write(dir.join("hooks.json"), original).unwrap();
        apply(&dir, Provider::Agy, true, EXE, true).unwrap();
        let v = load(&dir.join("hooks.json")).unwrap();
        assert!(v.get("lint").is_some());
        assert_eq!(v.pointer("/meowffice/PreToolUse/0/matcher").unwrap(), "run_command");
        assert!(v.pointer("/meowffice/PreToolUse/0/hooks/0/command").unwrap().as_str().unwrap().contains("--hook agy pretool"));
        assert!(v.pointer("/meowffice/Stop/0/command").unwrap().as_str().unwrap().contains("--hook agy stop"));
        assert_eq!(std::fs::read_to_string(dir.join("hooks.json.muneo-bak")).unwrap(), original);
        assert!(installed_command(&dir, Provider::Agy).is_some());
        apply(&dir, Provider::Agy, false, EXE, true).unwrap();
        assert_eq!(load(&dir.join("hooks.json")).unwrap(), serde_json::from_str::<Value>(original).unwrap());
        // 남이 쓴 meowffice 키는 덮어쓰지도 지우지도 않음
        std::fs::write(dir.join("hooks.json"), r#"{"meowffice":{"Stop":[{"command":"mine.sh"}]}}"#).unwrap();
        assert!(apply(&dir, Provider::Agy, true, EXE, true).is_err());
        apply(&dir, Provider::Agy, false, EXE, true).unwrap();
        assert!(load(&dir.join("hooks.json")).unwrap().get("meowffice").is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_json_is_not_overwritten() {
        let dir = tmp("bad");
        std::fs::write(dir.join("hooks.json"), "{ not json").unwrap();
        assert!(apply(&dir, Provider::Codex, true, EXE, true).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("hooks.json")).unwrap(), "{ not json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decision_formats() {
        let a = serde_json::from_str::<Value>(&allow_body(Provider::Codex, Event::Permission)).unwrap();
        assert_eq!(a["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(a["hookSpecificOutput"]["decision"]["behavior"], "allow");
        let d = serde_json::from_str::<Value>(&deny_body(Provider::Codex, Event::Permission, "no")).unwrap();
        assert_eq!(d["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert_eq!(d["hookSpecificOutput"]["decision"]["message"], "no");
        assert_eq!(serde_json::from_str::<Value>(&allow_body(Provider::Agy, Event::PreTool)).unwrap()["decision"], "allow");
        let d = serde_json::from_str::<Value>(&deny_body(Provider::Agy, Event::PreTool, "no")).unwrap();
        assert_eq!((d["decision"].as_str(), d["reason"].as_str()), (Some("deny"), Some("no")));
        assert_eq!(fail_open(Provider::Codex, Event::Permission), "");
        assert_eq!(serde_json::from_str::<Value>(fail_open(Provider::Agy, Event::PreTool)).unwrap()["decision"], "ask");
        assert_eq!(fail_open(Provider::Agy, Event::Stop), "{}");
    }

    #[test]
    fn agy_chat_entry_coexists_and_is_idempotent() {
        let dir = tmp("agy-chat");
        let original = r#"{"lint":{"Stop":[{"command":"./l.sh"}]}}"#;
        std::fs::write(dir.join("hooks.json"), original).unwrap();
        apply(&dir, Provider::Agy, true, EXE, true).unwrap();
        apply_agy_chat(&dir, EXE).unwrap();
        let v = load(&dir.join("hooks.json")).unwrap();
        assert!(v.get("lint").is_some() && v.pointer("/meowffice/Stop/0/command").is_some());
        let ping = v.pointer("/meowffice-chat/PreInvocation/0/command").unwrap().as_str().unwrap();
        let pre = v.pointer("/meowffice-chat/PreToolUse/0/hooks/0/command").unwrap().as_str().unwrap();
        assert_eq!(v.pointer("/meowffice-chat/PreToolUse/0/matcher").unwrap(), "*");
        assert_eq!(v.pointer("/meowffice-chat/PreToolUse/0/hooks/0/timeout").unwrap(), CHAT_HOOK_TIMEOUT);
        assert!(ping.contains(AGY_CHAT_ENV) && ping.ends_with("--hook agy chat-ping"), "{ping}");
        assert!(pre.contains(AGY_CHAT_ENV) && pre.ends_with("--hook agy chat-pretool"), "{pre}");
        // 다시 적용해도 파일 그대로, IDE 항목을 끄고 켜도 채팅 항목은 그대로
        let before = std::fs::read_to_string(dir.join("hooks.json")).unwrap();
        apply_agy_chat(&dir, EXE).unwrap();
        assert_eq!(before, std::fs::read_to_string(dir.join("hooks.json")).unwrap());
        apply(&dir, Provider::Agy, false, EXE, true).unwrap();
        assert!(load(&dir.join("hooks.json")).unwrap().get("meowffice-chat").is_some());
        // 남의 같은 이름 항목은 덮어쓰지 않음
        std::fs::write(dir.join("hooks.json"), r#"{"meowffice-chat":{"Stop":[{"command":"mine.sh"}]}}"#).unwrap();
        assert!(apply_agy_chat(&dir, EXE).is_err());
        assert_eq!(Event::from_arg(Provider::Agy, "chat-pretool"), Some(Event::ChatPreTool));
        assert_eq!(fail_open(Provider::Agy, Event::ChatPing), "");
        assert_eq!(serde_json::from_str::<Value>(fail_open(Provider::Agy, Event::ChatPreTool)).unwrap()["decision"], "deny");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 환경변수 문지기 명령: 변수가 없으면 아무것도 출력하지 않고 0 으로 끝나고, 있으면 뒤 명령을 실행한다(Windows `cmd /c`).
    #[cfg(windows)]
    #[test]
    fn agy_chat_command_gates_on_env() {
        use std::os::windows::process::CommandExt;
        let c = agy_chat_command(r"C:\Windows\System32\where.exe", "chat-ping").replace(" --hook agy chat-ping", " /q cmd");
        let run = |set: bool| {
            let mut cmd = std::process::Command::new("cmd");
            cmd.arg("/d").arg("/c").raw_arg(&c).env_remove(AGY_CHAT_ENV).creation_flags(0x0800_0000);
            if set {
                cmd.env(AGY_CHAT_ENV, "tok");
            }
            let o = cmd.output().unwrap();
            (o.status.code(), o.stdout.len() + o.stderr.len())
        };
        assert_eq!(run(false), (Some(0), 0));
        assert_eq!(run(true).0, Some(0)); // where /q cmd: 찾으면 0
    }

    #[test]
    fn agy_policy_from_settings() {
        let c = |p: &str, sandbox: bool| json!({"userSettings":{"permissionPreset":p,"enableTerminalSandbox":sandbox}});
        assert_eq!(agy_policy(None), AgyPolicy::Card);
        assert_eq!(agy_policy(Some(&c("AGENT_PERMISSION_PRESET_TURBO", true))), AgyPolicy::Allow);
        assert_eq!(agy_policy(Some(&c("AGENT_PERMISSION_PRESET_REQUEST_REVIEW", true))), AgyPolicy::Card);
        assert_eq!(agy_policy(Some(&c("AGENT_PERMISSION_PRESET_AUTO", true))), AgyPolicy::Pass);
        assert_eq!(agy_policy(Some(&c("AGENT_PERMISSION_PRESET_AUTO", false))), AgyPolicy::Card);
    }

    #[cfg(windows)]
    #[test]
    fn command_quoting() {
        assert_eq!(command_line(r"C:\a\m.exe", Provider::Codex, "permission"), r"C:\a\m.exe --hook codex permission");
        assert_eq!(command_line(EXE, Provider::Agy, "stop"), format!("{EXE} --hook agy stop"));
    }

    /// 비 Windows: 평범한 경로는 그대로(기존 등록 명령 유지), 특수문자 경로는 작은따옴표 — sh 로 돌려 원래 경로가 그대로 나오는지까지.
    #[cfg(not(windows))]
    #[test]
    fn command_quoting() {
        const MAC: &str = "/Applications/Meowffice.app/Contents/MacOS/muneo-claude-usage-tray";
        assert_eq!(command_line(MAC, Provider::Codex, "permission"), format!("{MAC} --hook codex permission"));
        assert_eq!(command_line("/a b/m", Provider::Codex, "permission"), "'/a b/m' --hook codex permission");
        assert_eq!(sh_quote("/it's/m"), r"'/it'\''s/m'");
        for path in ["/a b/m", "/x/$HOME/m", "/x/`id`/m", "/x/\"q\"/m", "/it's/m", "/x/(a)&b;c/m", "/x/\\n/m", "/홈/m", "/x/*?/m", ""] {
            let out = std::process::Command::new("/bin/sh").args(["-c", &format!("printf %s {}", sh_quote(path))]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), path, "{path}");
        }
        // 작은따옴표로 감싼 명령도 우리 것으로 알아봄
        assert!(is_ours_command(&command_line("/it's here/muneo-claude-usage-tray", Provider::Codex, "permission"), Provider::Codex));
    }

    #[test]
    fn temp_location_detected() {
        assert!(temp_location("/private/var/folders/ab/cd/T/AppTranslocation/1234-ABCD/d/Meowffice.app/Contents/MacOS/muneo-claude-usage-tray"));
        // 외장 디스크에 둔 앱은 임시 위치가 아님(브라우저로 받은 DMG 에서 바로 열면 이미 AppTranslocation 경로가 된다)
        assert!(!temp_location("/Volumes/Apps/Meowffice.app/Contents/MacOS/muneo-claude-usage-tray"));
        assert!(!temp_location("/Applications/Meowffice.app/Contents/MacOS/muneo-claude-usage-tray"));
        assert!(!temp_location("/Users/me/Applications/Meowffice.app/Contents/MacOS/muneo-claude-usage-tray"));
        assert!(!temp_location(EXE));
    }

    #[test]
    fn hook_exe_decision() {
        let short = |p: &str| Some(p.replace("Program Files (x86)", "PROGRA~2").replace("Meow office", "MEOWOF~1"));
        assert_eq!(hook_exe_with(r"C:\Apps\m.exe", |_| panic!("안전한 경로는 변환하지 않음")).unwrap(), r"C:\Apps\m.exe");
        assert_eq!(hook_exe_with(r"C:\Program Files (x86)\Meow office\m.exe", short).unwrap(), r"C:\PROGRA~2\MEOWOF~1\m.exe");
        for bad in ["a b", "a&b", "a^b", "a%b", "a(b", "a)b", "a!b", "a;b", "a,b"] {
            let path = format!(r"C:\{bad}\m.exe");
            assert!(hook_exe_with(&path, |_| None).is_err(), "{path}");
            // 짧은 경로가 여전히 위험 문자를 포함하거나 비어 있으면 거부
            assert!(hook_exe_with(&path, |p| Some(p.to_string())).is_err(), "{path}");
            assert!(hook_exe_with(&path, |_| Some(String::new())).is_err());
        }
        let e = hook_exe_with(r"C:\a b\m.exe", |_| None).unwrap_err();
        assert!(e.contains("짧은 경로"), "{e}");
    }

    #[test]
    fn agy_apply_follows_policy() {
        let dir = tmp("agy-policy");
        let h = || load(&dir.join("hooks.json")).unwrap();
        // Card: PreToolUse + Stop
        apply(&dir, Provider::Agy, true, EXE, true).unwrap();
        assert!(h().pointer("/meowffice/PreToolUse/0/matcher").is_some());
        assert!(h().pointer("/meowffice/Stop/0/command").is_some());
        // Turbo·샌드박스(Card 아님): PreToolUse 만 빠지고 Stop 유지
        apply(&dir, Provider::Agy, true, EXE, false).unwrap();
        assert!(h().pointer("/meowffice/PreToolUse").is_none());
        assert!(h().pointer("/meowffice/Stop/0/command").unwrap().as_str().unwrap().contains("--hook agy stop"));
        assert!(installed_command(&dir, Provider::Agy).unwrap().contains("--hook agy stop"));
        // 다시 Card
        apply(&dir, Provider::Agy, true, EXE, true).unwrap();
        assert!(h().pointer("/meowffice/PreToolUse/0/hooks/0/command").unwrap().as_str().unwrap().contains("--hook agy pretool"));
        // 같은 정책 반복은 파일 그대로
        let before = std::fs::read_to_string(dir.join("hooks.json")).unwrap();
        apply(&dir, Provider::Agy, true, EXE, true).unwrap();
        assert_eq!(before, std::fs::read_to_string(dir.join("hooks.json")).unwrap());
        // 끄기는 정책과 무관하게 모두 제거
        apply(&dir, Provider::Agy, false, EXE, false).unwrap();
        assert!(h().get("meowffice").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_nits() {
        // 이미 같은 명령이면 파일을 다시 쓰지 않음(모양·순서 그대로)
        let dir = tmp("codex-nit");
        apply(&dir, Provider::Codex, true, EXE, true).unwrap();
        let mut v = load(&dir.join("hooks.json")).unwrap();
        v["hooks"].as_object_mut().unwrap().insert("Zed".into(), json!([]));
        let custom = serde_json::to_string(&v).unwrap(); // 일부러 압축 모양으로 저장
        std::fs::write(dir.join("hooks.json"), &custom).unwrap();
        apply(&dir, Provider::Codex, true, EXE, true).unwrap();
        assert_eq!(custom, std::fs::read_to_string(dir.join("hooks.json")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        // 우리가 만들지 않은 빈 hooks 는 지우지 않음
        let dir = tmp("codex-empty-hooks");
        std::fs::write(dir.join("hooks.json"), r#"{"hooks":{},"x":1}"#).unwrap();
        apply(&dir, Provider::Codex, false, EXE, true).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("hooks.json")).unwrap(), r#"{"hooks":{},"x":1}"#);
        let _ = std::fs::remove_dir_all(&dir);
        // 우리 exe 이름이 아닌 명령은 표식이 같아도 우리 것이 아님
        assert!(!is_ours_command("other.exe --hook codex permission", Provider::Codex));
        assert!(is_ours_command(r"C:\PROGRA~1\MUNEO-~1.EXE --hook codex permission", Provider::Codex));
        assert!(is_ours_command(&format!("{EXE} --hook codex permission"), Provider::Codex));
    }

    /// macOS 실행 파일(.exe 없음)도 우리 것으로 알아보고, 시작할 때마다 쌓였던 중복 항목을 다음 적용·제거 때 정리하는지.
    #[test]
    fn codex_mac_binary_recognised_and_duplicates_cleaned() {
        const MAC: &str = "/Applications/Meowffice.app/Contents/MacOS/muneo-claude-usage-tray";
        assert!(is_ours_command(&format!("{MAC} --hook codex permission"), Provider::Codex));
        assert!(!is_ours_command("/usr/local/bin/muneo-other --hook codex permission", Provider::Codex));
        let dir = tmp("codex-mac");
        let ours = codex_entry(MAC, "permission");
        let mine = json!({"matcher":"Bash","hooks":[{"type":"command","command":"x"}]});
        // 예전 버그로 시작할 때마다 하나씩 덧붙은 상태
        let dup = json!({"hooks":{"PermissionRequest":[mine.clone(), ours.clone(), ours.clone(), ours.clone()]}});
        std::fs::write(dir.join("hooks.json"), dup.to_string()).unwrap();
        assert_eq!(installed_command(&dir, Provider::Codex).as_deref(), Some(command_line(MAC, Provider::Codex, "permission").as_str()));
        apply(&dir, Provider::Codex, true, MAC, true).unwrap();
        let pr = load(&dir.join("hooks.json")).unwrap().pointer("/hooks/PermissionRequest").unwrap().clone();
        assert_eq!(pr, json!([mine.clone(), ours]));
        // 다시 켜도 그대로(더 쌓이지 않음)
        let before = std::fs::read_to_string(dir.join("hooks.json")).unwrap();
        apply(&dir, Provider::Codex, true, MAC, true).unwrap();
        assert_eq!(before, std::fs::read_to_string(dir.join("hooks.json")).unwrap());
        // 끄면 우리 항목만 남김없이 사라짐
        std::fs::write(dir.join("hooks.json"), dup.to_string()).unwrap();
        apply(&dir, Provider::Codex, false, MAC, true).unwrap();
        assert!(installed_command(&dir, Provider::Codex).is_none());
        assert_eq!(load(&dir.join("hooks.json")).unwrap(), json!({"hooks":{"PermissionRequest":[mine]}}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn windows_short_path_resolves() {
        let dir = std::env::var("ProgramFiles").unwrap_or(r"C:\Program Files".into());
        if std::path::Path::new(&dir).exists() {
            let r = hook_exe_with(&dir, short_path);
            assert!(r.as_ref().is_ok_and(|s| !has_unsafe(s)), "{r:?}");
        }
    }
}

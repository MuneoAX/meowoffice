//! 로컬 비밀 암호화 — Windows DPAPI(현재 사용자 계정·머신에 묶임), macOS 는 로그인 키체인.
//! admin_api_key 를 평문으로 디스크에 두지 않기 위함. 같은 사용자만 복호 가능.
//! macOS 는 비밀을 키체인에 두고 설정 파일에는 표시(`keychain:<이름>`, `KC_ITEMS`)만 남긴다.

/// Windows DPAPI(crypt32)·LocalFree(kernel32) 의 FFI 선언 모음.
#[cfg(windows)]
mod sys {
    use std::os::raw::c_void;

    /// DPAPI 가 입출력에 쓰는 `DATA_BLOB`(길이 + 바이트 포인터) 구조체.
    ///
    /// `CryptProtectData`·`CryptUnprotectData` 에 넘기며, 출력 블롭의 메모리는 `LocalFree` 로 해제해야 한다.
    #[repr(C)]
    pub struct DataBlob {
        /// `pb` 가 가리키는 바이트 수.
        pub cb: u32,
        /// 바이트 버퍼 시작 주소(없으면 null).
        pub pb: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        /// 평문 블롭을 현재 사용자 계정에 묶어 암호화하는 Windows API.
        ///
        /// # 반환
        /// 성공하면 0 이 아닌 값, 실패하면 0. 성공 시 `data_out` 의 버퍼는 호출자가 `LocalFree` 로 해제한다.
        ///
        /// # 참조
        /// `encrypt` 가 호출.
        pub fn CryptProtectData(
            data_in: *const DataBlob,
            desc: *const u16,
            entropy: *const DataBlob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
        /// `CryptProtectData` 로 만든 암호문을 복호하는 Windows API.
        ///
        /// # 반환
        /// 성공하면 0 이 아닌 값, 실패하면 0. 성공 시 `data_out` 의 버퍼는 호출자가 `LocalFree` 로 해제한다.
        ///
        /// # 참조
        /// `decrypt` 가 호출.
        pub fn CryptUnprotectData(
            data_in: *const DataBlob,
            desc_out: *mut *mut u16,
            entropy: *const DataBlob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        /// Windows API 가 할당해 돌려준 버퍼를 해제한다.
        ///
        /// # 참조
        /// `encrypt`, `decrypt` 가 출력 블롭을 복사한 뒤 호출.
        pub fn LocalFree(h: *mut c_void) -> *mut c_void;
    }
}

/// 바이트열을 소문자 16진수 문자열로 바꾼다.
///
/// # 인자
/// - `b`: 변환할 바이트
///
/// # 반환
/// 바이트당 2글자인 16진수 문자열.
///
/// # 참조
/// `encrypt` 가 호출.
#[cfg(windows)]
fn to_hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push_str(&format!("{x:02x}"));
    }
    s
}

/// 16진수 문자열을 바이트열로 되돌린다.
///
/// # 인자
/// - `s`: 16진수 문자열(ASCII, 길이는 짝수)
///
/// # 반환
/// 변환된 바이트. 비 ASCII·홀수 길이·16진수가 아닌 글자가 있으면 None.
///
/// # 참조
/// `decrypt` 가 호출.
#[cfg(windows)]
fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.is_ascii() || !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// 평문을 Windows DPAPI 로 암호화해 16진수 문자열로 돌려준다.
///
/// 평문 바이트를 `DataBlob` 으로 감싸 `CryptProtectData` 로 암호화하고, 출력 블롭을 복사해 `LocalFree` 로 해제한 뒤 16진수로 바꾼다.
/// 결과는 같은 사용자 계정·머신에서만 복호할 수 있다.
///
/// # 인자
/// - `plain`: 암호화할 평문 문자열
///
/// # 반환
/// 암호문의 16진수 문자열. API 실패나 출력이 없으면 None.
///
/// # 참조
/// `to_hex`, `sys::CryptProtectData`, `sys::LocalFree`. `config::set_admin_key` 가 호출.
#[cfg(windows)]
pub fn encrypt(plain: &str) -> Option<String> {
    use std::os::raw::c_void;
    use std::ptr;
    unsafe {
        let mut input = plain.as_bytes().to_vec();
        let blob_in = sys::DataBlob { cb: input.len() as u32, pb: input.as_mut_ptr() };
        let mut out = sys::DataBlob { cb: 0, pb: ptr::null_mut() };
        let ok = sys::CryptProtectData(&blob_in, ptr::null(), ptr::null(), ptr::null_mut(), ptr::null_mut(), 0, &mut out);
        if ok == 0 || out.pb.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(out.pb, out.cb as usize).to_vec();
        sys::LocalFree(out.pb as *mut c_void);
        Some(to_hex(&bytes))
    }
}

/// `encrypt` 가 만든 16진수 암호문을 평문으로 복호한다.
///
/// 16진수를 바이트로 되돌린 뒤 `CryptUnprotectData` 로 복호하고, 출력 블롭을 복사해 `LocalFree` 로 해제한 뒤 UTF-8 문자열로 해석한다.
///
/// # 인자
/// - `hex`: `encrypt` 의 결과 형식(16진수) 문자열
///
/// # 반환
/// 평문. 16진수가 잘못됐거나 다른 사용자·머신에서 만든 암호문이거나 UTF-8 이 아니면 None.
///
/// # 참조
/// `from_hex`, `sys::CryptUnprotectData`, `sys::LocalFree`. `config::admin_key` 가 호출.
#[cfg(windows)]
pub fn decrypt(hex: &str) -> Option<String> {
    use std::os::raw::c_void;
    use std::ptr;
    let mut data = from_hex(hex)?;
    unsafe {
        let blob_in = sys::DataBlob { cb: data.len() as u32, pb: data.as_mut_ptr() };
        let mut out = sys::DataBlob { cb: 0, pb: ptr::null_mut() };
        let ok = sys::CryptUnprotectData(&blob_in, ptr::null_mut(), ptr::null(), ptr::null_mut(), ptr::null_mut(), 0, &mut out);
        if ok == 0 || out.pb.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(out.pb, out.cb as usize).to_vec();
        sys::LocalFree(out.pb as *mut c_void);
        String::from_utf8(bytes).ok()
    }
}

/// macOS 키체인 항목: (설정 파일에 값 대신 남기는 표시, 서비스, 계정). `decrypt` 가 표시를 보면 그 항목에서 읽는다.
#[cfg(target_os = "macos")]
const KC_ITEMS: &[(&str, &str, &str)] = &[
    ("keychain:admin_api_key", "co.kr.muneo.usage-tray.admin-api-key", "admin"),
    ("keychain:slack_bot", "co.kr.muneo.usage-tray.slack", "bot"),
    ("keychain:slack_app", "co.kr.muneo.usage-tray.slack", "app"),
];

/// 이름(`admin_api_key`·`slack_bot`·`slack_app`)의 키체인 항목.
#[cfg(target_os = "macos")]
fn kc_item(name: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    KC_ITEMS.iter().find(|i| i.0.strip_prefix("keychain:") == Some(name))
}

/// 키체인 일반 암호 항목을 만들거나 바꾼다(`security -i` 에 명령을 stdin 으로 넣는다).
///
/// `add-generic-password -w 값` 을 인자로 넘기면 잠깐이지만 ps 에 키가 보이므로
/// zalando/go-keyring 처럼 `security -i` 의 stdin 으로 넘긴다. 따옴표·역슬래시·공백·제어문자가 든 값은
/// 인용이 깨질 수 있어 저장하지 않는다(Admin API 키에는 없는 글자).
///
/// # 반환
/// `security` 가 성공으로 끝나면 true.
#[cfg(target_os = "macos")]
fn kc_set(service: &str, account: &str, secret: &str) -> bool {
    use std::io::Write;
    use std::process::{Command, Stdio};
    if secret.is_empty() || secret.chars().any(|c| c == '"' || c == '\\' || c.is_whitespace() || c.is_control()) {
        log::debug!("키체인 저장 거부: 허용하지 않는 글자 포함");
        return false;
    }
    let Ok(mut child) =
        Command::new("/usr/bin/security").arg("-i").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    else {
        return false;
    };
    let cmd = format!("add-generic-password -U -s \"{service}\" -a \"{account}\" -w \"{secret}\"\n");
    let wrote = child.stdin.take().is_some_and(|mut i| i.write_all(cmd.as_bytes()).is_ok());
    let ok = child.wait().is_ok_and(|s| s.success()) && wrote;
    log::debug!("키체인 저장: 성공={ok}");
    ok
}

/// 키체인 일반 암호 항목의 값을 읽는다. `security` 가 만든 항목이라 접근 허용 창이 뜨지 않는다.
///
/// # 반환
/// 값(끝 줄바꿈 제거). 항목이 없거나 실패하면 None.
#[cfg(target_os = "macos")]
fn kc_get(service: &str, account: &str) -> Option<String> {
    let out = std::process::Command::new("/usr/bin/security").args(["find-generic-password", "-s", service, "-a", account, "-w"]).output().ok()?;
    log::debug!("키체인 조회: 성공={}", out.status.success());
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok().map(|s| s.trim_end_matches('\n').to_string())
}

/// 키체인 일반 암호 항목을 지운다. 없으면 아무 일도 없다.
#[cfg(target_os = "macos")]
fn kc_delete(service: &str, account: &str) {
    let ok = std::process::Command::new("/usr/bin/security")
        .args(["delete-generic-password", "-s", service, "-a", account])
        .output()
        .is_ok_and(|o| o.status.success());
    log::debug!("키체인 삭제: 지움={ok}");
}

/// macOS: 평문을 로그인 키체인의 `name` 항목(`admin_api_key`·`slack_bot`·`slack_app`)에 저장하고 설정 파일에 남길 표시를 돌려준다.
///
/// # 반환
/// 표시(`keychain:<name>`). 모르는 이름이거나 키체인 저장에 실패하면 None.
#[cfg(target_os = "macos")]
pub fn encrypt_as(name: &str, plain: &str) -> Option<String> {
    let i = kc_item(name)?;
    kc_set(i.1, i.2, plain).then(|| i.0.to_string())
}

/// macOS 가 아닌 OS: 항목 이름은 쓰지 않는다(Windows 는 DPAPI 암호문이 설정 파일에 그대로 남는다).
#[cfg(not(target_os = "macos"))]
pub fn encrypt_as(_name: &str, plain: &str) -> Option<String> {
    encrypt(plain)
}

/// macOS: `encrypt_as` 가 남긴 표시면 키체인에서 값을 읽는다.
///
/// # 반환
/// 평문. 표시가 아니거나(예: Windows 에서 옮겨 온 DPAPI 암호문) 항목이 없으면 None.
#[cfg(target_os = "macos")]
pub fn decrypt(enc: &str) -> Option<String> {
    let i = KC_ITEMS.iter().find(|i| i.0 == enc)?;
    kc_get(i.1, i.2)
}

/// 저장된 비밀을 지운다(macOS 키체인 항목). 다른 OS 는 설정 값만 비우면 되므로 아무 일도 없다.
pub fn forget_as(_name: &str) {
    #[cfg(target_os = "macos")]
    if let Some(i) = kc_item(_name) {
        kc_delete(i.1, i.2);
    }
}

/// Windows·macOS 가 아닌 OS: 암호화 수단이 없으므로 항상 None.
///
/// # 인자
/// - `_plain`: 사용하지 않음
///
/// # 반환
/// 항상 None(`config::set_admin_key` 는 이 OS 에서 이 함수를 쓰지 않고 평문 접두를 붙임).
#[cfg(not(any(windows, target_os = "macos")))]
pub fn encrypt(_plain: &str) -> Option<String> {
    None
}
/// Windows·macOS 가 아닌 OS: 복호 수단이 없으므로 항상 None.
///
/// # 인자
/// - `_hex`: 사용하지 않음
///
/// # 반환
/// 항상 None.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn decrypt(_hex: &str) -> Option<String> {
    None
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// 시험용 항목으로 저장·덮어쓰기·읽기·삭제를 확인한다(security 가 만든 항목이라 창이 뜨지 않는다).
    #[test]
    fn keychain_roundtrip_with_dummy_item() {
        let (s, a) = ("co.kr.muneo.usage-tray.test-dummy", "test");
        kc_delete(s, a);
        assert!(kc_set(s, a, "sk-ant-admin01-AbC_d-123"));
        assert!(kc_set(s, a, "sk-ant-admin01-second"), "-U 로 덮어써야 함");
        assert_eq!(kc_get(s, a).as_deref(), Some("sk-ant-admin01-second"));
        kc_delete(s, a);
        assert_eq!(kc_get(s, a), None);
        assert!(!kc_set(s, a, "bad\" -w \"x"), "인용을 깨는 값은 거부");
        assert_eq!(kc_get(s, a), None);
    }

    #[test]
    fn decrypt_ignores_non_marker() {
        assert_eq!(decrypt("0a1b2c"), None);
    }
}

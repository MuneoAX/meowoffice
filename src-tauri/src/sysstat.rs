//! 시스템 사용률 — 사무실 아래 상태 바(좌하단)에 보일 CPU·메모리·배터리.
//! Windows API 를 직접 부른다(GetSystemTimes·GlobalMemoryStatusEx·GetSystemPowerStatus). 추가 크레이트 없음.
//! CPU 사용률은 두 번 잰 시각 사이의 차이로 계산하므로 직전 값을 전역에 둔다(첫 호출은 None).
//! macOS 는 mach host_statistics(CPU 틱)·sysctl hw.memsize·host_statistics64(메모리 페이지)·`pmset -g batt`(배터리)로 같은 값을 만든다.
//! 그 밖의 OS 는 모든 값이 None 이다(상태 바가 그 칸을 숨긴다).

use serde::Serialize;

/// 상태 바에 보낼 값. 못 잰 값은 None.
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SysStats {
    /// 전체 CPU 사용률(0~100). 첫 호출은 비교할 직전 값이 없어 None.
    pub cpu: Option<f32>,
    /// 사용 중인 물리 메모리(바이트).
    pub mem_used: Option<u64>,
    /// 전체 물리 메모리(바이트).
    pub mem_total: Option<u64>,
    /// 배터리 잔량(0~100). 배터리가 없거나 알 수 없으면 None.
    pub battery: Option<u8>,
    /// 전원 연결 여부(배터리가 있을 때만 의미).
    pub charging: Option<bool>,
}

/// 직전 CPU 시간(유휴, 커널, 사용자 — 100ns 단위). 커널 시간에 유휴가 포함된다.
#[cfg(windows)]
static LAST_CPU: std::sync::Mutex<Option<(u64, u64, u64)>> = std::sync::Mutex::new(None);

/// FILETIME → u64.
#[cfg(windows)]
fn ft(t: &windows_sys::Win32::Foundation::FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

/// 직전 호출 이후의 전체 CPU 사용률.
///
/// # 반환
/// 0~100. 첫 호출이거나 API 가 실패하면 None.
#[cfg(windows)]
fn cpu() -> Option<f32> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::GetSystemTimes;
    let zero = || FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut idle, mut kernel, mut user) = (zero(), zero(), zero());
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    let now = (ft(&idle), ft(&kernel), ft(&user));
    let mut last = LAST_CPU.lock().unwrap_or_else(|e| e.into_inner());
    let prev = last.replace(now)?;
    let idle_d = now.0.saturating_sub(prev.0);
    let total_d = now.1.saturating_sub(prev.1) + now.2.saturating_sub(prev.2);
    if total_d == 0 {
        return None;
    }
    Some((100.0 * (total_d.saturating_sub(idle_d)) as f64 / total_d as f64).clamp(0.0, 100.0) as f32)
}

/// 물리 메모리 (사용, 전체) 바이트.
#[cfg(windows)]
fn mem() -> Option<(u64, u64)> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 || m.ullTotalPhys == 0 {
        return None;
    }
    Some((m.ullTotalPhys.saturating_sub(m.ullAvailPhys), m.ullTotalPhys))
}

/// 배터리 (잔량 %, 전원 연결). 배터리가 없거나 알 수 없으면 None.
#[cfg(windows)]
fn battery() -> Option<(u8, bool)> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 {
        return None;
    }
    // BatteryFlag 128 = 배터리 없음, 255 = 알 수 없음. BatteryLifePercent 255 = 알 수 없음.
    if s.BatteryFlag & 128 != 0 || s.BatteryFlag == 255 || s.BatteryLifePercent > 100 {
        return None;
    }
    Some((s.BatteryLifePercent, s.ACLineStatus == 1))
}

/// 지금 시스템 사용률을 잰다.
///
/// # 반환
/// 잰 값들. Windows·macOS 가 아니면 모두 None.
#[cfg(windows)]
fn measure() -> SysStats {
    let (mem_used, mem_total) = mem().map_or((None, None), |(u, t)| (Some(u), Some(t)));
    let (battery, charging) = battery().map_or((None, None), |(p, c)| (Some(p), Some(c)));
    SysStats { cpu: cpu(), mem_used, mem_total, battery, charging }
}

/// 직전 CPU 틱(유휴, 전체). macOS 는 틱 단위.
#[cfg(target_os = "macos")]
static LAST_CPU: std::sync::Mutex<Option<(u64, u64)>> = std::sync::Mutex::new(None);

/// mach 호스트 포트. 부를 때마다 mach_host_self 를 하면 포트 참조가 쌓이므로 한 번만 얻는다.
#[cfg(target_os = "macos")]
#[allow(deprecated)]
fn host() -> libc::mach_port_t {
    static HOST: std::sync::OnceLock<libc::mach_port_t> = std::sync::OnceLock::new();
    *HOST.get_or_init(|| unsafe { libc::mach_host_self() })
}

/// 직전 호출 이후의 전체 CPU 사용률(모든 코어의 user·system·nice 틱 / 전체 틱).
///
/// # 반환
/// 0~100. 첫 호출이거나 API 가 실패하면 None.
#[cfg(target_os = "macos")]
fn cpu() -> Option<f32> {
    let mut info: libc::host_cpu_load_info = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
    let kr = unsafe { libc::host_statistics(host(), libc::HOST_CPU_LOAD_INFO, &mut info as *mut _ as libc::host_info_t, &mut count) };
    if kr != libc::KERN_SUCCESS {
        log::debug!("host_statistics(CPU) 실패: kr={kr}");
        return None;
    }
    let t = info.cpu_ticks.map(u64::from);
    let now = (t[libc::CPU_STATE_IDLE as usize], t.iter().sum::<u64>());
    let mut last = LAST_CPU.lock().unwrap_or_else(|e| e.into_inner());
    let prev = last.replace(now)?;
    // 틱은 32비트라 넘치면 되감긴다 → 그 한 번은 None.
    let (idle_d, total_d) = (now.0.checked_sub(prev.0)?, now.1.checked_sub(prev.1)?);
    if total_d == 0 {
        return None;
    }
    Some((100.0 * (total_d.saturating_sub(idle_d)) as f64 / total_d as f64).clamp(0.0, 100.0) as f32)
}

/// 물리 메모리 (사용, 전체) 바이트.
///
/// "사용"은 Windows(전체 − 사용 가능, 대기 캐시 제외)와 맞춰 활성 상태 보기의 "사용된 메모리"
/// (앱 메모리(익명 − 제거 가능) + 와이어드 + 압축)로 계산한다. 파일 캐시는 넣지 않는다.
#[cfg(target_os = "macos")]
fn mem() -> Option<(u64, u64)> {
    let mut total: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    let rc = unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), &mut total as *mut _ as *mut libc::c_void, &mut len, std::ptr::null_mut(), 0) };
    if rc != 0 || total == 0 {
        return None;
    }
    let mut vm: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    let kr = unsafe { libc::host_statistics64(host(), libc::HOST_VM_INFO64, &mut vm as *mut _ as libc::host_info64_t, &mut count) };
    if kr != libc::KERN_SUCCESS {
        log::debug!("host_statistics64(VM) 실패: kr={kr}");
        return None;
    }
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    let pages = u64::from(vm.internal_page_count).saturating_sub(vm.purgeable_count.into()) + u64::from(vm.wire_count) + u64::from(vm.compressor_page_count);
    Some(((pages * page).min(total), total))
}

/// `pmset -g batt` 출력에서 (잔량 %, 전원 연결)을 뽑는다.
///
/// 첫 줄 `Now drawing from 'AC Power'` 이면 연결, 내장 배터리 줄의 `85%;` 가 잔량. 배터리 줄이 없으면(데스크톱) None.
#[cfg(any(target_os = "macos", test))]
fn parse_pmset(out: &str) -> Option<(u8, bool)> {
    let ac = out.lines().next()?.contains("'AC Power'");
    let line = out.lines().find(|l| l.contains("InternalBattery"))?;
    let pct = line.split('\t').nth(1)?.split('%').next()?.trim().parse::<u8>().ok().filter(|p| *p <= 100)?;
    Some((pct, ac))
}

/// 배터리 (잔량 %, 전원 연결). 배터리가 없거나 알 수 없으면 None.
// shortcut: IOKit(IOPSCopyPowerSourcesInfo) 대신 pmset 을 2초마다 띄운다(새 의존성 없음), 비용이 문제 되면 IOKit FFI 로.
#[cfg(target_os = "macos")]
fn battery() -> Option<(u8, bool)> {
    let out = std::process::Command::new("/usr/bin/pmset").args(["-g", "batt"]).output().ok()?;
    parse_pmset(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(target_os = "macos")]
fn measure() -> SysStats {
    let (mem_used, mem_total) = mem().map_or((None, None), |(u, t)| (Some(u), Some(t)));
    let (battery, charging) = battery().map_or((None, None), |(p, c)| (Some(p), Some(c)));
    SysStats { cpu: cpu(), mem_used, mem_total, battery, charging }
}

#[cfg(not(any(windows, target_os = "macos")))]
fn measure() -> SysStats {
    SysStats::default()
}

/// 상태 바가 2초마다 부르는 명령.
///
/// # 반환
/// CPU·메모리·배터리. 못 잰 칸은 None.
#[tauri::command]
pub fn sys_stats() -> SysStats {
    measure()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pmset_batt() {
        let ac = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=22741091)\t100%; charged; 0:00 remaining present: true\n";
        assert_eq!(parse_pmset(ac), Some((100, true)));
        let bat = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=4653155)\t85%; discharging; 4:32 remaining present: true\n";
        assert_eq!(parse_pmset(bat), Some((85, false)));
        // 데스크톱(배터리 없음)·빈 출력.
        assert_eq!(parse_pmset("Now drawing from 'AC Power'\n"), None);
        assert_eq!(parse_pmset(""), None);
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn measures_memory_and_cpu_on_second_call() {
        let _ = measure();
        std::thread::sleep(std::time::Duration::from_millis(120));
        let s = measure();
        let (u, t) = (s.mem_used.unwrap(), s.mem_total.unwrap());
        assert!(t > 0 && u <= t);
        let c = s.cpu.unwrap();
        assert!((0.0..=100.0).contains(&c));
    }
}

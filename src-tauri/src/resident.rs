//! 상시근로자 고양이의 예약 실행 — 예정 판정(`due`, 순수 함수)·스케줄 감시(`sched_tick`, `Runner::tick` 이 20초마다)·실행 마무리(`finish_runs`, 1초마다)·명령.
//!
//! - 트리거는 세 가지(간격·매일/요일 시각·한 번)뿐이라 cron 식 없이 벽시계 비교만 한다. 매 판정마다 지금 벽시계로 계산하므로
//!   절전·App Nap 으로 타이머가 멈췄다 깨어나도 첫 판정에서 '놓친 것 중 가장 최근 1회, 12시간 이내면 따라잡기'가 그대로 적용된다.
//! - 앱이 꺼져 있으면 돌지 않는다(OS 작업 스케줄러 연동 없음).
//! - 상태: Job 켜짐 → 예정 → 관문(하루 상한·같은 작업 진행 중·이어가기 대화 중·동시 실행 상한·폴더) → 실행 중 → 대기 / 꺼짐·자동 꺼짐(연속 실패)·끝남(한 번).
//!   Run: running → done | failed(코드) | interrupted / skipped_missed | skipped_busy | skipped_cap | skipped_talking.
//! - 로그 규칙: 작업 id 앞 8자·예정 시각·늦은 분만. 지시문·이름·경로는 남기지 않는다.

use crate::chatstore::{Job, Resident, Run, When};
use crate::runner::{self, Runner, Service, MAX_ACTIVE_TURNS};
use chrono::{Datelike, Duration as CDur, NaiveDateTime, NaiveTime};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// 저장하는 지역 벽시계 형식.
const FMT: &str = "%Y-%m-%dT%H:%M";
/// 간격 최소(분).
const MIN_EVERY: u32 = 15;
/// 고양이당 작업 수 상한.
const MAX_JOBS: usize = 10;
/// 남겨 두는 실행 기록 수.
const MAX_RUNS: usize = 20;
/// 고양이당 하루 실행 상한.
const DAY_CAP: u32 = 24;
/// 실행 한 번 상한.
const RUN_LIMIT: Duration = Duration::from_secs(30 * 60);
/// 놓친 예정을 따라잡는 한도.
const CATCH_UP: CDur = CDur::hours(12);
/// 이어가기 대화 중일 때 미루는 한도(넘으면 건너뜀). 사용자가 마지막으로 보낸 뒤 이 시간 안이면 '대화 중'.
const DEFER: CDur = CDur::minutes(10);
/// 연속 실패가 이만큼이면 작업을 끈다.
const FAIL_OFF: u8 = 3;
/// 지시문 길이 상한(바이트).
const PROMPT_MAX: usize = 8 * 1024;

/// 진행 중인 예약 실행 표식(`Session::run`). `chat_send` 가 턴 시작과 같은 잠금 안에서 붙인다.
#[derive(Clone, Debug)]
pub struct RunTag {
    pub rid: String,
    pub job: String,
    pub at: Instant,
    /// 30분 상한으로 중단을 걸었는지.
    pub timed_out: bool,
    /// 턴 끝 결과(`on_event_turn` 이 채움).
    pub outcome: Option<runner::Outcome>,
}

impl RunTag {
    pub fn new(rid: &str, job: &str) -> RunTag {
        RunTag { rid: rid.into(), job: job.into(), at: Instant::now(), timed_out: false, outcome: None }
    }
}

/// 지금 지역 벽시계. 개발 빌드는 `MEOWFFICE_CLOCK_SHIFT_MIN`(분)만큼 당겨 시험할 수 있다.
pub fn now() -> NaiveDateTime {
    let n = chrono::Local::now().naive_local();
    if cfg!(debug_assertions) {
        if let Some(m) = std::env::var("MEOWFFICE_CLOCK_SHIFT_MIN").ok().and_then(|v| v.trim().parse::<i64>().ok()) {
            return n + CDur::minutes(m);
        }
    }
    n
}

pub fn fmt(t: NaiveDateTime) -> String {
    t.format(FMT).to_string()
}

fn parse(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, FMT).ok()
}

fn hm(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s, "%H:%M").ok()
}

/// 예정 판정 결과.
#[derive(Debug, PartialEq)]
pub enum Due {
    Wait,
    /// 실행(예정 시각).
    Run(NaiveDateTime),
    /// 12시간 넘게 놓침 — 기록만 남기고 건너뜀.
    Missed(NaiveDateTime),
}

/// 예정 판정(순수 함수). `last` = 처리한 마지막 예정 시각(새 작업은 만든 시각). 여러 번 놓쳐도 가장 최근 1회만.
/// shortcut: 지역 벽시계끼리 비교해 서머타임 없는 시각은 시계가 넘어간 직후 실행되고 겹친 시각은 이른 쪽에서 한 번만 돈다 — 시간대별 정확한 처리가 필요해지면 `chrono-tz` 로.
pub fn due(when: &When, last: &str, now: NaiveDateTime) -> Due {
    let Some(last) = parse(last) else { return Due::Wait };
    let at = match when {
        // 간격: 놓친 횟수와 무관하게 1회, 지금부터 다시 센다
        When::Every { min } => return if now >= last + CDur::minutes(i64::from(*min)) { Due::Run(now) } else { Due::Wait },
        When::At { hm: h, days } => {
            let Some(t) = hm(h) else { return Due::Wait };
            (0..=7).map(|d| (now.date() - CDur::days(d)).and_time(t)).find(|c| *c <= now && (days.is_empty() || days.contains(&(c.weekday().num_days_from_sunday() as u8))))
        }
        When::Once { at } => parse(at).filter(|t| *t <= now),
    };
    match at {
        Some(t) if t > last && now - t <= CATCH_UP => Due::Run(t),
        Some(t) if t > last => Due::Missed(t),
        _ => Due::Wait,
    }
}

/// 기록·로그용 원래 예정 시각: 간격 업무는 마지막 실행 + 간격(`due` 는 지금을 돌려준다), 그 밖은 판정한 예정 그대로.
fn planned_at(when: &When, last: &str, at: NaiveDateTime) -> NaiveDateTime {
    match (when, parse(last)) {
        (When::Every { min }, Some(l)) => l + CDur::minutes(i64::from(*min)),
        _ => at,
    }
}

/// 다음 예정 시각(표시용).
pub fn next(when: &When, last: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let last = parse(last)?;
    match when {
        When::Every { min } => Some((last + CDur::minutes(i64::from(*min))).max(now)),
        When::At { hm: h, days } => {
            let t = hm(h)?;
            (0..=7).map(|d| (now.date() + CDur::days(d)).and_time(t)).find(|c| *c > now && (days.is_empty() || days.contains(&(c.weekday().num_days_from_sunday() as u8))))
        }
        When::Once { at } => parse(at).filter(|t| *t > last),
    }
}

/// 실행 하나를 시작하는 데 필요한 값.
struct Start {
    owner: String,
    rid: String,
    job: String,
    prompt: String,
    keep: bool,
    service: Service,
    cwd: String,
    mode: runner::Mode,
}

/// 기록 한 줄을 더하고 오래된 것을 버린다.
fn push_run(r: &mut Resident, run: Run) {
    r.runs.push(run);
    let n = r.runs.len();
    if n > MAX_RUNS {
        r.runs.drain(..n - MAX_RUNS);
    }
}

/// 오늘 시작한 실행 수(`Resident::day`·`day_runs` 카운터, 날짜가 바뀌면 0).
fn started_today(r: &Resident, now: NaiveDateTime) -> u32 {
    if r.day == now.format("%Y-%m-%d").to_string() { r.day_runs } else { 0 }
}

/// 오늘 시작한 실행 수를 적는다(실행을 시작할 때만).
fn set_today(r: &mut Resident, now: NaiveDateTime, n: u32) {
    r.day = now.format("%Y-%m-%d").to_string();
    r.day_runs = n;
}

/// 이 작업의 실행 기록이 아직 열려 있는지(스케줄러·'지금 실행'이 같은 작업을 두 번 집지 않게).
fn job_running(r: &Resident, job: &str) -> bool {
    r.runs.iter().any(|x| x.job == job && x.result == "running")
}

/// 20초마다: 켜진 작업의 예정을 판정하고 관문을 거쳐 실행한다(잠금 안에서는 기록만, 실행은 잠금 밖).
pub fn sched_tick(rt: &Arc<Runner>) {
    let now = now();
    let mut starts: Vec<Start> = Vec::new();
    let mut changed: Vec<String> = Vec::new();
    {
        let mut g = rt.sessions.lock().unwrap();
        let owners: Vec<String> = g.iter().filter(|(_, s)| s.resident.as_ref().is_some_and(|r| !r.paused)).map(|(k, _)| k.clone()).collect();
        let active = rt.active_count();
        for key in owners {
            let Some(s) = g.get_mut(&key) else { continue };
            let talking = s.state.is_active() || s.user_at.is_some_and(|t| t.elapsed() < Duration::from_secs(600));
            let (service, cwd, mode) = (s.service, s.cwd.to_string_lossy().into_owned(), s.mode);
            let Some(r) = s.resident.as_mut() else { continue };
            let mut today = started_today(r, now);
            let today0 = today;
            let running: HashSet<String> = r.jobs.iter().filter(|j| job_running(r, &j.id)).map(|j| j.id.clone()).collect();
            let mut keep_started = false;
            let mut runs: Vec<Run> = Vec::new();
            for j in r.jobs.iter_mut().filter(|j| j.on) {
                let (at, missed) = match due(&j.when, &j.last, now) {
                    Due::Wait => continue,
                    Due::Run(t) => (t, false),
                    Due::Missed(t) => (t, true),
                };
                let late = now - at;
                let skip = if missed {
                    Some("skipped_missed")
                } else if today >= DAY_CAP {
                    Some("skipped_cap")
                } else if running.contains(&j.id) {
                    Some("skipped_busy")
                } else if r.keep && (talking || keep_started) {
                    if late <= DEFER {
                        continue; // 대화가 끝나길 기다린다(다음 판정에서 다시)
                    }
                    Some("skipped_talking")
                } else if active + starts.len() >= MAX_ACTIVE_TURNS - 1 {
                    continue; // 사용자 몫 한 칸은 남긴다. 칸이 날 때까지 미루고, 끝은 12시간 따라잡기 한도(due 의 Missed)가 정한다
                } else {
                    None
                };
                // 기록·로그의 예정 시각: 간격 업무는 '지금'으로 판정되지만 원래 예정은 마지막 실행 + 간격(실제 지연이 보이게, 동작은 그대로)
                let planned = planned_at(&j.when, &j.last, at);
                log::debug!("예약 판정 {}: 예정 {} 늦음 {}분 → {}", &j.id[..j.id.len().min(8)], fmt(planned), (now - planned).num_minutes(), skip.unwrap_or("실행"));
                j.last = fmt(at);
                if matches!(j.when, When::Once { .. }) {
                    j.on = false;
                }
                match skip {
                    Some(why) => runs.push(Run { job: j.id.clone(), due: fmt(planned), result: why.into(), ..Default::default() }),
                    None => {
                        today += 1;
                        keep_started |= r.keep;
                        runs.push(Run { job: j.id.clone(), due: fmt(planned), started: fmt(now), result: "running".into(), ..Default::default() });
                        starts.push(Start { owner: key.clone(), rid: r.rid.clone(), job: j.id.clone(), prompt: j.prompt.clone(), keep: r.keep, service, cwd: cwd.clone(), mode });
                    }
                }
            }
            if today != today0 {
                set_today(r, now, today);
            }
            if !runs.is_empty() {
                for x in runs {
                    push_run(r, x);
                }
                changed.push(key);
            }
        }
    }
    for k in changed {
        rt.persist(&k);
    }
    for st in starts {
        start(rt, st);
    }
}

/// 실행을 시작한다: 이어가기면 본 대화에, 아니면 새 임시 대화(`job_of`)에 무인 턴으로 지시문을 보낸다. 실패하면 기록을 failed 로 닫는다.
fn start(rt: &Arc<Runner>, st: Start) {
    let res = (|| -> Result<String, String> {
        runner::check_cwd_real(&st.cwd).map_err(|_| "bad_cwd".to_string())?;
        let key = if st.keep {
            st.owner.clone()
        } else {
            let v = rt.chat_new(st.service, &st.cwd, st.mode, true, false, None)?;
            let k = v["key"].as_str().unwrap_or_default().to_string();
            let mut g = rt.sessions.lock().unwrap();
            let (owner, model) = g.get(&st.owner).map(|o| (o.trusted, o.model.clone())).unwrap_or_default(); // 임시 대화는 본 대화의 신뢰·모델을 물려받는다(사본과 같은 규칙)
            if let Some(s) = g.get_mut(&k) {
                s.job_of = Some(st.rid.clone());
                s.trusted |= owner;
                s.model = model;
                log::debug!("예약 임시 대화 신뢰: 본 대화 {owner} → {} · 모델 {:?}", s.trusted, s.model);
            }
            drop(g);
            rt.persist(&k);
            k
        };
        rt.chat_send_run(&key, &st.prompt, Some(RunTag::new(&st.rid, &st.job)))?;
        Ok(key)
    })();
    match res {
        Ok(key) => {
            record(rt, &st.rid, |r| {
                if let Some(x) = r.runs.iter_mut().rev().find(|x| x.job == st.job && x.result == "running") {
                    x.key = key;
                }
            });
        }
        Err(code) => {
            log::warn!("예약 실행 시작 실패 {}: {code}", &st.job[..st.job.len().min(8)]);
            close_run(rt, &st.rid, &st.job, String::new(), "failed", Some(code), 0);
        }
    }
}

/// 주인 고양이(rid)의 프로필을 고치고 보관한다. 주인 (서비스, 세션 id) 를 돌려준다(해고됐으면 None).
fn record(rt: &Arc<Runner>, rid: &str, f: impl FnOnce(&mut Resident)) -> Option<(Service, String, String)> {
    let (key, who) = {
        let mut g = rt.sessions.lock().unwrap();
        let s = g.values_mut().find(|s| s.resident.as_ref().is_some_and(|r| r.rid == rid))?;
        f(s.resident.as_mut()?);
        (s.key.clone(), (s.service, s.id.clone(), s.resident.as_ref().map(|r| r.name.clone()).unwrap_or_default()))
    };
    rt.persist(&key);
    Some(who)
}

/// 실행 기록을 닫고(연속 실패 수·자동 꺼짐 반영) 알림을 낸다.
fn close_run(rt: &Arc<Runner>, rid: &str, job: &str, key: String, result: &str, error: Option<String>, denied: u32) {
    let (mut title, mut auto_off) = (String::new(), false);
    let who = record(rt, rid, |r| {
        if let Some(x) = r.runs.iter_mut().rev().find(|x| x.job == job && x.result == "running") {
            x.ended = Some(fmt(now()));
            x.result = result.into();
            x.error = error.clone();
            x.denied = denied;
            if !key.is_empty() {
                x.key = key;
            }
        }
        if let Some(j) = r.jobs.iter_mut().find(|j| j.id == job) {
            title = j.title.clone();
            if result == "failed" {
                j.fails = j.fails.saturating_add(1);
                if j.fails >= FAIL_OFF && j.on {
                    j.on = false;
                    auto_off = true;
                }
            } else {
                j.fails = 0;
            }
        }
    });
    log::info!("예약 실행 끝 {}: {result} {} 거절 {denied}", &job[..job.len().min(8)], error.as_deref().unwrap_or("-"));
    let (Some((svc, id, name)), Some(app)) = (who, rt.app()) else { return };
    let msg = if auto_off {
        crate::i18n::t("alert.sched.auto_off").to_string()
    } else if result == "done" {
        crate::i18n::t("alert.sched.done").to_string()
    } else {
        let why = match error.as_deref().unwrap_or("") {
            "auth" => "sched.why.auth",
            "limit" => "sched.why.limit",
            "no_cli" => "sched.why.no_cli",
            "timeout" => "sched.why.timeout",
            "bad_cwd" | "cwd_root" | "cwd_home" | "cwd_denied" => "sched.why.bad_cwd",
            _ => "sched.why.other",
        };
        crate::i18n::tf("alert.sched.fail", &[("why", crate::i18n::t(why))])
    };
    crate::sched_alert(app, svc.provider(), &id, &format!("{name} · {title}"), &msg, result == "done");
}

/// 1초마다: 끝난 예약 실행을 닫고, 30분 넘은 실행은 중단을 건다.
pub fn finish_runs(rt: &Arc<Runner>) {
    let mut stop: Vec<String> = Vec::new();
    let mut done: Vec<(RunTag, String, &'static str, Option<String>, u32)> = Vec::new();
    {
        let mut g = rt.sessions.lock().unwrap();
        for s in g.values_mut() {
            let Some(tag) = s.run.as_mut() else { continue };
            if s.state.is_active() {
                if tag.at.elapsed() > RUN_LIMIT && !tag.timed_out {
                    tag.timed_out = true;
                    stop.push(s.key.clone());
                }
                continue;
            }
            let Some(tag) = s.run.take() else { continue };
            s.unattended = false;
            let (result, error) = if tag.timed_out {
                ("failed", Some("timeout".to_string()))
            } else if s.state == runner::ChatState::Error {
                ("failed", Some(s.why.clone().unwrap_or_else(|| "unknown".into())))
            } else if tag.outcome == Some(runner::Outcome::Interrupted) {
                ("interrupted", None)
            } else {
                ("done", None)
            };
            done.push((tag, s.key.clone(), result, error, s.denied));
        }
    }
    for k in stop {
        log::info!("예약 실행 30분 상한: 중단");
        let _ = rt.chat_interrupt(&k);
    }
    for (tag, key, result, error, denied) in done {
        close_run(rt, &tag.rid, &tag.job, key, result, error, denied);
    }
}

// ── 명령 ────────────────────────────────────────────────────────────────────

fn rt(app: &AppHandle) -> Arc<Runner> {
    app.state::<crate::AppState>().runner.clone()
}

/// 고양이 프로필 + 작업마다 다음 예정 시각.
fn view(s: &runner::Session) -> Option<Value> {
    let r = s.resident.as_ref()?;
    let n = now();
    let jobs: Vec<Value> = r
        .jobs
        .iter()
        .map(|j| {
            let mut v = serde_json::to_value(j).unwrap_or_default();
            v["next"] = json!(if j.on { next(&j.when, &j.last, n).map(fmt) } else { None });
            v
        })
        .collect();
    let mut v = serde_json::to_value(r).unwrap_or_default();
    v["jobs"] = json!(jobs);
    v["mode"] = json!(s.mode);
    v["service"] = json!(s.service);
    Some(v)
}

/// 상시근로자 프로필·작업·실행 기록.
///
/// # 참조
/// UI 의 `invoke('resident_get')`(office/resident.js) 가 호출.
#[tauri::command(async)]
pub fn resident_get(app: AppHandle, key: String) -> Result<Value, String> {
    let g = rt(&app).sessions.lock().unwrap().get(&key).and_then(view);
    g.ok_or_else(|| "not_found".into())
}

/// 저장할 작업을 검사·정리한다(이전 작업의 `last`·`fails` 는 예약이 그대로면 이어 쓰고, 새 작업·바뀐 예약·다시 켠 작업은 지금부터 센다).
fn check_jobs(prev: &[Job], jobs: Vec<Job>, now: NaiveDateTime) -> Result<Vec<Job>, String> {
    if jobs.len() > MAX_JOBS {
        return Err("too_many_jobs".into());
    }
    let mut out = Vec::new();
    for mut j in jobs {
        j.title = j.title.trim().chars().take(80).collect();
        j.prompt = j.prompt.trim().to_string();
        if j.title.is_empty() || j.prompt.is_empty() || j.prompt.len() > PROMPT_MAX {
            return Err("bad_job".into());
        }
        let ok = match &j.when {
            When::Every { min } => (MIN_EVERY..=7 * 1440).contains(min),
            When::At { hm: h, days } => hm(h).is_some() && days.iter().all(|d| *d < 7),
            When::Once { at } => parse(at).is_some(),
        };
        if !ok {
            return Err(if matches!(j.when, When::Every { .. }) { "min_interval".into() } else { "bad_when".into() });
        }
        match prev.iter().find(|p| !j.id.is_empty() && p.id == j.id) {
            Some(p) if p.when == j.when && (p.on || !j.on) => {
                j.last = p.last.clone();
                j.fails = p.fails;
            }
            Some(_) => {
                j.last = fmt(now);
                j.fails = 0;
            }
            None => {
                j.id = runner::new_uuid();
                j.last = fmt(now);
                j.fails = 0;
            }
        }
        out.push(j);
    }
    Ok(out)
}

/// 프로필·작업을 저장한다(이름·포지션·스킬·이어가기·일시정지·작업 목록). rid·실행 기록은 그대로 둔다.
///
/// # 참조
/// UI 의 `invoke('resident_save')`(office/resident.js) 가 호출.
#[tauri::command(async)]
pub fn resident_save(app: AppHandle, key: String, data: Resident) -> Result<Value, String> {
    let rt = rt(&app);
    let checked = runner::check_profile(data.clone())?;
    {
        let mut g = rt.sessions.lock().unwrap();
        let s = g.get_mut(&key).ok_or("not_found")?;
        let r = s.resident.as_mut().ok_or("not_found")?;
        let jobs = check_jobs(&r.jobs, data.jobs, now())?;
        r.name = checked.name;
        r.position = checked.position;
        r.skill = checked.skill;
        r.keep = data.keep;
        r.paused = data.paused;
        r.jobs = jobs;
    }
    rt.persist(&key);
    resident_get(app, key)
}

/// '지금 실행': 예정과 무관하게 한 번 돌린다(예약 시각은 그대로). 관문은 같은 작업 진행 중·동시 실행 상한·하루 상한만.
///
/// # 참조
/// UI 의 `invoke('resident_run')`(office/resident.js) 가 호출.
#[tauri::command(async)]
pub fn resident_run(app: AppHandle, key: String, job: String) -> Result<(), String> {
    let rt = rt(&app);
    let st = {
        let mut g = rt.sessions.lock().unwrap();
        if rt.active_count() >= MAX_ACTIVE_TURNS {
            return Err("busy_limit".into());
        }
        let s = g.get_mut(&key).ok_or("not_found")?;
        let (service, cwd, mode, active) = (s.service, s.cwd.to_string_lossy().into_owned(), s.mode, s.state.is_active());
        let r = s.resident.as_mut().ok_or("not_found")?;
        if r.keep && active {
            return Err("busy".into());
        }
        if job_running(r, &job) {
            return Err("job_busy".into());
        }
        let n = now();
        let today = started_today(r, n);
        if today >= DAY_CAP {
            return Err("day_cap".into());
        }
        set_today(r, n, today + 1);
        let j = r.jobs.iter().find(|j| j.id == job).ok_or("not_found")?;
        let st = Start { owner: key.clone(), rid: r.rid.clone(), job: j.id.clone(), prompt: j.prompt.clone(), keep: r.keep, service, cwd, mode };
        push_run(r, Run { job: job.clone(), due: fmt(n), started: fmt(n), result: "running".into(), ..Default::default() });
        st
    };
    rt.persist(&key);
    log::debug!("예약 지금 실행 {}", &job[..job.len().min(8)]);
    start(&rt, st);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> NaiveDateTime {
        parse(s).unwrap()
    }

    #[test]
    fn every_runs_once_after_interval() {
        let w = When::Every { min: 30 };
        assert_eq!(due(&w, "2026-12-04T09:00", t("2026-12-04T09:29")), Due::Wait);
        assert_eq!(due(&w, "2026-12-04T09:00", t("2026-12-04T09:30")), Due::Run(t("2026-12-04T09:30")));
        // 사흘 꺼져 있었어도 1회, 지금부터 다시 센다
        assert_eq!(due(&w, "2026-12-01T09:00", t("2026-12-04T09:00")), Due::Run(t("2026-12-04T09:00")));
        // 시계가 뒤로 가면 기다린다(두 번 돌지 않음)
        assert_eq!(due(&w, "2026-12-04T09:00", t("2026-12-04T08:00")), Due::Wait);
    }

    #[test]
    fn at_days_midnight_and_catch_up_window() {
        let daily = When::At { hm: "09:00".into(), days: vec![] };
        // 새 작업(만든 시각이 오늘 9시 뒤)은 내일 9시까지 기다린다
        assert_eq!(due(&daily, "2026-12-04T10:00", t("2026-12-04T23:59")), Due::Wait);
        assert_eq!(due(&daily, "2026-12-04T10:00", t("2026-12-05T09:00")), Due::Run(t("2026-12-05T09:00")));
        // 같은 예정은 한 번만
        assert_eq!(due(&daily, "2026-12-05T09:00", t("2026-12-05T09:05")), Due::Wait);
        // 12시간 경계: 21:00 까지는 따라잡고, 넘으면 놓침
        assert_eq!(due(&daily, "2026-12-04T09:00", t("2026-12-05T21:00")), Due::Run(t("2026-12-05T09:00")));
        assert_eq!(due(&daily, "2026-12-04T09:00", t("2026-12-05T21:01")), Due::Missed(t("2026-12-05T09:00")));
        // 자정 넘김: 23:30 예정을 다음 날 00:10 에 따라잡음
        let late = When::At { hm: "23:30".into(), days: vec![] };
        assert_eq!(due(&late, "2026-12-03T23:30", t("2026-12-05T00:10")), Due::Run(t("2026-12-04T23:30")));
        // 요일: 2026-12-04 는 금(5). 월(1)만이면 지난 월요일 11-30 이 가장 최근 — 이미 처리했으면 대기
        let mon = When::At { hm: "09:00".into(), days: vec![1] };
        assert_eq!(due(&mon, "2026-11-30T09:00", t("2026-12-04T12:00")), Due::Wait);
        assert_eq!(due(&mon, "2026-11-29T09:00", t("2026-11-30T09:00")), Due::Run(t("2026-11-30T09:00")));
        assert_eq!(next(&mon, "2026-11-30T09:00", t("2026-12-04T12:00")), Some(t("2026-12-07T09:00")));
        // 시계가 뒤로: 처리한 예정보다 앞이면 다시 돌지 않음
        assert_eq!(due(&daily, "2026-12-05T09:00", t("2026-12-05T08:00")), Due::Wait);
        assert_eq!(due(&When::At { hm: "25:00".into(), days: vec![] }, "2026-12-04T00:00", t("2026-12-05T00:00")), Due::Wait);
    }

    #[test]
    fn planned_shows_real_delay_for_interval() {
        let w = When::Every { min: 60 };
        assert_eq!(planned_at(&w, "2026-12-04T08:00", t("2026-12-04T11:30")), t("2026-12-04T09:00"));
        let d = When::At { hm: "09:00".into(), days: vec![] };
        assert_eq!(planned_at(&d, "2026-12-03T09:00", t("2026-12-04T09:00")), t("2026-12-04T09:00"));
    }

    #[test]
    fn once_fires_once() {
        let w = When::Once { at: "2026-12-04T15:00".into() };
        assert_eq!(due(&w, "2026-12-04T10:00", t("2026-12-04T14:59")), Due::Wait);
        assert_eq!(due(&w, "2026-12-04T10:00", t("2026-12-04T15:00")), Due::Run(t("2026-12-04T15:00")));
        assert_eq!(due(&w, "2026-12-04T15:00", t("2026-12-04T16:00")), Due::Wait);
        assert_eq!(due(&w, "2026-12-04T10:00", t("2026-12-05T04:00")), Due::Missed(t("2026-12-04T15:00")));
        assert_eq!(due(&w, "bad", t("2026-12-05T04:00")), Due::Wait);
    }

    /// 끝난 예약 실행은 주인 기록에 닫히고, 3번 연속 실패하면 작업이 꺼진다.
    #[test]
    fn finish_runs_closes_and_auto_offs() {
        use runner::{ChatState, Mode, Session};
        let rt = Runner::new();
        let job = Job { id: "job1".into(), title: "보고".into(), prompt: "p".into(), when: When::Every { min: 60 }, on: true, last: String::new(), fails: 0 };
        let mut owner = Session::new(Service::Claude, "own", ".".into(), true, Mode::Ask, String::new(), true);
        owner.resident = Some(Resident { rid: "r1".into(), name: "n".into(), position: "office".into(), jobs: vec![job], ..Default::default() });
        rt.sessions.lock().unwrap().insert(owner.key.clone(), owner);
        let one = |state: ChatState, why: Option<&str>| {
            let mut run = Session::new(Service::Claude, "run", ".".into(), true, Mode::Ask, String::new(), true);
            run.job_of = Some("r1".into());
            run.state = state;
            run.why = why.map(str::to_string);
            run.unattended = true;
            run.denied = 2;
            let mut tag = RunTag::new("r1", "job1");
            tag.outcome = Some(runner::Outcome::Done);
            run.run = Some(tag);
            rt.sessions.lock().unwrap().insert(run.key.clone(), run);
            record(&rt, "r1", |r| push_run(r, Run { job: "job1".into(), due: "d".into(), result: "running".into(), ..Default::default() }));
            finish_runs(&rt);
            let g = rt.sessions.lock().unwrap();
            assert!(g["L:run"].run.is_none() && !g["L:run"].unattended);
            let r = g["L:own"].resident.clone().unwrap();
            (r.runs.last().cloned().unwrap(), r.jobs[0].clone())
        };
        let (run, job) = one(ChatState::Idle, None);
        assert_eq!((run.result.as_str(), run.denied, run.key.as_str(), job.fails), ("done", 2, "L:run", 0));
        for i in 1..=3 {
            let (run, job) = one(ChatState::Error, Some("auth"));
            assert_eq!((run.result.as_str(), run.error.as_deref(), job.fails, job.on), ("failed", Some("auth"), i, i < 3));
        }
        // 아직 일하는 중이면 닫지 않는다
        if let Some(s) = rt.sessions.lock().unwrap().get_mut("L:run") {
            s.state = ChatState::Streaming;
            s.run = Some(RunTag::new("r1", "job1"));
        }
        finish_runs(&rt);
        assert!(rt.sessions.lock().unwrap()["L:run"].run.is_some());
    }

    /// 관문: 이어가기 중 대화 중이면 미루고, 12시간 넘게 놓친 것은 건너뜀으로, 폴더가 없으면 실패로 남긴다.
    #[test]
    fn sched_tick_gates() {
        use runner::{Mode, Session};
        let rt = Runner::new();
        let n = now();
        let job = |id: &str, when: When| Job { id: id.into(), title: "t".into(), prompt: "p".into(), when, on: true, last: fmt(n - CDur::days(2)), fails: 0 };
        let mut owner = Session::new(Service::Claude, "own", "relative-missing".into(), true, Mode::Ask, String::new(), true);
        let hm2 = fmt(n - CDur::hours(13))[11..].to_string(); // 13시간 전 시각 → 어제 것도 오늘 것도 12시간 밖이면 놓침
        owner.resident = Some(Resident { rid: "r1".into(), name: "n".into(), position: "office".into(), keep: true, jobs: vec![job("every", When::Every { min: 60 }), job("at", When::At { hm: hm2, days: vec![] })], ..Default::default() });
        owner.user_at = Some(Instant::now());
        rt.sessions.lock().unwrap().insert(owner.key.clone(), owner);
        // 방금 활동(대화 중) + 이어가기 → 간격 작업은 미룸, 놓친 시각 작업은 건너뜀
        sched_tick(&rt);
        let r = rt.sessions.lock().unwrap()["L:own"].resident.clone().unwrap();
        assert_eq!(r.runs.iter().map(|x| (x.job.as_str(), x.result.as_str())).collect::<Vec<_>>(), [("at", "skipped_missed")]);
        assert_eq!(r.jobs[0].last, fmt(n - CDur::days(2)));
        // 조용해지면 실행 → 폴더가 없어 실패로 닫힘
        if let Some(s) = rt.sessions.lock().unwrap().get_mut("L:own") {
            s.user_at = Some(Instant::now() - Duration::from_secs(700));
        }
        sched_tick(&rt);
        let r = rt.sessions.lock().unwrap()["L:own"].resident.clone().unwrap();
        let last = r.runs.last().unwrap();
        assert_eq!((last.job.as_str(), last.result.as_str(), last.error.as_deref(), r.jobs[0].fails), ("every", "failed", Some("bad_cwd"), 1));
    }

    /// 하루 상한은 날짜별 카운터로(기록 줄 수와 무관), 기록이 열린 작업은 다시 집지 않는다.
    #[test]
    fn daily_cap_counter_and_running_guard() {
        use runner::{Mode, Session};
        let rt = Runner::new();
        let n = now();
        let job = |id: &str| Job { id: id.into(), title: "t".into(), prompt: "p".into(), when: When::Every { min: 60 }, on: true, last: fmt(n - CDur::days(1)), fails: 0 };
        let mut owner = Session::new(Service::Claude, "own", "relative-missing".into(), true, Mode::Ask, String::new(), true);
        let mut r = Resident { rid: "r1".into(), name: "n".into(), position: "office".into(), jobs: vec![job("a"), job("b")], ..Default::default() };
        push_run(&mut r, Run { job: "b".into(), due: "d".into(), result: "running".into(), ..Default::default() });
        set_today(&mut r, n, DAY_CAP - 2);
        owner.resident = Some(r);
        rt.sessions.lock().unwrap().insert(owner.key.clone(), owner);
        sched_tick(&rt);
        let r = rt.sessions.lock().unwrap()["L:own"].resident.clone().unwrap();
        let res: Vec<(&str, &str)> = r.runs.iter().map(|x| (x.job.as_str(), x.result.as_str())).collect();
        // a 는 시작해 하루 수가 1 늘고(폴더 없어 실패로 닫힘), b 는 열린 기록 때문에 건너뜀
        assert_eq!(res, [("b", "running"), ("a", "failed"), ("b", "skipped_busy")]);
        assert_eq!((r.day.as_str(), r.day_runs), (n.format("%Y-%m-%d").to_string().as_str(), DAY_CAP - 1));
        assert_eq!(started_today(&r, n + CDur::days(1)), 0);
    }

    #[test]
    fn check_jobs_validates_and_keeps_progress() {
        let n = t("2026-12-04T10:00");
        let j = |id: &str, when: When, on: bool| Job { id: id.into(), title: " 보고 ".into(), prompt: "써 줘".into(), when, on, last: "x".into(), fails: 2 };
        assert_eq!(check_jobs(&[], vec![j("", When::Every { min: 10 }, true)], n), Err("min_interval".into()));
        assert_eq!(check_jobs(&[], vec![j("", When::At { hm: "9시".into(), days: vec![] }, true)], n), Err("bad_when".into()));
        assert_eq!(check_jobs(&[], vec![j("", When::Every { min: 15 }, true); MAX_JOBS + 1], n), Err("too_many_jobs".into()));
        let new = check_jobs(&[], vec![j("", When::Every { min: 60 }, true)], n).unwrap();
        assert_eq!((new[0].id.len(), new[0].title.as_str(), new[0].last.as_str(), new[0].fails), (36, "보고", "2026-12-04T10:00", 0));
        let mut prev = new[0].clone();
        prev.last = "2026-12-04T09:00".into();
        prev.fails = 1;
        // 그대로면 이어 쓰고, 예약이 바뀌면 지금부터
        let same = check_jobs(std::slice::from_ref(&prev), vec![prev.clone()], n).unwrap();
        assert_eq!((same[0].last.as_str(), same[0].fails), ("2026-12-04T09:00", 1));
        let mut moved = prev.clone();
        moved.when = When::Every { min: 120 };
        assert_eq!(check_jobs(std::slice::from_ref(&prev), vec![moved], n).unwrap()[0].last, "2026-12-04T10:00");
    }
}

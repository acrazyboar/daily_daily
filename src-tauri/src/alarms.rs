use chrono::{DateTime, Datelike, Duration as ChronoDuration, Local, NaiveTime, TimeZone, Utc};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::Emitter;
use tauri_plugin_dialog::DialogExt;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum AlarmMode {
    Daily,
    Interval,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Alarm {
    id: String,
    name: String,
    enabled: bool,
    music_path: String,
    start_time: String,
    end_time: String,
    mode: AlarmMode,
    duration_seconds: u32,
    interval_minutes: u32,
    weekdays: Vec<u32>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Store {
    version: u32,
    revision: u64,
    alarms: Vec<Alarm>,
    #[serde(default)]
    last_fired: BTreeMap<String, i64>,
}
impl Default for Store {
    fn default() -> Self {
        Self {
            version: 1,
            revision: 0,
            alarms: vec![],
            last_fired: BTreeMap::new(),
        }
    }
}
fn parse_time(value: &str) -> Result<NaiveTime, String> {
    if value.len() != 5 || value.as_bytes()[2] != b':' {
        return Err("时间必须为 HH:MM 格式。".into());
    }
    NaiveTime::parse_from_str(value, "%H:%M").map_err(|_| "请输入有效的 24 小时时间。".into())
}
fn validate(alarms: &[Alarm], check_files: bool) -> Result<(), String> {
    if alarms.len() > 64 {
        return Err("最多设置 64 个闹钟。".into());
    }
    let mut ids = HashSet::new();
    for alarm in alarms {
        if alarm.id.is_empty()
            || alarm.id.len() > 80
            || !alarm
                .id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
            || !ids.insert(&alarm.id)
        {
            return Err("闹钟标识无效或重复。".into());
        }
        if alarm.name.trim().is_empty() || alarm.name.chars().count() > 100 {
            return Err("闹钟名称不能为空，且不能超过 100 个字符。".into());
        }
        parse_time(&alarm.start_time)?;
        parse_time(&alarm.end_time)?;
        if !(1..=3600).contains(&alarm.duration_seconds) {
            return Err("持续时间应为 1–3600 秒。".into());
        }
        if !(1..=1440).contains(&alarm.interval_minutes) {
            return Err("响铃间隔应为 1–1440 分钟。".into());
        }
        if alarm.mode == AlarmMode::Interval && alarm.duration_seconds > alarm.interval_minutes * 60
        {
            return Err("持续时间不能超过响铃间隔。".into());
        }
        if alarm.weekdays.is_empty()
            || alarm.weekdays.iter().any(|d| !(1..=7).contains(d))
            || alarm.weekdays.iter().collect::<HashSet<_>>().len() != alarm.weekdays.len()
        {
            return Err("请选择至少一个有效的星期。".into());
        }
        if !Path::new(&alarm.music_path).is_absolute() || alarm.music_path.len() > 4096 {
            return Err("请选择本地音乐文件。".into());
        }
        if check_files && alarm.enabled {
            check_music(Path::new(&alarm.music_path), false)?;
        }
    }
    Ok(())
}
fn check_music(path: &Path, decode: bool) -> Result<(), String> {
    let metadata = fs::metadata(path).map_err(|_| "音乐文件无法读取，请重新选择本地文件。")?;
    let extension = path
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !metadata.is_file()
        || metadata.len() == 0
        || metadata.len() > 250 * 1024 * 1024
        || !["mp3", "m4a", "wav", "aif", "aiff", "aac", "caf", "flac"].contains(&extension.as_str())
    {
        return Err("请选择不超过 250 MB 的 MP3、M4A、WAV、AIFF、AAC、CAF 或 FLAC 音频。".into());
    }
    #[cfg(target_os = "macos")]
    if decode {
        let output = Command::new("/usr/bin/afinfo")
            .arg(path)
            .output()
            .map_err(|e| format!("无法检查音乐文件：{e}"))?;
        if !output.status.success() {
            return Err("这个文件无法作为音频播放，请选择其他音乐。".into());
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = decode;
        return Err("本地音乐闹钟目前支持 macOS 桌面版。".into());
    }
    Ok(())
}
/// Slots are anchored to the selected start day. An end at/before start means the following day.
fn slots(alarm: &Alarm, now: DateTime<Local>) -> Vec<(DateTime<Local>, DateTime<Local>)> {
    let Ok(start) = parse_time(&alarm.start_time) else {
        return vec![];
    };
    let Ok(end) = parse_time(&alarm.end_time) else {
        return vec![];
    };
    (-1..=7)
        .filter_map(|day| {
            let date = now
                .date_naive()
                .checked_add_signed(ChronoDuration::days(day))?;
            if !alarm
                .weekdays
                .contains(&date.weekday().number_from_monday())
            {
                return None;
            }
            let start_at = Local
                .from_local_datetime(&date.and_time(start))
                .earliest()?;
            let end_date = if end <= start { date.succ_opt()? } else { date };
            let end_at = if alarm.mode == AlarmMode::Daily {
                start_at + ChronoDuration::seconds(1)
            } else {
                Local
                    .from_local_datetime(&end_date.and_time(end))
                    .earliest()?
            };
            Some((start_at, end_at))
        })
        .collect()
}
fn latest_due(alarm: &Alarm, now: DateTime<Local>) -> Option<DateTime<Local>> {
    if !alarm.enabled {
        return None;
    }
    slots(alarm, now)
        .into_iter()
        .filter_map(|(start, end)| {
            if now < start {
                return None;
            }
            if alarm.mode == AlarmMode::Daily {
                return Some(start);
            }
            if now >= end {
                return None;
            }
            let step = i64::from(alarm.interval_minutes) * 60;
            Some(start + ChronoDuration::seconds((now - start).num_seconds() / step * step))
        })
        .filter(|candidate| *candidate <= now)
        .max()
}
fn next_ring(alarm: &Alarm, now: DateTime<Local>) -> Option<DateTime<Local>> {
    if !alarm.enabled {
        return None;
    }
    slots(alarm, now)
        .into_iter()
        .filter_map(|(start, end)| {
            if now < start {
                return Some(start);
            }
            if alarm.mode == AlarmMode::Daily {
                return None;
            }
            let step = i64::from(alarm.interval_minutes) * 60;
            let next =
                start + ChronoDuration::seconds(((now - start).num_seconds() / step + 1) * step);
            (next < end).then_some(next)
        })
        .min()
}
fn load(root: &Path) -> Result<Store, String> {
    match fs::read(root.join("config.json")) {
        Ok(bytes) => {
            let store: Store = serde_json::from_slice(&bytes).map_err(
                |_| "闹钟设置损坏，原文件已保留，请恢复 alarms/config.backup.json 后重新启动。",
            )?;
            if store.version != 1 {
                return Err("闹钟设置版本不受支持。".into());
            }
            validate(&store.alarms, false)?;
            Ok(store)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(e) => Err(format!("无法读取闹钟设置：{e}")),
    }
}
fn persist(root: &Path, store: &Store, backup: bool) -> Result<(), String> {
    let path = root.join("config.json");
    if backup && path.exists() {
        fs::copy(&path, root.join("config.backup.json"))
            .map_err(|e| format!("无法备份闹钟设置：{e}"))?;
    }
    let mut tmp = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
    tmp.write_all(&serde_json::to_vec_pretty(store).map_err(|e| e.to_string())?)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    tmp.persist(path)
        .map_err(|e| format!("无法保存闹钟设置：{e}"))?;
    Ok(())
}
struct Playback {
    id: String,
    name: String,
    path: PathBuf,
    preview: bool,
    child: Child,
    deadline: Instant,
    until: DateTime<Utc>,
}
impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn spawn_audio(path: &Path, seconds: f64) -> Result<Child, String> {
    check_music(path, false)?;
    #[cfg(target_os = "macos")]
    {
        Command::new("/usr/bin/afplay")
            .args(["-t", &format!("{seconds:.3}")])
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("无法播放音乐：{e}"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = seconds;
        Err("本地音乐闹钟目前支持 macOS 桌面版。".into())
    }
}
fn playback(
    id: String,
    name: String,
    path: PathBuf,
    seconds: u32,
    preview: bool,
) -> Result<Playback, String> {
    Ok(Playback {
        id,
        name,
        child: spawn_audio(&path, f64::from(seconds))?,
        path,
        preview,
        deadline: Instant::now() + Duration::from_secs(u64::from(seconds)),
        until: Utc::now() + ChronoDuration::seconds(i64::from(seconds)),
    })
}
struct State {
    store: Store,
    root: PathBuf,
    startup_error: Option<String>,
    error: Option<String>,
    playing: Vec<Playback>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Ringing {
    id: String,
    name: String,
    preview: bool,
    until: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct NextRing {
    id: String,
    at: String,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Snapshot {
    revision: u64,
    alarms: Vec<Alarm>,
    ringing: Vec<Ringing>,
    next_rings: Vec<NextRing>,
    error: Option<String>,
}
impl State {
    fn snapshot(&self) -> Result<Snapshot, String> {
        if let Some(error) = &self.startup_error {
            return Err(error.clone());
        }
        let now = Local::now();
        Ok(Snapshot {
            revision: self.store.revision,
            alarms: self.store.alarms.clone(),
            error: self.error.clone(),
            ringing: self
                .playing
                .iter()
                .map(|p| Ringing {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    preview: p.preview,
                    until: p.until.to_rfc3339(),
                })
                .collect(),
            next_rings: self
                .store
                .alarms
                .iter()
                .filter_map(|a| {
                    next_ring(a, now).map(|at| NextRing {
                        id: a.id.clone(),
                        at: at.to_rfc3339(),
                    })
                })
                .collect(),
        })
    }
    fn tick(&mut self, previous: DateTime<Local>, now: DateTime<Local>) -> bool {
        if self.startup_error.is_some() {
            return false;
        }
        let mut changed = false;
        let jump = now.timestamp() - previous.timestamp();
        if jump < 0 || jump > 60 {
            changed = !self.playing.is_empty();
            self.playing.clear();
            return changed;
        }
        let mut keep = vec![];
        for mut p in self.playing.drain(..) {
            if Instant::now() >= p.deadline || Utc::now() >= p.until {
                changed = true;
                continue;
            }
            match p.child.try_wait() {
                Ok(None) => keep.push(p),
                Ok(Some(status)) if status.success() => {
                    match spawn_audio(
                        &p.path,
                        p.deadline
                            .saturating_duration_since(Instant::now())
                            .as_secs_f64(),
                    ) {
                        Ok(child) => {
                            p.child = child;
                            keep.push(p);
                        }
                        Err(error) => {
                            self.error = Some(error);
                            changed = true;
                        }
                    }
                }
                Ok(Some(_)) => {
                    let mut details = String::new();
                    if let Some(mut stderr) = p.child.stderr.take() {
                        let _ = stderr.read_to_string(&mut details);
                    }
                    self.error = Some(format!(
                        "“{}”的音乐无法播放，请重新选择音频。{}",
                        p.name,
                        if details.trim().is_empty() {
                            ""
                        } else {
                            "请检查音频文件和系统声音输出。"
                        }
                    ));
                    changed = true;
                }
                Err(e) => {
                    self.error = Some(format!("读取音乐播放状态失败：{e}"));
                    changed = true;
                }
            }
        }
        self.playing = keep;
        let alarms = self.store.alarms.clone();
        for alarm in alarms {
            let Some(due) = latest_due(&alarm, now) else {
                continue;
            };
            if due <= previous
                || self
                    .store
                    .last_fired
                    .get(&alarm.id)
                    .is_some_and(|last| *last >= due.timestamp())
            {
                continue;
            }
            // Persist before starting audio so restarting or clock rollback cannot replay this occurrence.
            let mut next = self.store.clone();
            next.last_fired.insert(alarm.id.clone(), due.timestamp());
            if let Err(error) = persist(&self.root, &next, false) {
                self.error = Some(error);
                changed = true;
                continue;
            }
            self.store = next;
            // Replace the prior occurrence, including a duration equal to its repeat interval.
            self.playing.retain(|p| !p.preview && p.id != alarm.id);
            {
                match playback(
                    alarm.id,
                    alarm.name,
                    PathBuf::from(alarm.music_path),
                    alarm.duration_seconds,
                    false,
                ) {
                    Ok(p) => self.playing.push(p),
                    Err(error) => self.error = Some(error),
                }
            }
            changed = true;
        }
        changed
    }
}
pub(super) struct AlarmManager {
    inner: Arc<Mutex<State>>,
    stopped: Arc<AtomicBool>,
    _lock: Option<File>,
}
impl AlarmManager {
    pub(super) fn start(app: tauri::AppHandle, root: PathBuf) -> Self {
        let mut startup_error = None;
        let lock = (|| -> Result<File, String> {
            fs::create_dir_all(&root).map_err(|e| e.to_string())?;
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(root.join("runtime.lock"))
                .map_err(|e| e.to_string())?;
            file.try_lock_exclusive()
                .map_err(|_| "另一个 ndaka 实例正在管理闹钟，请在那个实例中设置。")?;
            Ok(file)
        })()
        .map_err(|error| startup_error = Some(error))
        .ok();
        let store = if startup_error.is_none() {
            load(&root).unwrap_or_else(|error| {
                startup_error = Some(error);
                Store::default()
            })
        } else {
            Store::default()
        };
        let inner = Arc::new(Mutex::new(State {
            store,
            root,
            startup_error,
            error: None,
            playing: vec![],
        }));
        let stopped = Arc::new(AtomicBool::new(false));
        let (worker, stop) = (Arc::clone(&inner), Arc::clone(&stopped));
        thread::spawn(move || {
            let mut previous = Local::now();
            #[cfg(target_os = "macos")]
            let process = objc2_foundation::NSProcessInfo::processInfo();
            #[cfg(target_os = "macos")]
            let mut activity = None;
            while !stop.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(200));
                let now = Local::now();
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let (changed, needed) = match worker.lock() {
                    Ok(mut state) => {
                        if stop.load(Ordering::Relaxed) {
                            (false, false)
                        } else {
                            let changed = state.tick(previous, now);
                            (
                                changed,
                                !state.playing.is_empty()
                                    || state.store.alarms.iter().any(|a| a.enabled),
                            )
                        }
                    }
                    Err(_) => break,
                };
                // Keep the scheduler responsive under App Nap without preventing system sleep.
                #[cfg(target_os = "macos")]
                if needed && activity.is_none() {
                    activity = Some(process.beginActivityWithOptions_reason(
                        objc2_foundation::NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                        &objc2_foundation::NSString::from_str("ndaka scheduled music alarms"),
                    ));
                } else if !needed {
                    if let Some(token) = activity.take() {
                        // The token was created by beginActivityWithOptions_reason above.
                        unsafe {
                            process.endActivity(&token);
                        }
                    }
                }
                #[cfg(not(target_os = "macos"))]
                let _ = needed;
                previous = now;
                if changed {
                    let _ = app.emit("alarms-changed", ());
                }
            }
            #[cfg(target_os = "macos")]
            if let Some(token) = activity {
                unsafe {
                    process.endActivity(&token);
                }
            }
        });
        Self {
            inner,
            stopped,
            _lock: lock,
        }
    }
    pub(super) fn keep_running(&self) -> bool {
        self.inner.lock().is_ok_and(|state| {
            !state.playing.is_empty() || state.store.alarms.iter().any(|a| a.enabled)
        })
    }
    pub(super) fn shutdown(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        if let Ok(mut state) = self.inner.lock() {
            state.playing.clear();
        }
    }
}
impl Drop for AlarmManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}
#[tauri::command]
pub(super) fn load_alarms(manager: tauri::State<'_, AlarmManager>) -> Result<Snapshot, String> {
    manager
        .inner
        .lock()
        .map_err(|_| "闹钟状态不可用。")?
        .snapshot()
}
fn update_settings(
    state: &mut State,
    alarms: Vec<Alarm>,
    expected_revision: u64,
) -> Result<Snapshot, String> {
    validate(&alarms, true)?;
    state.snapshot()?;
    if state.store.revision != expected_revision {
        return Err("闹钟设置已更新，请刷新后重试。".into());
    }
    let mut next = state.store.clone();
    next.alarms = alarms;
    next.revision = next.revision.checked_add(1).ok_or("闹钟修订号溢出")?;
    next.last_fired
        .retain(|id, _| next.alarms.iter().any(|a| &a.id == id));
    persist(&state.root, &next, true)?;
    let old_alarms = state.store.alarms.clone();
    state.playing.retain(|p| {
        p.preview
            || next.alarms.iter().any(|a| {
                a.id == p.id && a.enabled && old_alarms.iter().find(|old| old.id == a.id) == Some(a)
            })
    });
    state.store = next;
    state.error = None;
    state.snapshot()
}
#[tauri::command]
pub(super) fn save_alarms(
    app: tauri::AppHandle,
    manager: tauri::State<'_, AlarmManager>,
    alarms: Vec<Alarm>,
    expected_revision: u64,
) -> Result<Snapshot, String> {
    let snapshot = {
        let mut state = manager.inner.lock().map_err(|_| "闹钟状态不可用。")?;
        update_settings(&mut state, alarms, expected_revision)?
    };
    let _ = app.emit("alarms-changed", ());
    Ok(snapshot)
}
#[derive(Serialize)]
pub(super) struct Music {
    path: String,
    name: String,
}
#[tauri::command]
pub(super) async fn choose_alarm_music(app: tauri::AppHandle) -> Result<Option<Music>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let selected = app
            .dialog()
            .file()
            .set_title("选择闹钟音乐")
            .add_filter(
                "音频",
                &["mp3", "m4a", "wav", "aiff", "aif", "aac", "caf", "flac"],
            )
            .blocking_pick_file();
        let Some(file) = selected else {
            return Ok(None);
        };
        let path = file.into_path().map_err(|_| "请选择本机音频文件。")?;
        check_music(&path, true)?;
        Ok(Some(Music {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: path.to_string_lossy().into_owned(),
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub(super) fn preview_alarm(
    app: tauri::AppHandle,
    manager: tauri::State<'_, AlarmManager>,
    music_path: String,
) -> Result<Snapshot, String> {
    let snapshot = {
        let mut state = manager.inner.lock().map_err(|_| "闹钟状态不可用。")?;
        state.snapshot()?;
        if state.playing.iter().any(|p| !p.preview) {
            return Err("已有闹钟正在响铃，请先停止响铃。".into());
        }
        state.playing.clear();
        state.playing.push(playback(
            "preview".into(),
            "音乐试听".into(),
            music_path.into(),
            10,
            true,
        )?);
        state.error = None;
        state.snapshot()?
    };
    let _ = app.emit("alarms-changed", ());
    Ok(snapshot)
}
#[tauri::command]
pub(super) fn stop_alarms(
    app: tauri::AppHandle,
    manager: tauri::State<'_, AlarmManager>,
    id: Option<String>,
) -> Result<Snapshot, String> {
    let snapshot = {
        let mut state = manager.inner.lock().map_err(|_| "闹钟状态不可用。")?;
        state
            .playing
            .retain(|p| id.as_ref().is_some_and(|id| &p.id != id));
        state.error = None;
        state.snapshot()?
    };
    let _ = app.emit("alarms-changed", ());
    Ok(snapshot)
}

#[tauri::command]
pub(super) fn clear_alarm_error(
    app: tauri::AppHandle,
    manager: tauri::State<'_, AlarmManager>,
) -> Result<Snapshot, String> {
    let snapshot = {
        let mut state = manager.inner.lock().map_err(|_| "闹钟状态不可用。")?;
        state.error = None;
        state.snapshot()?
    };
    let _ = app.emit("alarms-changed", ());
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(day: u32, hour: u32, minute: u32, second: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 12, day, hour, minute, second)
            .earliest()
            .unwrap()
    }
    fn alarm() -> Alarm {
        Alarm {
            id: "alarm-a".into(),
            name: "提醒".into(),
            enabled: true,
            music_path: "/missing/test.wav".into(),
            start_time: "09:00".into(),
            end_time: "18:00".into(),
            mode: AlarmMode::Interval,
            duration_seconds: 30,
            interval_minutes: 30,
            weekdays: vec![1, 2, 3, 4, 5, 6, 7],
        }
    }
    fn state(root: &Path) -> State {
        State {
            store: Store::default(),
            root: root.into(),
            startup_error: None,
            error: None,
            playing: vec![],
        }
    }
    fn silent_wave(path: &Path) {
        let data = vec![0u8; 16000];
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + data.len() as u32).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(8000u32.to_le_bytes());
        bytes.extend(16000u32.to_le_bytes());
        bytes.extend(2u16.to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
        fs::write(path, bytes).unwrap();
    }
    #[test]
    fn intervals_are_start_to_start_and_end_is_exclusive() {
        let a = alarm();
        assert_eq!(latest_due(&a, at(7, 8, 59, 59)), None);
        assert_eq!(latest_due(&a, at(7, 9, 0, 0)), Some(at(7, 9, 0, 0)));
        assert_eq!(latest_due(&a, at(7, 9, 35, 0)), Some(at(7, 9, 30, 0)));
        assert_eq!(next_ring(&a, at(7, 9, 30, 0)), Some(at(7, 10, 0, 0)));
        assert_eq!(latest_due(&a, at(7, 18, 0, 0)), None);
        assert_eq!(next_ring(&a, at(7, 17, 30, 0)), Some(at(8, 9, 0, 0)));
    }
    #[test]
    fn overnight_slots_belong_to_the_start_day_and_weekly_daily_repeats_work() {
        let mut a = alarm();
        a.start_time = "22:00".into();
        a.end_time = "02:00".into();
        a.weekdays = vec![1];
        assert_eq!(latest_due(&a, at(8, 0, 45, 0)), Some(at(8, 0, 30, 0)));
        assert_eq!(latest_due(&a, at(8, 2, 0, 0)), None);
        assert_eq!(next_ring(&a, at(8, 1, 30, 0)), Some(at(14, 22, 0, 0)));
        a.mode = AlarmMode::Daily;
        assert_eq!(next_ring(&a, at(7, 22, 0, 0)), Some(at(14, 22, 0, 0)));
        a.enabled = false;
        assert!(latest_due(&a, at(8, 0, 0, 0)).is_none());
        assert!(next_ring(&a, at(8, 0, 0, 0)).is_none());
    }
    #[test]
    fn equal_times_mean_a_full_day_and_interval_duration_constraints_are_validated() {
        let mut a = alarm();
        a.end_time = a.start_time.clone();
        assert_eq!(latest_due(&a, at(8, 1, 5, 0)), Some(at(8, 1, 0, 0)));
        assert!(validate(&[a.clone()], false).is_ok());
        a.duration_seconds = 1801;
        assert!(validate(&[a.clone()], false).is_err());
        a.duration_seconds = 30;
        a.weekdays = vec![1, 1];
        assert!(validate(&[a.clone()], false).is_err());
        a.weekdays = vec![];
        assert!(validate(&[a.clone()], false).is_err());
        a.weekdays = vec![1];
        a.start_time = "25:00".into();
        assert!(validate(&[a.clone()], false).is_err());
        a.start_time = "09:00".into();
        a.music_path = "relative.wav".into();
        assert!(validate(&[a], false).is_err());
        assert!(parse_time("9:00").is_err());
    }
    #[test]
    fn saves_are_atomic_revision_guarded_and_disabled_missing_music_is_allowed() {
        let root = tempfile::tempdir().unwrap();
        let mut state = state(root.path());
        let mut a = alarm();
        a.enabled = false;
        let saved = update_settings(&mut state, vec![a.clone()], 0).unwrap();
        assert_eq!(saved.revision, 1);
        let before = fs::read(root.path().join("config.json")).unwrap();
        assert!(update_settings(&mut state, vec![], 0).is_err());
        assert_eq!(fs::read(root.path().join("config.json")).unwrap(), before);
        a.enabled = true;
        assert!(update_settings(&mut state, vec![a], 1).is_err());
        assert_eq!(load(root.path()).unwrap().alarms.len(), 1);
        update_settings(&mut state, vec![], 1).unwrap();
        assert_eq!(
            fs::read(root.path().join("config.backup.json")).unwrap(),
            before
        );
    }
    #[test]
    fn failed_audio_is_recorded_once_and_clock_jumps_do_not_replay_missed_slots() {
        let root = tempfile::tempdir().unwrap();
        let mut s = state(root.path());
        s.store.alarms = vec![alarm()];
        assert!(s.tick(at(7, 8, 59, 59), at(7, 9, 0, 1)));
        assert!(s.error.is_some());
        assert!(s.playing.is_empty());
        assert_eq!(s.store.last_fired["alarm-a"], at(7, 9, 0, 0).timestamp());
        let saved = fs::read(root.path().join("config.json")).unwrap();
        assert!(!s.tick(at(7, 9, 0, 1), at(7, 9, 0, 2)));
        assert_eq!(fs::read(root.path().join("config.json")).unwrap(), saved);
        s.store = load(root.path()).unwrap();
        assert!(!s.tick(at(7, 8, 59, 59), at(7, 9, 0, 1)));
        assert!(!s.tick(at(7, 9, 29, 59), at(7, 10, 0, 5)));
        assert_eq!(s.store.last_fired["alarm-a"], at(7, 9, 0, 0).timestamp());
        assert!(!s.tick(at(7, 10, 0, 0), at(7, 8, 0, 0)));
    }
    #[test]
    fn corrupt_alarm_files_are_preserved_and_never_overwritten_with_empty_settings() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("config.json");
        fs::write(&file, b"not JSON").unwrap();
        assert!(load(root.path()).is_err());
        assert_eq!(fs::read(file).unwrap(), b"not JSON");
        let mut s = state(root.path());
        s.startup_error = Some("无法读取".into());
        assert!(update_settings(&mut s, vec![], 0).is_err());
    }
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "Requires a local macOS audio session; plays only generated silence"]
    fn native_silent_audio_stops_on_deadline_and_settings_disable() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("silence.wav");
        silent_wave(&path);
        check_music(&path, true).unwrap();
        let mut s = state(root.path());
        let mut a = alarm();
        a.music_path = path.to_string_lossy().into_owned();
        a.enabled = false;
        s.store.alarms = vec![a.clone()];
        s.playing
            .push(playback(a.id.clone(), a.name.clone(), path.clone(), 1, false).unwrap());
        let pid = s.playing[0].child.id();
        thread::sleep(Duration::from_millis(1200));
        let now = Local::now();
        assert!(s.tick(now - ChronoDuration::seconds(1), now));
        assert!(s.playing.is_empty());
        assert!(
            !Command::new("/bin/kill")
                .args(["-0", &pid.to_string()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        );
        s.playing
            .push(playback(a.id.clone(), a.name.clone(), path, 10, false).unwrap());
        let pid = s.playing[0].child.id();
        a.enabled = false;
        update_settings(&mut s, vec![a], 0).unwrap();
        assert!(s.playing.is_empty());
        assert!(
            !Command::new("/bin/kill")
                .args(["-0", &pid.to_string()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        );
    }
    #[test]
    fn background_mode_only_keeps_enabled_alarms_or_audio_alive() {
        let root = tempfile::tempdir().unwrap();
        let manager = AlarmManager {
            inner: Arc::new(Mutex::new(state(root.path()))),
            stopped: Arc::new(AtomicBool::new(false)),
            _lock: None,
        };
        assert!(!manager.keep_running());
        manager.inner.lock().unwrap().store.alarms.push(alarm());
        assert!(manager.keep_running());
        manager.inner.lock().unwrap().store.alarms[0].enabled = false;
        assert!(!manager.keep_running());
        manager.shutdown();
        assert!(manager.stopped.load(Ordering::Relaxed));
    }
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "Requires a local macOS audio session; plays only generated silence"]
    fn native_audio_loops_and_adjacent_occurrences_replace_the_prior_player() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("silent 音乐.wav");
        silent_wave(&path);
        let mut a = alarm();
        a.music_path = path.to_string_lossy().into_owned();
        a.duration_seconds = 60;
        a.interval_minutes = 1;
        let mut s = state(root.path());
        s.store.alarms = vec![a];
        assert!(s.tick(at(7, 8, 59, 59), at(7, 9, 0, 0)));
        thread::sleep(Duration::from_millis(1500));
        assert!(!s.tick(at(7, 9, 0, 0), at(7, 9, 0, 1)));
        assert_eq!(s.playing.len(), 1);
        assert!(s.playing[0].child.try_wait().unwrap().is_none(), "short music remains active for the configured duration");
        let looped = s.playing[0].child.id();
        assert!(s.tick(at(7, 9, 0, 1), at(7, 9, 1, 0)));
        assert_eq!(s.playing.len(), 1);
        assert_ne!(s.playing[0].child.id(), looped);
        assert_eq!(s.store.last_fired["alarm-a"], at(7, 9, 1, 0).timestamp());
        let last = s.playing[0].child.id();
        let manager = AlarmManager {
            inner: Arc::new(Mutex::new(s)),
            stopped: Arc::new(AtomicBool::new(false)),
            _lock: None,
        };
        manager.shutdown();
        assert!(manager.inner.lock().unwrap().playing.is_empty());
        assert!(
            !Command::new("/bin/kill")
                .args(["-0", &last.to_string()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        );
    }
}

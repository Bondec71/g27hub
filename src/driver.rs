//! Application state, persistent settings, registry integration and G27 commands.

use std::ffi::c_void;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegGetValueW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ,
};

use crate::hid::{self, HidHandle};

pub const APP_VERSION: &str = "1.0.3";
pub const CLSID_STR: &str = "{8ACC65FB-83D9-44C6-B251-44A0CA4E2609}";
const OEM_FF_SUBKEY: &str =
    "System\\CurrentControlSet\\Control\\MediaProperties\\PrivateProperties\\Joystick\\OEM\\VID_046D&PID_C29B\\OEMForceFeedback";
const CLSID64_SUBKEY: &str =
    "Software\\Classes\\CLSID\\{8ACC65FB-83D9-44C6-B251-44A0CA4E2609}\\InProcServer32";
const CLSID32_SUBKEY: &str =
    "Software\\Classes\\WOW6432Node\\CLSID\\{8ACC65FB-83D9-44C6-B251-44A0CA4E2609}\\InProcServer32";
const HVCI_SUBKEY: &str =
    "SYSTEM\\CurrentControlSet\\Control\\DeviceGuard\\Scenarios\\HypervisorEnforcedCodeIntegrity";
const TOOL_SUBKEY: &str = "Software\\g27tool";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ---------------------------------------------------------------------------
// Persistent configuration
// ---------------------------------------------------------------------------

fn d_range() -> i32 {
    900
}
fn d_gain() -> i32 {
    100
}
fn d_log() -> i32 {
    1
}
fn d_true() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "d_range")]
    pub range: i32,
    #[serde(default)]
    pub autocenter: i32,
    #[serde(default = "d_gain")]
    pub gain: i32,
    #[serde(default)]
    pub invert: bool,
    #[serde(default = "d_log")]
    pub log_level: i32,
    #[serde(default)]
    pub leds: i32,
    #[serde(default = "d_true")]
    pub auto_watch: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            range: 900,
            autocenter: 0,
            gain: 100,
            invert: false,
            log_level: 1,
            leds: 0,
            auto_watch: true,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub range: i32,
    pub autocenter: i32,
    pub gain: i32,
    pub invert: bool,
    #[serde(default)]
    pub builtin: bool,
}

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub custom_profiles: Vec<Profile>,
}

pub fn local_app_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("G27Hub")
}

pub fn log_file_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("g27tool").join("g27ffb.log")
}

/// Heartbeat written only while a force test is actively driving the motors.
/// The external watchdog process watches the file's mtime and cuts power if the
/// GUI/backend process freezes or is killed mid-test.
pub fn heartbeat_path() -> PathBuf {
    local_app_dir().join("force.heartbeat")
}

fn heartbeat_write() {
    let _ = fs::write(heartbeat_path(), b"active");
}

fn heartbeat_clear() {
    let _ = fs::remove_file(heartbeat_path());
}

/// Saved auto-centre percentage that the watchdog can restore when the main
/// process dies in the middle of a test (the benchmark temporarily disables it).
pub fn saved_autocenter() -> u32 {
    Config::load().settings.autocenter.clamp(0, 100) as u32
}

fn config_file_path() -> PathBuf {
    local_app_dir().join("settings.json")
}

impl Config {
    fn load() -> Config {
        let path = config_file_path();
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<Config>(&text) {
                return cfg;
            }
        }
        // First run: inherit the settings the existing g27ctl/driver already uses,
        // so installing the hub never silently changes force direction or gain.
        let mut s = Settings::default();
        if let Some(v) = reg_get_dword(TOOL_SUBKEY, "MasterGain") {
            s.gain = v.clamp(0, 100) as i32;
        }
        if let Some(v) = reg_get_dword(TOOL_SUBKEY, "Invert") {
            s.invert = v != 0;
        }
        if let Some(v) = reg_get_dword(TOOL_SUBKEY, "Log") {
            s.log_level = v.min(2) as i32;
        }
        let cfg = Config {
            settings: s,
            custom_profiles: Vec::new(),
        };
        let _ = cfg.save();
        cfg
    }

    fn save(&self) -> Result<(), String> {
        let dir = local_app_dir();
        fs::create_dir_all(&dir)
            .map_err(|e| format!("Не удалось создать {}: {e}", dir.display()))?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(config_file_path(), text)
            .map_err(|e| format!("Не удалось сохранить настройки: {e}"))
    }
}

fn builtin_profiles(invert: bool) -> Vec<Profile> {
    vec![
        Profile {
            id: "builtin:track".into(),
            name: "Трасса".into(),
            description: "Асфальт, полный ход 900° и плотная, стабильная отдача.".into(),
            range: 900,
            autocenter: 0,
            gain: 90,
            invert,
            builtin: true,
        },
        Profile {
            id: "builtin:drift".into(),
            name: "Дрифт".into(),
            description: "Полный диапазон для контрруля и чуть более мягкая отдача.".into(),
            range: 900,
            autocenter: 0,
            gain: 80,
            invert,
            builtin: true,
        },
        Profile {
            id: "builtin:formula".into(),
            name: "Формула".into(),
            description: "Короткая база 360° — быстрый отклик без лишних оборотов.".into(),
            range: 360,
            autocenter: 0,
            gain: 85,
            invert,
            builtin: true,
        },
        Profile {
            id: "builtin:rally".into(),
            name: "Ралли".into(),
            description: "540° для скользких покрытий и активной работы рулём.".into(),
            range: 540,
            autocenter: 0,
            gain: 75,
            invert,
            builtin: true,
        },
        Profile {
            id: "builtin:arcade".into(),
            name: "Аркада".into(),
            description: "Лёгкий руль 360° с аппаратным автоцентром для аркадных игр.".into(),
            range: 360,
            autocenter: 30,
            gain: 60,
            invert,
            builtin: true,
        },
    ]
}

// ---------------------------------------------------------------------------
// Registry helpers (HKCU only for writes; HKLM is read-only for HVCI status)
// ---------------------------------------------------------------------------

fn reg_get_sz(root: HKEY, subkey: &str, value: Option<&str>) -> Option<String> {
    unsafe {
        let sk = hid::wide(subkey);
        let vn = value.map(hid::wide);
        let vnp = vn.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        let mut size = 0u32;
        let mut typ = 0u32;
        let rc = RegGetValueW(
            root,
            sk.as_ptr(),
            vnp,
            RRF_RT_REG_SZ,
            &mut typ,
            std::ptr::null_mut(),
            &mut size,
        );
        if rc != 0 || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
        let mut size2 = (buf.len() * 2) as u32;
        let rc = RegGetValueW(
            root,
            sk.as_ptr(),
            vnp,
            RRF_RT_REG_SZ,
            &mut typ,
            buf.as_mut_ptr() as *mut c_void,
            &mut size2,
        );
        if rc != 0 {
            return None;
        }
        let mut len = 0usize;
        while len < buf.len() && buf[len] != 0 {
            len += 1;
        }
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

fn reg_get_dword(subkey: &str, name: &str) -> Option<u32> {
    reg_get_dword_root(HKEY_CURRENT_USER, subkey, name)
}

fn reg_get_dword_root(root: HKEY, subkey: &str, name: &str) -> Option<u32> {
    unsafe {
        let sk = hid::wide(subkey);
        let nm = hid::wide(name);
        let mut v = 0u32;
        let mut size = 4u32;
        let mut typ = 0u32;
        let rc = RegGetValueW(
            root,
            sk.as_ptr(),
            nm.as_ptr(),
            RRF_RT_REG_DWORD,
            &mut typ,
            &mut v as *mut u32 as *mut c_void,
            &mut size,
        );
        if rc == 0 {
            Some(v)
        } else {
            None
        }
    }
}

fn open_write_key(subkey: &str) -> Option<HKEY> {
    unsafe {
        let sk = hid::wide(subkey);
        let mut h: HKEY = std::ptr::null_mut();
        let rc = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sk.as_ptr(),
            0,
            std::ptr::null(),
            0,
            KEY_WRITE,
            std::ptr::null(),
            &mut h,
            std::ptr::null_mut(),
        );
        if rc == 0 && !h.is_null() {
            Some(h)
        } else {
            None
        }
    }
}

fn reg_set_dword(subkey: &str, name: &str, value: u32) -> bool {
    unsafe {
        let Some(h) = open_write_key(subkey) else {
            return false;
        };
        let nm = hid::wide(name);
        let rc = RegSetValueExW(
            h,
            nm.as_ptr(),
            0,
            REG_DWORD,
            &value as *const u32 as *const u8,
            4,
        );
        RegCloseKey(h);
        rc == 0
    }
}

fn reg_set_sz(subkey: &str, value_name: Option<&str>, value: &str) -> bool {
    unsafe {
        let Some(h) = open_write_key(subkey) else {
            return false;
        };
        let vn = value_name.map(hid::wide);
        let vnp = vn.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        let rc = RegSetValueExW(
            h,
            vnp,
            0,
            REG_SZ,
            data.as_ptr() as *const u8,
            (data.len() * 2) as u32,
        );
        RegCloseKey(h);
        rc == 0
    }
}

fn reg_delete_value(subkey: &str, value_name: &str) -> bool {
    unsafe {
        let Some(h) = open_write_key(subkey) else {
            return false;
        };
        let vn = hid::wide(value_name);
        let rc = RegDeleteValueW(h, vn.as_ptr());
        RegCloseKey(h);
        rc == 0
    }
}

fn reg_delete_tree(subkey: &str) -> bool {
    unsafe {
        let sk = hid::wide(subkey);
        RegDeleteTreeW(HKEY_CURRENT_USER, sk.as_ptr()) == 0
    }
}

fn file_exists(p: &str) -> bool {
    !p.is_empty() && Path::new(p).is_file()
}

fn startup_watcher_file() -> PathBuf {
    let appdata = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default();
    appdata
        .join("Microsoft\\Windows\\Start Menu\\Programs\\Startup")
        .join("G27FFB-watch.vbs")
}

// ---------------------------------------------------------------------------
// Driver / system diagnostics
// ---------------------------------------------------------------------------

pub fn driver_info(app_dir: &Path) -> Value {
    let oem_clsid = reg_get_sz(HKEY_CURRENT_USER, OEM_FF_SUBKEY, Some("CLSID")).unwrap_or_default();
    let dll64 = reg_get_sz(HKEY_CURRENT_USER, CLSID64_SUBKEY, None).unwrap_or_default();
    let dll32 = reg_get_sz(HKEY_CURRENT_USER, CLSID32_SUBKEY, None).unwrap_or_default();
    let hvci =
        reg_get_dword_root(HKEY_LOCAL_MACHINE, HVCI_SUBKEY, "Enabled").unwrap_or(0xFFFF_FFFF);
    let registered = oem_clsid.eq_ignore_ascii_case(CLSID_STR);
    let clsid_ok = registered;
    let bundled64 = app_dir.join("g27ffb.dll").is_file();
    let bundled32 = app_dir.join("g27ffb32.dll").is_file();
    json!({
        "registered": registered,
        "clsid_ok": clsid_ok,
        "oem_clsid": oem_clsid,
        "dll64": dll64,
        "dll64_ok": file_exists(&dll64),
        "dll32": dll32,
        "dll32_ok": file_exists(&dll32),
        "hvci": hvci,
        "bundled64": bundled64,
        "bundled32": bundled32,
    })
}

fn fix_clsid32_path(app_dir: &Path) -> bool {
    let p = app_dir.join("g27ffb32.dll");
    let Some(ps) = p.to_str() else {
        return false;
    };
    reg_set_sz(CLSID32_SUBKEY, None, ps)
        && reg_set_sz(CLSID32_SUBKEY, Some("ThreadingModel"), "Both")
}

fn hidden_command(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

// ---------------------------------------------------------------------------
// Shared runtime
// ---------------------------------------------------------------------------

#[derive(Clone, Serialize, Default)]
pub struct Telemetry {
    pub connected: bool,
    pub mode: String,
    pub pid: String,
    pub version: String,
    #[serde(skip)]
    pub path: Vec<u16>,
    pub steer: f32,
    pub angle_deg: f32,
    pub range: i32,
    pub gas: u8,
    pub brake: u8,
    pub clutch: u8,
    pub buttons: Vec<u8>,
    pub hat: u8,
}

pub struct Shared {
    pub cfg: Mutex<Config>,
    pub telemetry: Mutex<Telemetry>,
    pub test_active: AtomicBool,
    pub test_cancel: AtomicBool,
    pub watcher_proc: AtomicBool,
    pub app_dir: PathBuf,
    pub log_path: PathBuf,
}

impl Shared {
    pub fn new(app_dir: PathBuf, _port: u16) -> Arc<Shared> {
        let cfg = Config::load();
        let telemetry = Telemetry {
            mode: "none".into(),
            range: cfg.settings.range,
            ..Telemetry::default()
        };
        Arc::new(Shared {
            cfg: Mutex::new(cfg),
            telemetry: Mutex::new(telemetry),
            test_active: AtomicBool::new(false),
            test_cancel: AtomicBool::new(false),
            watcher_proc: AtomicBool::new(false),
            app_dir,
            log_path: log_file_path(),
        })
    }

    pub fn cfg(&self) -> Config {
        self.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn telemetry(&self) -> Telemetry {
        self.telemetry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

pub fn state_value(sh: &Shared) -> Value {
    let cfg = sh.cfg();
    let tel = sh.telemetry();
    let mut profiles = builtin_profiles(cfg.settings.invert);
    for mut p in cfg.custom_profiles.clone() {
        p.builtin = false;
        profiles.push(p);
    }
    let watcher_file = startup_watcher_file().is_file();
    let watcher_proc = sh.watcher_proc.load(Ordering::Relaxed);
    json!({
        "app_version": APP_VERSION,
        "connected": tel.connected,
        "mode": if tel.connected { tel.mode.clone() } else { "none".to_string() },
        "pid": if tel.connected { tel.pid.clone() } else { String::new() },
        "device_version": if tel.connected { tel.version.clone() } else { String::new() },
        "settings": {
            "range": cfg.settings.range,
            "autocenter": cfg.settings.autocenter,
            "gain": cfg.settings.gain,
            "invert": cfg.settings.invert,
            "log_level": cfg.settings.log_level,
            "leds": cfg.settings.leds
        },
        "auto_watch": cfg.settings.auto_watch,
        "driver": driver_info(&sh.app_dir),
        "profiles": profiles,
        "watcher": { "startup": watcher_file, "process": watcher_proc },
        "log_path": sh.log_path.to_string_lossy(),
    })
}

pub fn telemetry_value(sh: &Shared) -> Value {
    let tel = sh.telemetry();
    let range = sh.cfg().settings.range;
    json!({
        "connected": tel.connected,
        "mode": if tel.connected { tel.mode.clone() } else { "none".to_string() },
        "pid": if tel.connected { tel.pid.clone() } else { String::new() },
        "steer": tel.steer,
        "angle_deg": (tel.steer * (range.max(40) as f32 / 2.0) * 10.0).round() / 10.0,
        "range": range,
        "pedals": { "gas": tel.gas, "brake": tel.brake, "clutch": tel.clutch },
        "buttons": tel.buttons,
        "hat": tel.hat,
    })
}

/// Returns the first native G27, if any; otherwise the first compatibility-mode G27.
pub fn best_device() -> Option<hid::DeviceInfo> {
    let devs = hid::find_devices();
    if let Some(d) = devs.iter().find(|d| d.pid == hid::PID_NATIVE) {
        return Some(d.clone());
    }
    devs.into_iter().next()
}

pub fn native_device() -> Option<hid::DeviceInfo> {
    hid::find_devices()
        .into_iter()
        .find(|d| d.pid == hid::PID_NATIVE)
}

fn apply_hw_settings(h: &HidHandle, s: &Settings) {
    let _ = h.send(hid::range_cmd(s.range.clamp(40, 900) as u16));
    let _ = hid::send_autocenter(h, s.autocenter.clamp(0, 100) as u32);
    let _ = h.send(hid::led_cmd(s.leds.clamp(0, 31) as u8));
}

/// Switches the wheel to native mode (PID C29B) and applies the current settings.
fn switch_to_native(sh: &Shared) -> Result<String, String> {
    let devs = hid::find_devices();
    if let Some(native) = devs.iter().find(|d| d.pid == hid::PID_NATIVE) {
        let s = sh.cfg().settings;
        let Some(h) = HidHandle::open(&native.path) else {
            return Err("Не удалось открыть G27 для записи (устройство занято?).".into());
        };
        apply_hw_settings(&h, &s);
        return Ok(format!("G27 уже в native-режиме. Диапазон {}°.", s.range));
    }
    let Some(compat) = devs.iter().find(|d| d.pid == hid::PID_COMPAT) else {
        return Err("Logitech G27 не найден. Подключите руль и питание.".into());
    };
    {
        let Some(h) = HidHandle::open(&compat.path) else {
            return Err(
                "Не удалось открыть G27. Закройте игру, которая использует руль, и повторите."
                    .into(),
            );
        };
        let _ = h.send(hid::CMD_REVERT_ON_RESET);
        std::thread::sleep(Duration::from_millis(20));
        let _ = h.send(hid::CMD_SWITCH_NATIVE);
    }
    // The wheel re-enumerates after switching; wait up to ~8 seconds.
    let mut native = None;
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(200));
        if let Some(d) = native_device() {
            native = Some(d);
            break;
        }
    }
    let Some(native) = native else {
        return Err(
            "Руль не появился в native-режиме за 8 секунд. Проверьте питание и USB.".into(),
        );
    };
    let s = sh.cfg().settings;
    if let Some(h) = HidHandle::open(&native.path) {
        apply_hw_settings(&h, &s);
    }
    Ok(format!(
        "G27 переключён в native-режим (PID C29B), диапазон {}°.",
        s.range
    ))
}

fn run_pulse(sh: &Shared, magnitude: i32, duration_ms: u64) -> Result<String, String> {
    if sh
        .test_active
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Другой тест ещё выполняется. Дождитесь окончания или нажмите СТОП.".into());
    }
    sh.test_cancel.store(false, Ordering::SeqCst);
    heartbeat_write();
    let result = (|| -> Result<String, String> {
        let Some(dev) = native_device() else {
            return Err(
                "G27 не в native-режиме. Переключите руль в native (PID C29B) и повторите.".into(),
            );
        };
        let Some(h) = HidHandle::open(&dev.path) else {
            return Err("Не удалось открыть G27 для теста.".into());
        };
        // Hardware spring must be off during the test or it would fight the pulse.
        let _ = h.send(hid::CMD_AUTOCENTER_OFF);
        let cancelled = run_force_segment(sh, &h, magnitude, duration_ms);
        stop_and_restore(sh, &h);
        if cancelled {
            Ok("Тест остановлен. Мотор выключен.".into())
        } else if magnitude == 0 {
            Ok(format!(
                "Нулевой импульс · {duration_ms} мс. Мотор остановлен."
            ))
        } else {
            let dir = if magnitude < 0 {
                "влево"
            } else {
                "вправо"
            };
            Ok(format!(
                "Импульс {dir}: {magnitude:+}% · {duration_ms} мс. Мотор остановлен."
            ))
        }
    })();
    heartbeat_clear();
    sh.test_active.store(false, Ordering::SeqCst);
    result
}

fn run_auto_test(sh: &Shared, magnitude: i32, duration_ms: u64) -> Result<String, String> {
    let mag = magnitude.abs().clamp(1, 100);
    if sh
        .test_active
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("Другой тест ещё выполняется. Дождитесь окончания или нажмите СТОП.".into());
    }
    sh.test_cancel.store(false, Ordering::SeqCst);
    heartbeat_write();
    let result = (|| -> Result<String, String> {
        let Some(dev) = native_device() else {
            return Err(
                "G27 не в native-режиме. Переключите руль в native (PID C29B) и повторите.".into(),
            );
        };
        let Some(h) = HidHandle::open(&dev.path) else {
            return Err("Не удалось открыть G27 для теста.".into());
        };
        let _ = h.send(hid::CMD_AUTOCENTER_OFF);

        // One acquisition covers the whole left→right sequence. STOP can no longer
        // slip into a reset gap between the two pulses, and the busy flag remains
        // set during the pause as well.
        let mut cancelled = run_force_segment(sh, &h, -mag, duration_ms);
        if !cancelled {
            let pause = Instant::now();
            while pause.elapsed() < Duration::from_millis(250) {
                if sh.test_cancel.load(Ordering::SeqCst) {
                    cancelled = true;
                    break;
                }
                heartbeat_write();
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        if !cancelled {
            cancelled = run_force_segment(sh, &h, mag, duration_ms);
        }
        stop_and_restore(sh, &h);
        if cancelled {
            Ok("Авто-тест остановлен. Мотор выключен.".into())
        } else {
            Ok(format!(
                "Авто-тест завершён: влево −{mag}%, вправо +{mag}%, по {duration_ms} мс. Мотор остановлен."
            ))
        }
    })();
    heartbeat_clear();
    sh.test_active.store(false, Ordering::SeqCst);
    result
}

/// Sends one force command and refreshes the heartbeat. Returns true when STOP was requested.
fn run_force_segment(sh: &Shared, h: &HidHandle, magnitude: i32, duration_ms: u64) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(duration_ms) {
        if sh.test_cancel.load(Ordering::SeqCst) {
            break;
        }
        heartbeat_write();
        let _ = h.send(hid::force_command(magnitude));
        std::thread::sleep(Duration::from_millis(80));
    }
    sh.test_cancel.load(Ordering::SeqCst)
}

fn stop_and_restore(sh: &Shared, h: &HidHandle) {
    let _ = h.send(hid::CMD_STOP);
    let ac = sh.cfg().settings.autocenter.clamp(0, 100) as u32;
    let _ = hid::send_autocenter(h, ac);
}

fn find_profile(cfg: &Config, id: &str) -> Option<Profile> {
    let mut all = builtin_profiles(cfg.settings.invert);
    all.extend(cfg.custom_profiles.iter().cloned());
    all.into_iter().find(|p| p.id == id)
}

fn repair_driver(sh: &Shared) -> Result<String, String> {
    let dir = &sh.app_dir;
    let ctl = dir.join("g27ctl.exe");
    if !ctl.is_file() {
        return Err(format!(
            "Не найден {} — положите G27Hub.exe рядом с g27ctl.exe, g27ffb.dll и g27ffb32.dll.",
            ctl.display()
        ));
    }
    if !dir.join("g27ffb.dll").is_file() || !dir.join("g27ffb32.dll").is_file() {
        return Err("Рядом с приложением отсутствуют g27ffb.dll и/или g27ffb32.dll.".into());
    }
    let out = hidden_command(&ctl)
        .arg("register")
        .current_dir(dir)
        .output()
        .map_err(|e| format!("Не удалось запустить g27ctl: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() {
        return Err(format!("Регистрация не выполнена: {}", text.trim()));
    }
    let _ = fix_clsid32_path(dir);
    let info = driver_info(dir);
    let dll_ok = info
        .get("dll64_ok")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        && info
            .get("dll32_ok")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    if dll_ok {
        Ok(
            "Регистрация DirectInput FFB восстановлена: OEM CLSID и 64/32-битные DLL на месте."
                .into(),
        )
    } else {
        Err("g27ctl завершился, но проверка путей DLL не прошла. Нажмите «Проверить снова» и посмотрите диагностику.".into())
    }
}

fn unregister_driver(sh: &Shared) -> Result<String, String> {
    let ctl = sh.app_dir.join("g27ctl.exe");
    if ctl.is_file() {
        let _ = hidden_command(&ctl)
            .arg("unregister")
            .current_dir(&sh.app_dir)
            .output();
    }
    // g27ctl restores the original OEM CLSID only when it has a saved backup.
    // On this kit the backup may be absent, so guarantee that our own OEM binding is
    // really removed instead of trusting the exit code of the helper.
    let cur = reg_get_sz(HKEY_CURRENT_USER, OEM_FF_SUBKEY, Some("CLSID")).unwrap_or_default();
    if cur.eq_ignore_ascii_case(CLSID_STR) {
        let _ = reg_delete_value(OEM_FF_SUBKEY, "CLSID");
    }
    let _ = reg_delete_tree(&format!("Software\\Classes\\CLSID\\{CLSID_STR}"));
    let _ = reg_delete_tree(&format!(
        "Software\\Classes\\WOW6432Node\\CLSID\\{CLSID_STR}"
    ));
    let _ = reg_delete_value(TOOL_SUBKEY, "OrigClsid_C29B");
    let info = driver_info(&sh.app_dir);
    if info.get("registered").and_then(|v| v.as_bool()) == Some(false) {
        Ok("Регистрация DirectInput FFB снята: OEM CLSID и COM-классы удалены. Вернуть FFB можно кнопкой «Перерегистрировать драйвер».".into())
    } else {
        Err("Не удалось полностью снять регистрацию FFB — проверьте права пользователя на HKCU и повторите.".into())
    }
}

fn tail_log(path: &Path, max_lines: usize, max_bytes: usize) -> String {
    let Ok(meta) = fs::metadata(path) else {
        return String::new();
    };
    use std::io::{Read, Seek, SeekFrom};
    let size = meta.len();
    let start = size.saturating_sub(max_bytes as u64);
    let Ok(mut f) = fs::File::open(path) else {
        return String::new();
    };
    if f.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut data = Vec::new();
    let _ = f.take(max_bytes as u64).read_to_end(&mut data);
    let text = String::from_utf8_lossy(&data);
    let lines: Vec<&str> = text.lines().collect();
    let skip = lines.len().saturating_sub(max_lines);
    lines[skip..].join("\n")
}

pub fn read_log(sh: &Shared) -> String {
    tail_log(&sh.log_path, 200, 96 * 1024)
}

/// Called on application shutdown: if a bench test is running, cut motor power and
/// restore the configured hardware spring. Never touches the wheel when idle.
pub fn safety_stop(sh: &Shared) -> bool {
    if !sh.test_active.load(Ordering::SeqCst) {
        return false;
    }
    sh.test_cancel.store(true, Ordering::SeqCst);
    if let Some(dev) = native_device() {
        if let Some(h) = HidHandle::open(&dev.path) {
            let _ = h.send(hid::CMD_STOP);
            let ac = sh.cfg().settings.autocenter.clamp(0, 100) as u32;
            let _ = hid::send_autocenter(&h, ac);
        }
    }
    heartbeat_clear();
    true
}

// ---------------------------------------------------------------------------
// Action dispatcher used by HTTP POST /api/action
// ---------------------------------------------------------------------------

pub fn dispatch(sh: &Arc<Shared>, action: &str, value: &Value) -> Result<String, String> {
    match action {
        "set_range" => {
            let n = value
                .as_i64()
                .or_else(|| value.get("value").and_then(|v| v.as_i64()))
                .ok_or("Нужно числовое значение диапазона")?;
            if !(40..=900).contains(&n) {
                return Err("Диапазон должен быть в пределах 40..900°".into());
            }
            let n32 = n as i32;
            {
                let mut cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                cfg.settings.range = n32;
                cfg.save()?;
            }
            if let Some(dev) = native_device() {
                if let Some(h) = HidHandle::open(&dev.path) {
                    if !h.send(hid::range_cmd(n as u16)) {
                        return Err("Руль не принял команду диапазона".into());
                    }
                }
            }
            Ok(format!("Диапазон поворота: {n}°"))
        }
        "set_autocenter" => {
            let n = value
                .as_i64()
                .or_else(|| value.get("value").and_then(|v| v.as_i64()))
                .ok_or("Нужно числовое значение автоцентра")?;
            if !(0..=100).contains(&n) {
                return Err("Автоцентр должен быть в пределах 0..100%".into());
            }
            let n32 = n as i32;
            {
                let mut cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                cfg.settings.autocenter = n32;
                cfg.save()?;
            }
            if let Some(dev) = native_device() {
                if let Some(h) = HidHandle::open(&dev.path) {
                    if !hid::send_autocenter(&h, n as u32) {
                        return Err("Руль не принял команду автоцентра".into());
                    }
                }
            }
            Ok(if n == 0 {
                "Аппаратный автоцентр выключен".into()
            } else {
                format!("Аппаратный автоцентр: {n}%")
            })
        }
        "set_gain" => {
            let n = value
                .as_i64()
                .or_else(|| value.get("value").and_then(|v| v.as_i64()))
                .ok_or("Нужно числовое значение усиления")?;
            if !(0..=100).contains(&n) {
                return Err("Master Gain должен быть в пределах 0..100%".into());
            }
            {
                let mut cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                cfg.settings.gain = n as i32;
                cfg.save()?;
            }
            if !reg_set_dword(TOOL_SUBKEY, "MasterGain", n as u32) {
                return Err("Не удалось записать MasterGain в HKCU\\Software\\g27tool".into());
            }
            Ok(format!(
                "Master Gain: {n}%. Применится после перезапуска игры."
            ))
        }
        "set_invert" => {
            let b = value
                .as_bool()
                .or_else(|| value.get("value").and_then(|v| v.as_bool()))
                .ok_or("Нужно значение true/false")?;
            {
                let mut cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                cfg.settings.invert = b;
                cfg.save()?;
            }
            if !reg_set_dword(TOOL_SUBKEY, "Invert", if b { 1 } else { 0 }) {
                return Err("Не удалось записать Invert в HKCU\\Software\\g27tool".into());
            }
            Ok(format!(
                "Инверсия силы {}. Применится после перезапуска игры.",
                if b {
                    "включена"
                } else {
                    "выключена"
                }
            ))
        }
        "set_log_level" => {
            let n = value
                .as_i64()
                .or_else(|| value.get("value").and_then(|v| v.as_i64()))
                .ok_or("Нужно значение 0, 1 или 2")?;
            if !(0..=2).contains(&n) {
                return Err("Уровень журнала должен быть 0, 1 или 2".into());
            }
            {
                let mut cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                cfg.settings.log_level = n as i32;
                cfg.save()?;
            }
            let _ = reg_set_dword(TOOL_SUBKEY, "Log", n as u32);
            Ok(format!(
                "Журнал драйвера: {}",
                match n {
                    0 => "выключен",
                    1 => "события",
                    _ => "подробно",
                }
            ))
        }
        "set_leds" => {
            let n = value
                .as_i64()
                .or_else(|| value.get("value").and_then(|v| v.as_i64()))
                .ok_or("Нужна битовая маска 0..31")?;
            if !(0..=31).contains(&n) {
                return Err("Маска LED должна быть 0..31".into());
            }
            {
                let mut cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                cfg.settings.leds = n as i32;
                cfg.save()?;
            }
            if let Some(dev) = native_device() {
                if let Some(h) = HidHandle::open(&dev.path) {
                    let _ = h.send(hid::led_cmd(n as u8));
                }
            }
            Ok("Светодиоды обновлены".into())
        }
        "native" => switch_to_native(sh),
        "test_force" => {
            let magnitude = value
                .get("magnitude")
                .and_then(|v| v.as_i64())
                .or_else(|| value.as_i64())
                .ok_or("Не указана сила импульса")?;
            let duration = value
                .get("duration_ms")
                .and_then(|v| v.as_i64())
                .unwrap_or(500);
            if !(-100..=100).contains(&magnitude) {
                return Err("Сила импульса должна быть от −100 до +100%".into());
            }
            if !(100..=5000).contains(&duration) {
                return Err("Длительность импульса должна быть 100..5000 мс".into());
            }
            run_pulse(sh, magnitude as i32, duration as u64)
        }
        "auto_test" => {
            let magnitude = value
                .get("magnitude")
                .and_then(|v| v.as_i64())
                .unwrap_or(50);
            let duration = value
                .get("duration_ms")
                .and_then(|v| v.as_i64())
                .unwrap_or(500);
            if !(1..=100).contains(&magnitude) {
                return Err("Сила авто-теста должна быть 1..100%".into());
            }
            if !(100..=3000).contains(&duration) {
                return Err("Длительность авто-теста должна быть 100..3000 мс".into());
            }
            run_auto_test(sh, magnitude as i32, duration as u64)
        }
        "stop_force" => {
            sh.test_cancel.store(true, Ordering::SeqCst);
            if let Some(dev) = native_device() {
                if let Some(h) = HidHandle::open(&dev.path) {
                    let _ = h.send(hid::CMD_STOP);
                }
            }
            Ok("Мотор остановлен".into())
        }
        "apply_profile" => {
            let id = value
                .as_str()
                .or_else(|| value.get("id").and_then(|v| v.as_str()))
                .ok_or("Не указан идентификатор профиля")?;
            let (profile, name) = {
                let cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                match find_profile(&cfg, id) {
                    Some(p) => (p.clone(), p.name.clone()),
                    None => return Err("Профиль не найден".into()),
                }
            };
            {
                let mut cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                cfg.settings.range = profile.range.clamp(40, 900);
                cfg.settings.autocenter = profile.autocenter.clamp(0, 100);
                cfg.settings.gain = profile.gain.clamp(0, 100);
                cfg.settings.invert = profile.invert;
                cfg.save()?;
            }
            let s = sh.cfg().settings;
            let _ = reg_set_dword(TOOL_SUBKEY, "MasterGain", s.gain as u32);
            let _ = reg_set_dword(TOOL_SUBKEY, "Invert", if s.invert { 1 } else { 0 });
            if let Some(dev) = native_device() {
                if let Some(h) = HidHandle::open(&dev.path) {
                    apply_hw_settings(&h, &s);
                }
            }
            Ok(format!(
                "Профиль «{name}» применён: {}°, Master Gain {}%{}. Усиление и инверсия вступят в силу после перезапуска игры.",
                s.range,
                s.gain,
                if s.autocenter > 0 {
                    format!(", автоцентр {}%", s.autocenter)
                } else {
                    String::new()
                }
            ))
        }
        "save_profile" => {
            let name = value
                .get("name")
                .and_then(|v| v.as_str())
                .or_else(|| value.as_str())
                .map(str::trim)
                .unwrap_or("");
            if name.is_empty() {
                return Err("Введите название профиля".into());
            }
            if name.chars().count() > 40 {
                return Err("Название профиля слишком длинное (максимум 40 символов)".into());
            }
            let id = format!(
                "user:{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            );
            {
                let mut cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                if cfg
                    .custom_profiles
                    .iter()
                    .any(|p| p.name.eq_ignore_ascii_case(name))
                {
                    return Err("Профиль с таким названием уже существует".into());
                }
                let s = cfg.settings.clone();
                cfg.custom_profiles.push(Profile {
                    id,
                    name: name.to_string(),
                    description: "Пользовательский профиль".into(),
                    range: s.range,
                    autocenter: s.autocenter,
                    gain: s.gain,
                    invert: s.invert,
                    builtin: false,
                });
                cfg.save()?;
            }
            Ok(format!("Профиль «{name}» сохранён"))
        }
        "delete_profile" => {
            let id = value
                .as_str()
                .or_else(|| value.get("id").and_then(|v| v.as_str()))
                .ok_or("Не указан профиль")?;
            {
                let mut cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                let before = cfg.custom_profiles.len();
                cfg.custom_profiles.retain(|p| p.id != id);
                if cfg.custom_profiles.len() == before {
                    return Err(
                        "Пользовательский профиль не найден (встроенные профили удалить нельзя)"
                            .into(),
                    );
                }
                cfg.save()?;
            }
            Ok("Профиль удалён".into())
        }
        "repair_driver" => repair_driver(sh),
        "unregister_driver" => unregister_driver(sh),
        "set_auto_watch" => {
            let b = value
                .as_bool()
                .or_else(|| value.get("value").and_then(|v| v.as_bool()))
                .ok_or("Нужно значение true/false")?;
            {
                let mut cfg = sh.cfg.lock().unwrap_or_else(|e| e.into_inner());
                cfg.settings.auto_watch = b;
                cfg.save()?;
            }
            Ok(if b {
                "Автовозврат в native-режим включён".into()
            } else {
                "Автовозврат в native-режим выключен".into()
            })
        }
        "open_log_folder" => {
            let dir = sh.log_path.parent().unwrap_or(Path::new(".")).to_path_buf();
            let _ = fs::create_dir_all(&dir);
            Command::new("explorer.exe")
                .arg(&dir)
                .spawn()
                .map_err(|e| format!("Не удалось открыть папку журнала: {e}"))?;
            Ok("Открыта папка журнала".into())
        }
        "refresh" => Ok("Состояние обновлено".into()),
        _ => Err(format!("Неизвестное действие: {action}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_profiles_cover_expected_range_and_keep_user_invert() {
        let profiles = builtin_profiles(true);
        assert_eq!(profiles.len(), 5);
        assert_eq!(profiles[0].id, "builtin:track");
        assert!(profiles.iter().all(|p| p.invert));
        for p in &profiles {
            assert!((40..=900).contains(&p.range));
            assert!((0..=100).contains(&p.autocenter));
            assert!((0..=100).contains(&p.gain));
            assert!(p.builtin);
        }
        let off = builtin_profiles(false);
        assert!(off.iter().all(|p| !p.invert));
    }

    #[test]
    fn profiles_are_found_by_id_and_saved_settings_survive_json() {
        let mut cfg = Config::default();
        cfg.settings.range = 540;
        cfg.settings.autocenter = 30;
        cfg.custom_profiles.push(Profile {
            id: "user:test".into(),
            name: "Мой профиль".into(),
            description: "test".into(),
            range: 360,
            autocenter: 0,
            gain: 70,
            invert: true,
            builtin: false,
        });
        assert_eq!(find_profile(&cfg, "builtin:rally").unwrap().range, 540);
        assert_eq!(find_profile(&cfg, "user:test").unwrap().name, "Мой профиль");
        assert!(find_profile(&cfg, "builtin:missing").is_none());
        let json = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back.settings.range, 540);
        assert_eq!(back.custom_profiles.len(), 1);
        assert_eq!(back.custom_profiles[0].name, "Мой профиль");
    }
}

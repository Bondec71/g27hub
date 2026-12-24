#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod driver;
mod hid;
mod server;

use std::io::Write;
use std::net::TcpListener;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use driver::Shared;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, WAIT_FAILED, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Threading::{CreateMutexW, OpenProcess, WaitForSingleObject};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, MessageBoxW,
    SetForegroundWindow, SetWindowPos, ShowWindow, HWND_NOTOPMOST, HWND_TOPMOST, MB_ICONERROR,
    MB_OK, MB_SETFOREGROUND, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_MINIMIZE, SW_RESTORE,
    SW_SHOWNORMAL,
};

fn log_line(msg: &str) {
    let dir = driver::local_app_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("hub.log"))
    {
        let _ = writeln!(f, "{}", msg);
    }
}

fn main() {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--watchdog") {
        if let Some(pid) = args.get(i + 1).and_then(|s| s.parse::<u32>().ok()) {
            run_watchdog(pid);
        }
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("G27 Hub {}", driver::APP_VERSION);
        return;
    }
    if args.iter().any(|a| a == "--hid-debug") {
        let devs = hid::find_devices();
        println!("found {} devices", devs.len());
        for d in &devs {
            println!(
                "pid={:04X} ver={:04X} path={}",
                d.pid,
                d.version,
                String::from_utf16_lossy(&d.path)
            );
            if let Some(h) = hid::HidHandle::open(&d.path) {
                println!("  open=ok report={:?}", h.read());
            } else {
                println!("  open=failed");
            }
        }
        return;
    }
    let no_browser = args.iter().any(|a| a == "--no-browser");
    let force_port = args
        .iter()
        .position(|a| a == "--port")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<u16>().ok());

    // Single-instance guard. A second launch only focuses the already open window
    // and exits; it must never start a second backend/watchdog pair or a second
    // browser profile on the same port namespace.
    let mutex_name = hid::wide("Local\\G27Hub_SingleInstance_v1");
    let instance_mutex = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
    let already_running = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already_running {
        log_line("second instance: focusing existing Hub window and exiting");
        for _ in 0..30 {
            if let Some(hwnd) = find_hub_window(None) {
                unsafe {
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        return;
    }
    let _instance_mutex = instance_mutex;

    let listener = match TcpListener::bind(("127.0.0.1", force_port.unwrap_or(0))) {
        Ok(l) => l,
        Err(e) => {
            log_line(&format!("bind failed: {e}"));
            return;
        }
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    log_line(&format!(
        "=== G27 Hub {} start pid={} port={} dir={}",
        driver::APP_VERSION,
        std::process::id(),
        port,
        exe_dir.display()
    ));

    let sh = Shared::new(exe_dir, port);
    spawn_watchdog();

    start_telemetry(Arc::clone(&sh));
    start_watcher_status(Arc::clone(&sh));

    let serve_sh = Arc::clone(&sh);
    thread::spawn(move || server::serve(listener, serve_sh));

    let url = format!("http://127.0.0.1:{port}/");
    if no_browser {
        loop {
            thread::sleep(Duration::from_secs(3600));
        }
    }

    let profile_dir = driver::local_app_dir().join(format!("webview-{}", std::process::id()));
    cleanup_stale_profiles(&profile_dir);
    let browser = launch_browser(&url, &profile_dir);
    if let Some(child) = browser.as_ref() {
        // A browser spawned from a hidden parent (scheduler, shortcut helper, console-less
        // host) can inherit SW_HIDE and come up minimized or invisible. Explicitly surface
        // its main window so the user always sees G27 Hub.
        bring_to_front(child.id());
    }
    let wait_start = Instant::now();
    match browser {
        Some(mut child) => {
            let status = child.wait();
            let elapsed = wait_start.elapsed();
            log_line(&format!("browser exited: {:?} after {:?}", status, elapsed));
            let safety_stopped = driver::safety_stop(&sh);
            log_line(&format!("safety_stop active_test={safety_stopped}"));
            if elapsed < Duration::from_secs(3) {
                log_line("browser exited too early; refusing to keep an invisible server");
                show_error("Окно G27 Hub не удалось открыть: браузер завершился сразу после запуска.\n\nЗакройте старые окна G27 Hub, проверьте Edge/Chrome и повторите запуск.");
            }
        }
        None => {
            log_line("Chromium browser (Edge/Chrome) not found");
            show_error("Не найден Microsoft Edge или Google Chrome.\n\nG27 Hub открывает интерфейс в отдельном окне Chromium-браузера. Установите Edge или Chrome и запустите G27 Hub снова.");
        }
    }
    cleanup_profile(&profile_dir);
}

fn find_hub_window(pid: Option<u32>) -> Option<HWND> {
    struct Ctx {
        pid: Option<u32>,
        hwnd: HWND,
    }
    unsafe extern "system" fn callback(hwnd: HWND, lp: LPARAM) -> windows_sys::core::BOOL {
        let ctx = &mut *(lp as *mut Ctx);
        let mut wpid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut wpid);
        let mut title = [0u16; 200];
        let n = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        let is_hub = n > 0 && String::from_utf16_lossy(&title[..n as usize]).contains("G27 Hub");
        let pid_matches = ctx.pid.is_none_or(|p| p == wpid);
        if pid_matches && IsWindowVisible(hwnd) != 0 && is_hub {
            ctx.hwnd = hwnd;
            return 0;
        }
        1
    }
    let mut ctx = Ctx {
        pid,
        hwnd: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(Some(callback), &mut ctx as *mut Ctx as LPARAM);
    }
    if ctx.hwnd.is_null() {
        None
    } else {
        Some(ctx.hwnd)
    }
}

fn bring_to_front(pid: u32) {
    for _ in 0..60 {
        if let Some(hwnd) = find_hub_window(Some(pid)) {
            unsafe {
                // Chromium may create the window while the parent's startup show-state is
                // hidden and then skip its first paint. A minimize→restore cycle reliably
                // forces it to produce a frame even when launched from a hidden scheduler.
                ShowWindow(hwnd, SW_MINIMIZE);
                thread::sleep(Duration::from_millis(260));
                ShowWindow(hwnd, SW_RESTORE);
                ShowWindow(hwnd, SW_SHOWNORMAL);
                SetForegroundWindow(hwnd);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
                SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
            }
            log_line(&format!("browser window surfaced pid={pid}"));
            return;
        }
        thread::sleep(Duration::from_millis(120));
    }
    log_line(&format!("browser window not found for pid={pid}"));
}

fn find_browser() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            let b = PathBuf::from(base);
            candidates.push(b.join("Microsoft\\Edge\\Application\\msedge.exe"));
            candidates.push(b.join("Google\\Chrome\\Application\\chrome.exe"));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn launch_browser(url: &str, profile_dir: &Path) -> Option<Child> {
    let _ = std::fs::create_dir_all(profile_dir);
    if let Some(exe) = find_browser() {
        log_line(&format!("launching browser {}", exe.display()));
        let mut cmd = Command::new(&exe);
        cmd.arg(format!("--app={url}"))
            .arg("--window-size=1440,900")
            .arg(format!("--user-data-dir={}", profile_dir.display()))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-extensions")
            .arg("--disable-background-networking")
            .arg("--disable-component-update")
            .arg("--disable-sync")
            .arg("--disable-background-mode")
            .arg("--disable-features=msEdgeOnRamp,msEdgeSidebarV2")
            .arg("--hide-crash-restore-bubble")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match cmd.spawn() {
            Ok(c) => return Some(c),
            Err(e) => log_line(&format!("browser spawn failed: {e}")),
        }
    }
    log_line("no Chromium browser found (Edge/Chrome required)");
    None
}

fn show_error(message: &str) {
    let text = hid::wide(message);
    let caption = hid::wide("G27 Hub");
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            caption.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

fn cleanup_stale_profiles(current: &Path) {
    if let Ok(entries) = std::fs::read_dir(driver::local_app_dir()) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("webview-") && path != current {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
}

fn cleanup_profile(dir: &Path) {
    for _ in 0..8 {
        if !dir.exists() {
            return;
        }
        if std::fs::remove_dir_all(dir).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(150));
    }
}

fn spawn_watchdog() {
    let Ok(exe) = std::env::current_exe() else {
        log_line("watchdog spawn failed: current_exe unavailable");
        return;
    };
    let pid = std::process::id().to_string();
    match Command::new(&exe)
        .arg("--watchdog")
        .arg(&pid)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .spawn()
    {
        Ok(child) => log_line(&format!("watchdog spawned pid={}", child.id())),
        Err(e) => log_line(&format!("watchdog spawn failed: {e}")),
    }
}

fn watchdog_stop(reason: &str) {
    if let Some(dev) = driver::native_device() {
        if let Some(h) = hid::HidHandle::open(&dev.path) {
            let ok = h.send(hid::CMD_STOP);
            let ac = driver::saved_autocenter();
            let _ = hid::send_autocenter(&h, ac);
            log_line(&format!(
                "watchdog: STOP sent={} ({reason}), autocenter={ac}%",
                ok
            ));
            return;
        }
    }
    log_line(&format!(
        "watchdog: could not open native G27; STOP skipped ({reason})"
    ));
}

/// Separate lightweight process (`G27Hub.exe --watchdog <parent-pid>`): remains alive
/// if the main GUI/backend is frozen or killed mid-test. It monitors a heartbeat that
/// exists only while motors are actively driven. On stale heartbeat or parent death
/// with an active heartbeat it sends STOP and restores the saved hardware spring.
fn run_watchdog(parent_pid: u32) {
    let parent = unsafe { OpenProcess(0x0010_0000, 0, parent_pid) };
    log_line(&format!(
        "watchdog start pid={} parent={} opened={}",
        std::process::id(),
        parent_pid,
        !parent.is_null()
    ));
    if parent.is_null() {
        if driver::heartbeat_path().exists() {
            watchdog_stop("parent unavailable while heartbeat active");
            let _ = std::fs::remove_file(driver::heartbeat_path());
        }
        return;
    }
    loop {
        let wr = unsafe { WaitForSingleObject(parent, 100) };
        if wr == WAIT_OBJECT_0 {
            if driver::heartbeat_path().exists() {
                watchdog_stop("parent exited during active test");
                let _ = std::fs::remove_file(driver::heartbeat_path());
            } else {
                log_line("watchdog: parent exited cleanly");
            }
            break;
        }
        if wr == WAIT_FAILED {
            log_line("watchdog: WaitForSingleObject failed");
            break;
        }
        if let Ok(meta) = std::fs::metadata(driver::heartbeat_path()) {
            if let Ok(modified) = meta.modified() {
                if modified
                    .elapsed()
                    .map(|age| age > Duration::from_millis(1200))
                    .unwrap_or(true)
                {
                    watchdog_stop("force heartbeat stale");
                    let _ = std::fs::remove_file(driver::heartbeat_path());
                }
            }
        }
    }
    unsafe {
        CloseHandle(parent);
    }
    log_line("watchdog exit");
}

fn start_telemetry(sh: Arc<Shared>) {
    thread::spawn(move || {
        let mut handle: Option<(hid::HidHandle, hid::DeviceInfo)> = None;
        let mut prev_mode = String::from("none");
        let mut applied_fp = String::new();
        let mut last_switch_try: Option<Instant> = None;

        loop {
            if handle.is_none() {
                if let Some(dev) = driver::best_device() {
                    if let Some(h) = hid::HidHandle::open(&dev.path) {
                        handle = Some((h, dev));
                    }
                }
            }

            let Some((h, dev)) = handle.as_ref() else {
                set_disconnected(&sh, &mut prev_mode, &mut applied_fp);
                thread::sleep(Duration::from_millis(300));
                continue;
            };

            let report = h.read();
            let Some(buf) = report else {
                // Device went away (unplugged or re-enumerated during mode switch).
                handle = None;
                set_disconnected(&sh, &mut prev_mode, &mut applied_fp);
                thread::sleep(Duration::from_millis(200));
                continue;
            };

            let pid = dev.pid;
            if pid == hid::PID_NATIVE {
                let raw = hid::decode_native_report(&buf);
                // Reverse gear lives in a vendor-defined bit which HidD_GetInputReport
                // returns as zero; WinMM exposes it as button 23 of the joystick.
                let reverse = hid::joystick_reverse_pressed().unwrap_or(false);
                let buttons = hid::display_buttons(&raw.buttons, reverse);
                {
                    let mut t = sh.telemetry.lock().unwrap_or_else(|e| e.into_inner());
                    t.connected = true;
                    t.mode = "native".into();
                    t.pid = format!("{:04X}", pid);
                    t.version = format!("{:04X}", dev.version);
                    t.path = dev.path.clone();
                    t.steer = raw.steer;
                    t.gas = raw.gas;
                    t.brake = raw.brake;
                    t.clutch = raw.clutch;
                    t.buttons = buttons;
                    t.hat = raw.hat;
                }
                // Apply the saved hardware settings once for every new native attachment.
                let fp = format!("{}:{:04X}", dev.version, dev.path.len());
                if prev_mode != "native" || applied_fp != fp {
                    let s = sh.cfg().settings;
                    let _ = h.send(hid::range_cmd(s.range.clamp(40, 900) as u16));
                    let _ = hid::send_autocenter(h, s.autocenter.clamp(0, 100) as u32);
                    let _ = h.send(hid::led_cmd(s.leds.clamp(0, 31) as u8));
                    applied_fp = fp;
                    log_line(&format!(
                        "native G27 found; applied settings range={} ac={}",
                        s.range, s.autocenter
                    ));
                }
                prev_mode = "native".into();
                thread::sleep(Duration::from_millis(16));
            } else {
                {
                    let mut t = sh.telemetry.lock().unwrap_or_else(|e| e.into_inner());
                    t.connected = true;
                    t.mode = "compat".into();
                    t.pid = format!("{:04X}", pid);
                    t.version = format!("{:04X}", dev.version);
                    t.path = dev.path.clone();
                    t.steer = 0.0;
                    t.gas = 0;
                    t.brake = 0;
                    t.clutch = 0;
                    t.buttons = Vec::new();
                    t.hat = 8;
                }
                // If the proven PowerShell watcher is alive it already restores native
                // mode; we only take over when it is not running.
                let auto = sh.cfg().settings.auto_watch && !sh.watcher_proc.load(Ordering::Relaxed);
                let can_retry = last_switch_try
                    .map(|t| t.elapsed() > Duration::from_secs(8))
                    .unwrap_or(true);
                if auto && can_retry && !sh.test_active.load(Ordering::SeqCst) {
                    log_line("compatibility mode detected; switching to native");
                    last_switch_try = Some(Instant::now());
                    applied_fp.clear();
                    handle = None;
                    match driver::dispatch(&sh, "native", &serde_json::Value::Null) {
                        Ok(_) => log_line("native switch ok"),
                        Err(e) => log_line(&format!("native switch failed: {e}")),
                    }
                    prev_mode = "compat".into();
                    thread::sleep(Duration::from_millis(250));
                } else {
                    prev_mode = "compat".into();
                    thread::sleep(Duration::from_millis(120));
                }
            }
        }
    });
}

fn set_disconnected(sh: &Arc<Shared>, prev_mode: &mut String, applied_fp: &mut String) {
    let mut t = sh.telemetry.lock().unwrap_or_else(|e| e.into_inner());
    t.connected = false;
    t.mode = "none".into();
    t.pid.clear();
    t.version.clear();
    t.path.clear();
    t.steer = 0.0;
    t.gas = 0;
    t.brake = 0;
    t.clutch = 0;
    t.buttons.clear();
    t.hat = 8;
    *prev_mode = "none".into();
    applied_fp.clear();
}

fn start_watcher_status(sh: Arc<Shared>) {
    thread::spawn(move || loop {
        let script = "$n=@(Get-CimInstance Win32_Process -Filter \"Name='powershell.exe'\" | Where-Object { $_.CommandLine -like '*watch.ps1*' }).Count; Write-Output $n";
        let out = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                script,
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .output();
        if let Ok(o) = out {
            let text = String::from_utf8_lossy(&o.stdout);
            let n = text.trim().parse::<u32>().unwrap_or(0);
            sh.watcher_proc.store(n > 0, Ordering::Relaxed);
        }
        thread::sleep(Duration::from_secs(6));
    });
}

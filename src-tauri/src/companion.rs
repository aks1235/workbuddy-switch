//! Agent Companion host boundary. wb-switch owns the tray and enable switch;
//! the shared plugin owns its windows and monitor connection.

use tauri::AppHandle;

fn runtime_path() -> std::path::PathBuf {
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let bundled = std::env::current_exe().ok().and_then(|exe| {
        exe.parent()
            .map(|dir| dir.join(format!("agent-studio-runtime{suffix}")))
    });
    if let Some(path) = bundled.filter(|path| path.is_file()) {
        return path;
    }
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("binaries")
        .join(format!(
            "agent-studio-runtime-{}{suffix}",
            env!("AGENT_COMPANION_TARGET")
        ))
}

pub fn config() -> agent_studio_desktop::Config {
    agent_studio_desktop::Config {
        assets: "companion/".into(),
        runtime: runtime_path(),
        manage_autostart: false,
        default_enabled: false,
        show_rail: true,
    }
}

pub fn enabled(app: &AppHandle) -> bool {
    #[cfg(not(desktop))]
    {
        let _ = app;
        return false;
    }
    #[cfg(desktop)]
    {
        !crate::is_screenshot_demo() && agent_studio_desktop::is_enabled(app)
    }
}

#[tauri::command]
pub fn get_companion_enabled(app: AppHandle) -> bool {
    enabled(&app)
}

#[tauri::command]
pub async fn set_companion_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    #[cfg(not(desktop))]
    {
        let _ = (app, enabled);
        return Err("此平台不支持悬浮窗".into());
    }
    #[cfg(desktop)]
    {
        if crate::is_screenshot_demo() {
            return Err("演示模式不启用悬浮窗".into());
        }
        let host = app.clone();
        let confirmed = tauri::async_runtime::spawn_blocking(move || {
            agent_studio_desktop::set_enabled(&host, enabled)
        })
        .await
        .map_err(|error| error.to_string())??;
        crate::tray::refresh_tray_menu(&app);
        Ok(confirmed)
    }
}

#[tauri::command]
pub async fn open_companion_settings(app: AppHandle) -> Result<(), String> {
    #[cfg(not(desktop))]
    {
        let _ = app;
        return Err("此平台不支持悬浮窗".into());
    }
    #[cfg(desktop)]
    {
        if !enabled(&app) {
            return Err("请先启用悬浮窗".into());
        }
        tauri::async_runtime::spawn_blocking(move || agent_studio_desktop::open(&app, "settings"))
            .await
            .map_err(|error| error.to_string())?
    }
}

#[cfg(desktop)]
pub fn toggle_rail(app: &AppHandle) {
    if enabled(app) {
        agent_studio_desktop::toggle_rail(app);
    }
}

#[cfg(desktop)]
pub fn open_settings_from_tray(app: &AppHandle) {
    if !enabled(app) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let _ = agent_studio_desktop::open(&app, "settings");
    });
}

/// 从运行时端点文件解析服务进程 PID；字段缺失或非法时返回 None。
#[cfg(any(target_os = "windows", unix, test))]
fn runtime_pid_from_endpoint(bytes: &[u8]) -> Option<u32> {
    let info: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    u32::try_from(info.get("pid")?.as_u64()?).ok()
}

/// 运行时端点文件，与 `agent_studio_runtime::home` / `endpoint` 同规则
/// （`--home` 参数 > `AGENT_STUDIO_HOME` > `HOME` > `USERPROFILE`）。
#[cfg(any(target_os = "windows", unix))]
fn runtime_endpoint_path() -> Option<std::path::PathBuf> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let home = if let Some(index) = args.iter().position(|arg| arg.to_str() == Some("--home")) {
        args.get(index + 1).map(std::path::PathBuf::from)?
    } else {
        std::env::var_os("AGENT_STUDIO_HOME")
            .or_else(|| std::env::var_os("HOME"))
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(std::path::PathBuf::from)?
    };
    Some(home.join(".agent-studio").join("runtime-v1.json"))
}

/// 结束由本应用从安装目录拉起的 Agent Companion 运行时进程。
///
/// 运行时是共享常驻后台服务：最后一个客户端离开后仍会驻留约 20 秒才自行退出。
/// Windows 更新器走 `std::process::exit`，不触发 Tauri 的 `RunEvent::Exit` 清理；
/// 若不先结束它，安装器覆盖安装目录中的 `agent-studio-runtime.exe` 时会遇到文件
/// 占用（且该进程无窗口，安装器的“终止”按钮无法让它退出）。macOS / Linux 虽允许
/// 直接替换运行中的可执行文件，但残留的旧运行时会被更新后的新应用继续复用，因此
/// 同样在安装前与正常退出时结束它。
///
/// 仅在运行时可执行文件就是本应用随包分发的那一份时才结束，避免误杀其它宿主
/// 启动的同名服务或 PID 复用后的无关进程；找不到运行时或已退出均为空操作。
pub fn stop_runtime() {
    #[cfg(target_os = "windows")]
    let result = runtime_stop::stop();
    #[cfg(unix)]
    let result = runtime_stop::stop();
    #[cfg(not(any(target_os = "windows", unix)))]
    let result: Result<(), String> = Ok(());

    if let Err(error) = result {
        eprintln!("[companion] 结束 Agent Companion 运行时失败：{error}");
    }
}

#[cfg(target_os = "windows")]
mod runtime_stop {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    };

    /// 查询进程可执行文件路径；进程已退出或无权查询时返回 None。
    pub(super) fn process_image_path(pid: u32) -> Option<PathBuf> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle == 0 {
                return None;
            }
            let mut buffer = vec![0u16; 32768];
            let mut len = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            if ok == 0 {
                return None;
            }
            buffer.truncate(len as usize);
            Some(PathBuf::from(String::from_utf16_lossy(&buffer)))
        }
    }

    /// 强制结束进程（TerminateProcess）；失败返回 false。
    pub(super) fn terminate(pid: u32) -> bool {
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
            if handle == 0 {
                return false;
            }
            let ok = TerminateProcess(handle, 1) != 0;
            CloseHandle(handle);
            ok
        }
    }

    fn same_image(actual: &Path, expected: &Path) -> bool {
        let (Ok(actual), Ok(expected)) = (
            std::fs::canonicalize(actual),
            std::fs::canonicalize(expected),
        ) else {
            return false;
        };
        actual
            .to_string_lossy()
            .eq_ignore_ascii_case(&expected.to_string_lossy())
    }

    pub(super) fn stop() -> Result<(), String> {
        let expected = super::runtime_path();
        let Some(endpoint) = super::runtime_endpoint_path() else {
            return Ok(());
        };
        let Ok(bytes) = std::fs::read(&endpoint) else {
            return Ok(());
        };
        let Some(pid) = super::runtime_pid_from_endpoint(&bytes) else {
            return Ok(());
        };
        let Some(actual) = process_image_path(pid) else {
            return Ok(());
        };
        // 仅当 PID 对应的确实是本应用随包分发的运行时副本才结束；否则说明
        // 运行时来自其它宿主或 PID 已被复用，它不会锁住本次要替换的文件。
        if !same_image(&actual, &expected) {
            return Ok(());
        }
        if !terminate(pid) {
            // TerminateProcess 失败时进程可能恰在退出，等待循环会给出最终结论。
            eprintln!("[companion] TerminateProcess({pid}) 未成功，继续等待其退出");
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let alive =
                process_image_path(pid).is_some_and(|actual| same_image(&actual, &expected));
            if !alive {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!("PID {pid}（agent-studio-runtime）在 5 秒内未退出"));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Unix（macOS / Linux）下的运行时结束实现：按端点文件 PID 校验可执行文件后
/// 先发 SIGTERM，宽限期未退出再 SIGKILL。运行时没有远程关闭接口，进程退出时内核
/// 会自动释放 `runtime-v1.lock`；遗留的端点文件会在下次启动时被新实例原子覆盖。
#[cfg(unix)]
mod runtime_stop {
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    /// 查询进程可执行文件路径；进程已退出或无权查询时返回 None。
    pub(super) fn process_image_path(pid: u32) -> Option<PathBuf> {
        #[cfg(target_os = "linux")]
        {
            let raw = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
            // 可执行文件已被替换或删除时内核会追加 " (deleted)"；此时它已不是
            // 安装目录里那一份，按不匹配处理，避免误杀复用 PID 的进程。
            if raw.to_string_lossy().ends_with(" (deleted)") {
                return None;
            }
            // 进程已退出（含僵尸进程）时 /proc/<pid>/exe 读取失败，直接返回 None。
            Some(raw)
        }
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::ffi::OsStringExt;
            let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
            let len = unsafe {
                libc::proc_pidpath(
                    pid as libc::c_int,
                    buffer.as_mut_ptr().cast(),
                    buffer.len() as u32,
                )
            };
            if len <= 0 {
                return None;
            }
            buffer.truncate(len as usize);
            Some(PathBuf::from(std::ffi::OsString::from_vec(buffer)))
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = pid;
            None
        }
    }

    pub(super) fn same_image(actual: &Path, expected: &Path) -> bool {
        let (Ok(actual), Ok(expected)) = (
            std::fs::canonicalize(actual),
            std::fs::canonicalize(expected),
        ) else {
            return false;
        };
        actual == expected
    }

    fn signal(pid: u32, sig: libc::c_int) -> bool {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        unsafe { libc::kill(pid, sig) == 0 }
    }

    /// 等待进程退出（以校验过的可执行文件路径为准，规避 PID 复用误判）。
    fn wait_gone(pid: u32, expected: &Path, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let alive = process_image_path(pid).is_some_and(|actual| same_image(&actual, expected));
            if !alive {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub(super) fn stop() -> Result<(), String> {
        let expected = super::runtime_path();
        let Some(endpoint) = super::runtime_endpoint_path() else {
            return Ok(());
        };
        let Ok(bytes) = std::fs::read(&endpoint) else {
            return Ok(());
        };
        let Some(pid) = super::runtime_pid_from_endpoint(&bytes) else {
            return Ok(());
        };
        let Some(actual) = process_image_path(pid) else {
            return Ok(());
        };
        // 仅当 PID 对应的确实是本应用随包分发的运行时副本才结束；否则说明
        // 运行时来自其它宿主或 PID 已被复用，它不会影响本次安装/退出。
        if !same_image(&actual, &expected) {
            return Ok(());
        }
        // 先礼后兵：SIGTERM 给运行时默认终止的机会，宽限期后仍存活则 SIGKILL。
        let _ = signal(pid, libc::SIGTERM);
        if wait_gone(pid, &expected, Duration::from_secs(3)) {
            return Ok(());
        }
        let _ = signal(pid, libc::SIGKILL);
        if wait_gone(pid, &expected, Duration::from_secs(2)) {
            return Ok(());
        }
        Err(format!("PID {pid}（agent-studio-runtime）在 5 秒内未退出"))
    }
}

#[cfg(test)]
mod tests {
    use super::runtime_pid_from_endpoint;

    #[test]
    fn runtime_pid_from_endpoint_reads_pid_and_rejects_invalid_payloads() {
        assert_eq!(
            runtime_pid_from_endpoint(br#"{"protocol":1,"pid":4321}"#),
            Some(4321)
        );
        assert_eq!(runtime_pid_from_endpoint(br#"{"protocol":1}"#), None);
        assert_eq!(runtime_pid_from_endpoint(br#"{"pid":0}"#), Some(0));
        assert_eq!(runtime_pid_from_endpoint(br#"{"pid":-1}"#), None);
        assert_eq!(runtime_pid_from_endpoint(b"not json"), None);
        assert_eq!(runtime_pid_from_endpoint(br#"{"pid":4294967296}"#), None);
    }

    /// Unix：能按 PID 查询到当前进程的可执行文件路径，并与 `current_exe` 一致。
    #[cfg(unix)]
    #[test]
    fn process_image_path_resolves_current_process() {
        let actual = super::runtime_stop::process_image_path(std::process::id())
            .expect("应能查询当前进程可执行文件路径");
        let expected = std::env::current_exe().expect("应能定位当前可执行文件");
        assert!(super::runtime_stop::same_image(&actual, &expected));
    }
}

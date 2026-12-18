//! 主窗口位置与尺寸持久化。
//!
//! 状态写入 `~/.wb-switch/window_state.json`，在窗口显示前恢复：
//! - 位置按当前显示器工作区校验，显示器断开或分辨率变化时回退为居中；
//! - 尺寸以逻辑像素保存，恢复时按目标显示器缩放比例换算并限制在工作区内；
//! - 最大化状态单独记录，恢复普通尺寸后再在窗口显示后最大化（隐藏窗口直接
//!   `maximize()` 在 Windows 上会触发 `ShowWindow(SW_MAXIMIZE)`，导致静默启动闪窗）；
//! - 移动/缩放采用防抖写入，关闭到托盘与退出时立即写入。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, LogicalSize, Manager, Monitor, PhysicalPosition, Runtime, WebviewWindow, Window,
    WindowEvent,
};
use wb_switch_core::modules::config;

const STATE_FILE_NAME: &str = "window_state.json";
const MAIN_WINDOW_LABEL: &str = "main";
/// 默认普通窗口尺寸（逻辑像素），与 tauri.conf.json 的 `width` / `height` 保持一致。
const DEFAULT_WIDTH: u32 = 1200;
const DEFAULT_HEIGHT: u32 = 760;
/// 与 tauri.conf.json 的 `minWidth` / `minHeight` 保持一致（逻辑像素）。
const MIN_WIDTH: f64 = 990.0;
const MIN_HEIGHT: f64 = 610.0;
const SAVE_DEBOUNCE_MS: u64 = 350;
/// 判定“保存位置仍可见”的最少重叠尺寸（逻辑像素）：保证标题栏仍可拖动。
const MIN_VISIBLE_WIDTH: f64 = 160.0;
const MIN_VISIBLE_HEIGHT: f64 = 48.0;

static LAST_STATE: Mutex<Option<SavedWindowState>> = Mutex::new(None);
static RESTORE_MAXIMIZED: AtomicBool = AtomicBool::new(false);
static SAVE_GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SavedWindowState {
    /// 窗口左上角物理像素坐标（虚拟桌面坐标，可为负）。
    x: i32,
    y: i32,
    /// 窗口内容区逻辑像素尺寸。
    width: u32,
    height: u32,
    #[serde(default)]
    maximized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct WorkArea {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Placement {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    maximized: bool,
}

fn state_file_path() -> PathBuf {
    config::store_dir().join(STATE_FILE_NAME)
}

fn parse_state(text: &str) -> Option<SavedWindowState> {
    let state: SavedWindowState = serde_json::from_str(text).ok()?;
    (state.width > 0 && state.height > 0).then_some(state)
}

fn read_state() -> Option<SavedWindowState> {
    let text = std::fs::read_to_string(state_file_path()).ok()?;
    parse_state(&text)
}

fn write_state(state: &SavedWindowState) {
    let Ok(content) = serde_json::to_string_pretty(state) else {
        return;
    };
    let dir = config::store_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let _ = config::atomic_write(&dir.join(STATE_FILE_NAME), &content);
}

fn work_area_from_monitor(monitor: &Monitor) -> WorkArea {
    let area = monitor.work_area();
    WorkArea {
        x: area.position.x,
        y: area.position.y,
        width: area.size.width,
        height: area.size.height,
        scale: monitor.scale_factor(),
    }
}

fn physical_size(state: &SavedWindowState, scale: f64) -> (i32, i32) {
    let scale = scale.max(0.1);
    (
        (state.width as f64 * scale).round() as i32,
        (state.height as f64 * scale).round() as i32,
    )
}

fn overlap(x: i32, y: i32, width: i32, height: i32, area: &WorkArea) -> (i32, i32) {
    let ox = (x
        .saturating_add(width)
        .min(area.x.saturating_add(area.width as i32)))
        - x.max(area.x);
    let oy = (y
        .saturating_add(height)
        .min(area.y.saturating_add(area.height as i32)))
        - y.max(area.y);
    (ox.max(0), oy.max(0))
}

fn clamp_to_area(saved: &SavedWindowState, area: &WorkArea) -> Placement {
    let scale = area.scale.max(0.1);
    let max_width = (area.width as f64 / scale).floor();
    let max_height = (area.height as f64 / scale).floor();
    let width = (saved.width as f64)
        .max(MIN_WIDTH)
        .min(max_width)
        .max(1.0)
        .round() as u32;
    let height = (saved.height as f64)
        .max(MIN_HEIGHT)
        .min(max_height)
        .max(1.0)
        .round() as u32;
    let phys_w = (width as f64 * scale).round() as i32;
    let phys_h = (height as f64 * scale).round() as i32;
    let max_x = area.x + (area.width as i32 - phys_w).max(0);
    let max_y = area.y + (area.height as i32 - phys_h).max(0);
    Placement {
        x: saved.x.clamp(area.x, max_x),
        y: saved.y.clamp(area.y, max_y),
        width,
        height,
        maximized: saved.maximized,
    }
}

fn centered_in(saved: &SavedWindowState, area: &WorkArea) -> Placement {
    let mut placed = clamp_to_area(saved, area);
    let scale = area.scale.max(0.1);
    let phys_w = (placed.width as f64 * scale).round() as i32;
    let phys_h = (placed.height as f64 * scale).round() as i32;
    placed.x = area.x + (area.width as i32 - phys_w) / 2;
    placed.y = area.y + (area.height as i32 - phys_h) / 2;
    placed
}

/// 根据保存状态与当前显示器工作区计算最终位置与尺寸。
///
/// 优先沿用保存位置（夹紧到该显示器工作区内）；若没有任何显示器仍能看到
/// 足够区域（如显示器被拔掉），则回退到主显示器居中。
fn resolve_placement(
    saved: &SavedWindowState,
    monitors: &[WorkArea],
    primary: Option<WorkArea>,
) -> Option<Placement> {
    let fallback = primary.or_else(|| monitors.first().copied())?;
    let monitor = monitors.iter().copied().find(|area| {
        let (w, h) = physical_size(saved, area.scale);
        let (ox, oy) = overlap(saved.x, saved.y, w, h, area);
        let need_w = ((MIN_VISIBLE_WIDTH * area.scale).round() as i32).min(w);
        let need_h = ((MIN_VISIBLE_HEIGHT * area.scale).round() as i32).min(h);
        ox >= need_w && oy >= need_h
    });
    Some(match monitor {
        Some(area) => clamp_to_area(saved, &area),
        None => centered_in(saved, &fallback),
    })
}

fn capture_normal<R: Runtime>(window: &WebviewWindow<R>) -> Option<SavedWindowState> {
    let pos = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    let scale = window.scale_factor().ok().filter(|value| *value > 0.05)?;
    let width = (size.width as f64 / scale).round().max(1.0) as u32;
    let height = (size.height as f64 / scale).round().max(1.0) as u32;
    Some(SavedWindowState {
        x: pos.x,
        y: pos.y,
        width,
        height,
        maximized: false,
    })
}

/// 启动（或轻量模式重建窗口）时恢复保存的几何状态，须在窗口显示前调用。
pub(crate) fn restore<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) else {
        return;
    };
    let saved = read_state();
    let Some(saved) = saved else {
        // 首次启动：居中显示，并记录初始普通尺寸作为后续保存基线。
        let _ = window.center();
        if let Some(state) = capture_normal(&window) {
            *LAST_STATE.lock().unwrap() = Some(state);
        }
        RESTORE_MAXIMIZED.store(false, Ordering::SeqCst);
        return;
    };

    let monitors: Vec<WorkArea> = window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(work_area_from_monitor)
        .collect();
    let primary = window
        .primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| work_area_from_monitor(&monitor));
    let Some(placement) = resolve_placement(&saved, &monitors, primary) else {
        return;
    };

    let _ = window.set_size(LogicalSize::new(placement.width, placement.height));
    let _ = window.set_position(PhysicalPosition::new(placement.x, placement.y));
    *LAST_STATE.lock().unwrap() = Some(SavedWindowState {
        x: placement.x,
        y: placement.y,
        width: placement.width,
        height: placement.height,
        maximized: placement.maximized,
    });
    RESTORE_MAXIMIZED.store(placement.maximized, Ordering::SeqCst);
}

/// 清除已保存的几何状态（窗口尚未重建时使用），随后恢复逻辑按首次启动居中。
fn clear_saved_state() {
    let _ = std::fs::remove_file(state_file_path());
    *LAST_STATE.lock().unwrap() = None;
    RESTORE_MAXIMIZED.store(false, Ordering::SeqCst);
}

/// 恢复默认窗口尺寸（1200×760）并在主显示器工作区居中，同时立即落盘。
///
/// 供托盘「恢复默认窗口」调用。窗口尚未创建（轻量模式）时清除保存状态，
/// 由后续重建流程按首次启动居中；显示器尺寸小于默认值时按工作区夹紧。
pub(crate) fn reset_to_default<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) else {
        clear_saved_state();
        return;
    };
    // 先退出最大化/最小化，否则设置普通几何会被系统忽略或随后被恢复覆盖。
    let _ = window.unmaximize();
    let _ = window.unminimize();

    let saved = SavedWindowState {
        x: 0,
        y: 0,
        width: DEFAULT_WIDTH,
        height: DEFAULT_HEIGHT,
        maximized: false,
    };
    let primary = window
        .primary_monitor()
        .ok()
        .flatten()
        .map(|monitor| work_area_from_monitor(&monitor))
        .or_else(|| {
            window
                .available_monitors()
                .unwrap_or_default()
                .first()
                .map(work_area_from_monitor)
        });

    match primary {
        Some(area) => {
            let placement = centered_in(&saved, &area);
            let _ = window.set_size(LogicalSize::new(placement.width, placement.height));
            let _ = window.set_position(PhysicalPosition::new(placement.x, placement.y));
            let state = SavedWindowState {
                x: placement.x,
                y: placement.y,
                width: placement.width,
                height: placement.height,
                maximized: false,
            };
            write_state(&state);
            *LAST_STATE.lock().unwrap() = Some(state);
        }
        None => {
            let _ = window.set_size(LogicalSize::new(DEFAULT_WIDTH, DEFAULT_HEIGHT));
            let _ = window.center();
            if let Some(state) = capture_normal(&window) {
                write_state(&state);
                *LAST_STATE.lock().unwrap() = Some(state);
            }
        }
    }
    RESTORE_MAXIMIZED.store(false, Ordering::SeqCst);
}

/// 窗口显示后应用恢复的最大化状态。
pub(crate) fn apply_pending_maximize<R: Runtime>(window: &WebviewWindow<R>) {
    if RESTORE_MAXIMIZED.swap(false, Ordering::SeqCst) {
        let _ = window.maximize();
    }
}

fn save_window<R: Runtime>(window: &WebviewWindow<R>) {
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let state = if maximized {
        // 最大化时窗口几何是铺满屏幕的尺寸，不能覆盖普通窗口的位置与尺寸。
        let Some(mut last) = LAST_STATE.lock().unwrap().clone() else {
            return;
        };
        last.maximized = true;
        last
    } else {
        let Some(mut state) = capture_normal(window) else {
            return;
        };
        state.maximized = false;
        state
    };
    write_state(&state);
    *LAST_STATE.lock().unwrap() = Some(state);
}

/// 立即保存当前窗口状态。
pub(crate) fn save_now<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW_LABEL) {
        save_window(&window);
    }
}

fn schedule_flush<R: Runtime>(app: AppHandle<R>) {
    let generation = SAVE_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(SAVE_DEBOUNCE_MS)).await;
        if SAVE_GENERATION.load(Ordering::SeqCst) == generation {
            save_now(&app);
        }
    });
}

/// 主窗口事件入口：移动/缩放防抖保存，关闭请求（隐藏到托盘）立即保存。
pub(crate) fn on_window_event<R: Runtime>(window: &Window<R>, event: &WindowEvent) {
    if window.label() != MAIN_WINDOW_LABEL {
        return;
    }
    match event {
        WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
            if window.is_minimized().unwrap_or(false) {
                return;
            }
            schedule_flush(window.app_handle().clone());
        }
        WindowEvent::CloseRequested { .. } => save_now(window.app_handle()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{
        centered_in, clamp_to_area, parse_state, resolve_placement, SavedWindowState, WorkArea,
    };

    fn area(x: i32, y: i32, width: u32, height: u32, scale: f64) -> WorkArea {
        WorkArea {
            x,
            y,
            width,
            height,
            scale,
        }
    }

    fn saved(x: i32, y: i32, width: u32, height: u32, maximized: bool) -> SavedWindowState {
        SavedWindowState {
            x,
            y,
            width,
            height,
            maximized,
        }
    }

    #[test]
    fn keeps_saved_rect_when_fully_visible() {
        let monitor = area(0, 0, 1920, 1040, 1.0);
        let placement =
            resolve_placement(&saved(120, 80, 1200, 760, false), &[monitor], Some(monitor))
                .expect("placement");
        assert_eq!((placement.x, placement.y), (120, 80));
        assert_eq!((placement.width, placement.height), (1200, 760));
    }

    #[test]
    fn centers_when_saved_position_is_offscreen() {
        let primary = area(0, 0, 1920, 1040, 1.0);
        let placement = resolve_placement(
            &saved(4200, 300, 1200, 760, false),
            &[primary],
            Some(primary),
        )
        .expect("placement");
        assert_eq!(placement.width, 1200);
        assert_eq!(placement.x, (1920 - 1200) / 2);
        assert_eq!(placement.y, (1040 - 760) / 2);
    }

    #[test]
    fn clamps_partially_visible_window_back_into_work_area() {
        let primary = area(0, 0, 1920, 1040, 1.0);
        let placement = resolve_placement(
            &saved(1500, 900, 1200, 760, false),
            &[primary],
            Some(primary),
        )
        .expect("placement");
        assert!(placement.x <= 720);
        assert!(placement.y <= 280);
        assert_eq!((placement.width, placement.height), (1200, 760));
    }

    #[test]
    fn clamps_oversized_window_to_current_monitor() {
        let primary = area(0, 0, 1366, 728, 1.0);
        let placement =
            resolve_placement(&saved(10, 10, 2400, 1600, false), &[primary], Some(primary))
                .expect("placement");
        assert_eq!((placement.width, placement.height), (1366, 728));
        assert_eq!((placement.x, placement.y), (0, 0));
    }

    #[test]
    fn raises_to_minimum_size_and_converts_by_scale_factor() {
        let monitor = area(0, 0, 2560, 1400, 1.25);
        let placement = resolve_placement(&saved(0, 0, 600, 400, false), &[monitor], Some(monitor))
            .expect("placement");
        assert_eq!((placement.width, placement.height), (990, 610));
        assert!(placement.x >= 0 && placement.x + (990.0 * 1.25) as i32 <= 2560);
        assert!(placement.y >= 0 && placement.y + (610.0 * 1.25) as i32 <= 1400);
    }

    #[test]
    fn picks_monitor_with_visible_overlap_on_multi_monitor_setup() {
        let left = area(-1920, 0, 1920, 1040, 1.0);
        let right = area(0, 0, 1920, 1040, 1.0);
        let placement = resolve_placement(
            &saved(-1400, 100, 1200, 760, true),
            &[left, right],
            Some(right),
        )
        .expect("placement");
        assert_eq!((placement.x, placement.y), (-1400, 100));
        assert!(placement.maximized);
    }

    #[test]
    fn centered_in_uses_work_area_origin() {
        let monitor = area(0, 40, 1920, 1000, 1.0);
        let placement = centered_in(&saved(9999, 9999, 1200, 760, false), &monitor);
        assert_eq!(placement.x, (1920 - 1200) / 2);
        assert_eq!(placement.y, 40 + (1000 - 760) / 2);
    }

    #[test]
    fn clamp_to_area_respects_negative_work_area_origin() {
        let monitor = area(-1920, 0, 1920, 1040, 1.0);
        let placement = clamp_to_area(&saved(-5000, 0, 1200, 760, false), &monitor);
        assert_eq!(placement.x, -1920);
    }

    #[test]
    fn default_reset_centers_default_size_and_clamps_to_small_monitor() {
        let monitor = area(0, 0, 1920, 1040, 1.0);
        let placement = centered_in(&saved(0, 0, 1200, 760, false), &monitor);
        assert_eq!((placement.width, placement.height), (1200, 760));
        assert_eq!((placement.x, placement.y), (360, 140));

        let small = area(0, 0, 1024, 728, 1.0);
        let placement = centered_in(&saved(0, 0, 1200, 760, false), &small);
        assert_eq!((placement.width, placement.height), (1024, 728));
        assert_eq!((placement.x, placement.y), (0, 0));
    }

    #[test]
    fn parse_state_rejects_empty_or_invalid_dimensions() {
        assert!(parse_state("not json").is_none());
        assert!(parse_state(r#"{"x":0,"y":0,"width":0,"height":760}"#).is_none());
        let parsed = parse_state(r#"{"x":10,"y":20,"width":1200,"height":760}"#).expect("state");
        assert_eq!(
            (parsed.x, parsed.y, parsed.width, parsed.height),
            (10, 20, 1200, 760)
        );
        assert!(!parsed.maximized);
    }
}

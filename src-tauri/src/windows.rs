//! The Rust process owns the timer; WebViews exist only while the UI is in use.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use tauri::{
    window::Monitor, AppHandle, LogicalSize, Manager, PhysicalPosition, PhysicalSize, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, Window, WindowEvent,
};

use crate::{
    db::DbState,
    settings::{self, Settings},
    timer::TimerController,
    tray::TrayState,
};

type ScreenPoint = PhysicalPosition<f64>;

fn widget_size(style: &str, scale_percent: u32) -> LogicalSize<f64> {
    match style {
        "progress-ring" | "progress-pie" => {
            let scale = f64::from(scale_percent) / 100.0;
            LogicalSize::new(96.0 * scale, 36.0 * scale)
        }
        _ => LogicalSize::new(196.0, 112.0),
    }
}

// The per-window acrylic accent does not follow the activation policy of the
// Windows 11 transient system backdrop. Use the same material at either focus.
#[cfg(target_os = "windows")]
fn acrylic_accent(hwnd: *mut std::ffi::c_void, enabled: bool) -> bool {
    use std::ffi::c_void;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};

    #[repr(C)]
    struct AccentPolicy {
        state: u32,
        flags: u32,
        gradient_color: u32,
        animation: u32,
    }
    #[repr(C)]
    struct AttributeData {
        attribute: u32,
        policy: *mut AccentPolicy,
        size: usize,
    }
    type Setter = unsafe extern "system" fn(*mut c_void, *mut AttributeData) -> i32;
    // SAFETY: user32 is already loaded by the live window. The dynamically
    // resolved setter receives stack-owned, C-layout data for a synchronous call.
    unsafe {
        let module = GetModuleHandleA(c"user32.dll".as_ptr().cast());
        if module.is_null() {
            return false;
        }
        let Some(proc) = GetProcAddress(module, c"SetWindowCompositionAttribute".as_ptr().cast())
        else {
            return false;
        };
        let set: Setter = std::mem::transmute(proc);
        let mut policy = AccentPolicy {
            state: if enabled { 4 } else { 0 }, // Acrylic blur-behind / disabled
            flags: 0,
            gradient_color: 0x01000000, // Acrylic needs nonzero alpha; CSS supplies the tint.
            animation: 0,
        };
        let mut data = AttributeData {
            attribute: 19, // WCA_ACCENT_POLICY
            policy: &mut policy,
            size: std::mem::size_of::<AccentPolicy>(),
        };
        set(hwnd, &mut data) != 0
    }
}

/// True means Windows accepted a material request.
pub fn apply_material(
    window: &WebviewWindow,
    theme_mode: &str,
    enabled: bool,
) -> Result<bool, String> {
    let theme = match theme_mode {
        "auto" => None,
        "light" => Some(tauri::Theme::Light),
        "dark" => Some(tauri::Theme::Dark),
        _ => return Err("window_invalid_theme_mode".into()),
    };
    #[cfg(target_os = "windows")]
    {
        use tauri::window::{Effect, EffectsBuilder};

        // Prevent native show/hide transitions from exposing an unblurred backdrop.
        // This controls window transitions; DWM still owns Acrylic composition.
        #[link(name = "dwmapi")]
        extern "system" {
            fn DwmSetWindowAttribute(
                hwnd: *mut std::ffi::c_void,
                attribute: u32,
                value: *const std::ffi::c_void,
                size: u32,
            ) -> i32;
        }
        let disabled: i32 = 1;
        let hwnd = window.hwnd().map_err(|e| e.to_string())?;
        // SAFETY: HWND comes from this live Tauri window; BOOL remains valid for
        // the synchronous call and has the required four-byte Windows layout.
        let result =
            unsafe { DwmSetWindowAttribute(hwnd.0, 3, (&disabled as *const i32).cast(), 4) };
        if result < 0 {
            log::warn!("[window] could not disable native transitions: {result:#x}");
        }

        window.set_theme(theme).map_err(|e| e.to_string())?;
        if !acrylic_accent(hwnd.0, enabled) && enabled {
            log::warn!("[window] acrylic accent unavailable; using system Acrylic");
            window
                .set_effects(EffectsBuilder::new().effect(Effect::Acrylic).build())
                .map_err(|e| e.to_string())?;
        } else if !enabled {
            window.set_effects(None).map_err(|e| e.to_string())?;
        }
        Ok(enabled)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (window, theme, enabled);
        Ok(false)
    }
}

pub struct WindowState {
    // Only blocking workers acquire this lock. The event loop must remain free
    // to service the native window operations those workers are waiting for.
    lifecycle: Mutex<Lifecycle>,
    background: AtomicBool,
    initializing: AtomicBool,
    widget_active: AtomicBool,
    relocating: AtomicBool,
    startup_handled: AtomicBool,
}

#[derive(Default)]
struct Lifecycle {
    destroying: bool,
    // A pending show can come from a screen-specific action or an ordinary open.
    deferred_show: Option<Option<ScreenPoint>>,
    first_show_source: Option<ScreenPoint>,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            lifecycle: Mutex::new(Lifecycle::default()),
            background: AtomicBool::new(false),
            initializing: AtomicBool::new(true),
            widget_active: AtomicBool::new(false),
            relocating: AtomicBool::new(false),
            startup_handled: AtomicBool::new(false),
        }
    }
}

impl WindowState {
    fn with_lifecycle<T>(
        &self,
        action: impl FnOnce(&mut Lifecycle) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut lifecycle = self.lifecycle.lock().map_err(|e| e.to_string())?;
        action(&mut lifecycle)
    }
}

impl Lifecycle {
    fn defer_show_until_destroyed(&mut self, source: Option<ScreenPoint>) -> bool {
        if self.destroying && (source.is_some() || self.deferred_show.is_none()) {
            self.deferred_show = Some(source);
        }
        self.destroying
    }

    fn finish_destroy(&mut self) -> Option<Option<ScreenPoint>> {
        self.destroying = false;
        self.deferred_show.take()
    }
}

fn load_settings(app: &AppHandle) -> Result<Settings, String> {
    let db = app.state::<DbState>();
    let conn = db.lock().map_err(|e| e.to_string())?;
    settings::load(&conn).map_err(|e| e.to_string())
}

fn tray_available(app: &AppHandle) -> bool {
    app.try_state::<Arc<TrayState>>()
        .is_some_and(|state| state.available.load(Ordering::Acquire))
}

/// Serialize lifecycle work on blocking workers, never inside event handlers.
/// Tauri dispatches native operations to its event loop itself. In particular,
/// WebView2 creation from a Windows event handler can deadlock (WRY #583).
fn queue_lifecycle(
    app: &AppHandle,
    action: impl FnOnce(&AppHandle, &mut Lifecycle) -> Result<(), String> + Send + 'static,
) {
    let handle = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = handle.state::<WindowState>();
        if let Err(e) = state.with_lifecycle(|lifecycle| action(&handle, lifecycle)) {
            log::error!("[window] lifecycle action failed: {e}");
        }
    });
}

pub(crate) fn request_show(app: &AppHandle, source: Option<ScreenPoint>) {
    queue_lifecycle(app, move |handle, lifecycle| {
        show_main(handle, lifecycle, source)
    });
}

pub(crate) fn toggle_from_tray(app: &AppHandle, source: ScreenPoint) {
    queue_lifecycle(app, move |handle, lifecycle| {
        let source = Some(source);
        if lifecycle.defer_show_until_destroyed(source) {
            return Ok(());
        }
        if handle.get_webview_window("widget").is_some() {
            return show_main(handle, lifecycle, source);
        }
        let visible = handle.get_webview_window("main").is_some_and(|window| {
            window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
        });
        if visible {
            enter_background(handle, lifecycle)
        } else {
            show_main(handle, lifecycle, source)
        }
    });
}

/// Build and position the desktop widget window. Caller must hold the lifecycle lock.
fn build_widget_window(
    app: &AppHandle,
    main: &WebviewWindow,
    settings: &Settings,
) -> Result<(), String> {
    if app.get_webview_window("widget").is_some() {
        return Ok(());
    }
    let fallback_monitor = main.current_monitor().map_err(|e| e.to_string())?;
    let main_position = main.outer_position().map_err(|e| e.to_string())?;
    let main_width = main.outer_size().map_err(|e| e.to_string())?.width;
    let logical_size = widget_size(&settings.widget_style, settings.widget_scale);

    let builder = WebviewWindowBuilder::new(app, "widget", WebviewUrl::default())
        .title("小番茄")
        .inner_size(logical_size.width, logical_size.height)
        .visible(false)
        .focused(false)
        .decorations(false)
        .shadow(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true);
    #[cfg(not(target_os = "macos"))]
    let builder = builder
        .transparent(true)
        .background_color(tauri::window::Color(0, 0, 0, 0));
    let widget = builder.build().map_err(|e| e.to_string())?;

    // Prefer the saved widget position if its monitor is still connected.
    let saved_placement = settings
        .widget_x
        .zip(settings.widget_y)
        .and_then(|(wx, wy)| {
            let pos = PhysicalPosition::new(wx, wy);
            app.available_monitors().ok()?.into_iter().find_map(|mon| {
                let phys_size = logical_size.to_physical::<u32>(mon.scale_factor());
                if overlaps_monitor(pos, phys_size, &mon) {
                    Some((mon, pos, phys_size))
                } else {
                    None
                }
            })
        });

    if let Some((monitor, position, size)) = saved_placement {
        if let Err(error) = place_widget(&widget, &monitor, position, size) {
            discard_widget(app);
            return Err(error);
        }
    } else if let Some(monitor) = fallback_monitor {
        let size = logical_size.to_physical::<u32>(monitor.scale_factor());
        let position = PhysicalPosition::new(
            main_position
                .x
                .saturating_add_unsigned(main_width.saturating_sub(size.width)),
            main_position.y,
        );
        // Apply physical coordinates while hidden to preserve logical size at mixed DPI.
        if let Err(error) = place_widget(&widget, &monitor, position, size) {
            discard_widget(app);
            return Err(error);
        }
    }
    Ok(())
}

/// Create a dedicated WebView while preserving the main window's geometry and visibility.
pub fn open_widget(main: &WebviewWindow) -> Result<(), String> {
    let app = main.app_handle();
    let state = app.state::<WindowState>();
    state.with_lifecycle(|_| {
        if state.background.load(Ordering::Acquire) || state.initializing.load(Ordering::Acquire) {
            return Err("main window is unavailable".into());
        }
        let visible = main.is_visible().map_err(|e| e.to_string())?;
        if app.get_webview_window("widget").is_some() {
            return Ok(());
        }
        if !visible || main.is_minimized().map_err(|e| e.to_string())? {
            return Err("main window is not visible".into());
        }
        let settings = load_settings(app)?;
        build_widget_window(app, main, &settings)
    })
}

fn place_widget(
    widget: &WebviewWindow,
    monitor: &Monitor,
    preferred: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) -> Result<(), String> {
    let work = monitor.work_area();
    let position = clamp_to_work_area(preferred, size, work.position, work.size);
    widget
        .set_position(position)
        .and_then(|()| widget.set_size(size))
        .map_err(|e| e.to_string())
}

/// Called from a settings worker after releasing the database lock.
pub fn sync_widget_size(app: &AppHandle) -> Result<(), String> {
    app.state::<WindowState>().with_lifecycle(|_| {
        let Some(widget) = app.get_webview_window("widget") else {
            return Ok(());
        };
        let settings = load_settings(app)?;
        let size = widget_size(&settings.widget_style, settings.widget_scale);
        if let Some(monitor) = widget.current_monitor().map_err(|e| e.to_string())? {
            let size = size.to_physical(monitor.scale_factor());
            if widget.inner_size().map_err(|e| e.to_string())? == size {
                return Ok(());
            }
            let position = widget.outer_position().map_err(|e| e.to_string())?;
            place_widget(&widget, &monitor, position, size)
        } else {
            widget.set_size(size).map_err(|e| e.to_string())
        }
    })
}

/// The widget page signals readiness after it has rendered its first timer state.
pub fn widget_ready(widget: &WebviewWindow) -> Result<(), String> {
    let app = widget.app_handle();
    let state = app.state::<WindowState>();
    state.with_lifecycle(|_| {
        // Query the invoking window itself so an old ready request cannot open
        // or hide anything after the widget label has been reused.
        widget.inner_size().map_err(|e| e.to_string())?;
        if state.background.load(Ordering::Acquire) {
            return Err("main window is unavailable".into());
        }
        if state.widget_active.load(Ordering::Acquire) {
            return Ok(());
        }

        let main = app
            .get_webview_window("main")
            .ok_or("main window missing")?;
        let activate = || -> Result<(), String> {
            if !main.is_visible().map_err(|e| e.to_string())?
                || main.is_minimized().map_err(|e| e.to_string())?
            {
                return Err("main window is not visible".into());
            }
            widget.show().map_err(|e| e.to_string())?;
            #[cfg(target_os = "windows")]
            if !widget.is_visible().map_err(|e| e.to_string())? {
                return Err("widget window could not be shown".into());
            }
            state.widget_active.store(true, Ordering::Release);
            main.hide().map_err(|e| e.to_string())?;
            #[cfg(target_os = "windows")]
            if main.is_visible().map_err(|e| e.to_string())? {
                return Err("main window could not be hidden".into());
            }
            Ok(())
        };
        if let Err(error) = activate() {
            if state.widget_active.swap(false, Ordering::AcqRel) {
                if let Err(error) = main.show() {
                    log::error!(
                        "[window] could not restore main after failed widget activation: {error}"
                    );
                }
            }
            discard_widget(app);
            return Err(error);
        }
        Ok(())
    })
}

pub fn restore_main(widget: &WebviewWindow, click_point: Option<[f64; 2]>) -> Result<(), String> {
    let app = widget.app_handle();
    let state = app.state::<WindowState>();
    let source = click_point
        .and_then(|[x, y]| {
            let origin = widget.inner_position().ok()?;
            let scale = widget.scale_factor().ok()?;
            Some(ScreenPoint::new(
                f64::from(origin.x) + x * scale,
                f64::from(origin.y) + y * scale,
            ))
        })
        .or_else(|| window_screen_point(widget));
    state.with_lifecycle(|lifecycle| {
        if widget.inner_size().is_ok() {
            show_main(app, lifecycle, source)?;
        }
        Ok(())
    })
}

fn destroy_widget(app: &AppHandle) -> Result<(), String> {
    let Some(widget) = app.get_webview_window("widget") else {
        return Ok(());
    };
    let (tx, rx) = mpsc::channel();
    widget.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            let _ = tx.send(());
        }
    });
    widget.destroy().map_err(|e| e.to_string())?;
    // Await removal of the old label on this worker before another open can reuse it.
    rx.recv_timeout(Duration::from_secs(2))
        .map_err(|error| format!("widget destruction did not finish: {error}"))?;
    Ok(())
}

fn discard_widget(app: &AppHandle) {
    if let Err(error) = destroy_widget(app) {
        log::error!("[window] could not discard widget: {error}");
    }
}

fn monitor_center(monitor: Monitor) -> ScreenPoint {
    let position = monitor.position();
    let size = monitor.size();
    ScreenPoint::new(
        f64::from(position.x) + f64::from(size.width) / 2.0,
        f64::from(position.y) + f64::from(size.height) / 2.0,
    )
}

pub(crate) fn window_screen_point(window: &WebviewWindow) -> Option<ScreenPoint> {
    window.current_monitor().ok().flatten().map(monitor_center)
}

fn clamp_to_work_area(
    preferred: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    origin: PhysicalPosition<i32>,
    available: PhysicalSize<u32>,
) -> PhysicalPosition<i32> {
    PhysicalPosition::new(
        preferred.x.clamp(
            origin.x,
            origin
                .x
                .saturating_add_unsigned(available.width.saturating_sub(size.width)),
        ),
        preferred.y.clamp(
            origin.y,
            origin
                .y
                .saturating_add_unsigned(available.height.saturating_sub(size.height)),
        ),
    )
}

fn centered_in_work_area(monitor: &Monitor, size: PhysicalSize<u32>) -> PhysicalPosition<i32> {
    let work = monitor.work_area();
    PhysicalPosition::new(
        work.position
            .x
            .saturating_add_unsigned(work.size.width.saturating_sub(size.width) / 2),
        work.position
            .y
            .saturating_add_unsigned(work.size.height.saturating_sub(size.height) / 2),
    )
}

fn overlaps_monitor(
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    monitor: &Monitor,
) -> bool {
    let native = monitor.position();
    let extent = monitor.size();
    position.x < native.x.saturating_add_unsigned(extent.width)
        && position.x.saturating_add_unsigned(size.width) > native.x
        && position.y < native.y.saturating_add_unsigned(extent.height)
        && position.y.saturating_add_unsigned(size.height) > native.y
}

fn main_destination(window: &WebviewWindow, source: ScreenPoint) -> tauri::Result<Option<Monitor>> {
    let current = window.current_monitor()?;
    let target = match window
        .monitor_from_point(source.x, source.y)?
        .or_else(|| current.clone())
    {
        Some(monitor) => Some(monitor),
        None => window.primary_monitor()?,
    };
    let Some(target) = target else {
        return Ok(None);
    };
    let already_there = current.is_some_and(|monitor| monitor.position() == target.position())
        && (window.is_minimized()?
            || overlaps_monitor(window.outer_position()?, window.outer_size()?, &target));
    Ok((!already_there).then_some(target))
}

#[cfg(target_os = "windows")]
fn position_minimized_main(window: &WebviewWindow, target: &Monitor) -> Result<(), String> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, SetWindowPlacement, WINDOWPLACEMENT,
    };

    let hwnd = window.hwnd().map_err(|e| e.to_string())?;
    let mut placement = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    // SAFETY: hwnd is the window owned by this lifecycle and placement has the Win32 layout.
    unsafe { GetWindowPlacement(hwnd, &mut placement) }.map_err(|e| e.to_string())?;
    let normal = placement.rcNormalPosition;
    let current_size = PhysicalSize::new(
        normal.right.abs_diff(normal.left),
        normal.bottom.abs_diff(normal.top),
    );
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let size = fit_to_work_area(current_size.to_logical::<f64>(scale), target);
    let center = centered_in_work_area(target, size);
    // The main window uses workspace coordinates for placement. Keep the
    // minimized show command so Windows restores directly on the destination.
    let work = target.work_area().position;
    let screen = target.position();
    let x = center.x - (work.x - screen.x);
    let y = center.y - (work.y - screen.y);
    placement.rcNormalPosition = RECT {
        left: x,
        top: y,
        right: x.saturating_add_unsigned(size.width),
        bottom: y.saturating_add_unsigned(size.height),
    };
    // SAFETY: same live HWND and properly initialized placement returned by Win32 above.
    unsafe { SetWindowPlacement(hwnd, &placement) }.map_err(|e| e.to_string())
}

fn fit_to_work_area(size: LogicalSize<f64>, target: &Monitor) -> PhysicalSize<u32> {
    let size = size.to_physical::<u32>(target.scale_factor());
    let available = target.work_area().size;
    PhysicalSize::new(
        size.width.min(available.width),
        size.height.min(available.height),
    )
}

fn center_main(window: &WebviewWindow, target: &Monitor) -> Result<(), String> {
    let outer = window.outer_size().map_err(|e| e.to_string())?;
    let inner = window.inner_size().map_err(|e| e.to_string())?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let insets = PhysicalSize::new(
        outer.width.saturating_sub(inner.width),
        outer.height.saturating_sub(inner.height),
    )
    .to_logical::<f64>(scale)
    .to_physical::<u32>(target.scale_factor());
    let outer = fit_to_work_area(outer.to_logical::<f64>(scale), target);
    let size = PhysicalSize::new(
        outer.width.saturating_sub(insets.width).max(1),
        outer.height.saturating_sub(insets.height).max(1),
    );
    window
        .set_position(centered_in_work_area(target, outer))
        .and_then(|()| window.set_size(size))
        .map_err(|e| e.to_string())
}

fn relocate_main(window: &WebviewWindow, target: &Monitor) -> Result<(), String> {
    if window.is_minimized().map_err(|e| e.to_string())? {
        #[cfg(target_os = "windows")]
        return position_minimized_main(window, target);
        #[cfg(not(target_os = "windows"))]
        window.unminimize().map_err(|e| e.to_string())?;
    }
    if window.is_fullscreen().map_err(|e| e.to_string())? {
        window.set_fullscreen(false).map_err(|e| e.to_string())?;
    }
    if window.is_maximized().map_err(|e| e.to_string())? {
        window.unmaximize().map_err(|e| e.to_string())?;
    }
    center_main(window, target)
}

pub fn show_aux(window: &WebviewWindow, screen: Option<[f64; 2]>) -> Result<(), String> {
    let target = match screen {
        Some([x, y]) => main_destination(window, ScreenPoint::new(x, y)).map_err(|e| e.to_string())?,
        None => None,
    };
    reveal_main(window, target).map(|_| ())
}

fn reveal_main(window: &WebviewWindow, target: Option<Monitor>) -> Result<bool, String> {
    let (fullscreen, maximized) = if target.is_some() {
        (
            window.is_fullscreen().unwrap_or(false),
            window.is_maximized().unwrap_or(false),
        )
    } else {
        (false, false)
    };
    let moved = target.is_some_and(|target| match relocate_main(window, &target) {
        Ok(()) => true,
        Err(error) => {
            log::warn!("[window] could not move main to the requested monitor: {error}");
            false
        }
    });

    window.show().map_err(|e| e.to_string())?;
    window.unminimize().map_err(|e| e.to_string())?;
    if maximized {
        window.maximize().map_err(|e| e.to_string())?;
    }
    if fullscreen {
        window.set_fullscreen(true).map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "windows")]
    if !window.is_visible().map_err(|e| e.to_string())? {
        return Err("main window could not be shown".into());
    }
    window.set_focus().map_err(|e| e.to_string())?;
    Ok(moved)
}

/// Called only by a blocking worker holding the lifecycle lock. A newly built
/// window stays hidden until its page applies its theme and calls
/// window_set_visibility(true). No database lock spans any window operations.
fn show_main(
    app: &AppHandle,
    lifecycle: &mut Lifecycle,
    source: Option<ScreenPoint>,
) -> Result<(), String> {
    let state = app.state::<WindowState>();
    if lifecycle.defer_show_until_destroyed(source) {
        return Ok(());
    }
    if let Some(window) = app.get_webview_window("main") {
        if state.initializing.load(Ordering::Acquire) {
            if source.is_some() {
                lifecycle.first_show_source = source;
            }
            return Ok(());
        }
        let pending_source = lifecycle.first_show_source.take();
        let moved = if let Some(source) = source.or(pending_source) {
            // Run the spatial changes and show in one event-loop turn. Native
            // restore/unmaximize calls can touch visibility during a move.
            let (tx, rx) = mpsc::sync_channel(1);
            let window = window.clone();
            state.relocating.store(true, Ordering::Release);
            let result = app
                .run_on_main_thread(move || {
                    let target = main_destination(&window, source).unwrap_or_else(|error| {
                        log::warn!("[window] could not locate main destination: {error}");
                        None
                    });
                    let _ = tx.send(reveal_main(&window, target));
                })
                .map_err(|e| e.to_string())
                .and_then(|()| rx.recv().map_err(|e| e.to_string()))
                .and_then(|result| result);
            state.relocating.store(false, Ordering::Release);
            result?
        } else {
            reveal_main(&window, None)?
        };
        state.background.store(false, Ordering::Release);
        state.widget_active.store(false, Ordering::Release);
        if moved
            && matches!(window.is_maximized(), Ok(false))
            && matches!(window.is_fullscreen(), Ok(false))
        {
            if let Ok(size) = window.inner_size() {
                save_main_size_and_position(app, size, window.outer_position().ok());
            }
        }
        return destroy_widget(app);
    }

    let settings = load_settings(app)?;
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|config| config.label == "main")
        .ok_or("main window configuration missing")?;
    state.initializing.store(true, Ordering::Release);
    log::info!("[window] rebuilding main on blocking worker");
    let window = WebviewWindowBuilder::from_config(app, config)
        .map_err(|e| e.to_string())?
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?;
    configure_main(&window, &settings);
    lifecycle.first_show_source = source;
    log::info!("[window] rebuilt main (waiting for theme)");
    Ok(())
}

/// Runs on a blocking worker, never the event loop.
pub fn set_visibility(app: &AppHandle, visible: bool) -> Result<(), String> {
    let state = app.state::<WindowState>();
    state.with_lifecycle(|lifecycle| {
        if visible {
            // The page has applied its theme and is ready to appear.
            state.initializing.store(false, Ordering::Release);
            let is_initial_launch = !state.startup_handled.swap(true, Ordering::AcqRel);
            if is_initial_launch {
                if let Ok(settings) = load_settings(app) {
                    if settings.start_mode == "tray" && tray_available(app) {
                        return enter_background(app, lifecycle);
                    }
                    let widget_supported = settings.widget_style != "clock"
                        || settings.timer_style != settings::TimerStyle::Hourglass;
                    if settings.start_mode == "widget" && widget_supported {
                        if let Some(main) = app.get_webview_window("main") {
                            if build_widget_window(app, &main, &settings).is_ok() {
                                return Ok(());
                            }
                        }
                    }
                }
            }
            if state.widget_active.load(Ordering::Acquire) {
                Ok(())
            } else {
                show_main(app, lifecycle, None)
            }
        } else {
            load_settings(app).and_then(|settings| {
                if settings.min_to_tray && tray_available(app) {
                    enter_background(app, lifecycle)
                } else if let Some(window) = app.get_webview_window("main") {
                    if state.widget_active.load(Ordering::Acquire) {
                        show_main(app, lifecycle, None)?;
                    } else {
                        destroy_widget(app)?;
                    }
                    window.minimize().map_err(|e| e.to_string())
                } else {
                    Ok(())
                }
            })
        }
    })
}

fn enter_background(app: &AppHandle, lifecycle: &mut Lifecycle) -> Result<(), String> {
    if !tray_available(app) {
        return Err("system tray is unavailable".into());
    }
    let state = app.state::<WindowState>();
    // Repeated close/minimize requests must not overwrite an in-flight main
    // destruction after Tauri has already removed its old window handle.
    if lifecycle.destroying {
        return Ok(());
    }
    // Set this BEFORE destroying the last window. Explicit app.exit still wins.
    state.background.store(true, Ordering::Release);
    state.initializing.store(true, Ordering::Release);
    state.widget_active.store(false, Ordering::Release);
    lifecycle.destroying = app.get_webview_window("main").is_some();
    lifecycle.first_show_source = None;
    let mut failure = destroy_widget(app).err();
    for (label, window) in app.webview_windows() {
        if label == "widget" {
            continue;
        }
        if let Err(e) = window.destroy() {
            log::error!("[window] failed to destroy {}: {e}", window.label());
            failure = Some(e.to_string());
        }
    }
    log::info!("[window] entered Rust-only background");
    failure.map_or(Ok(()), Err)
}

pub fn configure_main(window: &WebviewWindow, settings: &Settings) {
    // The config sets decorations:true so macOS renders the window correctly
    // (decorations:false prevents event processing on macOS). On every other
    // platform, restore the decorations-free window immediately; the window is
    // still hidden at this point so there is no visible flash.
    #[cfg(not(target_os = "macos"))]
    let _ = window.set_decorations(false);

    // Enable macOS window tiling/arrangement.
    //
    // Two things are required for the full native experience:
    //
    // 1. NSWindowCollectionBehaviorManaged on the NSWindow — enables the
    //    tiling popup on the green traffic-light button AND tells macOS
    //    this window participates in Spaces / tiling.
    //
    // 2. NSApplication.setWindowsMenu: — registers the "Window" menu from
    //    the menu bar as the official windows menu. macOS then dynamically
    //    injects the standard window-management items (Fill, Center,
    //    Move & Resize with Halves/Quarters/Arrange, Full Screen Tile,
    //    Bring All to Front, etc.) when the menu is opened. Tauri may or
    //    may not wire this up, so we do it explicitly here.
    #[cfg(target_os = "macos")]
    {
        use objc2::msg_send;
        use objc2::runtime::{AnyClass, AnyObject};
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};

        if let Ok(handle) = window.window_handle() {
            if let RawWindowHandle::AppKit(h) = handle.as_raw() {
                let ns_view = h.ns_view.as_ptr() as *mut AnyObject;
                // SAFETY: ns_view is a valid NSView* supplied by Tauri/WRY.
                let ns_window: *mut AnyObject = unsafe { msg_send![ns_view, window] };

                // NSWindowCollectionBehaviorManaged        = 1 << 2  (tiling)
                // NSWindowCollectionBehaviorFullScreenPrimary = 1 << 10 (full-screen)
                let behavior: u64 = (1 << 2) | (1 << 10);
                unsafe {
                    let _: () = msg_send![ns_window, setCollectionBehavior: behavior];
                }

                // Walk the main menu bar looking for the "Window" menu and
                // register it with NSApplication. This causes macOS to
                // auto-populate it with all standard window-management items.
                unsafe {
                    let ns_app_class = AnyClass::get(
                        std::ffi::CStr::from_bytes_with_nul_unchecked(b"NSApplication\0"),
                    );
                    if let Some(cls) = ns_app_class {
                        let ns_app: *mut AnyObject = msg_send![cls, sharedApplication];
                        let main_menu: *mut AnyObject = msg_send![ns_app, mainMenu];
                        if !main_menu.is_null() {
                            let count: isize = msg_send![main_menu, numberOfItems];
                            for i in 0..count {
                                let item: *mut AnyObject = msg_send![main_menu, itemAtIndex: i];
                                let submenu: *mut AnyObject = msg_send![item, submenu];
                                if submenu.is_null() {
                                    continue;
                                }
                                let title: *mut AnyObject = msg_send![item, title];
                                let utf8: *const std::ffi::c_char = msg_send![title, UTF8String];
                                if utf8.is_null() {
                                    continue;
                                }
                                let s = std::ffi::CStr::from_ptr(utf8).to_str().unwrap_or("");
                                if s == "Window" {
                                    let _: () = msg_send![
                                    ns_app,
                                    setWindowsMenu: submenu
                                        ];
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let app = window.app_handle();
    let is_break = app
        .try_state::<TimerController>()
        .is_some_and(|timer| timer.get_snapshot().round_type != "work");
    let _ = window
        .set_always_on_top(settings.always_on_top && !(settings.break_always_on_top && is_break));

    if let (Some(wx), Some(wy), Some(ww), Some(wh)) = (
        settings.window_x,
        settings.window_y,
        settings.window_width,
        settings.window_height,
    ) {
        let position = PhysicalPosition::new(wx, wy);
        let size = PhysicalSize::new(ww, wh);
        let on_screen = app
            .available_monitors()
            .unwrap_or_default()
            .iter()
            .any(|monitor| overlaps_monitor(position, size, monitor));
        if on_screen {
            let _ = window.set_position(position);
            let _ = window.set_size(size);
        }
    }
}

fn save_main_size_and_position(
    app: &AppHandle,
    size: PhysicalSize<u32>,
    position: Option<PhysicalPosition<i32>>,
) {
    if let Some(db) = app.try_state::<DbState>() {
        if let Ok(conn) = db.lock() {
            let _ = settings::save_setting(&conn, "window_width", &size.width.to_string());
            let _ = settings::save_setting(&conn, "window_height", &size.height.to_string());
            if let Some(pos) = position {
                let _ = settings::save_setting(&conn, "window_x", &pos.x.to_string());
                let _ = settings::save_setting(&conn, "window_y", &pos.y.to_string());
            }
        }
    }
}

/// Global label routing also covers windows created after setup.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    let app = window.app_handle();
    let Some(state) = app.try_state::<WindowState>() else {
        return;
    };
    if window.label() == "widget" {
        match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let widget = window.clone();
                let source = widget.current_monitor().ok().flatten().map(monitor_center);
                queue_lifecycle(app, move |app, lifecycle| {
                    if widget.inner_size().is_ok() {
                        show_main(app, lifecycle, source)?;
                    }
                    Ok(())
                });
            }
            WindowEvent::Moved(pos) => {
                if !state.widget_active.load(Ordering::Acquire) {
                    return;
                }
                if let Some(db) = app.try_state::<DbState>() {
                    if let Ok(conn) = db.lock() {
                        let _ = settings::save_setting(&conn, "widget_x", &pos.x.to_string());
                        let _ = settings::save_setting(&conn, "widget_y", &pos.y.to_string());
                    }
                }
            }
            WindowEvent::Destroyed => {
                queue_lifecycle(app, |app, lifecycle| {
                    if app
                        .state::<WindowState>()
                        .widget_active
                        .load(Ordering::Acquire)
                        && app.get_webview_window("widget").is_none()
                    {
                        show_main(app, lifecycle, None)?;
                    }
                    Ok(())
                });
            }
            _ => {}
        }
        return;
    }
    if window.label() != "main" {
        return;
    }
    match event {
        WindowEvent::Destroyed => {
            // Never take the lifecycle lock in a callback: the worker holding
            // it may be waiting for this event loop. Serialize completion with
            // show requests so none can miss the deferred reopen flag.
            queue_lifecycle(app, |app, lifecycle| {
                // Fence runtime/manager cleanup of the old "main" label before
                // allowing a worker to attach its replacement. This callback
                // only acknowledges the fence; it does no lifecycle work.
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                app.run_on_main_thread(move || {
                    let _ = tx.send(());
                })
                .map_err(|e| e.to_string())?;
                rx.recv().map_err(|e| e.to_string())?;
                if let Some(source) = lifecycle.finish_destroy() {
                    show_main(app, lifecycle, source)?;
                }
                Ok(())
            });
        }
        WindowEvent::CloseRequested { api, .. } => {
            let to_tray = load_settings(app)
                .map(|settings| settings.min_to_tray_on_close)
                .unwrap_or(false)
                && tray_available(app);
            api.prevent_close();
            if to_tray {
                queue_lifecycle(app, enter_background);
            } else {
                // A normal close exits even when secondary windows are open.
                app.exit(0);
            }
        }
        WindowEvent::Moved(pos) => {
            if state.background.load(Ordering::Acquire)
                || state.initializing.load(Ordering::Acquire)
                || state.widget_active.load(Ordering::Acquire)
                || state.relocating.load(Ordering::Acquire)
                || window.is_minimized().unwrap_or(false)
            {
                return;
            }
            if let Some(db) = app.try_state::<DbState>() {
                if let Ok(conn) = db.lock() {
                    let _ = settings::save_setting(&conn, "window_x", &pos.x.to_string());
                    let _ = settings::save_setting(&conn, "window_y", &pos.y.to_string());
                }
            }
        }
        WindowEvent::Resized(size) => {
            if state.background.load(Ordering::Acquire)
                || state.initializing.load(Ordering::Acquire)
                || state.widget_active.load(Ordering::Acquire)
                || state.relocating.load(Ordering::Acquire)
            {
                return;
            }
            if window.is_minimized().unwrap_or(false) {
                if load_settings(app).is_ok_and(|settings| settings.min_to_tray)
                    && tray_available(app)
                {
                    queue_lifecycle(app, enter_background);
                }
                return;
            }
            // Fetch position before taking the DB lock: outer_position can
            // block on the event loop when requested from another thread.
            save_main_size_and_position(app, *size, window.outer_position().ok());
        }
        _ => {}
    }
}

fn should_prevent_exit(background: bool, code: Option<i32>) -> bool {
    background && code.is_none()
}

pub fn prevent_exit(app: &AppHandle, code: Option<i32>) -> bool {
    let background = app
        .try_state::<WindowState>()
        .is_some_and(|state| state.background.load(Ordering::Acquire));
    should_prevent_exit(background, code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};

    #[test]
    fn concurrent_show_requests_serialize_window_creation() {
        let state = Arc::new(WindowState::default());
        let exists = Arc::new(AtomicBool::new(false));
        let builds = Arc::new(AtomicUsize::new(0));
        let start = Arc::new(Barrier::new(8));
        let mut workers = Vec::new();
        for _ in 0..8 {
            let (state, exists, builds, start) = (
                Arc::clone(&state),
                Arc::clone(&exists),
                Arc::clone(&builds),
                Arc::clone(&start),
            );
            workers.push(std::thread::spawn(move || {
                start.wait();
                state
                    .with_lifecycle(|_| {
                        if !exists.load(Ordering::Acquire) {
                            builds.fetch_add(1, Ordering::AcqRel);
                            std::thread::yield_now();
                            exists.store(true, Ordering::Release);
                        }
                        Ok(())
                    })
                    .unwrap();
            }));
        }
        for worker in workers {
            worker.join().unwrap();
        }
        assert_eq!(builds.load(Ordering::Acquire), 1);
    }

    #[test]
    fn concurrent_show_and_destroy_completion_never_lose_reopen() {
        for _ in 0..32 {
            let state = Arc::new(WindowState::default());
            state.lifecycle.lock().unwrap().destroying = true;
            let reopens = Arc::new(AtomicUsize::new(0));
            let start = Arc::new(Barrier::new(2));
            let mut workers = Vec::new();
            for complete_destroy in [false, true] {
                let (state, reopens, start) =
                    (Arc::clone(&state), Arc::clone(&reopens), Arc::clone(&start));
                workers.push(std::thread::spawn(move || {
                    start.wait();
                    state
                        .with_lifecycle(|lifecycle| {
                            let reopen = if complete_destroy {
                                lifecycle.finish_destroy().is_some()
                            } else {
                                !lifecycle.defer_show_until_destroyed(None)
                            };
                            if reopen {
                                reopens.fetch_add(1, Ordering::AcqRel);
                            }
                            Ok(())
                        })
                        .unwrap();
                }));
            }
            for worker in workers {
                worker.join().unwrap();
            }
            assert_eq!(reopens.load(Ordering::Acquire), 1);
            let lifecycle = state.lifecycle.lock().unwrap();
            assert!(!lifecycle.destroying);
            assert!(lifecycle.deferred_show.is_none());
        }
    }

    #[test]
    fn show_during_destruction_is_replayed_once_after_destroyed() {
        let mut lifecycle = Lifecycle::default();
        let left = ScreenPoint::new(-900.0, 200.0);
        let right = ScreenPoint::new(2600.0, 450.0);
        assert!(!lifecycle.defer_show_until_destroyed(None));
        lifecycle.destroying = true;
        assert!(lifecycle.defer_show_until_destroyed(Some(left)));
        assert!(lifecycle.defer_show_until_destroyed(Some(right)));
        assert!(lifecycle.defer_show_until_destroyed(None));
        assert_eq!(lifecycle.finish_destroy(), Some(Some(right)));
        assert_eq!(lifecycle.finish_destroy(), None);
        assert!(!lifecycle.defer_show_until_destroyed(None));
    }

    #[test]
    fn widget_style_sizes_scale_with_the_destination_monitor() {
        assert_eq!(
            widget_size("clock", 200).to_physical::<u32>(1.5),
            (294, 168).into()
        );
        for style in ["progress-ring", "progress-pie"] {
            assert_eq!(widget_size(style, 150), LogicalSize::new(144.0, 54.0));
            assert_eq!(widget_size(style, 200).to_physical::<u32>(1.5), (288, 108).into());
        }
    }

    #[test]
    fn widget_expansion_stays_inside_the_negative_origin_work_area() {
        let position = clamp_to_work_area(
            (-144, -54).into(),
            (294, 168).into(),
            (-1920, -1100).into(),
            (1920, 1100).into(),
        );
        assert_eq!(position, (-294, -168).into());
    }

    #[test]
    fn last_window_exit_is_prevented_only_in_background() {
        assert!(should_prevent_exit(true, None));
        assert!(!should_prevent_exit(false, None));
    }

    #[test]
    fn explicit_exit_and_restart_always_finish() {
        for code in [0, 1, i32::MAX] {
            assert!(!should_prevent_exit(true, Some(code)));
            assert!(!should_prevent_exit(false, Some(code)));
        }
    }
}

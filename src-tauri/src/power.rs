/// OS sleep / session-lock monitor.
///
/// On Windows, spawns a dedicated message-only window (`HWND_MESSAGE`) to listen
/// for `WM_POWERBROADCAST` (suspend / resume) and `WM_WTSSESSION_CHANGE`
/// (lock / unlock) and forwards them to `TimerController::suspend` / `wake_resume`.
///
/// Because `engine::Phase::Paused` ignores `WakeResume`, a timer paused manually
/// by the user will never be resumed automatically on wake/unlock.
use tauri::AppHandle;

#[cfg(target_os = "windows")]
pub fn start(app: &AppHandle) {
    win::start(app);
}

#[cfg(not(target_os = "windows"))]
pub fn start(_app: &AppHandle) {}

#[cfg(target_os = "windows")]
mod win {
    use std::ptr::null_mut;
    use std::sync::OnceLock;

    use tauri::{AppHandle, Manager};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::RemoteDesktop::{
        WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
        TranslateMessage, HWND_MESSAGE, MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
        PBT_APMSUSPEND, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WNDCLASSW, WTS_SESSION_LOCK,
        WTS_SESSION_UNLOCK,
    };

    use crate::timer::TimerController;

    static APP_HANDLE: OnceLock<AppHandle> = OnceLock::new();

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum PowerAction {
        Suspend,
        WakeResume,
    }

    fn classify_message(msg: u32, wparam: usize) -> Option<PowerAction> {
        match msg {
            WM_POWERBROADCAST => match wparam as u32 {
                PBT_APMSUSPEND => Some(PowerAction::Suspend),
                PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => Some(PowerAction::WakeResume),
                _ => None,
            },
            WM_WTSSESSION_CHANGE => match wparam as u32 {
                WTS_SESSION_LOCK => Some(PowerAction::Suspend),
                WTS_SESSION_UNLOCK => Some(PowerAction::WakeResume),
                _ => None,
            },
            _ => None,
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if let Some(action) = classify_message(msg, wparam) {
            if let Some(app) = APP_HANDLE.get() {
                if let Some(timer) = app.try_state::<TimerController>() {
                    match action {
                        PowerAction::Suspend => {
                            log::info!("[power] system suspend/lock detected; freezing active timer");
                            timer.suspend();
                        }
                        PowerAction::WakeResume => {
                            log::info!("[power] system wake/unlock detected; resuming suspended timer");
                            timer.wake_resume();
                        }
                    }
                }
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    pub fn start(app: &AppHandle) {
        if APP_HANDLE.set(app.clone()).is_err() {
            return;
        }
        let spawn_result = std::thread::Builder::new()
            .name("power-monitor".to_string())
            .spawn(|| unsafe {
                let class_name: Vec<u16> = "PomotroidPowerMonitor\0".encode_utf16().collect();
                let hinstance = GetModuleHandleW(null_mut());
                let wc = WNDCLASSW {
                    style: 0,
                    lpfnWndProc: Some(wnd_proc),
                    cbClsExtra: 0,
                    cbWndExtra: 0,
                    hInstance: hinstance,
                    hIcon: null_mut(),
                    hCursor: null_mut(),
                    hbrBackground: null_mut(),
                    lpszMenuName: null_mut(),
                    lpszClassName: class_name.as_ptr(),
                };
                if RegisterClassW(&wc) == 0 {
                    log::warn!("[power] RegisterClassW failed; sleep/lock monitor disabled");
                    return;
                }
                let hwnd = CreateWindowExW(
                    0,
                    class_name.as_ptr(),
                    class_name.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    null_mut(),
                    hinstance,
                    null_mut(),
                );
                if hwnd.is_null() {
                    log::warn!("[power] CreateWindowExW failed; sleep/lock monitor disabled");
                    return;
                }
                if WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) == 0 {
                    log::warn!("[power] WTSRegisterSessionNotification failed; lock events unavailable");
                }
                log::info!("[power] Windows sleep & lock monitor started");

                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, hwnd, 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            });

        if let Err(e) = spawn_result {
            log::warn!("[power] failed to spawn power monitor thread: {e}");
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn classifies_sleep_and_lock_messages() {
            assert_eq!(
                classify_message(WM_POWERBROADCAST, PBT_APMSUSPEND as usize),
                Some(PowerAction::Suspend)
            );
            assert_eq!(
                classify_message(WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC as usize),
                Some(PowerAction::WakeResume)
            );
            assert_eq!(
                classify_message(WM_POWERBROADCAST, PBT_APMRESUMESUSPEND as usize),
                Some(PowerAction::WakeResume)
            );
            assert_eq!(
                classify_message(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize),
                Some(PowerAction::Suspend)
            );
            assert_eq!(
                classify_message(WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK as usize),
                Some(PowerAction::WakeResume)
            );
            assert_eq!(classify_message(WM_POWERBROADCAST, 9999), None);
        }
    }
}

/// Windows per-user launch-at-login via `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
///
/// Uses `windows-sys` directly with no external plugin dependency.
use std::path::Path;

pub fn format_run_command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

#[cfg(target_os = "windows")]
pub fn is_enabled() -> Result<bool, String> {
    win::is_enabled()
}

#[cfg(not(target_os = "windows"))]
pub fn is_enabled() -> Result<bool, String> {
    Ok(false)
}

#[cfg(target_os = "windows")]
pub fn set_enabled(enabled: bool) -> Result<bool, String> {
    win::set_enabled(enabled)
}

#[cfg(not(target_os = "windows"))]
pub fn set_enabled(_enabled: bool) -> Result<bool, String> {
    Err("autostart is only supported on Windows".into())
}

#[cfg(target_os = "windows")]
mod win {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
    };

    use super::format_run_command;

    const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const VALUE_NAME: &str = "Pomotroid";

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    struct RegKeyGuard(HKEY);

    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            unsafe {
                RegCloseKey(self.0);
            }
        }
    }

    fn open_run_key(access: u32) -> Result<RegKeyGuard, String> {
        let subkey = to_wide(RUN_SUBKEY);
        let mut hkey: HKEY = null_mut();
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                access,
                &mut hkey,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("failed to open Windows Run key (code {status})"));
        }
        Ok(RegKeyGuard(hkey))
    }

    pub fn is_enabled() -> Result<bool, String> {
        let key = open_run_key(KEY_QUERY_VALUE)?;
        let name = to_wide(VALUE_NAME);
        let mut value_type: u32 = 0;
        let mut data_len: u32 = 0;
        let status = unsafe {
            RegQueryValueExW(
                key.0,
                name.as_ptr(),
                null_mut(),
                &mut value_type,
                null_mut(),
                &mut data_len,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        if status != ERROR_SUCCESS {
            return Err(format!("failed to query Windows Run key (code {status})"));
        }
        // A valid non-empty REG_SZ has at least 2 UTF-16 units (1 char + null terminator = 4 bytes).
        Ok(value_type == REG_SZ && data_len >= 4)
    }

    pub fn set_enabled(enabled: bool) -> Result<bool, String> {
        let key = open_run_key(KEY_SET_VALUE)?;
        let name = to_wide(VALUE_NAME);
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let command = to_wide(&format_run_command(&exe));
            let byte_len = (command.len() * std::mem::size_of::<u16>()) as u32;
            let status = unsafe {
                RegSetValueExW(
                    key.0,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    command.as_ptr().cast::<u8>(),
                    byte_len,
                )
            };
            if status != ERROR_SUCCESS {
                return Err(format!("failed to enable Windows autostart (code {status})"));
            }
            Ok(true)
        } else {
            let status = unsafe { RegDeleteValueW(key.0, name.as_ptr()) };
            if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
                return Err(format!("failed to disable Windows autostart (code {status})"));
            }
            let _ = null::<u16>();
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn formats_quoted_executable_path_for_registry() {
        let path = PathBuf::from(r"C:\Program Files\小番茄\小番茄.exe");
        assert_eq!(
            format_run_command(&path),
            r#""C:\Program Files\小番茄\小番茄.exe""#
        );
    }
}

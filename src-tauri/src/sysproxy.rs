//! Windows System Proxy management with automatic restore on exit.

#[cfg(target_os = "windows")]
mod imp {
    use std::sync::Mutex;
    use winreg::enums::*;
    use winreg::RegKey;

    #[derive(Clone, Debug)]
    struct SavedSysProxy {
        enable: u32,
        server: Option<String>,
        override_list: Option<String>,
    }

    static PREV_STATE: Mutex<Option<SavedSysProxy>> = Mutex::new(None);

    #[link(name = "wininet")]
    extern "system" {
        fn InternetSetOptionW(
            h_internet: *mut std::ffi::c_void,
            dw_option: u32,
            lp_buffer: *mut std::ffi::c_void,
            dw_buffer_length: u32,
        ) -> i32;
    }

    const INTERNET_OPTION_SETTINGS_CHANGED: u32 = 39;
    const INTERNET_OPTION_REFRESH: u32 = 37;

    fn notify_wininet() {
        unsafe {
            InternetSetOptionW(std::ptr::null_mut(), INTERNET_OPTION_SETTINGS_CHANGED, std::ptr::null_mut(), 0);
            InternetSetOptionW(std::ptr::null_mut(), INTERNET_OPTION_REFRESH, std::ptr::null_mut(), 0);
        }
    }

    pub fn enable_system_proxy(port: u16) -> Result<(), String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu
            .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings")
            .map_err(|e| format!("Registry open failed: {e}"))?;

        let mut prev_guard = PREV_STATE.lock().unwrap();
        if prev_guard.is_none() {
            let enable: u32 = key.get_value("ProxyEnable").unwrap_or(0);
            let server: Option<String> = key.get_value("ProxyServer").ok();
            let override_list: Option<String> = key.get_value("ProxyOverride").ok();
            *prev_guard = Some(SavedSysProxy {
                enable,
                server,
                override_list,
            });
        }

        let proxy_str = format!("127.0.0.1:{port}");
        key.set_value("ProxyEnable", &1u32)
            .map_err(|e| format!("Failed to set ProxyEnable: {e}"))?;
        key.set_value("ProxyServer", &proxy_str)
            .map_err(|e| format!("Failed to set ProxyServer: {e}"))?;
        key.set_value("ProxyOverride", &"localhost;127.*;10.*;192.168.*;<local>")
            .map_err(|e| format!("Failed to set ProxyOverride: {e}"))?;

        notify_wininet();
        Ok(())
    }

    pub fn restore_system_proxy() {
        let prev = PREV_STATE.lock().unwrap().take();
        let Some(saved) = prev else {
            return;
        };
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(key) = hkcu.open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            KEY_WRITE,
        ) {
            let _ = key.set_value("ProxyEnable", &saved.enable);
            if let Some(s) = saved.server {
                let _ = key.set_value("ProxyServer", &s);
            } else {
                let _ = key.delete_value("ProxyServer");
            }
            if let Some(o) = saved.override_list {
                let _ = key.set_value("ProxyOverride", &o);
            } else {
                let _ = key.delete_value("ProxyOverride");
            }
            notify_wininet();
        }
    }

    pub fn is_system_proxy_active() -> bool {
        PREV_STATE.lock().unwrap().is_some()
    }

    pub fn cleanup_orphan_system_proxy() {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        if let Ok(key) = hkcu.open_subkey_with_flags(
            r"Software\Microsoft\Windows\CurrentVersion\Internet Settings",
            KEY_READ | KEY_WRITE,
        ) {
            let enable: u32 = key.get_value("ProxyEnable").unwrap_or(0);
            let server: String = key.get_value("ProxyServer").unwrap_or_default();
            if crate::sysproxy::should_clean_orphan_proxy(enable, &server) {
                let _ = key.set_value("ProxyEnable", &0u32);
                let _ = key.delete_value("ProxyServer");
                notify_wininet();
            }
        }
    }

    pub fn get_auto_start() -> bool {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        hkcu.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
            .ok()
            .and_then(|k| k.get_value::<String, _>("DualNet").ok())
            .is_some()
    }

    pub fn set_auto_start(enabled: bool) -> Result<bool, String> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (key, _) = hkcu
            .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
            .map_err(|e| format!("Registry error: {e}"))?;
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let cmd = format!("\"{}\" --minimized", exe.display());
            key.set_value("DualNet", &cmd).map_err(|e| e.to_string())?;
        } else {
            let _ = key.delete_value("DualNet");
        }
        Ok(enabled)
    }
}

#[cfg(not(target_os = "windows"))]
mod imp {
    pub fn enable_system_proxy(_port: u16) -> Result<(), String> {
        Err("System proxy auto-config is currently Windows-only.".into())
    }
    pub fn restore_system_proxy() {}
    pub fn is_system_proxy_active() -> bool {
        false
    }
    pub fn cleanup_orphan_system_proxy() {}
    pub fn get_auto_start() -> bool {
        false
    }
    pub fn set_auto_start(_enabled: bool) -> Result<bool, String> {
        Err("Auto-start is currently Windows-only.".into())
    }
}

pub(crate) fn should_clean_orphan_proxy(enable: u32, server: &str) -> bool {
    enable == 1 && server.starts_with("127.0.0.1:")
}

pub use imp::{
    cleanup_orphan_system_proxy, enable_system_proxy, get_auto_start, is_system_proxy_active,
    restore_system_proxy, set_auto_start,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orphan_proxy_detection_only_targets_loopback_enabled() {
        assert!(should_clean_orphan_proxy(1, "127.0.0.1:1080"));
        assert!(!should_clean_orphan_proxy(0, "127.0.0.1:1080"));
        assert!(!should_clean_orphan_proxy(1, "proxy.corp.local:8080"));
        assert!(!should_clean_orphan_proxy(1, ""));
    }

    #[test]
    fn restore_without_previous_state_is_safe_noop() {
        restore_system_proxy();
        assert!(!is_system_proxy_active());
    }
}

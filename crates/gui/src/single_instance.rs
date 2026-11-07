//! 单实例保护：第二个进程在创建 WebView2 之前退出，并唤起已有主窗口。
//!
//! 背景：WebView2 的 user data folder 同一时间只能被一个进程使用；托盘里已有
//! 实例时再次双击会报 `0x800700AA` 并闪退。这里用命名互斥量在 Tauri 建窗口前
//! 拦下第二个进程，避免它去抢 profile。

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    pub struct InstanceGuard(HANDLE);

    impl Drop for InstanceGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 拿到主实例锁；若已有实例，唤起它并退出当前进程。
    pub fn acquire() -> InstanceGuard {
        let name = wide("Local\\CrossHid.SingleInstance");
        let handle = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
        if handle.is_null() {
            eprintln!("[single-instance] CreateMutexW 失败，跳过多实例保护");
            return InstanceGuard(handle);
        }
        if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
            focus_existing();
            unsafe { CloseHandle(handle) };
            std::process::exit(0);
        }
        InstanceGuard(handle)
    }

    /// 第一个实例可能还在启动，窗口标题要等一会儿才出现。
    fn focus_existing() {
        let title = wide("CrossHid · 跨品牌键鼠");
        for _ in 0..20 {
            let hwnd = unsafe { FindWindowW(std::ptr::null(), title.as_ptr()) };
            if !hwnd.is_null() {
                unsafe {
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct InstanceGuard;

    pub fn acquire() -> InstanceGuard {
        InstanceGuard
    }
}

pub use imp::{acquire, InstanceGuard};

//! Windows 11 托盘图标"常驻显示"支持（**用户主动触发**，不自动改）。
//!
//! ## 问题
//!
//! Windows 11 默认把**新的**托盘图标折叠进 `^` 溢出区。程序创建图标成功
//! （`Shell_NotifyIcon` 返回成功、注册表里有登记项），但用户看不见。
//!
//! 判据：`HKCU\Control Panel\NotifyIconSettings\<id>\IsPromoted`
//! * 空 / 0 → 在溢出区
//! * 1 → 常驻任务栏
//!
//! ## 为什么不自动改
//!
//! 自动写注册表能让图标立刻出现在任务栏，但那是**替用户做决定**。
//! 溢出区是微软的默认设计，程序不该绕过它。
//!
//! 所以这些操作只由用户主动触发：
//! * 托盘菜单里的「固定到任务栏」
//! * 命令行 `crosshid promote-icon`
//!
//! 用户之后仍可在"任务栏设置"里改回去。

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 遍历注册表里属于**本程序**的托盘图标登记项。
///
/// 返回是否至少命中一项；`cb` 收到每一项的句柄（可读写）。
#[cfg(windows)]
fn for_each_our_entry(mut cb: impl FnMut(windows_sys::Win32::System::Registry::HKEY)) -> bool {
    unsafe {
        use windows_sys::Win32::Foundation::WIN32_ERROR;
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
            KEY_READ, KEY_WRITE, REG_SZ,
        };

        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let exe = exe.to_string_lossy().to_string();

        let sub = wide("Control Panel\\NotifyIconSettings");
        let mut root: HKEY = std::ptr::null_mut();
        let rc: WIN32_ERROR = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            KEY_READ | KEY_WRITE,
            &mut root,
        );
        if rc != 0 {
            return false;
        }

        let mut hit = false;
        let mut index: u32 = 0;
        loop {
            let mut name = [0u16; 512];
            let mut name_len: u32 = name.len() as u32;
            let rc = RegEnumKeyExW(
                root,
                index,
                name.as_mut_ptr(),
                &mut name_len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if rc != 0 {
                break;
            }
            index += 1;

            let mut key: HKEY = std::ptr::null_mut();
            if RegOpenKeyExW(root, name.as_ptr(), 0, KEY_READ | KEY_WRITE, &mut key) != 0 {
                continue;
            }

            let path_name = wide("ExecutablePath");
            let mut buf = [0u16; 1024];
            let mut buf_bytes: u32 = (buf.len() * 2) as u32;
            let mut ty: u32 = 0;
            let rc = RegQueryValueExW(
                key,
                path_name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                buf.as_mut_ptr() as *mut u8,
                &mut buf_bytes,
            );
            if rc == 0 && ty == REG_SZ {
                let chars = (buf_bytes as usize / 2).saturating_sub(1);
                let path = String::from_utf16_lossy(&buf[..chars]);
                if path.eq_ignore_ascii_case(&exe) {
                    cb(key);
                    hit = true;
                }
            }
            RegCloseKey(key);
        }
        RegCloseKey(root);
        hit
    }
}

/// 把本程序的托盘图标固定到任务栏（从溢出区移出）。
#[cfg(windows)]
pub fn promote_current_exe() -> bool {
    use windows_sys::Win32::System::Registry::{RegSetValueExW, REG_DWORD};
    let mut ok = false;
    for_each_our_entry(|key| unsafe {
        let vname = wide("IsPromoted");
        let one: u32 = 1;
        ok = RegSetValueExW(
            key,
            vname.as_ptr(),
            0,
            REG_DWORD,
            &one as *const u32 as *const u8,
            4,
        ) == 0;
    });
    ok
}

/// 查询本程序的图标是否已经固定到任务栏。
///
/// 返回 `None` 表示查不到登记项（图标还没创建过）。
#[cfg(windows)]
pub fn is_promoted() -> Option<bool> {
    use windows_sys::Win32::System::Registry::{RegQueryValueExW, REG_DWORD};

    let mut result: Option<bool> = None;
    for_each_our_entry(|key| unsafe {
        let vname = wide("IsPromoted");
        let mut value: u32 = 0;
        let mut bytes: u32 = 4;
        let mut ty: u32 = 0;
        let rc = RegQueryValueExW(
            key,
            vname.as_ptr(),
            std::ptr::null_mut(),
            &mut ty,
            &mut value as *mut u32 as *mut u8,
            &mut bytes,
        );
        result = Some(rc == 0 && ty == REG_DWORD && value == 1);
    });
    result
}

#[cfg(not(windows))]
pub fn promote_current_exe() -> bool {
    false
}

#[cfg(not(windows))]
pub fn is_promoted() -> Option<bool> {
    None
}

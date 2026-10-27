//! 控制台依附（Windows 专用）。
//!
//! ## 为什么需要这个
//!
//! release 构建用 `windows_subsystem = "windows"`，好处是**双击不弹黑框**，
//! 代价是进程没有控制台，`println!` 全部进黑洞——从终端跑
//! `crosshid verify ...` 会看不到任何输出，CI 里就没法用。
//!
//! 常见解法有两种：
//!
//! 1. 拆成两个可执行文件（GUI 一个、CLI 一个）——用户要记住用哪个
//! 2. **运行时依附父控制台**（本文件）——一个二进制兼顾两种形态
//!
//! 采用第二种：只在**带参数**（=CLI 模式）时依附控制台；
//! 无参数（=双击启动托盘）不依附，保持零窗口。
//!
//! `AttachConsole` 会把本进程的标准输入/输出/错误句柄接到父控制台上，
//! 因此只要在**第一次输出之前**调用即可——Rust 的 `stdout` 是懒初始化的。

/// 如果是 CLI 模式，就把标准输出接到控制台上。
///
/// 必须在 `main` 最开头调用。
pub fn attach_for_cli() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Console::{
            AllocConsole, AttachConsole, ATTACH_PARENT_PROCESS,
        };

        // 接父进程的控制台（cmd / PowerShell / CI）；
        // 再没有（例如从资源管理器带参数启动）就自己开一个，至少能看到报错。
        if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
            AllocConsole();
        }
    }
}

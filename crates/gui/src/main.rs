#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    // 必须早于 Tauri/WebView2 初始化：第二个实例直接唤起已有窗口并退出。
    let _instance = crosshid_gui::single_instance::acquire();

    // GUI 子系统没有控制台：双击闪退时把 panic 写到 exe 旁边（失败再写 %TEMP%），
    // 方便定位。Tauri 在 setup 阶段创建 WebView2 失败会直接 panic。
    std::panic::set_hook(Box::new(|info| {
        let msg = format!("{info}\n");
        eprintln!("{msg}");
        let mut targets = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                targets.push(dir.join("crosshid-gui-crash.log"));
            }
        }
        targets.push(std::env::temp_dir().join("crosshid-gui-crash.log"));
        for path in targets {
            if std::fs::write(&path, &msg).is_ok() {
                break;
            }
        }
    }));
    crosshid_gui::run()
}

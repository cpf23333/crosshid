#![cfg_attr(windows, windows_subsystem = "windows")]

//! CrossHid × NSH 迁移试验：Rust host（引擎桥）+ TSX 主窗口。

mod battery_history;
mod device_http;
mod dw_text;
mod monitor_identity;
mod pack_manager;
mod taskbar_strip;

use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use crosshid::caps::CapInfo;
use crosshid::pack::{self, DevicePack};
use crosshid::{device, listener, settings};
use nsh_engine::{HostCall, HostChannel};
use nsh_platform_windows::{
    AppOptions, AppSource, AppView, AssetBase, Bundle, run_app, set_ui_sets,
};
use serde::Serialize;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GWL_EXSTYLE, GetMessageW, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST,
    LWA_ALPHA, MSG, SW_HIDE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
};

mod diagnostics;
mod handlers;
mod overlay;
mod pack_html;
mod state;

pub(crate) use diagnostics::*;
use handlers::install_handlers;
pub(crate) use overlay::*;
pub(crate) use pack_html::*;
pub(crate) use state::*;

fn main() -> std::process::ExitCode {
    let state = Arc::new(State::load());
    let channel = HostChannel::new();
    install_handlers(&channel, state.clone());
    taskbar_strip::start(state.clone());

    let root = runtime_root();
    let out = main_ui_out(&root);
    let code = std::fs::read_to_string(out.join("bundle.js")).expect("ui bundle.js");
    let declared = std::fs::read_to_string(out.join("capabilities.json")).expect("capabilities");
    let mut bundle = Bundle::source(code)
        .with_capabilities_json(Some(&declared))
        .expect("declared capabilities");
    bundle.policy.granted = Some(nsh_engine::parse_capabilities(&declared).expect("host grant"));

    set_ui_sets(vec![nsh_base::registry()]);

    run_app(
        AppSource::Bundle(bundle),
        AppOptions {
            app_id: "dev.crosshid.nsh".into(),
            title: "CrossHid · NSH 迁移原型".into(),
            size: (980, 680),
            // 给宿主主窗/托盘一个真实的 .ico（安装版在 icons/icon.ico，开发版回退到仓库图标）。
            icon: app_icon_path(&root),
            asset_base: asset_base(&out),
            single_instance: true,
            host: channel,
            ..Default::default()
        },
    )
}

#[cfg(test)]
mod tests;

//! crosshid 核心库。
//!
//! 分层（详见 `docs/架构设计.md`）：
//!
//! * L1 `pack` —— device.toml 数据模型与 schema 校验
//! * L2 `wire` / `checksum` / `capture` —— 帧构造、校验和、抓包解析
//! * L3 `flow` —— 谓词 / 轮询 / 字段提取
//! * L4 `transport` / `hid` —— 传输抽象与 hidapi 实现
//! * L5 `device` / `listener` —— 真机读写、监听能力值
//! * L6 `guard` —— 写操作闸门 L0-L3
//! * L7 `tray` / `verify` / `replay` / `pcap` / `build` —— 呈现与工具
//!
//! **库里没有任何设备名**：设备支持完全由数据目录下 `devices/<id>/device.toml` 描述。

pub mod build;
pub mod caps;
pub mod capture;
pub mod checksum;
pub mod console;
pub mod device;
pub mod filelock;
pub mod flow;
pub mod guard;
pub mod hid;
pub mod listener;
pub mod overlay_layout;
pub mod overlay_spec;
pub mod pack;
pub mod pcap;
pub mod platform;
pub mod replay;
pub mod settings;
pub mod state;
pub mod transport;
pub mod tray;
pub mod verify;
pub mod win_tray;
pub mod wire;

//! 能力值后台更新（通用，不含任何设备知识）。
//!
//! 「listen 类能力由某个通道驱动」这件事现在被**建模**了：
//!
//! * `capabilities.<name>.channel = "status"` 指向 `channels.status`
//! * `channels.<name>.mode` 决定取数方式：
//!   - `push`：设备主动推（雷柏状态报告）→ 挂着读
//!   - `poll`：需要主动发帧去问（T88 心跳）→ 定时 exchange
//!
//! 容器只做这两件事，具体是哪个界面、哪个寄存器、字段在哪，全部来自设备包。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::device;
use crate::pack::DevicePack;

pub type Values = Arc<Mutex<HashMap<String, i64>>>;

/// 为设备包里所有 `listen` 能力启动后台更新线程。
pub fn spawn_all(packs: Vec<Arc<DevicePack>>) -> Values {
    let values: Values = Arc::new(Mutex::new(HashMap::new()));

    for pack in packs {
        // 不支持的平台不启动监听线程：避免在错误的 OS 上抢设备。
        if !crate::platform::supported_here(&pack) {
            continue;
        }
        for (cap_name, cap) in &pack.capabilities {
            if cap.kind != "listen" {
                continue;
            }
            let Some(channel_name) = cap.channel.clone() else {
                continue; // 没有通道声明的 listen 能力无法自动更新
            };
            let Some(chan) = pack.channels.get(&channel_name) else {
                continue;
            };
            let mode = chan.r#mode.clone();
            let interval = Duration::from_secs(chan.interval_hint_s.unwrap_or(15).max(2) as u64);
            let key = format!("{}:{}", pack.pack.id, cap_name);
            let sink = values.clone();
            let pack = pack.clone();
            let cap_name = cap_name.clone();

            thread::spawn(move || match mode.as_str() {
                "poll" => loop {
                    if let Ok(v) = device::poll_value(&pack, &cap_name) {
                        if let Ok(mut m) = sink.lock() {
                            m.insert(key.clone(), v);
                        }
                    }
                    thread::sleep(interval);
                },
                _ => {
                    // push：挂着读，设备一有动作就推上来
                    if let Err(e) = device::listen_push(&pack, &cap_name, sink, key.clone()) {
                        eprintln!("[listener] {key}: {e}");
                    }
                }
            });
        }
    }

    values
}

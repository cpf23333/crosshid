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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::device;
use crate::pack::DevicePack;

pub type Values = Arc<Mutex<HashMap<String, i64>>>;

/// 每次 `spawn_all` 递增；旧监听线程看到自己代次过期后退出（poll 循环会
/// 在下一个轮询周期前退出，推送线程在下一次底层读取返回后退出），且旧线程
/// 只写入旧 Values 映射，不会污染热重载后的新状态。
static GENERATION: AtomicU64 = AtomicU64::new(0);
static LAST_UPDATE: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();

fn last_update_map() -> &'static Mutex<HashMap<String, u64>> {
    LAST_UPDATE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub(crate) fn mark_updated(generation: u64, key: &str) {
    if GENERATION.load(Ordering::SeqCst) != generation {
        return;
    }
    if let Ok(mut updates) = last_update_map().lock() {
        updates.insert(format!("{generation}:{key}"), now_ms());
    }
}

/// Timestamp of the last actual report/poll update for a listener value key
/// (`<pack>:<capability>`) in the current generation. None means no timestamp
/// was recorded (e.g. a test inserted the value directly).
pub fn last_update_ms(key: &str) -> Option<u64> {
    let generation = GENERATION.load(Ordering::SeqCst);
    last_update_map()
        .lock()
        .ok()
        .and_then(|updates| updates.get(&format!("{generation}:{key}")).copied())
}

/// 为设备包里所有 `listen` 能力启动后台更新线程。
pub fn spawn_all(packs: Vec<Arc<DevicePack>>) -> Values {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    if let Ok(mut updates) = last_update_map().lock() {
        updates.clear();
    }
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
                    if GENERATION.load(Ordering::SeqCst) != generation {
                        break;
                    }
                    if let Ok(v) = device::poll_value(&pack, &cap_name) {
                        if GENERATION.load(Ordering::SeqCst) == generation {
                            if let Ok(mut m) = sink.lock() {
                                m.insert(key.clone(), v);
                            }
                            mark_updated(generation, &key);
                        }
                    }
                    // Sleep in short slices so a superseded generation exits soon.
                    let mut remaining = interval;
                    while !remaining.is_zero() {
                        if GENERATION.load(Ordering::SeqCst) != generation {
                            break;
                        }
                        let step = remaining.min(Duration::from_millis(250));
                        thread::sleep(step);
                        remaining = remaining.saturating_sub(step);
                    }
                },
                _ => {
                    // push：挂着读，设备一有动作就推上来
                    if GENERATION.load(Ordering::SeqCst) != generation {
                        return;
                    }
                    if let Err(e) =
                        device::listen_push(&pack, &cap_name, sink, key.clone(), generation)
                    {
                        if GENERATION.load(Ordering::SeqCst) == generation {
                            eprintln!("[listener] {key}: {e}");
                        }
                    }
                }
            });
        }
    }

    values
}

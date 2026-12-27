//! 设备包能力的通用界面投影（Tauri 与 NSH 两个 GUI 共用）。
//!
//! 只暴露能力级信息（值域、当前值、状态槽回显），不放原始帧/字节。

use serde::Serialize;

use crate::listener;
use crate::pack::DevicePack;
use crate::{device, state as mem};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CapInfo {
    pub pack: String,
    pub key: String,
    pub name: String,
    pub kind: String,
    pub unit: Option<String>,
    pub hint: Option<String>,
    pub param: Option<String>,
    pub frame: Option<String>,
    pub group: Option<String>,
    pub order: i64,
    pub choices: Vec<Choice>,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub value: Option<i64>,
    pub selected: bool,
    pub from_initial: bool,
}

#[derive(Serialize, Clone)]
pub struct Choice {
    pub value: i64,
    pub label: String,
}
pub fn collect_caps(pack: &DevicePack, dir: &str, values: &listener::Values) -> Vec<CapInfo> {
    let p = pack;
    let mut out = Vec::new();

    for (key, cap) in &p.capabilities {
        let mut choices = Vec::new();
        let mut min = None;
        let mut max = None;

        // 取值域：能力自带 labels / 固定帧参数 labels 或 range
        if !cap.labels.is_empty() {
            let mut v: Vec<(&String, &String)> = cap.labels.iter().collect();
            v.sort_by_key(|(k, _)| k.parse::<i64>().unwrap_or(i64::MAX));
            for (k, label) in v {
                choices.push(Choice {
                    value: k.parse().unwrap_or(0),
                    label: label.clone(),
                });
            }
        } else if let (Some(frame_name), Some(param)) = (&cap.frame, &cap.param) {
            if let Some(fr) = p.frames.get(frame_name) {
                if let Some(spec) = fr.params.get(param) {
                    if !spec.labels.is_empty() {
                        let mut v: Vec<(&String, &String)> = spec.labels.iter().collect();
                        v.sort_by_key(|(k, _)| k.parse::<i64>().unwrap_or(i64::MAX));
                        for (k, label) in v {
                            choices.push(Choice {
                                value: k.parse().unwrap_or(0),
                                label: label.clone(),
                            });
                        }
                    } else if let Some(r) = &spec.range {
                        min = Some(r.min);
                        max = Some(r.max);
                    }
                }
            }
        } else if let Some(r) = &cap.range {
            min = Some(r.min);
            max = Some(r.max);
        }

        // 状态槽记忆：设备只写、读不到当前状态，界面要回显"本程序上次设置"。
        // 槽名来自帧的 memorize，或能力自己的 restore。
        let slot = cap
            .frame
            .as_ref()
            .and_then(|f| p.frames.get(f))
            .and_then(|f| f.memorize.clone())
            .or_else(|| cap.restore.clone());
        let mut memo_frame: Option<String> = None;
        let mut memo_vars: std::collections::BTreeMap<String, u8> = Default::default();
        let mut memo_off = false;
        if let Some(slot) = &slot {
            memo_off = device::remembered_off(&p.pack.id, slot);
            if let Some((f, v)) = device::remembered_state(&p.pack.id, slot) {
                memo_frame = Some(f);
                memo_vars = v;
            }
        }

        // 没有记忆时，用设备包声明的 initial 回显（并标记来源，界面要注明"默认值"）
        let mut from_initial = false;
        let mut init_frame: Option<String> = None;
        let mut init_vars: std::collections::BTreeMap<String, u8> = Default::default();
        if memo_frame.is_none() {
            if let Some(slot) = &slot {
                if let Some((f, v)) = device::initial_state(p, slot) {
                    init_frame = Some(f);
                    init_vars = v;
                }
            }
        }

        // 当前值：listen 从监听表；read 真机读；写能力取记忆（含参数级兜底）
        let value = if cap.kind == "listen" {
            values
                .lock()
                .ok()
                .and_then(|m| m.get(&format!("{}:{}", p.pack.id, key)).copied())
        } else if matches!(cap.kind.as_str(), "read" | "read_write") {
            device::read_value(dir, key).ok()
        } else if let Some(param) = &cap.param {
            if let Some(v) = memo_vars.get(param) {
                Some(*v as i64)
            } else if let Some(v) = init_vars.get(param) {
                Some(*v as i64)
            } else if memo_frame.is_none() && init_frame.is_none() {
                // Only legacy/partially-migrated state has no whole-frame memory;
                // fall back to the old per-parameter key in that case. When the
                // current frame is known (e.g. static_white) a parameter missing
                // from it (e.g. effect) belongs to another frame and its old
                // key must not make a second tile look active.
                mem::peek(&format!("{}:{}", p.pack.id, param))
            } else {
                None
            }
        } else {
            None
        };
        if value.is_some()
            && memo_frame.is_none()
            && init_vars.contains_key(cap.param.as_deref().unwrap_or(""))
        {
            from_initial = true;
        }

        // 整帧动作/开关：当前记忆落在哪一帧（关灯帧不写记忆，用 off 标志判断）
        let frame_is_off = cap
            .frame
            .as_ref()
            .and_then(|f| p.frames.get(f))
            .map(|f| f.off)
            .unwrap_or(false);
        let selected = if frame_is_off {
            memo_off
        } else if cap.restore.is_some() {
            !memo_off && !memo_vars.is_empty()
        } else {
            match (&cap.frame, &memo_frame) {
                (Some(f), Some(m)) => f == m,
                (Some(f), None) => {
                    // 没有记忆但有 initial：高亮"设备包默认值"那一帧
                    let hit = init_frame.as_deref() == Some(f.as_str());
                    if hit {
                        from_initial = true;
                    }
                    hit
                }
                _ => false,
            }
        };

        out.push(CapInfo {
            pack: p.pack.id.clone(),
            key: key.clone(),
            name: cap.name.clone().unwrap_or_else(|| key.clone()),
            kind: cap.kind.clone(),
            unit: cap
                .field
                .as_ref()
                .and_then(|f| f.unit.clone())
                .or(cap.unit.clone()),
            hint: cap.ui_hint.clone(),
            param: cap.param.clone(),
            frame: cap.frame.clone(),
            group: cap.group.clone(),
            order: cap.order.unwrap_or(50),
            choices,
            min,
            max,
            value,
            selected,
            from_initial,
        });
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

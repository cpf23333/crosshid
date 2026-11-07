//! `[ui.overlay.*]`：设备包声明浮窗片区。
//!
//! 设备包只描述"片区 + wasm + 尺寸 + action 映射"；渲染和数据由宿主负责。

use serde::Deserialize;
use std::collections::BTreeMap;

use crate::pack::DevicePack;

#[derive(Debug, Deserialize, Default)]
pub struct OverlaySpec {
    #[serde(default)]
    pub regions: BTreeMap<String, OverlayRegion>,
}

#[derive(Debug, Deserialize)]
pub struct OverlayRegion {
    #[serde(default)]
    pub name: String,
    /// 相对 `ui/` 的 wasm 路径。
    pub wasm: String,
    /// 推荐尺寸（逻辑像素）；宿主给片区分配的空间可以不同。
    #[serde(default)]
    pub size: Option<[u32; 2]>,
    #[serde(default)]
    pub actions: BTreeMap<String, OverlayAction>,
}

#[derive(Debug, Deserialize)]
pub struct OverlayAction {
    /// 本包能力的 key。
    pub cap: String,
    /// `auto`（有 param/frame 走 action，否则 set）/ `set` / `action`
    #[serde(default = "default_mode")]
    pub mode: String,
    /// 固定帧参数名；给出时必须在帧参数里。
    #[serde(default)]
    pub param: Option<String>,
}

fn default_mode() -> String {
    "auto".to_string()
}

fn valid_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

/// 校验设备包里的 overlay 声明（由 `pack::validate` 调用）。
pub fn validate(pack: &DevicePack) -> Vec<String> {
    let mut errs = Vec::new();
    let Some(overlay) = pack.ui.as_ref().and_then(|u| u.overlay.as_ref()) else {
        return errs;
    };

    for (rid, region) in &overlay.regions {
        let pre = format!("ui.overlay.regions.{rid}");
        if !valid_id(rid) {
            errs.push(format!("{pre}: 片区 id 非法（只允许 a-z0-9_-）"));
        }

        let wasm = region.wasm.trim();
        if wasm.is_empty() {
            errs.push(format!("{pre}.wasm 不能为空"));
        } else {
            let norm = wasm.replace('\\', "/");
            let bad_seg = norm
                .split('/')
                .any(|s| s.is_empty() || s == ".." || s == ".");
            if norm.starts_with('/') || norm.contains(':') || bad_seg || !norm.ends_with(".wasm") {
                errs.push(format!(
                    "{pre}.wasm 必须是 ui/ 下的相对 .wasm 路径（不能绝对路径/..）: {wasm}"
                ));
            }
        }

        if let Some([w, h]) = region.size {
            if !(16..=1024).contains(&w) || !(16..=1024).contains(&h) {
                errs.push(format!("{pre}.size 必须在 16..=1024 之间（当前 {w}x{h}）"));
            }
        }

        for (aid, action) in &region.actions {
            let apre = format!("{pre}.actions.{aid}");
            if !valid_id(aid) {
                errs.push(format!("{apre}: action id 非法（只允许 a-z0-9_-）"));
            }
            if !["auto", "set", "action"].contains(&action.mode.as_str()) {
                errs.push(format!(
                    "{apre}.mode 非法: {}（可选 auto/set/action）",
                    action.mode
                ));
            }
            let Some(cap) = pack.capabilities.get(&action.cap) else {
                errs.push(format!("{apre}.cap 不存在: {}", action.cap));
                continue;
            };
            if cap.kind == "listen" {
                errs.push(format!(
                    "{apre}.cap 是 listen 能力，不能作为 action: {}",
                    action.cap
                ));
            }
            if let Some(param) = &action.param {
                let Some(frame_name) = &cap.frame else {
                    errs.push(format!(
                        "{apre}.param 需要能力声明 frame（{}.frame 缺失）",
                        action.cap
                    ));
                    continue;
                };
                let Some(frame) = pack.frames.get(frame_name) else {
                    errs.push(format!("{apre}.param 引用的 frames.{frame_name} 不存在"));
                    continue;
                };
                if !frame.params.contains_key(param) {
                    errs.push(format!(
                        "{apre}.param 不在 frames.{frame_name}.params 里: {param}"
                    ));
                }
            }
        }
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(overlay: &str) -> DevicePack {
        let text = format!(
            r#"
[pack]
id = "test.overlay"
name = "测试"

[device]
vendor = "T"
model = "L"

[match]
vid = 0x1234
pid = 0x5678
product_regex = "^T"
usage_pages = [0xFF60]

[transport.windows]
frame_len = 32
recv_mode = "interrupt"
status = "unverified"

[capabilities.dpi]
kind = "write"
frame = "set_dpi"

[capabilities.battery]
kind = "listen"
channel = "status"

[frames.set_dpi]
bytes = "00 01"
params = {{ level = {{ type = "u8", range = {{ min = 1, max = 5 }} }} }}

[channels.status]
mode = "push"

{overlay}
"#
        );
        toml::from_str(&text).expect("测试包应能解析")
    }

    const OK: &str = r#"
[ui.overlay.regions.dpi]
name = "DPI"
wasm = "overlay/dpi.wasm"
size = [180, 96]

[ui.overlay.regions.dpi.actions.set]
cap = "dpi"
mode = "action"
param = "level"
"#;

    #[test]
    fn accepts_valid_region() {
        assert!(validate(&pack(OK)).is_empty());
    }

    #[test]
    fn rejects_unknown_action_cap() {
        let errs = validate(&pack(&OK.replace("cap = \"dpi\"", "cap = \"nope\"")));
        assert!(errs.iter().any(|e| e.contains("nope")), "{errs:?}");
    }

    #[test]
    fn rejects_listen_capability_action() {
        let errs = validate(&pack(&OK.replace("cap = \"dpi\"", "cap = \"battery\"")));
        assert!(errs.iter().any(|e| e.contains("listen")), "{errs:?}");
    }

    #[test]
    fn rejects_bad_action_mode() {
        let errs = validate(&pack(&OK.replace("mode = \"action\"", "mode = \"magic\"")));
        assert!(errs.iter().any(|e| e.contains("mode")), "{errs:?}");
    }

    #[test]
    fn rejects_wasm_traversal() {
        let errs = validate(&pack(&OK.replace("overlay/dpi.wasm", "../dpi.wasm")));
        assert!(errs.iter().any(|e| e.contains("wasm")), "{errs:?}");
    }

    #[test]
    fn rejects_bad_size() {
        let errs = validate(&pack(&OK.replace("size = [180, 96]", "size = [8, 96]")));
        assert!(errs.iter().any(|e| e.contains("size")), "{errs:?}");
    }

    #[test]
    fn rejects_param_not_in_frame() {
        let errs = validate(&pack(&OK.replace("param = \"level\"", "param = \"nope\"")));
        assert!(errs.iter().any(|e| e.contains("nope")), "{errs:?}");
    }

    #[test]
    fn rejects_bad_region_id() {
        let errs = validate(&pack(
            "[ui.overlay.regions.DPI]\nwasm = \"overlay/dpi.wasm\"\n",
        ));
        assert!(errs.iter().any(|e| e.contains("DPI")), "{errs:?}");
    }

    #[test]
    fn parses_into_ui_spec() {
        let p = pack(OK);
        let ui = p.ui.as_ref().expect("应有 [ui]");
        let overlay = ui.overlay.as_ref().expect("应有 overlay");
        assert!(overlay.regions.contains_key("dpi"));
    }
}

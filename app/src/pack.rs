//! 设备包（device.toml）的数据模型。
//!
//! 只解析 verify 工具需要的部分；其余字段保留但不强制，方便设备包逐步完善。

use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Deserialize)]
pub struct DevicePack {
    pub pack: PackMeta,
    pub device: DeviceInfo,
    #[serde(rename = "match")]
    pub matcher: MatchRule,
    #[serde(default)]
    pub transport: BTreeMap<String, Transport>,
    #[serde(default)]
    pub checksums: BTreeMap<String, Checksum>,
    #[serde(default)]
    pub wire: BTreeMap<String, Wire>,
    #[serde(default)]
    pub frames: BTreeMap<String, Frame>,
    #[serde(default)]
    pub flows: BTreeMap<String, Flow>,
    #[serde(default)]
    pub capabilities: BTreeMap<String, Capability>,
    #[serde(default)]
    pub channels: BTreeMap<String, Channel>,
    #[serde(default)]
    pub safety: Option<Safety>,
    #[serde(default)]
    pub ui: Option<UiSpec>,
}

#[derive(Debug, Deserialize)]
pub struct PackMeta {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub min_app: Option<String>,
    #[serde(default = "default_trust")]
    pub trust: String,
}

fn default_trust() -> String {
    "community".into()
}

#[derive(Debug, Deserialize)]
pub struct DeviceInfo {
    #[serde(default)]
    pub vendor: String,
    #[serde(default)]
    pub model: String,
    /// 设备是否支持读回真实状态
    #[serde(default)]
    pub readable: bool,
    #[serde(default)]
    pub notes: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct MatchRule {
    pub vid: u32,
    pub pid: PidList,
    #[serde(default)]
    pub product_regex: Option<String>,
    #[serde(default)]
    pub usage_pages: Vec<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum PidList {
    One(u32),
    Many(Vec<u32>),
}

impl PidList {
    pub fn contains(&self, pid: u16) -> bool {
        match self {
            PidList::One(v) => *v as u16 == pid,
            PidList::Many(v) => v.iter().any(|x| *x as u16 == pid),
        }
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct Transport {
    /// `locate = { mi = 3 }` 之类的定位信息
    #[serde(default)]
    pub locate: Option<toml::Value>,
    #[serde(default)]
    pub report_id: Option<u32>,
    /// 用于在 hidapi 枚举结果里定位到正确集合（0xFF00/0x0E 之类）
    #[serde(default)]
    pub usage: Option<u32>,
    /// Windows API 需要报告 ID 前缀但线上帧没有时，填这个字节（T88 为 0x00）
    #[serde(default)]
    pub api_prefix: Option<u32>,
    #[serde(default)]
    pub frame_len: Option<usize>,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default)]
    pub recv_mode: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Checksum {
    pub algo: String,
    #[serde(default)]
    pub span: Option<String>,
    #[serde(default)]
    pub target: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct Wire {
    /// 每个 token 是 ["name", arg...]
    pub tokens: Vec<Vec<toml::Value>>,
    #[serde(default)]
    pub checksum: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Frame {
    #[serde(default)]
    pub name: Option<String>,
    pub bytes: String,
    #[serde(default)]
    pub checksum: Option<String>,
    #[serde(default)]
    pub params: BTreeMap<String, FrameParam>,
}

#[derive(Debug, Deserialize)]
pub struct FrameParam {
    #[serde(default)]
    pub r#type: Option<String>,
    #[serde(default)]
    pub range: Option<ParamRange>,
    /// 枚举值的显示名（如灯效编号 → 名字）；UI 据此生成菜单
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct ParamRange {
    pub min: i64,
    pub max: i64,
}

#[derive(Debug, Deserialize)]
pub struct Flow {
    #[serde(default)]
    pub send: Option<toml::Value>,
    #[serde(default)]
    pub recv: Option<toml::Value>,
    #[serde(default)]
    pub extract: Option<toml::Value>,
}

#[derive(Debug, Deserialize)]
pub struct Capability {
    #[serde(default)]
    pub name: Option<String>,
    pub kind: String,
    #[serde(default)]
    pub read_addr: Option<u32>,
    /// 读帧的长度字段（雷柏 `a5 a4 <len> <addr>` 里的 len）
    #[serde(default)]
    pub read_len: Option<usize>,
    #[serde(default)]
    pub write_addr: Option<u32>,
    #[serde(default)]
    pub write_payload: Option<PayloadSpec>,
    #[serde(default)]
    pub flow_read: Option<String>,
    #[serde(default)]
    pub flow_write: Option<String>,
    #[serde(default)]
    pub frame: Option<String>,
    #[serde(default)]
    pub allowed_offsets: Vec<usize>,
    #[serde(default)]
    pub field: Option<FieldSpec>,
    /// 写载荷里被修改的字段（注意：读应答的偏移通常比它大 4，因为有状态头）
    #[serde(default)]
    pub write_field: Option<FieldSpec>,
    /// 该能力控制固定帧里的哪个参数（UI 据此生成子菜单）
    #[serde(default)]
    pub param: Option<String>,
    /// 与其他能力合并在同一个菜单子项下（例如"静态恒亮"与"动态灯效"同属「灯效」）
    #[serde(default)]
    pub group: Option<String>,
    /// 同一组内的排序（小的在前）
    #[serde(default)]
    pub order: Option<i64>,
    /// listen 类能力由哪个通道驱动（引用 channels.*）
    #[serde(default)]
    pub channel: Option<String>,
    /// 数值区间（没有 labels 时 UI 用它画滑杆）
    #[serde(default)]
    pub range: Option<ParamRange>,
    #[serde(default)]
    pub unit: Option<String>,
    /// 给用户看的说明（UI 提示、菜单 tooltip）
    #[serde(default)]
    pub ui_hint: Option<String>,
    /// 枚举值的显示名，如 { 0 = "400", 1 = "800" }；UI 据此生成菜单。
    /// 用字符串键是因为 TOML 的键本质是字符串。
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct PayloadSpec {
    pub len: usize,
    #[serde(default)]
    pub fill: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FieldSpec {
    pub offset: usize,
    pub r#type: String,
    #[serde(default)]
    pub unit: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Channel {
    #[serde(default)]
    pub report_id: Option<u32>,
    /// 用于在 hidapi 枚举结果里定位到正确集合
    #[serde(default)]
    pub usage: Option<u32>,
    #[serde(default)]
    pub usage_page: Option<u32>,
    #[serde(default)]
    pub frame_len: Option<usize>,
    /// Windows API 需要报告 ID 前缀、但线上帧没有时填这个字节
    #[serde(default)]
    pub api_prefix: Option<u32>,
    /// `push` = 设备主动推；`poll` = 需要主动发帧去问
    #[serde(default = "default_channel_mode")]
    pub r#mode: String,
    /// poll 模式下用哪个 flow 发请求
    #[serde(default)]
    pub flow: Option<String>,
    /// 收到的帧是否**包含**报告 ID（雷柏状态报告含 0x07；T88 心跳不含）
    /// 不显式声明就只能靠猜，而"首字节等于报告 ID"这种启发式会把
    /// 恰好以该值开头的正常帧误剥（T88 首字节就是 0x20）
    #[serde(default)]
    pub frame_includes_report_id: bool,
    #[serde(default)]
    pub interval_hint_s: Option<u32>,
}

fn default_channel_mode() -> String {
    "push".to_string()
}

/// 设备自带界面的使用方式
#[derive(Debug, Deserialize)]
pub struct UiSpec {
    /// `replace`（默认）= 用设备界面替换容器的通用渲染器
    /// `generic`       = 忽略设备界面，始终用容器通用渲染器（保持统一外观）
    #[serde(default = "default_ui_mode")]
    pub mode: String,
}

fn default_ui_mode() -> String {
    "replace".to_string()
}

#[derive(Debug, Deserialize)]
pub struct Safety {
    #[serde(default)]
    pub backup_before_write: Option<bool>,
    #[serde(default)]
    pub verify_after_write: Option<bool>,
    #[serde(default)]
    pub rollback_on_mismatch: Option<bool>,
}

pub fn load(path: &str) -> Result<DevicePack, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("读取失败: {e}"))?;
    toml::from_str(&text).map_err(|e| format!("TOML 解析失败: {e}"))
}

/// 基本 schema 检查（L1 闸门）。
pub fn validate(p: &DevicePack) -> Vec<String> {
    let mut errs = Vec::new();
    if p.pack.id.is_empty() {
        errs.push("pack.id 不能为空".into());
    }
    if p.matcher.product_regex.is_none() {
        errs.push("match.product_regex 必填（防借壳 VID）".into());
    }
    if p.matcher.usage_pages.is_empty() {
        errs.push("match.usage_pages 必填（确认厂商通道存在）".into());
    }
    let win = p.transport.get("windows");
    match win {
        None => errs.push("缺少 [transport.windows]".into()),
        Some(t) => {
            if t.frame_len.is_none() {
                errs.push("transport.windows.frame_len 必填".into());
            }
            if t.recv_mode.is_none() {
                errs.push("transport.windows.recv_mode 必填（control | interrupt）".into());
            }
            if let Some(s) = &t.status {
                if !["verified", "unverified", "unsupported"].contains(&s.as_str()) {
                    errs.push(format!("transport.windows.status 取值非法: {s}"));
                }
            } else {
                errs.push("transport.windows.status 必填".into());
            }
        }
    }
    // 写能力必须声明授权偏移（否则写闸门无从执行）
    for (name, cap) in &p.capabilities {
        if cap.kind == "write" || cap.kind == "read_write" {
            if cap.allowed_offsets.is_empty() && cap.frame.is_none() {
                errs.push(format!(
                    "capabilities.{name} 是写能力，但没有 allowed_offsets（写闸门无法执行）"
                ));
            }
        }
    }
    // frame 名称引用必须存在
    for (name, cap) in &p.capabilities {
        if let Some(f) = &cap.frame {
            if !p.frames.contains_key(f) {
                errs.push(format!("capabilities.{name}.frame 引用了不存在的 frames.{f}"));
            }
        }
    }
    errs
}

/// 自动发现设备包目录（CLI 与 GUI 共用）。
///
/// 查找顺序：当前工作目录 → exe 同级 → 从 exe 目录逐级向上 5 层。
/// 都是找 `devices/` 下的子目录（含 device.toml 的）。
pub fn discover_dirs() -> Vec<String> {
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        roots.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..5 {
            let Some(d) = dir else { break };
            roots.push(d.clone());
            dir = d.parent().map(|p| p.to_path_buf());
        }
    }

    for root in roots {
        let base = root.join("devices");
        let Ok(rd) = std::fs::read_dir(&base) else { continue };
        let mut found: Vec<String> = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            if p.join("device.toml").is_file() {
                if let Some(s) = p.to_str() {
                    found.push(s.to_string());
                }
            }
        }
        if !found.is_empty() {
            found.sort();
            return found;
        }
    }
    Vec::new()
}

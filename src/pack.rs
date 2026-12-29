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
    /// 状态槽的初始状态：没有本程序记忆时，界面按它回显、引擎按它兜底。
    /// 它不是设备真值，只是设备包声明的"推荐起点"；**不会自动写给设备**。
    #[serde(default)]
    pub initial: BTreeMap<String, InitialState>,
}

/// `[initial.<slot>]`：某个状态槽的初始状态。
#[derive(Debug, Deserialize)]
pub struct InitialState {
    /// 初始帧（必须属于同一个状态槽，即 `frames.<frame>.memorize == <slot>`）
    pub frame: String,
    /// 该帧的参数初值
    #[serde(default)]
    pub params: BTreeMap<String, i64>,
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
    /// 可选设备类型，仅用于通用图标/展示分类，不影响协议：mouse / keyboard /
    /// gamepad / headset / default。缺省时宿主会尝试按 HID usage 推断。
    #[serde(default)]
    pub r#type: Option<String>,
    /// 设备是否支持读回真实状态
    #[serde(default)]
    pub readable: bool,
    /// 设备包支持的平台；缺省 = `["windows"]`（兼容现有包）。
    /// 每个平台必须有对应的 `[transport.<os>]`（见 `platform` 模块）。
    #[serde(default)]
    pub platforms: Vec<String>,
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
    /// 允许匹配的传输（`usb` / `bluetooth` / `i2c` / `spi`）。
    /// 空 = 不限；三模设备可以只放行 usb（4G/有线），蓝牙模式在 UI 里明确提示。
    #[serde(default)]
    pub bus: Vec<String>,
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
    /// 该宿主系统下**可配置**的传输；空 = 不限。
    /// `[match] bus` 决定"认不认这台设备"，这里决定"在这个宿主上能不能配置"。
    #[serde(default)]
    pub buses: Vec<String>,
}

/// 传输名是否在允许列表里（空列表 = 不限）。
pub fn bus_allowed(allowed: &[String], bus: &str) -> bool {
    allowed.is_empty() || allowed.iter().any(|b| b.eq_ignore_ascii_case(bus))
}

/// 合法传输名
pub const BUS_NAMES: [&str; 4] = ["usb", "bluetooth", "i2c", "spi"];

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
    /// 这一帧属于哪个"状态槽"（如灯光用 `light`）。
    ///
    /// 写成功后把「帧名 + 用到的参数」记进 state.toml；后续控制**同一个槽**
    /// 的能力（例如只改亮度）会沿用槽里那一帧，而不是拿默认值把别的参数覆盖掉。
    /// 设备只写、读不到当前状态时，这是唯一能保证"改亮度不换灯效"的办法。
    #[serde(default)]
    pub memorize: Option<String>,
    /// 该帧表示"关闭 / 无状态"：不写入状态槽记忆。
    /// 这样关灯之后仍然记得上次的灯效，开灯能原样恢复。
    #[serde(default)]
    pub off: bool,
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
    /// 没有调用方参数、也没有记忆时的默认值（不写则用 range.min）
    #[serde(default)]
    pub default: Option<i64>,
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
    /// 读应答的前缀/状态头长度（字节），默认 4（如雷柏的 `01 00 00 00`）。
    /// `run_set` 用它在应答里切出旧配置载荷；读字段偏移仍按完整应答计。
    #[serde(default)]
    pub read_prefix_len: Option<usize>,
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
    /// 重发状态槽里记下的最后一帧（例：开灯 = 恢复上次的灯效与亮度）。
    /// 记忆为空时用 `fallback_frame` / `frame`。
    #[serde(default)]
    pub restore: Option<String>,
    /// 表格型能力（`kind = "table"`）：一段固定长度的配置区，按行列解释。
    #[serde(default)]
    pub table: Option<TableSpec>,
    /// 记忆为空、或当前帧不含本能力控制的参数时，改用的兜底帧。
    /// 例：从没用过灯光时调亮度 → 直接发"静态恒亮 + 该亮度"，而不是猜灯效编号。
    #[serde(default)]
    pub fallback_frame: Option<String>,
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

/// 表格型能力：一段配置区（`item_len × count` 字节）按行解释。
///
/// 典型用途：手柄按键映射、摇杆曲线、多套 profile。容器不知道表里是什么，
/// 只知道"每行多少字节、每列在哪、什么类型"。
#[derive(Debug, Clone, Deserialize)]
pub struct TableSpec {
    /// 每行字节数
    pub item_len: usize,
    /// 行数
    pub count: usize,
    #[serde(default)]
    pub columns: BTreeMap<String, Column>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Column {
    /// 行内偏移
    pub offset: usize,
    /// 字节宽度（1 = u8，2 = u16le；默认 1）
    #[serde(default = "one")]
    pub len: usize,
    /// 类型：`u8`（默认）或 `u16le`
    #[serde(default)]
    pub r#type: Option<String>,
    /// 取值 → 显示名（按键/功能名）
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

fn one() -> usize {
    1
}

impl TableSpec {
    pub fn bytes(&self) -> usize {
        self.item_len * self.count
    }

    /// 某一行的字节范围
    pub fn row_range(&self, row: usize) -> std::ops::Range<usize> {
        let start = row * self.item_len;
        start..start + self.item_len
    }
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
    /// `[ui.taskbar]`：任务栏电量条可选的设备自带图标。
    #[serde(default)]
    pub taskbar: Option<TaskbarUiSpec>,
    /// `[ui.overlay.*]`：悬浮窗片区声明（可选）
    #[serde(default)]
    pub overlay: Option<crate::overlay_spec::OverlaySpec>,
}

#[derive(Debug, Default, Deserialize)]
pub struct TaskbarUiSpec {
    /// 相对设备包 `ui/` 目录的图标文件；宿主只读取该目录内的 PNG/JPEG。
    #[serde(default)]
    pub icon: Option<String>,
}

pub fn valid_device_type(value: &str) -> bool {
    matches!(
        value,
        "mouse" | "keyboard" | "gamepad" | "headset" | "default"
    )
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
    if let Some(ty) = &p.device.r#type {
        if !valid_device_type(ty) {
            errs.push(format!(
                "[device] type 取值非法: {ty}（可选 mouse / keyboard / gamepad / headset / default）"
            ));
        }
    }
    if let Some(icon) =
        p.ui.as_ref()
            .and_then(|ui| ui.taskbar.as_ref())
            .and_then(|tb| tb.icon.as_deref())
    {
        let path = std::path::Path::new(icon);
        let bad_component = path.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        });
        let ext_ok = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg"));
        if icon.trim().is_empty() || bad_component || !ext_ok {
            errs.push(format!(
                "[ui.taskbar].icon 必须是 ui/ 下的相对 PNG/JPEG 路径: {icon}"
            ));
        }
    }
    if p.matcher.product_regex.is_none() {
        errs.push("match.product_regex 必填（防借壳 VID）".into());
    }
    if p.matcher.usage_pages.is_empty() {
        errs.push("match.usage_pages 必填（确认厂商通道存在）".into());
    }
    // 逐平台校验：先确认平台名合法，再要求对应 transport 完整。
    for os in crate::platform::effective_platforms(p) {
        if !crate::platform::KNOWN_PLATFORMS.contains(&os.as_str()) {
            errs.push(format!(
                "[device] platforms 取值非法: {os}（可选 windows / linux / macos）"
            ));
            continue;
        }
        match p.transport.get(&os) {
            None => errs.push(format!("缺少 [transport.{os}]")),
            Some(t) => {
                if t.frame_len.is_none() {
                    errs.push(format!("transport.{os}.frame_len 必填"));
                }
                if t.recv_mode.is_none() {
                    errs.push(format!(
                        "transport.{os}.recv_mode 必填（control | interrupt）"
                    ));
                }
                if let Some(s) = &t.status {
                    if !["verified", "unverified", "unsupported"].contains(&s.as_str()) {
                        errs.push(format!("transport.{os}.status 取值非法: {s}"));
                    }
                } else {
                    errs.push(format!("transport.{os}.status 必填"));
                }
            }
        }
    }
    // table 能力必须自洽
    for (name, cap) in &p.capabilities {
        if let Some(prefix) = cap.read_prefix_len {
            if prefix > 64 {
                errs.push(format!(
                    "capabilities.{name}.read_prefix_len={prefix} 过大（最多 64 字节）"
                ));
            }
        }
        if cap.kind != "table" {
            if cap.table.is_some() {
                errs.push(format!(
                    "capabilities.{name} 声明了 table，但 kind = {}（应为 table）",
                    cap.kind
                ));
            }
            continue;
        }
        let Some(t) = &cap.table else {
            errs.push(format!(
                "capabilities.{name} 是 table 能力，但缺少 [capabilities.{name}.table]"
            ));
            continue;
        };
        if t.item_len == 0 || t.count == 0 {
            errs.push(format!(
                "capabilities.{name}.table 的 item_len/count 不能为 0"
            ));
        }
        if t.columns.is_empty() {
            errs.push(format!("capabilities.{name}.table 至少声明一列"));
        }
        for (col, spec) in &t.columns {
            let w = spec.len.max(1);
            if spec.offset + w > t.item_len {
                errs.push(format!(
                    "capabilities.{name}.table.columns.{col} 超出 item_len（offset {} + len {} > {}）",
                    spec.offset, w, t.item_len
                ));
            }
            if let Some(ty) = &spec.r#type {
                if !["u8", "u16le"].contains(&ty.as_str()) {
                    errs.push(format!(
                        "capabilities.{name}.table.columns.{col}.type 非法: {ty}（可选 u8 / u16le）"
                    ));
                }
                if ty == "u16le" && w != 2 {
                    errs.push(format!(
                        "capabilities.{name}.table.columns.{col} 是 u16le 但 len != 2"
                    ));
                }
            }
        }
        if cap.flow_read.is_none() || cap.flow_write.is_none() {
            errs.push(format!(
                "capabilities.{name} 是 table 能力，必须声明 flow_read 与 flow_write"
            ));
        }
        if cap.write_addr.is_none() || cap.read_addr.is_none() {
            errs.push(format!(
                "capabilities.{name} 是 table 能力，必须声明 read_addr / write_addr"
            ));
        }
    }

    // 传输名必须合法
    for b in &p.matcher.bus {
        if !BUS_NAMES.iter().any(|x| x.eq_ignore_ascii_case(b)) {
            errs.push(format!(
                "match.bus 取值非法: {b}（可选 {}）",
                BUS_NAMES.join(" / ")
            ));
        }
    }
    for (os, t) in &p.transport {
        for b in &t.buses {
            if !BUS_NAMES.iter().any(|x| x.eq_ignore_ascii_case(b)) {
                errs.push(format!(
                    "transport.{os}.buses 取值非法: {b}（可选 {}）",
                    BUS_NAMES.join(" / ")
                ));
            }
        }
    }

    // `readable` 是给应用和用户的承诺：声明只写，就不能有"读能力"，
    // 否则运行期只会得到一句"读失败"，用户也不知道该信谁。
    if !p.device.readable {
        for (name, cap) in &p.capabilities {
            if matches!(cap.kind.as_str(), "read" | "read_write") {
                errs.push(format!(
                    "capabilities.{name} 是 {} 能力，但 [device] readable = false（设备读不回状态）",
                    cap.kind
                ));
            }
        }
    }

    // 写能力必须声明授权偏移（否则写闸门无从执行）
    for (name, cap) in &p.capabilities {
        if (cap.kind == "write" || cap.kind == "read_write")
            && cap.allowed_offsets.is_empty()
            && cap.frame.is_none()
        {
            errs.push(format!(
                "capabilities.{name} 是写能力，但没有 allowed_offsets（写闸门无法执行）"
            ));
        }
    }
    // frame 名称引用必须存在
    for (name, cap) in &p.capabilities {
        if let Some(f) = &cap.frame {
            if !p.frames.contains_key(f) {
                errs.push(format!(
                    "capabilities.{name}.frame 引用了不存在的 frames.{f}"
                ));
            }
        }
        if let Some(f) = &cap.fallback_frame {
            if !p.frames.contains_key(f) {
                errs.push(format!(
                    "capabilities.{name}.fallback_frame 引用了不存在的 frames.{f}"
                ));
            }
        }
        if let Some(slot) = &cap.restore {
            if slot.is_empty() {
                errs.push(format!("capabilities.{name}.restore 不能为空"));
            }
            if cap.frame.is_none() && cap.fallback_frame.is_none() {
                errs.push(format!(
                    "capabilities.{name} 是 restore 能力，但没有 fallback_frame（记忆为空时无帧可发）"
                ));
            }
            if cap.param.is_some() {
                errs.push(format!(
                    "capabilities.{name} 同时声明了 restore 和 param（前者整帧恢复，后者改单个参数，语义冲突）"
                ));
            }
        }
    }
    // 初始状态：[initial.<slot>] 必须和帧的状态槽一致，参数必须在帧里、值在区间内
    for (slot, init) in &p.initial {
        match p.frames.get(&init.frame) {
            None => errs.push(format!(
                "initial.{slot}.frame 引用了不存在的 frames.{}",
                init.frame
            )),
            Some(fr) => {
                match &fr.memorize {
                    Some(m) if m == slot => {}
                    Some(m) => errs.push(format!(
                        "initial.{slot}.frame = frames.{}，但该帧的 memorize = \"{m}\"（槽名不一致）",
                        init.frame
                    )),
                    None => errs.push(format!(
                        "initial.{slot}.frame = frames.{}，但该帧没有声明 memorize",
                        init.frame
                    )),
                }
                for (pname, pv) in &init.params {
                    match fr.params.get(pname) {
                        None => errs.push(format!(
                            "initial.{slot}.params.{pname} 不在 frames.{}.params 里",
                            init.frame
                        )),
                        Some(spec) => {
                            if let Some(r) = &spec.range {
                                if *pv < r.min || *pv > r.max {
                                    errs.push(format!(
                                        "initial.{slot}.params.{pname} = {pv} 超出区间 {}..{}",
                                        r.min, r.max
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 状态槽声明
    for (name, fr) in &p.frames {
        if let Some(slot) = &fr.memorize {
            if slot.is_empty() {
                errs.push(format!("frames.{name}.memorize 不能为空"));
            }
        }
    }
    errs.extend(crate::overlay_spec::validate(p));
    errs
}

/// 设备包目录：**只从数据目录下的 `devices/` 读**。
///
/// 这是刻意的：设备包是外部资源，安装包不携带、程序不复制、更不"猜哪份新"。
/// 数据目录的位置由 [`crate::settings`] 决定（默认 `%APPDATA%\crosshid`），
/// 所以同一台机器上只可能有一个生效的设备包目录，不会出现
/// "exe 旁边有个旧副本、仓库里有个新副本，读了旧的那份"这种问题。
pub fn discover_dirs() -> Vec<String> {
    discover_dirs_verbose().0
}

/// 同 [`discover_dirs`]，额外返回来源目录（供界面显示"这次读的是哪"）。
pub fn discover_dirs_verbose() -> (Vec<String>, String) {
    /// 扫一个根目录下的 `devices/`
    fn scan(base: &std::path::Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(base) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.join("device.toml").is_file() {
                if let Some(s) = p.to_str() {
                    out.push(s.to_string());
                }
            }
        }
    }

    let main = crate::settings::devices_dir();
    let mut found: Vec<String> = Vec::new();
    let mut bases = vec![main.clone()];
    bases.extend(
        crate::settings::extra_devices_dirs()
            .into_iter()
            .map(|root| root.join("devices")),
    );
    for base in &bases {
        scan(base, &mut found);
    }
    found.sort();
    found.dedup();

    let hint = if bases.len() > 1 {
        format!(
            "{}（另有 {} 个额外设备包目录）",
            main.to_string_lossy(),
            bases.len() - 1
        )
    } else {
        main.to_string_lossy().to_string()
    };
    (found, hint)
}

// ---------------------------------------------------------------- 数据目录扫描

/// 单个设备包的扫描结果（设置界面「校验」与 `crosshid settings --scan` 共用）。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackScan {
    pub id: String,
    pub name: String,
    pub version: String,
    /// 设备能否读回真实状态（`[device] readable`）：应用与用户据此决定
    /// "显示的是实时值还是本程序上次设置"
    pub readable: bool,
    /// 设备包声明的平台（缺省 windows）
    pub platforms: Vec<String>,
    /// 当前 OS 是否支持（在 platforms 里且 transport 存在）
    pub supported_here: bool,
    /// 解析或 schema 校验失败时的错误（成功为 None）
    pub error: Option<String>,
}

/// 扫描一个数据目录，回答"这个目录里有什么"。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanOutcome {
    pub data_dir: String,
    pub devices_dir: String,
    pub packs: Vec<PackScan>,
    /// `<数据目录>/state.toml` 是否已存在（改目录时会被复制过去）
    pub state_file: bool,
    pub error: Option<String>,
}

/// 扫描 `<dir>/devices/` 下的设备包。不修改任何文件。
pub fn scan_data_dir(raw: &str) -> ScanOutcome {
    let dir = std::path::PathBuf::from(raw.trim());
    let devices = dir.join("devices");
    let mut packs: Vec<PackScan> = Vec::new();
    let mut error: Option<String> = None;

    if !dir.exists() {
        error = Some(format!("目录不存在：{}（应用时会自动创建）", dir.display()));
    } else if !devices.is_dir() {
        error = Some(format!(
            "目录下没有 devices 子目录：{}（应用时会自动创建）",
            devices.display()
        ));
    } else if let Ok(rd) = std::fs::read_dir(&devices) {
        let mut subdirs: Vec<std::path::PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("device.toml").is_file())
            .collect();
        subdirs.sort();
        for d in subdirs {
            let toml_path = d.join("device.toml");
            let Some(toml_str) = toml_path.to_str() else {
                continue;
            };
            match load(toml_str) {
                Ok(p) => {
                    let errs = validate(&p);
                    packs.push(PackScan {
                        id: p.pack.id.clone(),
                        name: p.pack.name.clone(),
                        version: p.pack.version.clone().unwrap_or_default(),
                        readable: p.device.readable,
                        platforms: crate::platform::effective_platforms(&p),
                        supported_here: crate::platform::supported_here(&p),
                        error: if errs.is_empty() {
                            None
                        } else {
                            Some(errs.join("；"))
                        },
                    });
                }
                Err(e) => packs.push(PackScan {
                    id: d
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    name: String::new(),
                    version: String::new(),
                    readable: false,
                    platforms: Vec::new(),
                    supported_here: false,
                    error: Some(e),
                }),
            }
        }
        if packs.is_empty() {
            error = Some(format!(
                "{} 下没有找到设备包（每个设备应是一个含 device.toml 的子目录）",
                devices.display()
            ));
        }
    }

    ScanOutcome {
        data_dir: dir.to_string_lossy().to_string(),
        devices_dir: devices.to_string_lossy().to_string(),
        packs,
        state_file: dir.join("state.toml").is_file(),
        error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(initial: &str) -> String {
        format!(
            r#"
[pack]
id = "test.initial"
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

[checksums.body]
algo = "sum8"
span = "0..31"
target = 31

[frames.static]
bytes = "05 10 00 01 ff ff ff 00 00 00 00 00 {{level}} 03 00 00 00 aa 55"
checksum = "body"
memorize = "light"
params = {{ level = {{ type = "u8", range = {{ min = 1, max = 5 }} }} }}

[frames.plain]
bytes = "05 10 00 02 00 00 00 00 00 00 00 00 00 00 00 00 00 aa 55"
checksum = "body"

[frames.off]
bytes = "05 10 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 aa 55"
checksum = "body"
memorize = "light"
off = true

{initial}
"#
        )
    }

    fn validate_with(initial: &str) -> Vec<String> {
        let p: DevicePack = toml::from_str(&base(initial)).expect("TOML 应能解析");
        validate(&p)
    }

    #[test]
    fn initial_ok() {
        let errs = validate_with("[initial.light]\nframe = \"static\"\nparams = { level = 3 }");
        assert!(errs.is_empty(), "不应有错误: {errs:?}");
    }

    #[test]
    fn initial_frame_must_belong_to_slot() {
        let errs = validate_with("[initial.light]\nframe = \"plain\"");
        assert!(
            errs.iter().any(|e| e.contains("memorize")),
            "槽名不一致应报错: {errs:?}"
        );
    }

    #[test]
    fn initial_param_must_exist_in_frame() {
        let errs = validate_with("[initial.light]\nframe = \"static\"\nparams = { effect = 3 }");
        assert!(
            errs.iter().any(|e| e.contains("effect")),
            "未知参数应报错: {errs:?}"
        );
    }

    #[test]
    fn initial_param_must_be_in_range() {
        let errs = validate_with("[initial.light]\nframe = \"static\"\nparams = { level = 9 }");
        assert!(
            errs.iter().any(|e| e.contains("超出区间")),
            "越界应报错: {errs:?}"
        );
    }

    #[test]
    fn initial_frame_must_exist() {
        let errs = validate_with("[initial.light]\nframe = \"nope\"");
        assert!(
            errs.iter().any(|e| e.contains("nope")),
            "不存在的帧应报错: {errs:?}"
        );
    }

    fn minimal_pack(readable: bool, kind: &str) -> DevicePack {
        let text = format!(
            r#"
[pack]
id = "test.readable"
name = "测试"

[device]
vendor = "T"
model = "L"
readable = {readable}

[match]
vid = 0x1234
pid = 0x5678
product_regex = "^T"
usage_pages = [0xFF60]

[transport.windows]
frame_len = 32
recv_mode = "interrupt"
status = "unverified"

[capabilities.x]
kind = "{kind}"
"#
        );
        toml::from_str(&text).expect("应能解析")
    }

    /// 声明只写，就不能有读能力：否则用户看到的"只写"是假的。
    #[test]
    fn write_only_must_not_declare_read_capability() {
        let errs = validate(&minimal_pack(false, "read"));
        assert!(
            errs.iter().any(|e| e.contains("readable = false")),
            "只写设备声明读能力应报错: {errs:?}"
        );
    }

    /// 可回读设备声明读能力：合法。
    #[test]
    fn readable_device_may_declare_read_capability() {
        let errs = validate(&minimal_pack(true, "read"));
        assert!(errs.is_empty(), "不应有错误: {errs:?}");
    }
}

#[cfg(test)]
mod table_tests {
    use super::*;

    fn pack_with(table_line: &str, cap_extra: &str) -> String {
        let template = r#"
[pack]
id = "test.table"
name = "测试表"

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
recv_mode = "control"
status = "unverified"

[checksums.none]
algo = "none"

[wire.read]
tokens = [["const", 0xA5]]
checksum = "none"

[wire.write]
tokens = [["const", 0xA5], ["payload"]]
checksum = "none"

[flows.r]
send = "read"
recv = { timeout_ms = 1 }

[flows.w]
send = "write"
recv = { timeout_ms = 1 }

[capabilities.keymap]
kind = "table"
flow_read = "r"
flow_write = "w"
read_addr = 0x0400
write_addr = 0x0400
read_len = 8
__TABLE__
__CAP__
"#;
        template
            .replace("__TABLE__", table_line)
            .replace("__CAP__", cap_extra)
    }

    fn validate_text(text: &str) -> Vec<String> {
        let p: DevicePack = toml::from_str(text).expect("TOML 应能解析");
        validate(&p)
    }

    #[test]
    fn table_ok() {
        let text = pack_with(
            r#"table = { item_len = 2, count = 4, columns = { key = { offset = 0 }, action = { offset = 1, labels = { "1" = "左键" } } } }"#,
            "",
        );
        let errs = validate_text(&text);
        assert!(errs.is_empty(), "不应有错误: {errs:?}");
    }

    #[test]
    fn table_kind_requires_spec() {
        let text = pack_with("", "");
        let errs = validate_text(&text);
        assert!(
            errs.iter().any(|e| e.contains("缺少")),
            "缺 table 应报错: {errs:?}"
        );
    }

    #[test]
    fn table_column_must_fit_item_len() {
        let text = pack_with(
            r#"table = { item_len = 2, count = 4, columns = { key = { offset = 1, len = 2 } } }"#,
            "",
        );
        let errs = validate_text(&text);
        assert!(
            errs.iter().any(|e| e.contains("超出 item_len")),
            "越界应报错: {errs:?}"
        );
    }

    #[test]
    fn table_u16_requires_len_2() {
        let text = pack_with(
            r#"table = { item_len = 4, count = 2, columns = { action = { offset = 1, len = 1, type = "u16le" } } }"#,
            "",
        );
        let errs = validate_text(&text);
        assert!(
            errs.iter().any(|e| e.contains("len != 2")),
            "u16le 宽度错应报错: {errs:?}"
        );
    }

    #[test]
    fn table_requires_flows_and_addrs() {
        let text = pack_with(
            r#"table = { item_len = 2, count = 2, columns = { key = { offset = 0 } } }"#,
            "",
        );
        let text = text
            .replace("flow_read = \"r\"\n", "")
            .replace("read_addr = 0x0400\n", "");
        let errs = validate_text(&text);
        assert!(
            errs.iter().any(|e| e.contains("flow_read")),
            "缺 flow 应报错: {errs:?}"
        );
        assert!(
            errs.iter().any(|e| e.contains("read_addr")),
            "缺 addr 应报错: {errs:?}"
        );
    }
}

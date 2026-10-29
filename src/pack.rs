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

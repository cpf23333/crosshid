//! HID 传输层（hidapi）。
//!
//! 三平台统一：Windows 走 SetupAPI + hid.dll，Linux 走 hidraw，macOS 走 IOKit。
//! `hidapi` crate 把这些差异抹平，所以我们只关心两件事：
//!
//! 1. **用哪个 API 发**：控制管道（`send_output_report`）还是中断端点（`write`）
//! 2. **用哪个 API 收**：控制管道（`get_input_report`）还是中断端点（`read_timeout`）
//!
//! 这由设备包的 `transport.<os>.recv_mode` 决定：
//!
//! | recv_mode | 发送 | 接收 | 设备 |
//! |---|---|---|---|
//! | `control` | `send_output_report` | `get_input_report` | 雷柏 VT9（官方驱动走控制管道） |
//! | `interrupt` | `write` | `read_timeout` | 狼途 T88（中断端点 0x05/0x85） |
//!
//! ## 报告 ID 前缀
//!
//! Windows 的 HID API 要求缓冲区首字节是报告 ID：
//! * 雷柏：报告 ID `0x06` **本来就是线上帧的第一个字节**，不需要额外处理。
//! * T88：线上帧 32 字节没有报告 ID，但 API 需要补一个 `0x00`，
//!   由设备包的 `api_prefix` 声明。

use hidapi::{HidApi, HidDevice};

use crate::pack::DevicePack;
use crate::transport::Transport;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RecvMode {
    Control,
    Interrupt,
}

impl RecvMode {
    pub fn parse(s: &str) -> RecvMode {
        if s.eq_ignore_ascii_case("interrupt") {
            RecvMode::Interrupt
        } else {
            RecvMode::Control
        }
    }
}

pub struct HidTransport {
    dev: HidDevice,
    mode: RecvMode,
    /// API 要求的前缀字节（线上帧不含报告 ID 时用）
    api_prefix: Option<u8>,
    /// 读缓冲区长度（含前缀）
    read_len: usize,
    /// 控制管道 GET_REPORT 时缓冲区首字节必须填报告 ID（踩过坑）
    report_id: Option<u8>,
}

impl HidTransport {
    /// 按设备包声明打开设备。
    pub fn open(pack: &DevicePack) -> Result<Self, String> {
        let win = pack.transport_here()?;
        let frame_len = win.frame_len.unwrap_or(0);
        let usage = win.usage.map(|v| v as u16);
        let api_prefix = win.api_prefix.map(|v| v as u8);
        let mode = RecvMode::parse(win.recv_mode.as_deref().unwrap_or("control"));
        let read_len = frame_len + usize::from(api_prefix.is_some());

        let api = HidApi::new().map_err(|e| format!("hidapi 初始化失败: {e}"))?;

        // 收集候选：先按 VID/PID，再按 usage page / usage 收窄
        let pids: Vec<u16> = match &pack.matcher.pid {
            crate::pack::PidList::One(v) => vec![*v as u16],
            crate::pack::PidList::Many(v) => v.iter().map(|x| *x as u16).collect(),
        };
        let usage_pages: Vec<u16> = pack.matcher.usage_pages.iter().map(|v| *v as u16).collect();

        // `locate = { mi = 3 }`：接口号能唯一区分 0xFF60（33B）和 0xFF59（65B）——
        // 这两个接口的 usage 都是 0x61，只按 usage 过滤会开错（实测踩过）
        let want_mi: Option<i32> = win
            .locate
            .as_ref()
            .and_then(|v| v.as_table())
            .and_then(|t| t.get("mi"))
            .and_then(|v| v.as_integer())
            .map(|v| v as i32);

        let mut candidates: Vec<&hidapi::DeviceInfo> = Vec::new();
        for info in api.device_list() {
            if info.vendor_id() as u32 != pack.matcher.vid {
                continue;
            }
            if !pids.contains(&info.product_id()) {
                continue;
            }
            if !usage_pages.is_empty() && !usage_pages.contains(&info.usage_page()) {
                continue;
            }
            if let Some(mi) = want_mi {
                if info.interface_number() != mi {
                    continue;
                }
            }
            candidates.push(info);
        }
        if let Some(u) = usage {
            candidates.retain(|i| i.usage() == u);
        }

        // 传输过滤：`[match] bus`（认不认这台设备）与 `[transport.*] buses`（能不能配置）
        let allowed: Vec<&str> = candidates
            .iter()
            .map(|i| bus_name(i.bus_type()))
            .filter(|b| {
                crate::pack::bus_allowed(&pack.matcher.bus, b)
                    && crate::pack::bus_allowed(&win.buses, b)
            })
            .collect();
        let filtered_out: Vec<&str> = candidates
            .iter()
            .map(|i| bus_name(i.bus_type()))
            .filter(|b| {
                !(crate::pack::bus_allowed(&pack.matcher.bus, b)
                    && crate::pack::bus_allowed(&win.buses, b))
            })
            .collect();
        if allowed.is_empty() && !filtered_out.is_empty() {
            let mut seen = filtered_out.clone();
            seen.sort_unstable();
            seen.dedup();
            return Err(format!(
                "设备存在，但当前连接方式（{}）不在设备包允许的传输里（[match] bus / [transport.windows] buses）。请切到允许的连接方式再试",
                seen.join(", ")
            ));
        }
        let Some(info) = candidates.iter().find(|i| {
            let b = bus_name(i.bus_type());
            crate::pack::bus_allowed(&pack.matcher.bus, b)
                && crate::pack::bus_allowed(&win.buses, b)
        }) else {
            return Err(format!(
                "找不到设备 {:#06x}:{:?}（usage_page 过滤后无匹配）",
                pack.matcher.vid, pack.matcher.pid
            ));
        };
        let info = *info;

        if std::env::var("CROSSHID_DEBUG").is_ok() {
            eprintln!(
                "[debug] open: {} if={} page=0x{:04x} usage=0x{:04x}",
                info.path().to_string_lossy(),
                info.interface_number(),
                info.usage_page(),
                info.usage()
            );
        }
        let dev = info
            .open_device(&api)
            .map_err(|e| format!("打开设备失败: {e}"))?;

        Ok(Self {
            dev,
            mode,
            api_prefix,
            read_len,
            report_id: win.report_id.map(|v| v as u8),
        })
    }

    fn with_prefix(&self, frame: &[u8]) -> Vec<u8> {
        match self.api_prefix {
            Some(p) => {
                let mut v = Vec::with_capacity(frame.len() + 1);
                v.push(p);
                v.extend_from_slice(frame);
                v
            }
            None => frame.to_vec(),
        }
    }
}

impl Transport for HidTransport {
    fn send(&mut self, frame: &[u8]) -> Result<(), String> {
        let buf = self.with_prefix(frame);
        if std::env::var("CROSSHID_DEBUG").is_ok() {
            eprintln!(
                "[debug] send {} 字节: {}",
                buf.len(),
                buf.iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        // 实验开关：CROSSHID_SEND=write 强制走中断端点
        if std::env::var("CROSSHID_SEND")
            .map(|v| v == "write")
            .unwrap_or(false)
        {
            return self
                .dev
                .write(&buf)
                .map(|_| ())
                .map_err(|e| format!("write 失败: {e}"));
        }
        match self.mode {
            RecvMode::Control => self
                .dev
                .send_output_report(&buf)
                .map_err(|e| format!("send_output_report 失败: {e}")),
            RecvMode::Interrupt => self
                .dev
                .write(&buf)
                .map(|_| ())
                .map_err(|e| format!("write 失败: {e}")),
        }
    }

    fn recv(&mut self, timeout_ms: u32) -> Result<Option<Vec<u8>>, String> {
        let dbg = std::env::var("CROSSHID_DEBUG").is_ok();
        let mut buf = vec![0u8; self.read_len];

        let (n, raw) = match self.mode {
            RecvMode::Control => {
                // ★ GET_REPORT 必须在缓冲区首字节填报告 ID，否则设备不理
                if let Some(id) = self.report_id {
                    if !buf.is_empty() {
                        buf[0] = id;
                    }
                }
                match self.dev.get_input_report(&mut buf) {
                    Ok(n) => (n, true),
                    Err(e) => {
                        if dbg {
                            eprintln!("[debug] get_input_report err: {e}");
                        }
                        return Ok(None);
                    }
                }
            }
            RecvMode::Interrupt => match self.dev.read_timeout(&mut buf, timeout_ms as i32) {
                Ok(n) => (n, false),
                Err(e) => {
                    if dbg {
                        eprintln!("[debug] read_timeout err: {e}");
                    }
                    return Ok(None);
                }
            },
        };

        if n == 0 {
            return Ok(None);
        }
        buf.truncate(n);

        // 剥前缀/报告 ID 的规则：
        //  * 控制管道：有的后端会把报告 ID 一起返回
        //  * 中断：hidapi 通常已经剥掉了报告 ID（实测 read_timeout 返回 32 而非 33），
        //    只有长度确实多 1 时才剥——这一条踩过坑，误剥会把首字节吃掉
        if raw {
            if let Some(id) = self.report_id {
                if buf.len() > 1 && buf[0] == id {
                    buf.remove(0);
                }
            }
        } else if self.api_prefix.is_some() && buf.len() == self.read_len {
            buf.remove(0);
        }

        if dbg {
            let hx: Vec<String> = buf.iter().map(|b| format!("{b:02x}")).collect();
            eprintln!(
                "[debug] recv({:?}) {} 字节: {}",
                self.mode,
                buf.len(),
                hx.join(" ")
            );
        }
        Ok(Some(buf))
    }
}
/// 列出系统里的 HID 设备（`crosshid hidscan`）。
pub fn scan(
    filter_usage_page: Option<u16>,
    filter_bus: Option<&str>,
) -> Result<Vec<String>, String> {
    let api = HidApi::new().map_err(|e| format!("hidapi 初始化失败: {e}"))?;
    let mut out = Vec::new();
    for info in api.device_list() {
        if let Some(p) = filter_usage_page {
            if info.usage_page() != p {
                continue;
            }
        }
        let bus = bus_name(info.bus_type());
        if let Some(b) = filter_bus {
            if !b.eq_ignore_ascii_case(bus) {
                continue;
            }
        }
        out.push(format!(
            "{:04x}:{:04x}  if={:<2} bus={:<9} page=0x{:04x} usage=0x{:04x}  {}",
            info.vendor_id(),
            info.product_id(),
            info.interface_number(),
            bus,
            info.usage_page(),
            info.usage(),
            info.product_string().unwrap_or("<无名称>")
        ));
    }
    out.sort();
    Ok(out)
}

/// hidapi 的传输类型 → 配置里用的名字。
pub fn bus_name(t: hidapi::BusType) -> &'static str {
    match t {
        hidapi::BusType::Usb => "usb",
        hidapi::BusType::Bluetooth => "bluetooth",
        hidapi::BusType::I2c => "i2c",
        hidapi::BusType::Spi => "spi",
        _ => "unknown",
    }
}

/// 设备当前是否以"可配置的传输"连着（供界面显示，不打开设备）。
pub enum Probe {
    Connected {
        bus: String,
        product: Option<String>,
    },
    WrongBus {
        bus: Vec<String>,
    },
    NotFound,
}

/// 只枚举、不打开：判断设备包对应的设备现在以什么传输连着。
pub fn probe(pack: &DevicePack) -> Probe {
    let Ok(api) = HidApi::new() else {
        return Probe::NotFound;
    };
    probe_with_api(&api, pack)
}

fn probe_with_api(api: &HidApi, pack: &DevicePack) -> Probe {
    let host_buses: Vec<String> = pack
        .transport_here()
        .map(|w| w.buses.clone())
        .unwrap_or_default();
    let pids: Vec<u16> = match &pack.matcher.pid {
        crate::pack::PidList::One(v) => vec![*v as u16],
        crate::pack::PidList::Many(v) => v.iter().map(|x| *x as u16).collect(),
    };
    let usage_pages: Vec<u16> = pack.matcher.usage_pages.iter().map(|v| *v as u16).collect();

    let mut other_buses: Vec<String> = Vec::new();
    for info in api.device_list() {
        if info.vendor_id() as u32 != pack.matcher.vid || !pids.contains(&info.product_id()) {
            continue;
        }
        if !usage_pages.is_empty() && !usage_pages.contains(&info.usage_page()) {
            continue;
        }
        let b = bus_name(info.bus_type());
        if crate::pack::bus_allowed(&pack.matcher.bus, b)
            && crate::pack::bus_allowed(&host_buses, b)
        {
            return Probe::Connected {
                bus: b.to_string(),
                product: info.product_string().map(|s| s.to_string()),
            };
        }
        if !other_buses.iter().any(|x| x == b) {
            other_buses.push(b.to_string());
        }
    }
    if other_buses.is_empty() {
        Probe::NotFound
    } else {
        Probe::WrongBus { bus: other_buses }
    }
}

/// Reusable HID enumeration cache for callers that probe several packs per
/// refresh (the taskbar strip). Creating a fresh `HidApi` per pack repeatedly
/// enumerates the whole HID bus and blocked the taskbar refresh.
pub struct ProbeCache {
    api: Option<HidApi>,
}

impl ProbeCache {
    pub fn new() -> Self {
        Self {
            api: HidApi::new().ok(),
        }
    }

    pub fn refresh(&mut self) -> bool {
        match &mut self.api {
            Some(api) => api.refresh_devices().is_ok(),
            None => {
                self.api = HidApi::new().ok();
                self.api.is_some()
            }
        }
    }

    pub fn is_connected(&self, pack: &DevicePack) -> bool {
        self.api
            .as_ref()
            .is_some_and(|api| matches!(probe_with_api(api, pack), Probe::Connected { .. }))
    }
}

impl Default for ProbeCache {
    fn default() -> Self {
        Self::new()
    }
}

/// Best-effort HID usage classification for generic taskbar icons. This is not
/// part of protocol selection: a pack declaring `[device] type` is authoritative
/// and callers only use this when the pack did not declare a type. If the
/// matching VID/PID exposes several conflicting generic usages (common for
/// composite gaming peripherals), return `None` so the caller falls back to
/// the default icon.
pub fn detect_kind(pack: &DevicePack) -> Option<&'static str> {
    let api = HidApi::new().ok()?;
    let pids: Vec<u16> = match &pack.matcher.pid {
        crate::pack::PidList::One(v) => vec![*v as u16],
        crate::pack::PidList::Many(v) => v.iter().map(|x| *x as u16).collect(),
    };
    let mut kinds: Vec<&'static str> = Vec::new();
    for info in api.device_list() {
        if info.vendor_id() as u32 != pack.matcher.vid || !pids.contains(&info.product_id()) {
            continue;
        }
        let kind = match (info.usage_page(), info.usage()) {
            (0x01, 0x02) => Some("mouse"),
            (0x01, 0x06 | 0x07) => Some("keyboard"),
            (0x01, 0x04 | 0x05 | 0x08) => Some("gamepad"),
            (0x0C, 0x05) => Some("headset"),
            _ => None,
        };
        if let Some(kind) = kind {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
    }
    if kinds.len() == 1 {
        kinds.first().copied()
    } else {
        None
    }
}

/// 打开设备包声明的某个通道（用于 listen 能力）。
pub fn open_channel(
    pack: &crate::pack::DevicePack,
    chan: &crate::pack::Channel,
) -> Result<hidapi::HidDevice, String> {
    let api = HidApi::new().map_err(|e| format!("hidapi 初始化失败: {e}"))?;
    let pids: Vec<u16> = match &pack.matcher.pid {
        crate::pack::PidList::One(v) => vec![*v as u16],
        crate::pack::PidList::Many(v) => v.iter().map(|x| *x as u16).collect(),
    };
    let page = chan
        .usage_page
        .map(|v| v as u16)
        .or_else(|| pack.matcher.usage_pages.first().map(|v| *v as u16));
    let usage = chan.usage.map(|v| v as u16);

    let allowed = |b: &str| crate::pack::bus_allowed(&pack.matcher.bus, b);
    let info = api.device_list().find(|i| {
        i.vendor_id() as u32 == pack.matcher.vid
            && pids.contains(&i.product_id())
            && page.map(|p| i.usage_page() == p).unwrap_or(true)
            && usage.map(|u| i.usage() == u).unwrap_or(true)
            && allowed(bus_name(i.bus_type()))
    });
    let Some(info) = info else {
        return Err(format!("找不到通道 usage=0x{usage:?} 对应的设备"));
    };
    info.open_device(&api)
        .map_err(|e| format!("打开通道失败: {e}"))
}

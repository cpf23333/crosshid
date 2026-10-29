//! USBPcap 抓包读取。
//!
//! ## 包头长度：27 还是 28？（这里踩过坑，写清楚）
//!
//! `USBPCAP_BUFFER_PACKET_HEADER` 是 **27 字节**，`#pragma pack(1)` 一字节对齐。
//! **控制传输**在这之后多 1 字节 `stage`（SETUP / DATA / STATUS），所以是 28。
//!
//! 实测统计（两个抓包合计 14 万+ 记录）：
//!
//! ```text
//! transfer     headerLen
//! INTERRUPT    27
//! BULK         27
//! CONTROL      28
//! ```
//!
//! **★ 永远读记录开头的 `headerLen`，不要硬编码。**
//! 早期版本因为在样本里看到的全是控制传输（命令帧都是 SET_REPORT），
//! 就误以为"包头固定 28"，在中断传输上会整体错位 1 字节。
//! 本项目第一版按 26 字节硬解时，表现是 `bus=512 / device=1024` 这种离谱值。
//!
//! ## 字段偏移（27 字节基础头）
//!
//! ```text
//! 偏移  长度  字段
//! 0     2     headerLen        （27 或 28，控制传输带 stage）
//! 2     8     irpId
//! 10    4     status
//! 14    2     function
//! 16    1     info             0=提交 1=完成
//! 17    2     bus
//! 19    2     device
//! 21    1     endpoint
//! 22    1     transfer         0=ISO 1=INTERRUPT 2=CONTROL 3=BULK
//! 23    4     dataLength       （官方规范给出的偏移就是 23）
//! 27    1     stage            ← 仅控制传输有这个字节
//! -----      ----------------- 数据从 headerLen 处开始
//! ```

use std::fs;
use std::io;

/// 一条抓包记录里我们关心的部分。
pub struct Record {
    /// 提交/完成的配对键
    pub irp: u64,
    pub bus: u16,
    pub device: u16,
    pub endpoint: u8,
    pub transfer: u8,
    /// 0 = 提交（含 SETUP），1 = 完成（含数据）
    pub info: u8,
    pub data: Vec<u8>,
}

impl Record {
    pub fn is_completion(&self) -> bool {
        self.info & 0x01 != 0
    }
    pub fn is_control_out_report(&self) -> bool {
        // bmRequestType = 0x21（类/接口/主机→设备），bRequest = 0x09（SET_REPORT）
        self.transfer == 2
            && !self.is_completion()
            && self.data.len() >= 9
            && self.data[0] == 0x21
            && self.data[1] == 0x09
    }
    pub fn is_interrupt_out(&self) -> bool {
        self.transfer == 1 && self.endpoint & 0x80 == 0
    }
    pub fn is_interrupt_in(&self) -> bool {
        self.transfer == 1 && self.endpoint & 0x80 != 0
    }
}

pub fn read_usbpcap(path: &str) -> io::Result<Vec<Record>> {
    let blob = fs::read(path)?;
    if blob.len() < 24 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "文件太短，不是 pcap",
        ));
    }
    let little = match &blob[0..4] {
        [0xd4, 0xc3, 0xb2, 0xa1] => true,
        [0xa1, 0xb2, 0xc3, 0xd4] => false,
        other => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("不认识的 pcap magic: {:02x?}", other),
            ))
        }
    };
    let u32_at = |b: &[u8], off: usize| -> u32 {
        let a = [b[off], b[off + 1], b[off + 2], b[off + 3]];
        if little {
            u32::from_le_bytes(a)
        } else {
            u32::from_be_bytes(a)
        }
    };

    let mut out = Vec::new();
    let mut off = 24;
    while off + 16 <= blob.len() {
        let incl = u32_at(&blob, off + 8) as usize;
        off += 16;
        if off + incl > blob.len() || incl == 0 {
            break;
        }
        let rec = &blob[off..off + incl];
        off += incl;
        // 有些记录比 USBPcap 头还短（实测出现过 incl=27），跳过而不是中断——
        // 中断会让后面的几万条全部丢失（第一版就是这么丢掉 5 万多条的）。
        if rec.len() < 28 {
            continue;
        }

        let header_len = u16::from_le_bytes([rec[0], rec[1]]) as usize;
        let header_len = if header_len < 20 || header_len > rec.len() {
            27
        } else {
            header_len
        };
        let info = rec[16];
        let bus = u16::from_le_bytes([rec[17], rec[18]]);
        let device = u16::from_le_bytes([rec[19], rec[20]]);
        let endpoint = rec[21];
        let transfer = rec[22];
        let dlen = u32::from_le_bytes([rec[23], rec[24], rec[25], rec[26]]) as usize;
        let end = (header_len + dlen).min(rec.len());
        let data = rec[header_len..end].to_vec();

        let irp = u64::from_le_bytes([
            rec[2], rec[3], rec[4], rec[5], rec[6], rec[7], rec[8], rec[9],
        ]);
        out.push(Record {
            irp,
            bus,
            device,
            endpoint,
            transfer,
            info,
            data,
        });
    }
    Ok(out)
}

/// 从抓包里抽出某台设备的"命令帧"。
///
/// `recv_mode = "control"`  → 取控制管道 SET_REPORT 的数据段
/// `recv_mode = "interrupt"`→ 取中断 OUT 端点
///
/// `strip_report_id = true` 时剥掉首字节报告 ID（verify 比较"载荷体"用）；
/// 回放执行引擎时需要**完整线上字节**，应传 `false`。
pub fn command_frames(
    records: &[Record],
    bus: u16,
    device: u16,
    recv_mode: &str,
    frame_len: usize,
    strip_report_id: bool,
) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for r in records {
        if r.bus != bus || r.device != device {
            continue;
        }
        let body: Option<Vec<u8>> = if recv_mode == "control" {
            if r.is_control_out_report() && r.data.len() >= 8 + frame_len {
                let payload = &r.data[8..];
                if payload.len() >= frame_len {
                    Some(payload[..frame_len].to_vec())
                } else {
                    None
                }
            } else {
                None
            }
        } else if r.is_interrupt_out() && r.data.len() >= frame_len {
            Some(r.data[..frame_len].to_vec())
        } else {
            None
        };
        if let Some(mut b) = body {
            if strip_report_id && !b.is_empty() {
                b.remove(0);
            }
            out.push(b);
        }
    }
    out
}

/// 抽出应答帧（回放执行引擎用）。
///
/// * `recv_mode = "control"`：必须按 `irpId` 把 GET_REPORT 的 SETUP 和完成配对，
///   只取 `bmRequestType=0xA1 & bRequest=0x01`（类/接口/设备→主机，GET_REPORT）的完成数据。
///   仅靠长度过滤会把描述符响应混进来，所以必须配对。
/// * `recv_mode = "interrupt"`：直接取中断 IN 端点。
pub fn response_frames(
    records: &[Record],
    bus: u16,
    device: u16,
    recv_mode: &str,
    frame_len: usize,
) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    if recv_mode != "control" {
        for r in records {
            // 只取厂商通道的报文：键盘/鼠标集合的输入帧长度不同，必须按 frame_len 过滤
            if r.bus == bus
                && r.device == device
                && r.is_interrupt_in()
                && r.data.len() >= frame_len
            {
                out.push(r.data[..frame_len].to_vec());
            }
        }
        return out;
    }

    // 控制管道：按 irpId 配对提交/完成
    use std::collections::HashMap;
    let mut pending: HashMap<u64, (u8, u8)> = HashMap::new();
    let mut last_setup: Option<(u8, u8)> = None;
    for r in records {
        if r.bus != bus || r.device != device || r.transfer != 2 {
            continue;
        }
        if !r.is_completion() {
            if r.data.len() >= 8 {
                let setup = (r.data[0], r.data[1]);
                pending.insert(r.irp, setup);
                last_setup = Some(setup);
            }
        } else {
            let setup = pending.remove(&r.irp).or(last_setup);
            let Some((bm, req)) = setup else { continue };
            // 0xA1 = 类 / 接口 / 设备→主机；0x01 = GET_REPORT
            if bm == 0xA1 && req == 0x01 && !r.data.is_empty() {
                let n = r.data.len().min(frame_len);
                out.push(r.data[..n].to_vec());
            }
        }
    }
    out
}

/// 找出抓包里出现过的 (bus, device) 组合。
pub fn devices(records: &[Record]) -> Vec<(u16, u16)> {
    let mut v: Vec<(u16, u16)> = records.iter().map(|r| (r.bus, r.device)).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// 从注入的设备描述符恢复 `(bus,device) -> (vid,pid)`。
pub fn descriptors(records: &[Record]) -> Vec<((u16, u16), (u16, u16))> {
    let mut map: std::collections::BTreeMap<(u16, u16), (u16, u16)> = Default::default();
    for r in records {
        if r.data.len() >= 18 && r.data[0] == 18 && r.data[1] == 0x01 {
            let vid = u16::from_le_bytes([r.data[8], r.data[9]]);
            let pid = u16::from_le_bytes([r.data[10], r.data[11]]);
            if vid != 0 || pid != 0 {
                map.entry((r.bus, r.device)).or_insert((vid, pid));
            }
        }
    }
    map.into_iter().collect()
}

/// 把命令帧和它对应的应答**成组配对**。
///
/// 这是回放执行引擎的正确模型：
/// 官方驱动的一次请求，其应答可能有多帧（雷柏：先 0x02 处理中，再来 0x01 完成；
/// T88：一帧 ACK）。这些应答必须绑定到发起它的那条命令上，
/// 不能塞进一个全局队列——否则会张冠李戴（实测就发生过：
/// 读 DPI 列表却拿到了 CFG1 配置块的应答）。
pub fn command_response_pairs(
    records: &[Record],
    bus: u16,
    device: u16,
    recv_mode: &str,
    frame_len: usize,
    body_len: usize,
) -> Vec<(Vec<u8>, Vec<Vec<u8>>)> {
    let mut groups: Vec<(Vec<u8>, Vec<Vec<u8>>)> = Vec::new();

    if recv_mode != "control" {
        for r in records {
            if r.bus != bus || r.device != device {
                continue;
            }
            if r.is_interrupt_out() && r.data.len() >= frame_len {
                groups.push((r.data[..frame_len].to_vec(), Vec::new()));
            } else if r.is_interrupt_in() && r.data.len() >= body_len {
                if let Some(last) = groups.last_mut() {
                    last.1.push(r.data[..body_len].to_vec());
                }
            }
        }
        return groups;
    }

    // 控制管道：SET_REPORT 开新组，后续 GET_REPORT 完成挂到当前组
    use std::collections::HashMap;
    let mut pending: HashMap<u64, (u8, u8)> = HashMap::new();
    let mut last_setup: Option<(u8, u8)> = None;
    for r in records {
        if r.bus != bus || r.device != device || r.transfer != 2 {
            continue;
        }
        if !r.is_completion() {
            if r.data.len() >= 8 {
                let setup = (r.data[0], r.data[1]);
                pending.insert(r.irp, setup);
                last_setup = Some(setup);
                // 0x21 = 类/接口/主机→设备，0x09 = SET_REPORT
                if setup.0 == 0x21 && setup.1 == 0x09 && r.data.len() >= 8 + frame_len {
                    let payload = &r.data[8..8 + frame_len];
                    groups.push((payload.to_vec(), Vec::new()));
                }
            }
        } else {
            let setup = pending.remove(&r.irp).or(last_setup);
            let Some((bm, req)) = setup else { continue };
            if bm == 0xA1 && req == 0x01 && !r.data.is_empty() {
                if let Some(last) = groups.last_mut() {
                    let n = r.data.len().min(body_len);
                    last.1.push(r.data[..n].to_vec());
                }
            }
        }
    }
    groups
}

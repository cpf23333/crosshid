//! 帧模式（Pattern）构造与匹配。
//!
//! 核心思想：设备包描述的是"帧长什么样"，其中**参数位置是通配的**。
//! verify 工具拿真实抓包去套模式，能套上说明描述正确，并顺便读出参数取值。

use crate::pack::{DevicePack, Wire};

#[derive(Clone, Debug, PartialEq)]
pub enum Slot {
    Fixed(u8),
    /// 通配：匹配时记录这里出现的字节值
    Wild(String),
}

#[derive(Clone, Debug)]
pub struct Pattern {
    pub label: String,
    pub slots: Vec<Slot>,
    /// 校验位算法（匹配时通配，另做独立校验）
    pub checksum: Option<String>,
}

impl Pattern {
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// 用真实帧匹配模式。成功时返回通配槽取到的值。
    pub fn matches(&self, frame: &[u8]) -> Option<Vec<(String, u8)>> {
        if frame.len() < self.slots.len() {
            return None;
        }
        let mut got = Vec::new();
        for (i, slot) in self.slots.iter().enumerate() {
            match slot {
                Slot::Fixed(v) => {
                    if frame[i] != *v {
                        return None;
                    }
                }
                Slot::Wild(name) => got.push((name.clone(), frame[i])),
            }
        }
        Some(got)
    }

    pub fn to_display(&self) -> String {
        self.slots
            .iter()
            .map(|s| match s {
                Slot::Fixed(v) => format!("{v:02x}"),
                Slot::Wild(n) => format!("{{{n}}}"),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

// ---------------------------------------------------------------- 解析参数

/// 从 token 的第二个元素里取整数（支持 0x 前缀）
fn as_u8(v: &toml::Value) -> Option<u8> {
    match v {
        toml::Value::Integer(i) => Some(*i as u8),
        toml::Value::String(s) => u8::from_str_radix(s.trim_start_matches("0x"), 16).ok(),
        _ => None,
    }
}

fn as_u16(v: &toml::Value) -> Option<u16> {
    match v {
        toml::Value::Integer(i) => Some(*i as u16),
        toml::Value::String(s) => u16::from_str_radix(s.trim_start_matches("0x"), 16).ok(),
        _ => None,
    }
}

fn as_str(v: &toml::Value) -> Option<&str> {
    v.as_str()
}

fn as_usize(v: &toml::Value) -> Option<usize> {
    v.as_integer().map(|i| i as usize)
}

// ---------------------------------------------------------------- wire 展开

/// 展开一条 wire 定义。
///
/// `addr` / `payload_len` 来自能力声明；未提供的参数会展开成通配槽。
pub fn expand_wire(
    label: &str,
    wire: &Wire,
    addr: Option<u32>,
    payload_len: Option<usize>,
    checksum_algo: Option<&str>,
) -> Result<Pattern, String> {
    let mut slots: Vec<Slot> = Vec::new();
    for token in &wire.tokens {
        let name = token
            .first()
            .and_then(as_str)
            .ok_or_else(|| format!("{label}: token 缺少名字: {token:?}"))?;
        match name {
            "const" => {
                slots.push(Slot::Fixed(
                    token
                        .get(1)
                        .and_then(as_u8)
                        .ok_or_else(|| format!("{label}: const 缺少值"))?,
                ));
            }
            "const16le" | "const16be" => {
                let v = token
                    .get(1)
                    .and_then(as_u16)
                    .ok_or_else(|| format!("{label}: {name} 缺少值"))?;
                let b = if name.ends_with("be") {
                    v.to_be_bytes()
                } else {
                    v.to_le_bytes()
                };
                slots.push(Slot::Fixed(b[0]));
                slots.push(Slot::Fixed(b[1]));
            }
            "const8" => {
                let p = token
                    .get(1)
                    .and_then(as_str)
                    .ok_or_else(|| format!("{label}: const8 缺少参数名"))?;
                slots.push(Slot::Wild(p.to_string()));
            }
            "len8" => {
                // 写帧的长度字段 = 载荷长度；读帧没有载荷，长度位视为通配
                match payload_len {
                    Some(n) => slots.push(Slot::Fixed(n as u8)),
                    None => slots.push(Slot::Wild("len".into())),
                }
            }
            "addr16le" => {
                let a = addr.ok_or_else(|| format!("{label}: addr16le 需要 addr 参数"))?;
                let b = (a as u16).to_le_bytes();
                slots.push(Slot::Fixed(b[0]));
                slots.push(Slot::Fixed(b[1]));
            }
            "param16le" => {
                let p = token
                    .get(1)
                    .and_then(as_str)
                    .ok_or_else(|| format!("{label}: param16le 缺少参数名"))?;
                slots.push(Slot::Wild(format!("{p}_lo")));
                slots.push(Slot::Wild(format!("{p}_hi")));
            }
            "payload" => {
                let n = payload_len.ok_or_else(|| format!("{label}: payload 需要长度"))?;
                for i in 0..n {
                    slots.push(Slot::Wild(format!("payload[{i}]")));
                }
            }
            "pad_to" => {
                let n = token
                    .get(1)
                    .and_then(as_usize)
                    .ok_or_else(|| format!("{label}: pad_to 缺少目标长度"))?;
                if n < slots.len() {
                    return Err(format!(
                        "{label}: pad_to {n} 小于已展开长度 {}（帧描述有误）",
                        slots.len()
                    ));
                }
                while slots.len() < n {
                    slots.push(Slot::Fixed(0));
                }
            }
            other => return Err(format!("{label}: 未知 token `{other}`")),
        }
    }
    Ok(Pattern {
        label: label.to_string(),
        slots,
        checksum: checksum_algo.map(|s| s.to_string()),
    })
}

// ---------------------------------------------------------------- frames 展开

/// 展开一条固定帧定义。`{name}` 占位符变成通配槽。
pub fn expand_bytes(label: &str, bytes: &str, checksum: Option<&str>) -> Result<Pattern, String> {
    let mut slots = Vec::new();
    for tok in bytes.split_whitespace() {
        if tok.starts_with('{') {
            let name = tok.trim_matches(|c| c == '{' || c == '}');
            slots.push(Slot::Wild(name.to_string()));
        } else {
            let v = u8::from_str_radix(tok, 16)
                .map_err(|_| format!("{label}: 非法十六进制字节 `{tok}`"))?;
            slots.push(Slot::Fixed(v));
        }
    }
    Ok(Pattern {
        label: label.to_string(),
        slots,
        checksum: checksum.map(|s| s.to_string()),
    })
}

// ---------------------------------------------------------------- 收集所有模式

pub struct DeclaredPattern {
    pub label: String,
    pub pattern: Pattern,
    /// 该模式引用哪个校验和定义
    pub checksum_def: Option<String>,
}

/// 把模式规整到 `frame_len` 长度，并把"校验位"位置标记为通配。
///
/// 校验位是**算出来的**，不是设备包写死的；匹配时应当通配，
/// 再由 checksum::verify_frame 独立验证算法与真实帧是否一致。
fn finalize(p: &mut Pattern, frame_len: usize, pack: &DevicePack, cs_def: &Option<String>) {
    while p.slots.len() < frame_len {
        p.slots.push(Slot::Fixed(0));
    }
    p.slots.truncate(frame_len);

    let Some(def) = cs_def else { return };
    let Some(cs) = pack.checksums.get(def) else {
        return;
    };
    let width = crate::checksum::compute(&cs.algo, &[])
        .map(|v| v.len())
        .unwrap_or(0);
    if width == 0 {
        return;
    }
    let target = cs.target.unwrap_or(frame_len.saturating_sub(width));
    for i in target..(target + width).min(p.slots.len()) {
        p.slots[i] = Slot::Wild(format!("checksum[{i}]"));
    }
}

/// 从设备包收集所有"可以对抓包做匹配"的模式。
pub fn collect_patterns(pack: &DevicePack, frame_len: usize) -> Vec<DeclaredPattern> {
    let mut out = Vec::new();

    // 1) 固定帧
    for (name, frame) in &pack.frames {
        let cs = frame.checksum.clone();
        match expand_bytes(&format!("frames.{name}"), &frame.bytes, cs.as_deref()) {
            Ok(mut p) => {
                finalize(&mut p, frame_len, pack, &cs);
                out.push(DeclaredPattern {
                    label: format!("frames.{name}"),
                    pattern: p,
                    checksum_def: cs,
                });
            }
            Err(e) => eprintln!("  ! {e}"),
        }
    }

    // 2) 能力里声明的 wire 读写
    for (cname, cap) in &pack.capabilities {
        // 用固定帧的能力不走 wire 展开
        if cap.frame.is_some() {
            continue;
        }
        let is_write = matches!(cap.kind.as_str(), "write" | "read_write");
        let is_read = matches!(cap.kind.as_str(), "read" | "read_write");
        if is_write {
            if let Some(w) = pack.wire.get("write") {
                let plen = cap.write_payload.as_ref().map(|p| p.len);
                let cs = w.checksum.clone();
                match expand_wire(
                    &format!("capabilities.{cname}.write"),
                    w,
                    cap.write_addr,
                    plen,
                    cs.as_deref(),
                ) {
                    Ok(mut p) => {
                        finalize(&mut p, frame_len, pack, &cs);
                        out.push(DeclaredPattern {
                            label: format!("capabilities.{cname}.write"),
                            pattern: p,
                            checksum_def: cs,
                        });
                    }
                    Err(e) => eprintln!("  ! {e}"),
                }
            }
        }
        if is_read {
            if let Some(w) = pack.wire.get("read") {
                let cs = w.checksum.clone();
                match expand_wire(
                    &format!("capabilities.{cname}.read"),
                    w,
                    cap.read_addr,
                    None,
                    cs.as_deref(),
                ) {
                    Ok(mut p) => {
                        finalize(&mut p, frame_len, pack, &cs);
                        out.push(DeclaredPattern {
                            label: format!("capabilities.{cname}.read"),
                            pattern: p,
                            checksum_def: cs,
                        });
                    }
                    Err(e) => eprintln!("  ! {e}"),
                }
            }
        }
    }

    out
}

// ---------------------------------------------------------------- 构造真实帧

/// 构造一帧时需要的参数。
#[derive(Default)]
pub struct FrameParams {
    /// 写/读地址（`addr16le` token 使用）
    pub addr: Option<u16>,
    /// 载荷字节（`payload` token 使用，`len8` 取其长度）
    pub payload: Vec<u8>,
    /// 单字节具名变量（`const8 "reg"` 之类）
    pub vars: std::collections::BTreeMap<String, u8>,
}

/// 把校验和写进 body。
fn apply_checksum(body: &mut [u8], cs: Option<(&str, &str, usize)>) -> Result<(), String> {
    let Some((algo, span, target)) = cs else {
        return Ok(());
    };
    if algo == "none" {
        return Ok(());
    }
    let (a, b) = crate::checksum::parse_span(span, body.len())?;
    let sum = crate::checksum::compute(algo, &body[a..b])
        .ok_or_else(|| format!("未知校验和算法 {algo}"))?;
    if target + sum.len() > body.len() {
        return Err(format!(
            "校验位 target={target} 超出 body 长度 {}",
            body.len()
        ));
    }
    body[target..target + sum.len()].copy_from_slice(&sum);
    Ok(())
}

fn finish(
    mut body: Vec<u8>,
    body_len: usize,
    report_id: Option<u8>,
    cs: Option<(&str, &str, usize)>,
) -> Result<Vec<u8>, String> {
    body.resize(body_len, 0);
    apply_checksum(&mut body, cs)?;
    let mut out = Vec::with_capacity(body_len + usize::from(report_id.is_some()));
    if let Some(id) = report_id {
        out.push(id);
    }
    out.extend_from_slice(&body);
    Ok(out)
}

/// 按 `[wire.*]` 的 token 构造真实帧（含报告 ID 与校验位）。
pub fn build(
    label: &str,
    wire: &Wire,
    params: &FrameParams,
    body_len: usize,
    report_id: Option<u8>,
    cs: Option<(&str, &str, usize)>,
) -> Result<Vec<u8>, String> {
    let mut body: Vec<u8> = Vec::new();
    for token in &wire.tokens {
        let name = token
            .first()
            .and_then(as_str)
            .ok_or_else(|| format!("{label}: token 缺少名字"))?;
        match name {
            "const" => body.push(
                token
                    .get(1)
                    .and_then(as_u8)
                    .ok_or_else(|| format!("{label}: const 缺值"))?,
            ),
            "const16le" | "const16be" => {
                let v = token
                    .get(1)
                    .and_then(as_u16)
                    .ok_or_else(|| format!("{label}: {name} 缺值"))?;
                let b = if name.ends_with("be") {
                    v.to_be_bytes()
                } else {
                    v.to_le_bytes()
                };
                body.extend_from_slice(&b);
            }
            "const8" => {
                let p = token
                    .get(1)
                    .and_then(as_str)
                    .ok_or_else(|| format!("{label}: const8 缺参数名"))?;
                let v = params.vars.get(p).copied().ok_or_else(|| {
                    format!("{label}: 缺少参数 `{p}`（用 --var {p}=<0..255> 指定）")
                })?;
                body.push(v);
            }
            "len8" => {
                if params.payload.is_empty() && params.addr.is_none() {
                    // 读帧没有载荷：长度位由调用方通过 payload 的"占位长度"决定
                    return Err(format!("{label}: len8 缺少长度（读帧请传 --len）"));
                }
                body.push(params.payload.len() as u8);
            }
            "addr16le" => {
                let a = params
                    .addr
                    .ok_or_else(|| format!("{label}: addr16le 缺少 addr（用 --addr 指定）"))?;
                body.extend_from_slice(&a.to_le_bytes());
            }
            "param16le" => {
                let p = token
                    .get(1)
                    .and_then(as_str)
                    .ok_or_else(|| format!("{label}: param16le 缺参数名"))?;
                let v = params
                    .vars
                    .get(p)
                    .copied()
                    .ok_or_else(|| format!("{label}: 缺少参数 `{p}`"))?;
                body.extend_from_slice(&(v as u16).to_le_bytes());
            }
            "payload" => body.extend_from_slice(&params.payload),
            "pad_to" => {
                let n = token
                    .get(1)
                    .and_then(as_usize)
                    .ok_or_else(|| format!("{label}: pad_to 缺长度"))?;
                if body.len() > n {
                    return Err(format!(
                        "{label}: 已写入 {} 字节，超出 pad_to {n}",
                        body.len()
                    ));
                }
                body.resize(n, 0);
            }
            other => return Err(format!("{label}: 未知 token `{other}`")),
        }
    }
    finish(body, body_len, report_id, cs)
}

/// 按 `[frames.*].bytes` 构造真实帧（`{name}` 用 vars 替换）。
pub fn build_bytes(
    label: &str,
    bytes: &str,
    params: &FrameParams,
    body_len: usize,
    report_id: Option<u8>,
    cs: Option<(&str, &str, usize)>,
) -> Result<Vec<u8>, String> {
    let mut body: Vec<u8> = Vec::new();
    for tok in bytes.split_whitespace() {
        if tok.starts_with('{') {
            let name = tok.trim_matches(|c| c == '{' || c == '}');
            let v = params.vars.get(name).copied().ok_or_else(|| {
                format!("{label}: 缺少参数 `{name}`（用 --var {name}=<0..255> 指定）")
            })?;
            body.push(v);
        } else {
            body.push(
                u8::from_str_radix(tok, 16).map_err(|_| format!("{label}: 非法字节 `{tok}`"))?,
            );
        }
    }
    finish(body, body_len, report_id, cs)
}

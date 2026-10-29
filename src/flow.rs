//! 交互流程（flow）执行：`send` → `recv`（带 accept / busy 谓词）→ `extract`。
//!
//! 这里的谓词是**枚举原语**，不是表达式语言——这是 DSL 不失控的关键约束。
//! 目前支持：
//!
//! * `{ index = N, eq = V }`     第 N 字节等于 V
//! * `{ index = N, ne = V }`     第 N 字节不等于 V
//! * `{ index = N, in = [..] }`  第 N 字节属于集合
//! * `{ prefix = "05 10" }`      帧头匹配
//! * `{ len = N }`               帧长匹配

use crate::transport::Transport;

#[derive(Debug, Clone)]
pub enum Predicate {
    None,
    ByteEq { index: usize, value: u8 },
    ByteNe { index: usize, value: u8 },
    ByteIn { index: usize, values: Vec<u8> },
    Prefix(Vec<u8>),
    Len(usize),
}

impl Predicate {
    pub fn matches(&self, frame: &[u8]) -> bool {
        match self {
            Predicate::None => true,
            Predicate::ByteEq { index, value } => frame.get(*index).copied() == Some(*value),
            Predicate::ByteNe { index, value } => frame.get(*index).copied() != Some(*value),
            Predicate::ByteIn { index, values } => frame
                .get(*index)
                .map(|b| values.contains(b))
                .unwrap_or(false),
            Predicate::Prefix(p) => frame.starts_with(p),
            Predicate::Len(n) => frame.len() == *n,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Predicate::None => "任意".into(),
            Predicate::ByteEq { index, value } => format!("b[{index}]==0x{value:02x}"),
            Predicate::ByteNe { index, value } => format!("b[{index}]=0x{value:02x}"),
            Predicate::ByteIn { index, values } => format!(
                "b[{index}]∈{:?}",
                values
                    .iter()
                    .map(|v| format!("{v:02x}"))
                    .collect::<Vec<_>>()
            ),
            Predicate::Prefix(p) => format!(
                "prefix={}",
                p.iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            Predicate::Len(n) => format!("len=={n}"),
        }
    }
}

fn parse_hex_prefix(s: &str) -> Result<Vec<u8>, String> {
    s.split_whitespace()
        .map(|t| u8::from_str_radix(t, 16).map_err(|_| format!("非法字节 `{t}`")))
        .collect()
}

/// 解析 `[flows.*].recv`
pub struct RecvSpec {
    pub timeout_ms: u32,
    pub accept: Predicate,
    pub busy: Option<Predicate>,
    /// 最多轮询多少次（防止回放把整个抓包耗尽）
    pub max_polls: usize,
}

pub fn parse_recv(v: &toml::Value) -> Result<RecvSpec, String> {
    let table = v.as_table().ok_or_else(|| "recv 必须是表".to_string())?;

    let timeout_ms = table
        .get("timeout_ms")
        .and_then(|x| x.as_integer())
        .unwrap_or(1500) as u32;

    let parse_pred = |val: &toml::Value| -> Result<Predicate, String> {
        let t = val.as_table().ok_or_else(|| "谓词必须是表".to_string())?;
        if let Some(p) = t.get("prefix").and_then(|x| x.as_str()) {
            return Ok(Predicate::Prefix(parse_hex_prefix(p)?));
        }
        if let Some(n) = t.get("len").and_then(|x| x.as_integer()) {
            return Ok(Predicate::Len(n as usize));
        }
        let index = t
            .get("index")
            .and_then(|x| x.as_integer())
            .ok_or_else(|| "谓词缺少 index".to_string())? as usize;
        if let Some(v) = t.get("eq").and_then(|x| x.as_integer()) {
            return Ok(Predicate::ByteEq {
                index,
                value: v as u8,
            });
        }
        if let Some(v) = t.get("ne").and_then(|x| x.as_integer()) {
            return Ok(Predicate::ByteNe {
                index,
                value: v as u8,
            });
        }
        if let Some(arr) = t.get("in").and_then(|x| x.as_array()) {
            return Ok(Predicate::ByteIn {
                index,
                values: arr
                    .iter()
                    .filter_map(|x| x.as_integer())
                    .map(|v| v as u8)
                    .collect(),
            });
        }
        Err("谓词缺少 eq / ne / in".into())
    };

    let accept = match table.get("accept") {
        Some(v) => parse_pred(v)?,
        None => Predicate::None,
    };
    let busy = match table.get("busy") {
        Some(v) => Some(parse_pred(v)?),
        None => None,
    };

    Ok(RecvSpec {
        timeout_ms,
        accept,
        busy,
        max_polls: 64,
    })
}

/// 一次完整的请求/应答：发一帧，然后轮询直到 accept 命中。
///
/// 行为说明：
/// * 先 `send` 一次（**不重发**——雷柏和 T88 都是发一次然后反复读）。
/// * 收到的帧如果命中 `busy`（如雷柏的 0x02）或都不命中（如 T88 的心跳），
///   继续读，直到 accept 命中、或超过 `max_polls`、或设备不再给数据。
pub fn exchange(
    tx: &mut dyn Transport,
    frame: &[u8],
    spec: &RecvSpec,
) -> Result<Option<Vec<u8>>, String> {
    tx.send(frame)?;
    // 轮询节奏很重要：设备处理需要几毫秒。紧循环会"打空"——
    // 实测雷柏收到命令后需要 ~10ms 才从 0x02 变 0x01，
    // 而 64 次紧循环总共只花了几毫秒，于是永远读到 0x02。
    let poll_gap = std::time::Duration::from_millis(3);
    let max_polls = ((spec.timeout_ms / 3).max(16)) as usize;
    let mut polls = 0;
    while polls < max_polls {
        polls += 1;
        if polls > 1 {
            std::thread::sleep(poll_gap);
        }
        match tx.recv(spec.timeout_ms)? {
            Some(resp) => {
                if spec.accept.matches(&resp) {
                    return Ok(Some(resp));
                }
                // busy 或无关帧（心跳等）：继续
                continue;
            }
            None => return Ok(None),
        }
    }
    Err(format!(
        "轮询 {} 次（约 {}ms）仍未命中 accept={}",
        max_polls,
        spec.timeout_ms,
        spec.accept.describe()
    ))
}

/// 从应答里按字段规格取值。
pub fn extract(resp: &[u8], offset: usize, ty: &str) -> Result<i64, String> {
    let need = match ty {
        "u8" | "i8" | "bool" => 1,
        "u16le" | "u16be" => 2,
        "u32le" | "u32be" => 4,
        other => return Err(format!("未知字段类型 {other}")),
    };
    if offset + need > resp.len() {
        return Err(format!(
            "字段越界: offset={offset} 需要 {need} 字节，应答只有 {}",
            resp.len()
        ));
    }
    let b = &resp[offset..offset + need];
    Ok(match ty {
        "u8" => b[0] as i64,
        "i8" => b[0] as i8 as i64,
        "bool" => (b[0] != 0) as i64,
        "u16le" => u16::from_le_bytes([b[0], b[1]]) as i64,
        "u16be" => u16::from_be_bytes([b[0], b[1]]) as i64,
        "u32le" => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64,
        "u32be" => u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as i64,
        _ => unreachable!(),
    })
}

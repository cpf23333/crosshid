//! 内置校验和算法表。
//!
//! 设备包只能**引用算法名**，不能手写校验位——
//! 手写校验位是验证过程中踩过的坑（漏算校验和的帧会被设备静默丢弃）。

/// 计算校验和。返回 None 表示"该算法不写校验字节"。
pub fn compute(algo: &str, span: &[u8]) -> Option<Vec<u8>> {
    match algo {
        "none" => None,
        "sum8" => Some(vec![span.iter().fold(0u8, |a, b| a.wrapping_add(*b))]),
        "xor8" => Some(vec![span.iter().fold(0u8, |a, b| a ^ b)]),
        "sum16le" => {
            let s = span.iter().fold(0u16, |a, b| a.wrapping_add(*b as u16));
            Some(s.to_le_bytes().to_vec())
        }
        "sum16be" => {
            let s = span.iter().fold(0u16, |a, b| a.wrapping_add(*b as u16));
            Some(s.to_be_bytes().to_vec())
        }
        "crc8_0x07" => {
            let mut crc = 0u8;
            for b in span {
                crc ^= *b;
                for _ in 0..8 {
                    crc = if crc & 0x80 != 0 {
                        (crc << 1) ^ 0x07
                    } else {
                        crc << 1
                    };
                }
            }
            Some(vec![crc])
        }
        "crc16_ccitt" => {
            let mut crc = 0xFFFFu16;
            for b in span {
                crc ^= (*b as u16) << 8;
                for _ in 0..8 {
                    crc = if crc & 0x8000 != 0 {
                        (crc << 1) ^ 0x1021
                    } else {
                        crc << 1
                    };
                }
            }
            Some(crc.to_le_bytes().to_vec())
        }
        _ => None,
    }
}

/// 解析 `span = "0..31"` 这样的范围（左闭右开）。
pub fn parse_span(s: &str, len: usize) -> Result<(usize, usize), String> {
    let (a, b) = s
        .split_once("..")
        .ok_or_else(|| format!("span 格式应为 \"N..M\"，实际 {s}"))?;
    let a: usize = a
        .trim()
        .parse()
        .map_err(|_| format!("span 起点非法: {a}"))?;
    let b: usize = b
        .trim()
        .parse()
        .map_err(|_| format!("span 终点非法: {b}"))?;
    if b > len {
        return Err(format!("span 终点 {b} 超出帧长 {len}"));
    }
    if a >= b {
        return Err(format!("span 起点 {a} 不小于终点 {b}"));
    }
    Ok((a, b))
}

/// 校验一条真实帧的校验位是否符合声明的算法。
pub fn verify_frame(algo: &str, span: &str, target: usize, frame: &[u8]) -> Result<(), String> {
    if algo == "none" {
        return Ok(());
    }
    let (a, b) = parse_span(span, frame.len())?;
    let expect = compute(algo, &frame[a..b]).ok_or_else(|| format!("未知算法 {algo}"))?;
    if target + expect.len() > frame.len() {
        return Err(format!("target={target} 超出帧长 {}", frame.len()));
    }
    let actual = &frame[target..target + expect.len()];
    if actual != expect.as_slice() {
        return Err(format!(
            "校验位不符: 期望 {:02x?}, 帧内 {:02x?}",
            expect, actual
        ));
    }
    Ok(())
}

pub const ALGOS: &[&str] = &[
    "none",
    "sum8",
    "xor8",
    "sum16le",
    "sum16be",
    "crc8_0x07",
    "crc16_ccitt",
];

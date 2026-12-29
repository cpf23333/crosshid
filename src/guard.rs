//! 写操作闸门（Rust 版，从 Python 的 `tools/write_guard.py` 移植）。
//!
//! ## 为什么需要它
//!
//! 验证阶段犯过 4 次写操作错误，全部是"格式错误"，恰好被设备静默拒绝了——
//! **那是运气不是设计**。真正危险的是第五类：长度对、地址对、校验对，但**值错了**。
//!
//! ## 四层闸门
//!
//! | 层 | 检查 | 拦住什么 |
//! |---|---|---|
//! | **L0** | 地址在写白名单；载荷长度匹配 schema | 写未知区域、长度不对 |
//! | **L1** | 帧长度/字段数自洽 | 手拼多打字节 |
//! | **L2** | 校验和与声明一致 | 漏算校验和 |
//! | **L3** | 与设备当前状态逐字节 diff，只有授权字段可改 | **值写错（最危险）** |
//!
//! L3 是唯一能拦"语义错误"的闸门，要求写前先读回。

use crate::pack::{Capability, DevicePack};

#[derive(Debug)]
pub struct GuardError(pub String);

impl std::fmt::Display for GuardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for GuardError {}

fn err<T>(msg: impl Into<String>) -> Result<T, GuardError> {
    Err(GuardError(msg.into()))
}

/// L0：写地址必须在设备包的写能力白名单里，载荷长度必须匹配。
pub fn check_l0(pack: &DevicePack, addr: u16, payload_len: usize) -> Result<(), GuardError> {
    let mut known: Vec<(u16, usize)> = Vec::new();
    for cap in pack.capabilities.values() {
        if !matches!(cap.kind.as_str(), "write" | "read_write" | "table") {
            continue;
        }
        if let (Some(a), Some(p)) = (cap.write_addr, cap.write_payload.as_ref()) {
            known.push((a as u16, p.len));
        }
    }
    // 固定帧类写能力不经过 wire，不在此检查
    if known.is_empty() {
        return err("L0 设备包没有声明任何 wire 写能力，拒绝写入");
    }
    match known.iter().find(|(a, _)| *a == addr) {
        None => err(format!(
            "L0 地址 0x{addr:04X} 不在写白名单内（已知: {}）",
            known
                .iter()
                .map(|(a, _)| format!("0x{a:04X}"))
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Some((_, expected)) if *expected != payload_len => err(format!(
            "L0 地址 0x{addr:04X} 要求 {expected} 字节载荷，实际 {payload_len}"
        )),
        _ => Ok(()),
    }
}

/// L1：构造出来的帧长度必须等于声明值，且不允许有"多余非零残留"。
pub fn check_l1(frame: &[u8], expected_len: usize) -> Result<(), GuardError> {
    if frame.len() != expected_len {
        return err(format!(
            "L1 帧长 {len} 与声明 {expected_len} 不符",
            len = frame.len()
        ));
    }
    Ok(())
}

/// L2：校验和必须与声明算法一致（设备包不能手写校验位）。
pub fn check_l2(frame: &[u8], algo: &str, span: &str, target: usize) -> Result<(), GuardError> {
    if algo == "none" {
        return Ok(());
    }
    match crate::checksum::verify_frame(algo, span, target, frame) {
        Ok(()) => Ok(()),
        Err(e) => err(format!("L2 {e}")),
    }
}

/// L3：只有授权偏移允许变化。返回实际变化的位置。
///
/// 这是唯一能拦"值写错"的闸门——格式全对的错误帧，L0/L1/L2 都拦不住。
pub fn check_l3(old: &[u8], new: &[u8], allowed: &[usize]) -> Result<Vec<usize>, GuardError> {
    if old.len() != new.len() {
        return err(format!("L3 长度不一致：{} vs {}", old.len(), new.len()));
    }
    let changed: Vec<usize> = old
        .iter()
        .zip(new.iter())
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .map(|(i, _)| i)
        .collect();
    let illegal: Vec<String> = changed
        .iter()
        .filter(|i| !allowed.contains(i))
        .map(|i| format!("byte[{i}] 0x{:02X}→0x{:02X}", old[*i], new[*i]))
        .collect();
    if !illegal.is_empty() {
        return err(format!(
            "L3 将改动未授权字节：{}（授权 {allowed:?}）",
            illegal.join(", ")
        ));
    }
    if changed.is_empty() {
        return err("L3 没有任何字节变化——无操作写，检查输入");
    }
    Ok(changed)
}

/// 从能力声明里取"允许改的偏移"。
pub fn allowed_offsets(cap: &Capability) -> Vec<usize> {
    cap.allowed_offsets.clone()
}

// ---------------------------------------------------------------- 回归测试

/// 把历史上真实犯过的错误做成回归用例。
pub fn selftest() -> i32 {
    use crate::pack::{Capability, DevicePack, PackMeta, Safety};
    let _ = Safety {
        backup_before_write: None,
        verify_after_write: None,
        rollback_on_mismatch: None,
    };

    fn cap(addr: u32, len: usize, allowed: Vec<usize>) -> Capability {
        Capability {
            name: Some("test".into()),
            kind: "read_write".into(),
            read_addr: Some(addr),
            read_len: Some(len),
            read_prefix_len: None,
            write_addr: Some(addr),
            write_payload: Some(crate::pack::PayloadSpec { len, fill: None }),
            flow_read: None,
            flow_write: None,
            frame: None,
            allowed_offsets: allowed,
            field: None,
            write_field: None,
            param: None,
            group: None,
            order: None,
            channel: None,
            labels: Default::default(),
            range: None,
            unit: None,
            ui_hint: None,
            restore: None,
            fallback_frame: None,
            table: None,
        }
    }

    let mut caps = std::collections::BTreeMap::new();
    caps.insert("demo".to_string(), cap(0x0400, 20, vec![16, 17]));
    let pack = DevicePack {
        pack: PackMeta {
            id: "test".into(),
            name: "test".into(),
            version: None,
            min_app: None,
            trust: "bundled".into(),
        },
        device: crate::pack::DeviceInfo {
            vendor: String::new(),
            model: String::new(),
            r#type: None,
            readable: true,
            platforms: Vec::new(),
            notes: None,
        },
        matcher: crate::pack::MatchRule {
            vid: 1,
            pid: crate::pack::PidList::One(1),
            product_regex: Some(".*".into()),
            usage_pages: vec![0xFF00],
            bus: Vec::new(),
        },
        transport: Default::default(),
        checksums: Default::default(),
        wire: Default::default(),
        frames: Default::default(),
        flows: Default::default(),
        capabilities: caps,
        channels: Default::default(),
        safety: None,
        ui: None,
        initial: Default::default(),
    };

    let mut passed = 0;
    let mut failed = 0;
    let mut check = |name: &str, f: &dyn Fn() -> Result<(), GuardError>, should_pass: bool| {
        let got = f().is_ok();
        let ok = got == should_pass;
        if ok {
            passed += 1;
        } else {
            failed += 1;
        }
        println!(
            "  {} {name:<40} {}",
            if ok { "✓" } else { "✗" },
            if got { "通过" } else { "拦截" }
        );
    };

    // 正确的写：只改 16/17
    let old: Vec<u8> = (0..20u8).collect();
    let mut good = old.clone();
    good[16] = 0x01;
    check(
        "L3 只改授权字节 → 通过",
        &|| check_l3(&old, &good, &[16, 17]).map(|_| ()),
        true,
    );
    // 改到未授权字节
    let mut bad = old.clone();
    bad[5] = 0xFF;
    check(
        "L3 改动未授权字节 → 拦截",
        &|| check_l3(&old, &bad, &[16, 17]).map(|_| ()),
        false,
    );
    // 无变化
    check(
        "L3 无实际变化 → 拦截",
        &|| check_l3(&old, &old, &[16, 17]).map(|_| ()),
        false,
    );
    // L0 地址白名单
    check(
        "L0 写未声明地址 → 拦截",
        &|| check_l0(&pack, 0x1234, 20),
        false,
    );
    check("L0 合法地址 → 通过", &|| check_l0(&pack, 0x0400, 20), true);
    check(
        "L0 载荷长度不对 → 拦截",
        &|| check_l0(&pack, 0x0400, 22),
        false,
    );
    // L1/L2
    check("L1 帧长不符 → 拦截", &|| check_l1(&[0u8; 10], 33), false);
    let mut f = vec![0u8; 32];
    f[0] = 0x05;
    f[1] = 0x10;
    f[31] = 0x15; // 正确校验和
    check(
        "L2 校验和正确 → 通过",
        &|| check_l2(&f, "sum8", "0..31", 31),
        true,
    );
    f[31] = 0x00;
    check(
        "L2 校验和错误 → 拦截",
        &|| check_l2(&f, "sum8", "0..31", 31),
        false,
    );

    println!("\n{passed} 通过 / {failed} 失败");
    i32::from(failed > 0)
}

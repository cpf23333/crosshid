//! `crosshid verify` —— 设备包回放校验。
//!
//! 数据化的协议描述必须可验证，否则就是瞎写。四项检查：
//!   1. schema 校验
//!   2. 声明的每一种帧，都能在抓包里找到逐字节一致的真实帧
//!   3. 校验和算法声明与实际帧一致
//!   4. 抓包里出现的设备帧，被某个声明覆盖（关键：漏声明会在这里暴露）
//!
//! 支持多个 `--fixture`：设备的不同功能常常分散在不同抓包里
//! （例：雷柏的读帧在一个包、写帧在另一个包）。

use std::collections::BTreeMap;

use crate::capture;
use crate::checksum;
use crate::pack;
use crate::wire::{self, DeclaredPattern};

pub struct Options {
    pub pack_dir: String,
    pub fixtures: Vec<String>,
    /// 覆盖率不足也算失败（CI 用）。默认只警告，方便逐步补设备包。
    pub strict: bool,
}

fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 从抓包里恢复 (bus,device) -> (vid,pid)
fn descriptors(records: &[capture::Record]) -> BTreeMap<(u16, u16), (u16, u16)> {
    let mut map = BTreeMap::new();
    for r in records {
        if r.data.len() >= 18 && r.data[0] == 18 && r.data[1] == 0x01 {
            let vid = u16::from_le_bytes([r.data[8], r.data[9]]);
            let pid = u16::from_le_bytes([r.data[10], r.data[11]]);
            if vid != 0 || pid != 0 {
                map.entry((r.bus, r.device)).or_insert((vid, pid));
            }
        }
    }
    map
}

/// 从一个抓包里抽出目标设备的全部命令帧（已剥掉报告 ID）。
fn frames_from(
    path: &str,
    pack: &pack::DevicePack,
    frame_len: usize,
    recv_mode: &str,
    has_report_id: bool,
) -> Result<Vec<Vec<u8>>, String> {
    let records = capture::read_usbpcap(path).map_err(|e| format!("读取失败: {e}"))?;
    let descs = descriptors(&records);
    let target = descs
        .iter()
        .find(|(_, (vid, pid))| *vid as u32 == pack.matcher.vid && pack.matcher.pid.contains(*pid));

    let Some(((bus, device), (vid, pid))) = target.map(|(a, v)| (*a, *v)) else {
        return Err(format!(
            "抓包里没有匹配 {:#06x}:{:?} 的设备（包内设备: {}）",
            pack.matcher.vid,
            pack.matcher.pid,
            descs
                .iter()
                .map(|((b, d), (v, p))| format!("bus={b} dev={d} {v:04x}:{p:04x}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    };
    println!("  {path}");
    println!(
        "    bus={bus} dev={device}  {vid:04x}:{pid:04x}  共 {} 条记录",
        records.len()
    );
    Ok(capture::command_frames(
        &records,
        bus,
        device,
        recv_mode,
        frame_len,
        has_report_id,
    ))
}

pub fn run(opts: &Options) -> i32 {
    let toml_path = format!(
        "{}/device.toml",
        opts.pack_dir.trim_end_matches(['/', '\\'])
    );
    println!("设备包  {toml_path}");

    // ---------- 1. 解析 + schema ----------
    let pack = match pack::load(&toml_path) {
        Ok(p) => p,
        Err(e) => {
            println!("  ✗ 加载失败: {e}");
            return 1;
        }
    };
    println!(
        "  {}  v{}  trust={}",
        pack.pack.name,
        pack.pack.version.clone().unwrap_or_else(|| "?".into()),
        pack.pack.trust
    );

    let errs = pack::validate(&pack);
    if errs.is_empty() {
        println!("  ✓ schema 校验通过");
        let safety = crate::device::safety_flags(&pack);
        if safety.any_disabled() {
            println!(
                "  ⚠ 设备包关闭了部分安全措施：备份={} 回读={} 回滚={}（L0-L2 始终强制）",
                if safety.backup { "开" } else { "关" },
                if safety.verify { "开" } else { "关" },
                if safety.rollback { "开" } else { "关" }
            );
        }
    } else {
        println!("  ✗ schema 校验失败:");
        for e in &errs {
            println!("      - {e}");
        }
        return 1;
    }

    let win = match pack.transport_here() {
        Ok(w) => w,
        Err(e) => {
            println!("  ✗ {e}");
            return 1;
        }
    };
    let frame_len = win.frame_len.unwrap_or(0);
    let recv_mode = win.recv_mode.clone().unwrap_or_else(|| "control".into());
    let has_report_id = win.report_id.is_some();
    // 比较时用的是"载荷体"：报告 ID 由核心拼，不参与模式匹配
    let body_len = frame_len.saturating_sub(usize::from(has_report_id));

    if opts.fixtures.is_empty() {
        println!("\n（未指定 --fixture，跳过回放校验）");
        return 0;
    }

    // ---------- 收集所有抓包的帧 ----------
    println!("\n抓包:");
    let mut frames: Vec<Vec<u8>> = Vec::new();
    for f in &opts.fixtures {
        match frames_from(f, &pack, frame_len, &recv_mode, has_report_id) {
            Ok(mut v) => {
                println!("    命令帧 {} 条", v.len());
                frames.append(&mut v);
            }
            Err(e) => println!("    ✗ {e}"),
        }
    }
    println!(
        "\n合计 {} 条命令帧（{body_len} 字节载荷体，recv_mode={recv_mode}）",
        frames.len()
    );
    if frames.is_empty() {
        println!("  ✗ 没有抽到任何命令帧（recv_mode / frame_len 可能不对）");
        return 1;
    }

    // ---------- 2/3. 模式匹配 + 校验和 ----------
    let patterns: Vec<DeclaredPattern> = wire::collect_patterns(&pack, body_len);
    println!("\n声明的帧: {} 种", patterns.len());

    let mut covered = vec![false; frames.len()];
    let mut failed = false;

    for dp in &patterns {
        let mut hits = 0usize;
        let mut params: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut cs_fail: Option<String> = None;

        for (i, f) in frames.iter().enumerate() {
            if let Some(vals) = dp.pattern.matches(f) {
                hits += 1;
                covered[i] = true;
                for (k, v) in vals {
                    if k.starts_with("payload[") || k.starts_with("checksum[") {
                        continue;
                    }
                    let e = params.entry(k).or_default();
                    let s = format!("{v}");
                    if !e.contains(&s) && e.len() < 8 {
                        e.push(s);
                    }
                }
                if let (Some(def), None) = (&dp.checksum_def, &cs_fail) {
                    if let Some(cs) = pack.checksums.get(def) {
                        let span = cs
                            .span
                            .clone()
                            .unwrap_or_else(|| format!("0..{}", f.len().saturating_sub(1)));
                        let target = cs.target.unwrap_or(f.len().saturating_sub(1));
                        if let Err(e) = checksum::verify_frame(&cs.algo, &span, target, f) {
                            cs_fail = Some(e);
                        }
                    }
                }
            }
        }

        let mark = if hits > 0 { "✓" } else { "✗" };
        let mut line = format!("  {mark} {:<34} 匹配 {hits:>3} 条", dp.label);
        if !params.is_empty() {
            let kv: Vec<String> = params
                .iter()
                .map(|(k, v)| format!("{k}={}", v.join("|")))
                .collect();
            line.push_str(&format!("  [{}]", kv.join(", ")));
        }
        println!("{line}");
        if hits == 0 {
            println!("      模式: {}", dp.pattern.to_display());
            failed = true;
        }
        if let Some(e) = &cs_fail {
            println!("      ✗ 校验和: {e}");
            failed = true;
        }
    }

    // ---------- 4. 覆盖率 ----------
    let uncovered: Vec<usize> = covered
        .iter()
        .enumerate()
        .filter(|(_, c)| !**c)
        .map(|(i, _)| i)
        .collect();
    println!("\n覆盖检查:");
    if uncovered.is_empty() {
        println!("  ✓ 抓包里所有命令帧都被声明覆盖");
    } else {
        println!(
            "  ⚠ 有 {} 条命令帧没有被任何声明覆盖（设备包尚未描述的功能）:",
            uncovered.len()
        );
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for i in &uncovered {
            *seen.entry(hex(&frames[*i])).or_insert(0) += 1;
        }
        for (k, n) in seen.iter().take(8) {
            println!("      ×{n}  {k}");
        }
        if seen.len() > 8 {
            println!("      … 共 {} 种", seen.len());
        }
        println!("  （提示：抓包里可能包含本包未打算覆盖的功能）");
        if opts.strict {
            println!("  ✗ --strict：覆盖率不足即视为失败");
            failed = true;
        }
    }

    println!(
        "\n{}",
        if failed {
            "结果: 未通过"
        } else {
            "结果: 通过"
        }
    );
    i32::from(failed)
}

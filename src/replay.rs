//! `crosshid replay` —— 用抓包回放，跑设备包声明的流程。
//!
//! 这是执行引擎的安全网。它回答两个问题：
//!
//!   1. 引擎按设备包构造出来的帧，是否和官方驱动的真实帧**逐字节一致**？
//!   2. 流程的收发顺序（send → recv 轮询 → accept）是否和真实时序一致？
//!
//! 两个都通过，才说明"设备包 + 引擎"能真实复现官方行为。
//! 之后换上 hidapi 传输层，协议逻辑不需要改。

use std::collections::BTreeMap;

use crate::capture;
use crate::flow::{self, RecvSpec};
use crate::pack::{self, DevicePack};
use crate::transport::ReplayTransport;
use crate::wire::{self, FrameParams};

pub struct Options {
    pub pack_dir: String,
    pub fixtures: Vec<String>,
    /// 覆盖参数：`--var reg=6 --var level=3`
    pub vars: BTreeMap<String, u8>,
    pub addr: Option<u16>,
    pub len: Option<usize>,
    pub payload: Option<Vec<u8>>,
}

fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// 找到引用某个固定帧的 flow 名
fn flow_for_frame(pack: &DevicePack, frame_name: &str) -> Option<String> {
    for (name, flow) in &pack.flows {
        let Some(send) = &flow.send else { continue };
        if let Some(t) = send.as_table() {
            if t.get("frame").and_then(|v| v.as_str()) == Some(frame_name) {
                return Some(name.clone());
            }
        }
    }
    None
}

fn recv_spec(pack: &DevicePack, flow_name: &str) -> Result<RecvSpec, String> {
    let flow = pack
        .flows
        .get(flow_name)
        .ok_or_else(|| format!("找不到 flows.{flow_name}"))?;
    let Some(recv) = &flow.recv else {
        return Err(format!("flows.{flow_name} 没有 recv"));
    };
    flow::parse_recv(recv)
}

/// 从 pack 里取校验和三元组 (algo, span, target)
fn cs_of<'a>(
    pack: &'a DevicePack,
    name: &Option<String>,
) -> Result<Option<(&'a str, &'a str, usize)>, String> {
    let Some(n) = name else { return Ok(None) };
    let cs = pack
        .checksums
        .get(n)
        .ok_or_else(|| format!("找不到 checksums.{n}"))?;
    let span = cs.span.clone().unwrap_or_default();
    let target = cs.target.unwrap_or(0);
    // span 用 String，转成 'static 不方便；这里返回 owned，调用处再借用
    Ok(Some((
        Box::leak(cs.algo.clone().into_boxed_str()),
        Box::leak(span.into_boxed_str()),
        target,
    )))
}

/// 从 wire 的报错里取出缺失的参数名：`... 缺少参数 \`level\`（用 --var ...）`
fn missing_param(err: &str) -> Option<String> {
    let marker = "缺少参数 `";
    let start = err.find(marker)? + marker.len();
    let rest = &err[start..];
    let end = rest.find('`')?;
    Some(rest[..end].to_string())
}

/// 抓包里该帧的该参数出现过哪些值（升序、去重）。
fn suggested_values(
    patterns: &[wire::DeclaredPattern],
    frame_name: &str,
    param: &str,
    cmds: &[Vec<u8>],
) -> Option<String> {
    let label = format!("frames.{frame_name}");
    let dp = patterns.iter().find(|p| p.label == label)?;
    let mut vals: Vec<u8> = Vec::new();
    for c in cmds {
        if let Some(got) = dp.pattern.matches(c) {
            for (k, v) in got {
                if k == param && !vals.contains(&v) {
                    vals.push(v);
                }
            }
        }
    }
    if vals.is_empty() {
        return None;
    }
    vals.sort_unstable();
    Some(
        vals.iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(", "),
    )
}

pub fn run(opts: &Options) -> i32 {
    let toml_path = format!(
        "{}/device.toml",
        opts.pack_dir.trim_end_matches(['/', '\\'])
    );
    println!("设备包  {toml_path}");
    let pack = match pack::load(&toml_path) {
        Ok(p) => p,
        Err(e) => {
            println!("  ✗ 加载失败: {e}");
            return 1;
        }
    };
    println!(
        "  {}  v{}",
        pack.pack.name,
        pack.pack.version.clone().unwrap_or_default()
    );

    let errs = pack::validate(&pack);
    if !errs.is_empty() {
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
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);
    let recv_mode = win.recv_mode.clone().unwrap_or_else(|| "control".into());

    // ---------- 载入抓包 ----------
    // 多个抓包汇集到一起：设备的不同功能常常分散在不同抓包里
    let mut groups: Vec<(Vec<u8>, Vec<Vec<u8>>)> = Vec::new();
    let mut found_device = false;
    println!();
    for path in &opts.fixtures {
        let records = match capture::read_usbpcap(path) {
            Ok(r) => r,
            Err(e) => {
                println!("  ✗ {path}: 读取失败 {e}");
                continue;
            }
        };
        let descs = capture::descriptors(&records);
        let target = descs.iter().find(|(_, (vid, pid))| {
            *vid as u32 == pack.matcher.vid && pack.matcher.pid.contains(*pid)
        });
        let Some(((bus, device), (vid, pid))) = target.map(|(a, v)| (*a, *v)) else {
            println!("  - {path}: 无匹配设备，跳过");
            continue;
        };
        found_device = true;
        let mut pairs =
            capture::command_response_pairs(&records, bus, device, &recv_mode, frame_len, body_len);
        let n_cmds = pairs.len();
        let n_resp: usize = pairs.iter().map(|(_, r)| r.len()).sum();
        println!(
            "  抓包 {path}\n       bus={bus} dev={device}  {vid:04x}:{pid:04x}  记录 {} 条 / 命令 {} / 应答 {}",
            records.len(),
            n_cmds,
            n_resp
        );
        groups.append(&mut pairs);
    }
    if !found_device {
        println!("  ✗ 所有抓包里都没有匹配的设备");
        return 1;
    }
    if groups.is_empty() {
        println!("  ✗ 抓包解析不完整，无法回放");
        return 1;
    }

    // 抓包里的命令帧（提示可用值时要用，ReplayTransport 会消费 groups）
    let all_cmds: Vec<Vec<u8>> = groups.iter().map(|(c, _)| c.clone()).collect();
    let patterns = wire::collect_patterns(&pack, body_len);

    let mut tx = ReplayTransport::new(groups);
    let mut failures = 0usize;

    // ---------- 跑固定帧类能力 ----------
    println!("\n执行（固定帧 / action）:");
    for (cname, cap) in &pack.capabilities {
        let Some(frame_name) = &cap.frame else {
            continue;
        };
        let Some(fr) = pack.frames.get(frame_name) else {
            println!("  ✗ capabilities.{cname}: 找不到 frames.{frame_name}");
            failures += 1;
            continue;
        };
        let Some(flow_name) = flow_for_frame(&pack, frame_name).or_else(|| cap.flow_write.clone())
        else {
            println!("  - capabilities.{cname}: 没有引用它的 flow，跳过");
            continue;
        };
        let spec = match recv_spec(&pack, &flow_name) {
            Ok(s) => s,
            Err(e) => {
                println!("  ✗ capabilities.{cname}: {e}");
                failures += 1;
                continue;
            }
        };
        let cs = match cs_of(&pack, &fr.checksum) {
            Ok(c) => c,
            Err(e) => {
                println!("  ✗ capabilities.{cname}: {e}");
                failures += 1;
                continue;
            }
        };
        let params = FrameParams {
            addr: None,
            payload: Vec::new(),
            vars: opts.vars.clone(),
        };
        let frame = match wire::build_bytes(
            &format!("frames.{frame_name}"),
            &fr.bytes,
            &params,
            body_len,
            report_id,
            cs,
        ) {
            Ok(f) => f,
            Err(e) => {
                let mut msg = e.clone();
                if let Some(param) = missing_param(&e) {
                    if let Some(sugg) = suggested_values(&patterns, frame_name, &param, &all_cmds) {
                        msg.push_str(&format!(
                            "
      抓包里 {param} 出现过: {sugg}（用 --var {param}=<值> 指定）"
                        ));
                    }
                }
                println!("  ✗ capabilities.{cname}: {msg}");
                failures += 1;
                continue;
            }
        };
        match flow::exchange(&mut tx, &frame, &spec) {
            Ok(Some(resp)) => println!("  ✓ {cname:<28} 发送 {}  应答 {}", hex(&frame), hex(&resp)),
            Ok(None) => {
                println!("  ✗ {cname:<28} 发送 {}  无应答", hex(&frame));
                failures += 1;
            }
            Err(e) => {
                println!("  ✗ {cname:<28} {e}");
                failures += 1;
            }
        }
    }

    // ---------- 跑 wire 读类能力 ----------
    println!("\n执行（wire 读）:");
    for (cname, cap) in &pack.capabilities {
        if !matches!(cap.kind.as_str(), "read" | "read_write") {
            continue;
        }
        let Some(flow_name) = cap.flow_read.clone() else {
            continue;
        };
        let Some(w) = pack.wire.get("read") else {
            println!("  ✗ {cname}: 缺少 [wire.read]");
            failures += 1;
            continue;
        };
        let spec = match recv_spec(&pack, &flow_name) {
            Ok(s) => s,
            Err(e) => {
                println!("  ✗ {cname}: {e}");
                failures += 1;
                continue;
            }
        };
        let cs = match cs_of(&pack, &w.checksum) {
            Ok(c) => c,
            Err(e) => {
                println!("  ✗ {cname}: {e}");
                failures += 1;
                continue;
            }
        };
        let read_len = opts
            .len
            .or(cap.read_len)
            .or(cap.write_payload.as_ref().map(|p| p.len));
        let Some(len) = read_len else {
            println!("  - {cname}: 未声明 read_len，跳过（可用 --len 指定）");
            continue;
        };
        // 读帧的 len8 取自 "载荷长度"，这里用 read_len 当长度来源
        let params = FrameParams {
            addr: opts.addr.or(cap.read_addr.map(|a| a as u16)),
            payload: vec![0u8; len],
            vars: opts.vars.clone(),
        };
        let frame = match wire::build(
            &format!("capabilities.{cname}.read"),
            w,
            &params,
            body_len,
            report_id,
            cs,
        ) {
            Ok(f) => f,
            Err(e) => {
                println!("  ✗ {cname}: {e}");
                failures += 1;
                continue;
            }
        };
        match flow::exchange(&mut tx, &frame, &spec) {
            Ok(Some(resp)) => {
                let mut line = format!("  ✓ {cname:<28} 发送 {}  应答 {}", hex(&frame), hex(&resp));
                if let Some(f) = &cap.field {
                    match flow::extract(&resp, f.offset, &f.r#type) {
                        Ok(v) => line.push_str(&format!(
                            "\n      字段 {}(offset {} {}) = {}",
                            f.unit.clone().unwrap_or_default(),
                            f.offset,
                            f.r#type,
                            v
                        )),
                        Err(e) => line.push_str(&format!("\n      提取失败: {e}")),
                    }
                }
                println!("{line}");
            }
            Ok(None) => {
                println!("  ✗ {cname:<28} 无应答");
                failures += 1;
            }
            Err(e) => {
                println!("  ✗ {cname:<28} {e}");
                failures += 1;
            }
        }
    }

    // ---------- 回放一致性 ----------
    println!("\n回放一致性:");
    println!("  发出命令 {} 条 / 消费应答 {} 条", tx.sent, tx.received);
    if tx.mismatches.is_empty() {
        println!("  ✓ 引擎构造的每一帧都与抓包逐字节一致");
    } else {
        println!("  ✗ {} 条命令帧与抓包不一致:", tx.mismatches.len());
        for m in tx.mismatches.iter().take(6) {
            println!("      {m}");
        }
        failures += tx.mismatches.len();
    }

    println!(
        "\n{}",
        if failures == 0 {
            "结果: 通过"
        } else {
            "结果: 未通过"
        }
    );
    i32::from(failures > 0)
}

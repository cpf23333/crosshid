//! 真机操作入口：把"设备包 + 引擎 + HID 传输层"三者接起来。
//!
//! 目前提供只读路径（`crosshid read`），写入路径在 guard 模块里。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::flow::{self, RecvSpec};

/// 托盘模式下把日志静音
pub static QUIET: AtomicBool = AtomicBool::new(false);

macro_rules! say {
    ($($arg:tt)*) => {
        if !QUIET.load(Ordering::Relaxed) {
            ::std::println!($($arg)*);
        }
    };
}
use crate::hid::HidTransport;
use crate::pack::{self, DevicePack};
use crate::transport::Transport;
use crate::wire::{self, FrameParams};

fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn recv_spec(pack: &DevicePack, flow_name: &str) -> Result<RecvSpec, String> {
    let flow = pack
        .flows
        .get(flow_name)
        .ok_or_else(|| format!("找不到 flows.{flow_name}"))?;
    let recv = flow
        .recv
        .as_ref()
        .ok_or_else(|| format!("flows.{flow_name} 没有 recv"))?;
    flow::parse_recv(recv)
}

fn cs_of(
    pack: &DevicePack,
    name: &Option<String>,
) -> Result<Option<(String, String, usize)>, String> {
    let Some(n) = name else { return Ok(None) };
    let cs = pack
        .checksums
        .get(n)
        .ok_or_else(|| format!("找不到 checksums.{n}"))?;
    Ok(Some((
        cs.algo.clone(),
        cs.span.clone().unwrap_or_default(),
        cs.target.unwrap_or(0),
    )))
}

pub struct ReadOptions {
    pub pack_dir: String,
    /// 只读某个能力（不填则跑所有读能力）
    pub cap: Option<String>,
    pub addr: Option<u16>,
    pub len: Option<usize>,
}

pub fn run_read(opts: &ReadOptions) -> i32 {
    let toml_path = format!(
        "{}/device.toml",
        opts.pack_dir.trim_end_matches(['/', '\\'])
    );
    let pack = match pack::load(&toml_path) {
        Ok(p) => p,
        Err(e) => {
            say!("✗ 设备包加载失败: {e}");
            return 1;
        }
    };
    let errs = pack::validate(&pack);
    if !errs.is_empty() {
        say!("✗ schema 校验失败:");
        for e in &errs {
            say!("    - {e}");
        }
        return 1;
    }
    say!("设备  {}  ({})", pack.pack.name, pack.pack.id);

    let Ok(win) = pack.transport_here() else {
        say!("✗ 缺少当前系统的 transport");
        return 1;
    };
    let frame_len = win.frame_len.unwrap_or(0);
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);

    let mut tx = match HidTransport::open(&pack) {
        Ok(t) => t,
        Err(e) => {
            say!("✗ {e}");
            return 1;
        }
    };

    let mut failures = 0;
    let mut ran = 0;

    for (cname, cap) in &pack.capabilities {
        if !matches!(cap.kind.as_str(), "read" | "read_write") {
            continue;
        }
        if let Some(filter) = &opts.cap {
            if filter != cname {
                continue;
            }
        }
        let Some(flow_name) = cap.flow_read.clone() else {
            continue;
        };
        let Some(w) = pack.wire.get("read") else {
            say!("✗ {cname}: 缺少 [wire.read]");
            failures += 1;
            continue;
        };
        let spec = match recv_spec(&pack, &flow_name) {
            Ok(s) => s,
            Err(e) => {
                say!("✗ {cname}: {e}");
                failures += 1;
                continue;
            }
        };
        let cs_owned = match cs_of(&pack, &w.checksum) {
            Ok(c) => c,
            Err(e) => {
                say!("✗ {cname}: {e}");
                failures += 1;
                continue;
            }
        };
        let read_len = opts
            .len
            .or(cap.read_len)
            .or(cap.write_payload.as_ref().map(|p| p.len));
        let Some(len) = read_len else {
            say!("- {cname}: 未声明 read_len，跳过");
            continue;
        };
        let params = FrameParams {
            addr: opts.addr.or(cap.read_addr.map(|a| a as u16)),
            payload: vec![0u8; len],
            vars: Default::default(),
        };
        let frame = match wire::build(
            &format!("capabilities.{cname}.read"),
            w,
            &params,
            body_len,
            report_id,
            cs_owned
                .as_ref()
                .map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
        ) {
            Ok(f) => f,
            Err(e) => {
                say!("✗ {cname}: {e}");
                failures += 1;
                continue;
            }
        };

        ran += 1;
        match flow::exchange(&mut tx, &frame, &spec) {
            Ok(Some(resp)) => {
                let mut line = format!(
                    "✓ {cname}\n    发送 {}\n    应答 {}",
                    hex(&frame),
                    hex(&resp)
                );
                if let Some(f) = &cap.field {
                    match flow::extract(&resp, f.offset, &f.r#type) {
                        Ok(v) => line.push_str(&format!(
                            "\n    值 {} = {} {}",
                            cname,
                            v,
                            f.unit.clone().unwrap_or_default()
                        )),
                        Err(e) => line.push_str(&format!("\n    ✗ 提取失败: {e}")),
                    }
                }
                say!("{line}");
            }
            Ok(None) => {
                say!("✗ {cname}: 设备无应答");
                failures += 1;
            }
            Err(e) => {
                say!("✗ {cname}: {e}");
                failures += 1;
            }
        }
    }

    if ran == 0 {
        say!("（没有可执行的读能力）");
    }
    say!(
        "\n{}",
        if failures == 0 {
            "结果: 通过"
        } else {
            "结果: 未通过"
        }
    );
    i32::from(failures > 0)
}

// ================================================================ 写入路径

/// 把值编码进字节缓冲（按字段规格）。
fn encode(field: &crate::pack::FieldSpec, value: i64, buf: &mut [u8]) -> Result<(), String> {
    let (off, ty) = (field.offset, field.r#type.as_str());
    match ty {
        "u8" | "bool" => {
            if off >= buf.len() {
                return Err("字段越界".into());
            }
            buf[off] = (value as u64 & 0xFF) as u8;
        }
        "u16le" => {
            if off + 2 > buf.len() {
                return Err("字段越界".into());
            }
            buf[off..off + 2].copy_from_slice(&(value as u16).to_le_bytes());
        }
        "u16be" => {
            if off + 2 > buf.len() {
                return Err("字段越界".into());
            }
            buf[off..off + 2].copy_from_slice(&(value as u16).to_be_bytes());
        }
        "u32le" => {
            if off + 4 > buf.len() {
                return Err("字段越界".into());
            }
            buf[off..off + 4].copy_from_slice(&(value as u32).to_le_bytes());
        }
        other => return Err(format!("不支持的字段类型 {other}")),
    }
    Ok(())
}

pub struct SetOptions {
    pub pack_dir: String,
    pub cap: String,
    pub value: i64,
    pub yes: bool,
}

/// 从读应答中切出配置载荷：前 `prefix_len` 字节是设备包声明的状态头/前缀。
fn payload_after_prefix(
    response: &[u8],
    prefix_len: usize,
    payload_len: usize,
) -> Result<Vec<u8>, String> {
    if response.len() < prefix_len + payload_len {
        return Err(format!(
            "应答长度不足：{} 字节（需要前缀 {} + 配置区 {}）",
            response.len(),
            prefix_len,
            payload_len
        ));
    }
    Ok(response[prefix_len..prefix_len + payload_len].to_vec())
}

/// 设备包声明的安全开关（`[safety]`）。缺省全部开启——框架下限，包只能收紧不能放宽。
#[derive(Debug, Clone, Copy)]
pub struct SafetyFlags {
    pub backup: bool,
    pub verify: bool,
    pub rollback: bool,
}

impl SafetyFlags {
    pub fn any_disabled(&self) -> bool {
        !(self.backup && self.verify && self.rollback)
    }
}

/// 读设备包的 `[safety]`；没写就当全开。
pub fn safety_flags(pack: &DevicePack) -> SafetyFlags {
    let s = pack.safety.as_ref();
    SafetyFlags {
        backup: s.and_then(|x| x.backup_before_write).unwrap_or(true),
        verify: s.and_then(|x| x.verify_after_write).unwrap_or(true),
        rollback: s.and_then(|x| x.rollback_on_mismatch).unwrap_or(true),
    }
}

/// 安全写入：读回 → 构造 → 四层闸门 → 备份 → 写 → 回读 → 失败回滚。
pub fn run_set(opts: &SetOptions) -> i32 {
    use crate::guard;

    let toml_path = format!(
        "{}/device.toml",
        opts.pack_dir.trim_end_matches(['/', '\\'])
    );
    let pack = match pack::load(&toml_path) {
        Ok(p) => p,
        Err(e) => {
            say!("✗ 设备包加载失败: {e}");
            return 1;
        }
    };
    let errs = pack::validate(&pack);
    if !errs.is_empty() {
        say!("✗ schema 校验失败:");
        for e in &errs {
            say!("    - {e}");
        }
        return 1;
    }
    say!("设备  {}  ({})", pack.pack.name, pack.pack.id);

    let Some(cap) = pack.capabilities.get(&opts.cap) else {
        say!("✗ 没有能力 `{}`", opts.cap);
        return 1;
    };
    let (Some(wire_read), Some(wire_write)) = (pack.wire.get("read"), pack.wire.get("write"))
    else {
        say!("✗ 设备包缺少 [wire.read] 或 [wire.write]");
        return 1;
    };
    let (Some(flow_read), Some(flow_write)) = (cap.flow_read.clone(), cap.flow_write.clone())
    else {
        say!("✗ 能力 {} 缺少 flow_read / flow_write", opts.cap);
        return 1;
    };
    let (Some(read_addr), Some(write_addr)) = (cap.read_addr, cap.write_addr) else {
        say!("✗ 能力 {} 缺少 read_addr / write_addr", opts.cap);
        return 1;
    };
    let Some(write_len) = cap.write_payload.as_ref().map(|p| p.len) else {
        say!("✗ 能力 {} 缺少 write_payload", opts.cap);
        return 1;
    };
    let Some(write_field) = cap.write_field.clone() else {
        say!(
            "✗ 能力 {} 缺少 write_field（写闸门不知道改哪个字节）",
            opts.cap
        );
        return 1;
    };
    let read_len = cap.read_len.unwrap_or(write_len);
    let read_prefix_len = cap.read_prefix_len.unwrap_or(4);

    let Ok(win) = pack.transport_here() else {
        say!("✗ 缺少当前系统的 transport");
        return 1;
    };
    let frame_len = win.frame_len.unwrap_or(0);
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);
    if !opts.yes {
        say!("\n写操作需要加 --yes 确认。当前值读取如下（只读）：");
    }

    let mut tx = match HidTransport::open(&pack) {
        Ok(t) => t,
        Err(e) => {
            say!("✗ {e}");
            return 1;
        }
    };

    // ---------- 1. 读回当前配置 ----------
    let cs_read = cs_of(&pack, &wire_read.checksum).unwrap_or(None);
    let read_frame = match wire::build(
        "wire.read",
        wire_read,
        &FrameParams {
            addr: Some(read_addr as u16),
            payload: vec![0u8; read_len],
            vars: Default::default(),
        },
        body_len,
        report_id,
        cs_read
            .as_ref()
            .map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
    ) {
        Ok(f) => f,
        Err(e) => {
            say!("✗ 构造读帧失败: {e}");
            return 1;
        }
    };
    let read_spec = match recv_spec(&pack, &flow_read) {
        Ok(s) => s,
        Err(e) => {
            say!("✗ {e}");
            return 1;
        }
    };
    let resp = match flow::exchange(&mut tx, &read_frame, &read_spec) {
        Ok(Some(r)) => r,
        Ok(None) => {
            say!("✗ 读回失败：设备无应答");
            return 1;
        }
        Err(e) => {
            say!("✗ 读回失败: {e}");
            return 1;
        }
    };
    // 应答体 = 设备包声明的状态头前缀（默认 4 字节）+ 配置区
    let old_payload = match payload_after_prefix(&resp, read_prefix_len, write_len) {
        Ok(payload) => payload,
        Err(e) => {
            say!("✗ {e}");
            return 1;
        }
    };
    let current = flow::extract(
        &resp,
        cap.field
            .as_ref()
            .map(|f| f.offset)
            .unwrap_or(read_prefix_len),
        cap.field
            .as_ref()
            .map(|f| f.r#type.as_str())
            .unwrap_or("u16le"),
    )
    .unwrap_or(-1);
    say!("    当前 {} = {}", opts.cap, current);
    if current == opts.value {
        say!("    目标值相同，无需写入（闸门会按「无操作写」拒绝）");
        if !opts.yes {
            return 0;
        }
    }

    // ---------- 2. 构造新载荷 ----------
    let mut new_payload = old_payload.clone();
    if let Err(e) = encode(&write_field, opts.value, &mut new_payload) {
        say!("✗ {e}");
        return 1;
    }

    // ---------- 3. 闸门 L3（值写错唯一防线）----------
    let allowed = guard::allowed_offsets(cap);
    match guard::check_l3(&old_payload, &new_payload, &allowed) {
        Ok(changed) => say!("    L3 差异校验通过：只改动 byte{changed:?}"),
        Err(e) => {
            say!("✗ 被闸门拦下：{e}");
            return 1;
        }
    }

    // ---------- 4. 闸门 L0 ----------
    if let Err(e) = guard::check_l0(&pack, write_addr as u16, new_payload.len()) {
        say!("✗ {e}");
        return 1;
    }

    // ---------- 5. 构造写帧 ----------
    let cs_write = cs_of(&pack, &wire_write.checksum).unwrap_or(None);
    let write_frame = match wire::build(
        "wire.write",
        wire_write,
        &FrameParams {
            addr: Some(write_addr as u16),
            payload: new_payload.clone(),
            vars: Default::default(),
        },
        body_len,
        report_id,
        cs_write
            .as_ref()
            .map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
    ) {
        Ok(f) => f,
        Err(e) => {
            say!("✗ 构造写帧失败: {e}");
            return 1;
        }
    };

    // ---------- 6. 闸门 L1 / L2 ----------
    if let Err(e) = guard::check_l1(&write_frame, frame_len) {
        say!("✗ {e}");
        return 1;
    }
    if let Some((algo, span, target)) = &cs_write {
        if let Err(e) = guard::check_l2(&write_frame, algo, span, *target) {
            say!("✗ {e}");
            return 1;
        }
    }

    say!(
        "    写入载荷 {}",
        new_payload
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    say!("    写入帧   {}", hex(&write_frame));

    let safety = safety_flags(&pack);
    if safety.any_disabled() {
        say!(
            "⚠ 设备包关闭了部分安全措施：备份={} 回读={} 回滚={}（[safety] 只能收紧，这是设备包主动声明的）",
            on_off(safety.backup),
            on_off(safety.verify),
            on_off(safety.rollback)
        );
    }

    if !opts.yes {
        say!("\n（未加 --yes，已停在写入前。）");
        return 0;
    }

    // ---------- 7. 备份 ----------
    // 备份放数据目录下（`<data_dir>/backup/`），不跟设备包目录混在一起
    if !safety.backup {
        say!("    已跳过备份（[safety] backup_before_write = false）");
    }
    let out_dir = crate::settings::backup_dir();
    let _ = std::fs::create_dir_all(&out_dir);
    let backup_path = out_dir.join(format!("backup-{}-{}.txt", pack.pack.id, opts.cap));
    let backup_text = format!(
        "saved_at: {}\npack: {}\ncapability: {}\naddr: 0x{:04X}\npayload_before: {}\n",
        chrono_like_now(),
        pack.pack.id,
        opts.cap,
        write_addr,
        old_payload
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" "),
    );
    if std::fs::write(&backup_path, backup_text).is_ok() {
        say!("    备份已写入 {}", backup_path.display());
    }

    // ---------- 8. 写入 ----------
    let write_spec = match recv_spec(&pack, &flow_write) {
        Ok(s) => s,
        Err(e) => {
            say!("✗ {e}");
            return 1;
        }
    };
    match flow::exchange(&mut tx, &write_frame, &write_spec) {
        Ok(Some(r)) => say!("    写应答 {}", hex(&r)),
        Ok(None) => {
            say!("✗ 写入无应答");
            return 1;
        }
        Err(e) => {
            say!("✗ 写入失败: {e}");
            return 1;
        }
    }

    // ---------- 9. 回读校验 ----------
    if !safety.verify {
        say!("    已跳过回读校验（[safety] verify_after_write = false）");
        say!("\n✓ 写入成功（未回读验证）");
        return 0;
    }
    std::thread::sleep(std::time::Duration::from_millis(60));
    let resp2 = match flow::exchange(&mut tx, &read_frame, &read_spec) {
        Ok(Some(r)) => r,
        _ => {
            if safety.rollback {
                say!("✗ 回读失败，尝试回滚…");
                let _ = flow::exchange(&mut tx, &write_frame, &write_spec);
            } else {
                say!("✗ 回读失败（[safety] rollback_on_mismatch = false，不自动回滚）");
            }
            return 1;
        }
    };
    let got = flow::extract(
        &resp2,
        cap.field
            .as_ref()
            .map(|f| f.offset)
            .unwrap_or(read_prefix_len),
        cap.field
            .as_ref()
            .map(|f| f.r#type.as_str())
            .unwrap_or("u16le"),
    )
    .unwrap_or(-1);
    say!("    回读 {} = {}", opts.cap, got);

    if got != opts.value {
        if !safety.rollback {
            say!("✗ 回读不一致（[safety] rollback_on_mismatch = false，不自动回滚）");
            return 1;
        }
        say!("✗ 回读不一致，自动回滚…");
        // 用原始载荷重建写帧并写回
        if let Ok(rollback_frame) = wire::build(
            "wire.write(rollback)",
            wire_write,
            &FrameParams {
                addr: Some(write_addr as u16),
                payload: old_payload.clone(),
                vars: Default::default(),
            },
            body_len,
            report_id,
            cs_write
                .as_ref()
                .map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
        ) {
            let _ = flow::exchange(&mut tx, &rollback_frame, &write_spec);
            say!("    已回滚到原值");
        }
        return 1;
    }

    say!("\n✓ 写入成功");
    0
}

fn chrono_like_now() -> String {
    // 避免为了时间戳引入 chrono 依赖
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("unix:{}", d.as_secs())
}

/// 静默读取一个能力的值（托盘用）。
pub fn read_value(pack_dir: &str, cap_name: &str) -> Result<i64, String> {
    let toml_path = format!("{}/device.toml", pack_dir.trim_end_matches(['/', '\\']));
    let pack = pack::load(&toml_path)?;
    let cap = pack
        .capabilities
        .get(cap_name)
        .ok_or_else(|| format!("没有能力 {cap_name}"))?;
    let wire_read = pack.wire.get("read").ok_or("缺少 [wire.read]")?;
    let flow_name = cap.flow_read.clone().ok_or("缺少 flow_read")?;
    let read_addr = cap.read_addr.ok_or("缺少 read_addr")?;
    let read_len = cap
        .read_len
        .or(cap.write_payload.as_ref().map(|p| p.len))
        .ok_or("缺少 read_len")?;
    let win = pack.transport_here()?;
    let frame_len = win.frame_len.unwrap_or(0);
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);
    let cs = cs_of(&pack, &wire_read.checksum)?;
    let spec = recv_spec(&pack, &flow_name)?;
    let frame = wire::build(
        "wire.read",
        wire_read,
        &FrameParams {
            addr: Some(read_addr as u16),
            payload: vec![0u8; read_len],
            vars: Default::default(),
        },
        body_len,
        report_id,
        cs.as_ref().map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
    )?;
    let mut tx = HidTransport::open(&pack)?;
    let resp = flow::exchange(&mut tx, &frame, &spec)?.ok_or("设备无应答")?;
    let field = cap.field.as_ref().ok_or("缺少 field 声明")?;
    flow::extract(&resp, field.offset, &field.r#type)
}

/// 构造唤醒帧序列：优先 `frames.heartbeat`（实测 T88 低功耗时只回心跳），
/// 其次 `frames.handshake`。都不存在则返回空。
fn build_wake_frames(pack: &DevicePack, body_len: usize, report_id: Option<u8>) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for name in ["heartbeat", "handshake"] {
        let Some(fr) = pack.frames.get(name) else {
            continue;
        };
        let Ok(Some((algo, span, target))) = cs_of(pack, &fr.checksum) else {
            continue;
        };
        if let Ok(f) = wire::build_bytes(
            &format!("frames.{name}"),
            &fr.bytes,
            &FrameParams {
                addr: None,
                payload: Vec::new(),
                vars: Default::default(),
            },
            body_len,
            report_id,
            Some((algo.as_str(), span.as_str(), target)),
        ) {
            out.push(f);
        }
    }
    out
}
// ================================================================ 状态槽记忆

/// 状态槽记忆的 key：`<包 id>:mem:<槽名>`。
fn mem_key(pack_id: &str, slot: &str) -> String {
    format!("{pack_id}:mem:{slot}")
}

/// 把状态槽编码成一行：`帧名|参数=值|参数=值`。
fn mem_encode(frame: &str, vars: &BTreeMap<String, u8>) -> String {
    let mut out = frame.to_string();
    for (k, v) in vars {
        out.push('|');
        out.push_str(k);
        out.push('=');
        out.push_str(&v.to_string());
    }
    out
}

/// 解析状态槽；格式不对就当成没有记忆（宁可退到兜底帧，也不要瞎发）。
fn mem_decode(raw: &str) -> Option<(String, BTreeMap<String, u8>)> {
    let mut parts = raw.split('|');
    let frame = parts.next()?.trim().to_string();
    if frame.is_empty() {
        return None;
    }
    let mut vars = BTreeMap::new();
    for kv in parts {
        let Some((k, v)) = kv.split_once('=') else {
            continue;
        };
        if let Ok(n) = v.trim().parse::<u8>() {
            vars.insert(k.trim().to_string(), n);
        }
    }
    Some((frame, vars))
}

/// 读回状态槽：`(帧名, 参数)`。
fn mem_load(pack_id: &str, slot: &str) -> Option<(String, BTreeMap<String, u8>)> {
    mem_decode(&crate::state::get_str(&mem_key(pack_id, slot))?)
}

/// 状态槽的 `key`：记录"当前是不是关着"，与"上次灯效"分开存。
///
/// 为什么分开：关灯不覆盖"上次灯效"（开灯要能恢复），但界面又需要知道
/// 现在是开还是关，所以用一个独立标志位。
fn off_key(pack_id: &str, slot: &str) -> String {
    format!("{pack_id}:mem:{slot}:off")
}

/// 设备包为某个状态槽声明的**初始状态**（`[initial.<slot>]`）。
///
/// 语义：没有本程序记忆时，界面按它回显、引擎按它兜底。
/// 它不是设备真值，也**不会自动写给设备**——只有用户显式"恢复初始状态"才会发。
pub fn initial_state(pack: &DevicePack, slot: &str) -> Option<(String, BTreeMap<String, u8>)> {
    let init = pack.initial.get(slot)?;
    let mut vars = BTreeMap::new();
    for (k, v) in &init.params {
        vars.insert(k.clone(), (*v).clamp(0, 255) as u8);
    }
    Some((init.frame.clone(), vars))
}

/// 读状态槽记忆（供界面回显"本程序上次设置"）。返回 `(帧名, 参数)`。
pub fn remembered_state(pack_id: &str, slot: &str) -> Option<(String, BTreeMap<String, u8>)> {
    mem_load(pack_id, slot)
}

/// 状态槽当前是否处于"关闭"状态（由写了 `off = true` 的帧置位）。
pub fn remembered_off(pack_id: &str, slot: &str) -> bool {
    crate::state::get(&off_key(pack_id, slot), 0) == 1
}

/// 写入状态槽（只记成功发送过的帧）。
fn mem_save(pack_id: &str, slot: &str, frame: &str, vars: &BTreeMap<String, u8>) {
    crate::state::set_str(&mem_key(pack_id, slot), &mem_encode(frame, vars));
}

/// 决定这次要发哪一帧，以及从记忆里带过来的基础参数。
///
/// 三种情况：
/// 1. `restore` 能力（开灯）：把槽里记的最后一帧原样再发一次；
/// 2. 只控制单个参数的能力（亮度）：沿用槽里当前那一帧，改亮度不换灯效；
/// 3. 其余：用它自己声明的那一帧。
fn pick_frame(
    pack: &DevicePack,
    cap: &pack::Capability,
) -> Result<(String, BTreeMap<String, u8>), String> {
    pick_frame_with(pack, cap, &|slot| mem_load(&pack.pack.id, slot))
}

/// 状态槽记忆：`(帧名, 参数)`
type MemoryEntry = (String, BTreeMap<String, u8>);

/// [`pick_frame`] 的可注入版本：记忆从 `mem` 取，便于单测（不碰真实状态文件）。
fn pick_frame_with(
    pack: &DevicePack,
    cap: &pack::Capability,
    mem: &dyn Fn(&str) -> Option<MemoryEntry>,
) -> Result<MemoryEntry, String> {
    // 1. restore：恢复上次的灯光状态
    if let Some(slot) = &cap.restore {
        if let Some((frame, vars)) = mem(slot) {
            if pack.frames.contains_key(&frame) {
                return Ok((frame, vars));
            }
        }
        // 没有记忆：优先设备包声明的 initial，再退到 fallback_frame / 主帧
        if let Some(init) = initial_state(pack, slot) {
            return Ok(init);
        }
        let fallback = cap
            .fallback_frame
            .clone()
            .or_else(|| cap.frame.clone())
            .ok_or_else(|| "restore 能力缺少 fallback_frame".to_string())?;
        return Ok((fallback, BTreeMap::new()));
    }

    let primary = cap.frame.clone().ok_or("该能力没有绑定固定帧")?;
    let Some(slot) = pack.frames.get(&primary).and_then(|f| f.memorize.clone()) else {
        return Ok((primary, BTreeMap::new()));
    };

    // 只有"单参数"能力才沿用槽里的帧：整帧动作（关灯/静态恒亮）必须用它自己的帧，
    // 否则会把别的参数一起带过去。
    let Some(param) = &cap.param else {
        return Ok((primary, BTreeMap::new()));
    };

    match mem(&slot) {
        Some((frame, vars)) => {
            let carries_param = pack
                .frames
                .get(&frame)
                .map(|f| f.params.contains_key(param))
                .unwrap_or(false);
            if carries_param {
                Ok((frame, vars))
            } else {
                Ok((primary, BTreeMap::new()))
            }
        }
        // 从没用过这个槽：优先设备包声明的 initial（前提是它真的带这个参数），
        // 其次 fallback_frame（"不需要猜未知参数"的帧），最后才用主帧。
        None => {
            if let Some((frame, vars)) = initial_state(pack, &slot) {
                let carries = pack
                    .frames
                    .get(&frame)
                    .map(|f| f.params.contains_key(param))
                    .unwrap_or(false);
                if carries {
                    return Ok((frame, vars));
                }
            }
            match &cap.fallback_frame {
                Some(fb) => Ok((fb.clone(), BTreeMap::new())),
                None => Ok((primary, BTreeMap::new())),
            }
        }
    }
}

/// 参数补全顺序：调用方 → 状态槽记忆 → 上次同类参数（`lookup`）→ 声明默认值 → range.min。
///
/// 设备不可读时这是唯一能做到"改亮度不换灯效"的办法。
fn fill_vars(
    fr: &pack::Frame,
    vars: &mut BTreeMap<String, u8>,
    remembered: &BTreeMap<String, u8>,
    lookup: &dyn Fn(&str, i64) -> i64,
) {
    for (pname, pspec) in &fr.params {
        if vars.contains_key(pname) {
            continue;
        }
        if let Some(v) = remembered.get(pname) {
            vars.insert(pname.clone(), *v);
            continue;
        }
        let def = pspec
            .default
            .or_else(|| pspec.range.as_ref().map(|r| r.min))
            .unwrap_or(1);
        vars.insert(pname.clone(), lookup(pname, def) as u8);
    }
}

/// 执行一个"固定帧 / action"类能力（托盘、设备界面、CLI 共用）。
///
/// 除了发帧，还负责设备不可读时的**状态记忆**：写成功后把这一帧记进状态槽，
/// 供"改亮度保持灯效""开灯恢复上次状态"使用。
pub fn run_action(
    pack_dir: &str,
    cap_name: &str,
    vars: std::collections::BTreeMap<String, u8>,
) -> Result<(), String> {
    let plan = prepare_action_frame(pack_dir, cap_name, vars)?;
    let spec = recv_spec(&plan.pack, &plan.flow_name)?;
    let win = plan.pack.transport_here()?;
    let frame_len = win.frame_len.unwrap_or(0);
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);
    let mut tx = HidTransport::open(&plan.pack)?;

    // 设备空闲后会进入低功耗：实测 T88 此时只回心跳、不回灯光帧。
    // 对策：先发唤醒帧（优先 heartbeat，其次 handshake），再重试业务帧。
    let mut resp = flow::exchange(&mut tx, &plan.frame, &spec)?;
    if resp.is_none() {
        for wake in build_wake_frames(&plan.pack, body_len, report_id) {
            let _ = tx.send(&wake);
            let _ = tx.recv(spec.timeout_ms);
            resp = flow::exchange(&mut tx, &plan.frame, &spec)?;
            if resp.is_some() {
                break;
            }
        }
    }
    if resp.is_none() {
        return Err("设备无应答".into());
    }

    // 成功后记住这次用到的参数，供下次补全
    let fr = plan
        .pack
        .frames
        .get(&plan.frame_name)
        .ok_or_else(|| format!("找不到 frames.{}", plan.frame_name))?;
    for (pname, v) in &plan.vars {
        if fr.params.contains_key(pname) {
            crate::state::set(&format!("{}:{pname}", plan.pack.pack.id), *v as i64);
        }
    }
    // 记住"当前灯光状态"，供调亮度 / 开灯 / 界面回显使用。
    // 关灯帧（off）不覆盖记忆：关灯后仍记得上次的灯效。
    if let Some(slot) = &fr.memorize {
        if fr.off {
            crate::state::set(&off_key(&plan.pack.pack.id, slot), 1);
        } else {
            crate::state::set(&off_key(&plan.pack.pack.id, slot), 0);
            mem_save(&plan.pack.pack.id, slot, &plan.frame_name, &plan.vars);
        }
    }
    Ok(())
}

struct ActionFramePlan {
    pack: DevicePack,
    frame_name: String,
    vars: BTreeMap<String, u8>,
    frame: Vec<u8>,
    flow_name: String,
}

/// 只做"选帧 + 补参数 + 构造字节"，不打开设备、不发送、不写状态。
fn prepare_action_frame(
    pack_dir: &str,
    cap_name: &str,
    input_vars: BTreeMap<String, u8>,
) -> Result<ActionFramePlan, String> {
    let mut vars = input_vars;
    let toml_path = format!("{}/device.toml", pack_dir.trim_end_matches(['/', '\\']));
    let pack = pack::load(&toml_path)?;
    let cap = pack
        .capabilities
        .get(cap_name)
        .ok_or_else(|| format!("没有能力 {cap_name}"))?;
    let (frame_name, remembered) = pick_frame(&pack, cap)?;
    let fr = pack
        .frames
        .get(&frame_name)
        .ok_or_else(|| format!("找不到 frames.{frame_name}"))?;
    fill_vars(fr, &mut vars, &remembered, &|pname, def| {
        crate::state::get(&format!("{}:{pname}", pack.pack.id), def)
    });
    let win = pack.transport_here()?;
    let frame_len = win.frame_len.unwrap_or(0);
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);
    let cs = cs_of(&pack, &fr.checksum)?;
    let frame = wire::build_bytes(
        &format!("frames.{frame_name}"),
        &fr.bytes,
        &FrameParams {
            addr: None,
            payload: Vec::new(),
            vars: vars.clone(),
        },
        body_len,
        report_id,
        cs.as_ref().map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
    )?;
    let flow_name = pack
        .flows
        .iter()
        .find(|(_, f)| {
            f.send
                .as_ref()
                .and_then(|s| s.as_table())
                .and_then(|t| t.get("frame"))
                .and_then(|v| v.as_str())
                == Some(frame_name.as_str())
        })
        .map(|(name, _)| name.clone())
        .ok_or("找不到引用该帧的 flow")?;
    Ok(ActionFramePlan {
        pack,
        frame_name,
        vars,
        frame,
        flow_name,
    })
}

/// `action --print-frame` 的预览结果（不含任何写设备/写状态副作用）。
pub struct ActionPreview {
    pub pack_id: String,
    pub pack_name: String,
    pub cap: String,
    pub frame_name: String,
    pub flow_name: String,
    pub vars: BTreeMap<String, u8>,
    pub frame_hex: String,
}

pub fn preview_action(
    pack_dir: &str,
    cap_name: &str,
    vars: BTreeMap<String, u8>,
) -> Result<ActionPreview, String> {
    let plan = prepare_action_frame(pack_dir, cap_name, vars)?;
    Ok(ActionPreview {
        pack_id: plan.pack.pack.id.clone(),
        pack_name: plan.pack.pack.name.clone(),
        cap: cap_name.to_owned(),
        frame_name: plan.frame_name,
        flow_name: plan.flow_name,
        vars: plan.vars,
        frame_hex: hex(&plan.frame),
    })
}

/// 发一帧：查引用它的 flow、开设备、发、无应答时先唤醒再重试。
fn send_frame(
    pack: &DevicePack,
    frame_name: &str,
    vars: &BTreeMap<String, u8>,
) -> Result<(), String> {
    let fr = pack
        .frames
        .get(frame_name)
        .ok_or_else(|| format!("找不到 frames.{frame_name}"))?;
    let win = pack.transport_here()?;
    let frame_len = win.frame_len.unwrap_or(0);
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);

    let cs = cs_of(pack, &fr.checksum)?;
    let frame = wire::build_bytes(
        &format!("frames.{frame_name}"),
        &fr.bytes,
        &FrameParams {
            addr: None,
            payload: Vec::new(),
            vars: vars.clone(),
        },
        body_len,
        report_id,
        cs.as_ref().map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
    )?;

    let flow_name = pack
        .flows
        .iter()
        .find(|(_, f)| {
            f.send
                .as_ref()
                .and_then(|s| s.as_table())
                .and_then(|t| t.get("frame"))
                .and_then(|v| v.as_str())
                == Some(frame_name)
        })
        .map(|(name, _)| name.clone())
        .ok_or("找不到引用该帧的 flow")?;

    let spec = recv_spec(pack, &flow_name)?;
    let mut tx = HidTransport::open(pack)?;

    // 设备空闲后会进入低功耗：实测 T88 此时只回心跳、不回灯光帧。
    // 对策：先发唤醒帧（优先 heartbeat，其次 handshake），再重试业务帧。
    let mut resp = flow::exchange(&mut tx, &frame, &spec)?;
    if resp.is_none() {
        for wake in build_wake_frames(pack, body_len, report_id) {
            let _ = tx.send(&wake);
            let _ = tx.recv(spec.timeout_ms);
            resp = flow::exchange(&mut tx, &frame, &spec)?;
            if resp.is_some() {
                break;
            }
        }
    }
    match resp {
        Some(_) => Ok(()),
        None => Err("设备无应答".into()),
    }
}

/// 「恢复初始状态」：把设备包 `[initial.<slot>]` 声明的帧与参数发给设备，
/// 并把它记为当前状态。**只有用户显式请求才会调用**，不会自动执行。
pub fn apply_initial(pack_dir: &str, slot: &str) -> Result<(), String> {
    let toml_path = format!("{}/device.toml", pack_dir.trim_end_matches(['/', '\\']));
    let pack = pack::load(&toml_path)?;
    let (frame_name, vars) =
        initial_state(&pack, slot).ok_or_else(|| format!("设备包没有声明 initial.{slot}"))?;
    send_frame(&pack, &frame_name, &vars)?;

    let fr = pack
        .frames
        .get(&frame_name)
        .ok_or_else(|| format!("找不到 frames.{frame_name}"))?;
    for (pname, v) in &vars {
        if fr.params.contains_key(pname) {
            crate::state::set(&format!("{}:{}", pack.pack.id, pname), *v as i64);
        }
    }
    if let Some(s) = &fr.memorize {
        if fr.off {
            crate::state::set(&off_key(&pack.pack.id, s), 1);
        } else {
            crate::state::set(&off_key(&pack.pack.id, s), 0);
            mem_save(&pack.pack.id, s, &frame_name, &vars);
        }
    }
    Ok(())
}

// ================================================================ listen 能力

/// `poll` 模式：发一帧去问，解析出字段值（T88 心跳）。
pub fn poll_value(pack: &DevicePack, cap_name: &str) -> Result<i64, String> {
    let cap = pack
        .capabilities
        .get(cap_name)
        .ok_or_else(|| format!("没有能力 {cap_name}"))?;
    let channel_name = cap.channel.clone().ok_or("该能力没有 channel 声明")?;
    let chan = pack
        .channels
        .get(&channel_name)
        .ok_or_else(|| format!("找不到 channels.{channel_name}"))?;
    let flow_name = chan.flow.clone().ok_or("poll 通道缺少 flow 声明")?;
    let flow = pack
        .flows
        .get(&flow_name)
        .ok_or_else(|| format!("找不到 flows.{flow_name}"))?;
    let frame_name = flow
        .send
        .as_ref()
        .and_then(|s| s.as_table())
        .and_then(|t| t.get("frame"))
        .and_then(|v| v.as_str())
        .ok_or("poll flow 的 send 没有指定 frame")?;
    let fr = pack
        .frames
        .get(frame_name)
        .ok_or_else(|| format!("找不到 frames.{frame_name}"))?;

    let win = pack.transport_here()?;
    let frame_len = win.frame_len.unwrap_or(0);
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);
    let cs = cs_of(pack, &fr.checksum)?;
    let frame = wire::build_bytes(
        &format!("frames.{frame_name}"),
        &fr.bytes,
        &FrameParams {
            addr: None,
            payload: Vec::new(),
            vars: Default::default(),
        },
        body_len,
        report_id,
        cs.as_ref().map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
    )?;
    let spec = recv_spec(pack, &flow_name)?;
    let mut tx = HidTransport::open(pack)?;
    let resp = flow::exchange(&mut tx, &frame, &spec)?.ok_or("设备无应答")?;
    let field = cap.field.as_ref().ok_or("缺少 field 声明")?;
    flow::extract(&resp, field.offset, &field.r#type)
}

/// `push` 模式：挂着读设备主动推来的帧，直到进程退出（雷柏状态报告）。
pub fn listen_push(
    pack: &Arc<DevicePack>,
    cap_name: &str,
    sink: crate::listener::Values,
    key: String,
    generation: u64,
) -> Result<(), String> {
    let cap = pack
        .capabilities
        .get(cap_name)
        .ok_or_else(|| format!("没有能力 {cap_name}"))?;
    let channel_name = cap.channel.clone().ok_or("该能力没有 channel 声明")?;
    let chan = pack
        .channels
        .get(&channel_name)
        .ok_or_else(|| format!("找不到 channels.{channel_name}"))?;
    let field = cap.field.clone().ok_or("缺少 field 声明")?;
    let frame_len = chan.frame_len.unwrap_or(20);
    let _report_id = chan.report_id.map(|v| v as u8);
    let has_prefix = chan.api_prefix.is_some();

    let dev = crate::hid::open_channel(pack, chan)?;
    let mut buf = vec![0u8; frame_len + usize::from(has_prefix)];

    loop {
        match dev.read_timeout(&mut buf, 1000) {
            Ok(n) if n > 0 => {
                let mut data = buf[..n].to_vec();
                if has_prefix {
                    data.remove(0);
                }
                // 只有通道**显式声明**帧内含报告 ID 时才剥，见 pack.rs 的注释
                if chan.frame_includes_report_id && !data.is_empty() {
                    data.remove(0);
                }
                if std::env::var("CROSSHID_DEBUG").is_ok() {
                    eprintln!(
                        "[listen_push] 原始 {} 字节: {}",
                        buf.len().min(n),
                        buf[..n]
                            .iter()
                            .map(|b| format!("{b:02x}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    );
                }
                if let Ok(v) = flow::extract(&data, field.offset, &field.r#type) {
                    if let Ok(mut m) = sink.lock() {
                        m.insert(key.clone(), v);
                    }
                    crate::listener::mark_updated(generation, &key);
                }
            }
            _ => {} // 超时：设备空闲，继续等
        }
    }
}

// ================================================================ 单元测试
//
// 只测"设备不可读时怎么决定发哪一帧"这一层——真机读写由 verify / replay / 实机验证覆盖。

#[cfg(test)]
mod tests {
    use super::*;

    /// 假灯包：帧结构与 T88 灯光同形，但 id 不同，避免污染真实设备的状态槽。
    pub(crate) const PACK: &str = r#"
[pack]
id = "test.light"
name = "测试灯"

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

[frames.off]
bytes = "05 10 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 aa 55"
checksum = "body"
memorize = "light"
off = true

[frames.static]
bytes = "05 10 00 01 ff ff ff 00 00 00 00 00 {level} 03 00 00 00 aa 55"
checksum = "body"
memorize = "light"
params = { level = { type = "u8", range = { min = 1, max = 5 }, default = 3 } }

[frames.dyn]
bytes = "05 10 00 {effect} ff 00 00 00 00 00 00 01 {level} 03 00 00 00 aa 55"
checksum = "body"
memorize = "light"
params = { effect = { type = "u8", range = { min = 2, max = 20 } }, level = { type = "u8", range = { min = 1, max = 5 }, default = 3 } }

[initial.light]
frame = "static"
params = { level = 2 }

[capabilities.brightness]
kind = "write"
frame = "dyn"
param = "level"
fallback_frame = "static"

[capabilities.effect]
kind = "write"
frame = "dyn"
param = "effect"

[capabilities.on]
kind = "action"
restore = "light"
fallback_frame = "static"

[capabilities.off]
kind = "action"
frame = "off"

[flows.off]
send = { frame = "off" }
"#;

    type Mem = Vec<(&'static str, &'static str, Vec<(&'static str, u8)>)>;

    fn pack() -> DevicePack {
        toml::from_str(PACK).expect("测试包 TOML 应能解析")
    }

    fn memory(items: Mem) -> impl Fn(&str) -> Option<(String, BTreeMap<String, u8>)> {
        move |slot: &str| {
            items
                .iter()
                .find(|(s, _, _)| *s == slot)
                .map(|(_, f, vars)| {
                    (
                        f.to_string(),
                        vars.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
                    )
                })
        }
    }

    fn pick(
        cap_name: &str,
        mem: impl Fn(&str) -> Option<(String, BTreeMap<String, u8>)>,
    ) -> (String, BTreeMap<String, u8>) {
        let p = pack();
        let cap = p.capabilities.get(cap_name).expect("能力应存在");
        pick_frame_with(&p, cap, &mem).expect("应能选出帧")
    }

    /// 从未设过灯光就调亮度：用设备包声明的 initial（静态恒亮 + 亮度 2），
    /// 不能猜灯效编号（否则会变成"单点亮"）。
    #[test]
    fn brightness_without_memory_uses_initial() {
        let (frame, vars) = pick("brightness", memory(vec![]));
        assert_eq!(frame, "static");
        assert_eq!(vars.get("level"), Some(&2));
    }

    /// initial 只对"带该参数"的帧生效：灯效能力没有 initial 参数时回主帧。
    #[test]
    fn initial_ignored_when_it_lacks_param() {
        let (frame, _) = pick("effect", memory(vec![]));
        assert_eq!(frame, "dyn");
    }

    /// 有记忆时以记忆为准，initial 不覆盖。
    #[test]
    fn memory_wins_over_initial() {
        let (frame, vars) = pick(
            "brightness",
            memory(vec![("light", "static", vec![("level", 4)])]),
        );
        assert_eq!(frame, "static");
        assert_eq!(vars.get("level"), Some(&4));
    }

    /// 当前是静态恒亮，调亮度必须还发静态恒亮那一帧（只换亮度字节）。
    #[test]
    fn brightness_keeps_static_frame() {
        let (frame, vars) = pick(
            "brightness",
            memory(vec![("light", "static", vec![("level", 2)])]),
        );
        assert_eq!(frame, "static");
        assert_eq!(vars.get("level"), Some(&2));
    }

    /// 当前是动态灯效，调亮度必须保留灯效编号。
    #[test]
    fn brightness_keeps_dynamic_effect() {
        let (frame, vars) = pick(
            "brightness",
            memory(vec![("light", "dyn", vec![("effect", 7), ("level", 4)])]),
        );
        assert_eq!(frame, "dyn");
        assert_eq!(vars.get("effect"), Some(&7));
        assert_eq!(vars.get("level"), Some(&4));
    }

    /// 切换灯效：记忆里那一帧没有 effect 参数，就回到主帧（不能拿静态帧凑）。
    #[test]
    fn effect_switches_back_to_primary_frame() {
        let (frame, vars) = pick(
            "effect",
            memory(vec![("light", "static", vec![("level", 5)])]),
        );
        assert_eq!(frame, "dyn");
        assert!(vars.is_empty());
    }

    /// 整帧动作（关灯）必须用它自己的帧，不受记忆影响。
    #[test]
    fn plain_action_ignores_memory() {
        let (frame, _) = pick("off", memory(vec![("light", "dyn", vec![("effect", 7)])]));
        assert_eq!(frame, "off");
    }

    /// 开灯 = 重发记忆里的那一帧。
    #[test]
    fn restore_replays_remembered_frame() {
        let (frame, vars) = pick(
            "on",
            memory(vec![("light", "dyn", vec![("effect", 6), ("level", 2)])]),
        );
        assert_eq!(frame, "dyn");
        assert_eq!(vars.get("effect"), Some(&6));
    }

    /// 从没用过灯光就点开灯：用设备包声明的 initial。
    #[test]
    fn restore_without_memory_uses_initial() {
        let (frame, vars) = pick("on", memory(vec![]));
        assert_eq!(frame, "static");
        assert_eq!(vars.get("level"), Some(&2));
    }

    /// 参数优先级：调用方 > 状态槽记忆 > 上次同类参数 > 默认值。
    #[test]
    fn fill_vars_precedence() {
        let p = pack();
        let fr = p.frames.get("dyn").unwrap();
        let mut vars = BTreeMap::new();
        vars.insert("level".to_string(), 5u8);
        let remembered: BTreeMap<String, u8> =
            [("effect".to_string(), 7u8), ("level".to_string(), 2u8)]
                .into_iter()
                .collect();
        fill_vars(fr, &mut vars, &remembered, &|_, def| def);
        assert_eq!(vars.get("level"), Some(&5), "调用方显式值优先");
        assert_eq!(vars.get("effect"), Some(&7), "记忆补全缺失参数");
    }

    /// 什么都不知道时用声明默认值，没有 default 才用 range.min。
    #[test]
    fn fill_vars_uses_declared_default() {
        let p = pack();
        let fr = p.frames.get("dyn").unwrap();
        let mut vars = BTreeMap::new();
        fill_vars(fr, &mut vars, &BTreeMap::new(), &|_, def| def);
        assert_eq!(vars.get("level"), Some(&3), "level 声明了 default=3");
        assert_eq!(
            vars.get("effect"),
            Some(&2),
            "effect 没 default → range.min"
        );
    }

    /// 状态槽编解码：帧名 + 参数原样往返。
    #[test]
    fn memory_roundtrip() {
        let vars: BTreeMap<String, u8> = [("effect".to_string(), 7u8), ("level".to_string(), 2u8)]
            .into_iter()
            .collect();
        let raw = mem_encode("lighting", &vars);
        assert_eq!(raw, "lighting|effect=7|level=2");
        let (frame, back) = mem_decode(&raw).unwrap();
        assert_eq!(frame, "lighting");
        assert_eq!(back, vars);
        assert!(mem_decode("").is_none());
    }

    #[test]
    fn preview_action_builds_frame_without_opening_device() {
        let dir =
            std::env::temp_dir().join(format!("crosshid-preview-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("device.toml"), PACK).unwrap();
        let preview =
            preview_action(dir.to_str().unwrap(), "off", BTreeMap::new()).expect("preview");
        assert_eq!(preview.frame_name, "off");
        assert_eq!(preview.vars.len(), 0);
        assert!(
            preview.frame_hex.starts_with("05 10 00 00"),
            "{}",
            preview.frame_hex
        );
        assert_eq!(preview.frame_hex.split_whitespace().count(), 32);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capability_parses_optional_read_prefix_len() {
        let cap: pack::Capability =
            toml::from_str("kind = \"write\"\nread_prefix_len = 2\n").unwrap();
        assert_eq!(cap.read_prefix_len, Some(2));
        let default_cap: pack::Capability = toml::from_str("kind = \"write\"\n").unwrap();
        assert_eq!(default_cap.read_prefix_len, None);
    }

    #[test]
    fn payload_slicing_respects_declared_prefix_len() {
        let response = [0xAA, 0xBB, 0x11, 0x22, 0x33, 0x44];
        assert_eq!(
            payload_after_prefix(&response, 2, 4).unwrap(),
            vec![0x11, 0x22, 0x33, 0x44]
        );
        assert!(payload_after_prefix(&response, 4, 4).is_err());
    }
}

/// 布尔 → "开/关"（日志用）
fn on_off(v: bool) -> &'static str {
    if v {
        "开"
    } else {
        "关"
    }
}

// ================================================================ 备份回滚（restore）

/// 备份文件解析结果
#[derive(Debug, Clone, PartialEq)]
pub struct Backup {
    pub addr: u16,
    pub payload: Vec<u8>,
}

/// 解析 `backup-<pack>-<cap>.txt`。
///
/// 格式见 \`run_set\` 写备份处：
/// \`\`\`text
/// saved_at: ...
/// pack: rapoo.vt9pro
/// capability: dpi_gear
/// addr: 0x0888
/// payload_before: 90 01 20 03 ...
/// \`\`\`
pub fn parse_backup(text: &str) -> Result<Backup, String> {
    let mut addr: Option<u16> = None;
    let mut payload: Option<Vec<u8>> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("addr:") {
            let t = v.trim().trim_start_matches("0x").trim_start_matches("0X");
            addr =
                Some(u16::from_str_radix(t, 16).map_err(|_| format!("备份里的 addr 非法: {v}"))?);
        } else if let Some(v) = line.strip_prefix("payload_before:") {
            let mut bytes = Vec::new();
            for tok in v.split_whitespace() {
                let b =
                    u8::from_str_radix(tok, 16).map_err(|_| format!("备份载荷非法字节: {tok}"))?;
                bytes.push(b);
            }
            if bytes.is_empty() {
                return Err("备份载荷为空".into());
            }
            payload = Some(bytes);
        }
    }
    Ok(Backup {
        addr: addr.ok_or("备份缺少 addr 字段")?,
        payload: payload.ok_or("备份缺少 payload_before 字段")?,
    })
}

pub struct RestoreOptions {
    pub pack_dir: String,
    pub cap: String,
    pub yes: bool,
}

/// `crosshid restore`：把备份里的原始载荷写回设备（回滚）。
///
/// 与 \`set\` 的差别：不再是"读 → 改一个字节 → 写"，而是"写回当时的完整载荷"，
/// 所以不做 L3 差异校验；仍然走 L1（长度）/L2（校验和），并按 \`[safety]\`
/// 决定是否回读比对。
pub fn run_restore(opts: &RestoreOptions) -> i32 {
    let toml_path = format!(
        "{}/device.toml",
        opts.pack_dir.trim_end_matches(['/', '\\'])
    );
    let pack = match pack::load(&toml_path) {
        Ok(p) => p,
        Err(e) => {
            say!("✗ 设备包加载失败: {e}");
            return 1;
        }
    };
    let Some(cap) = pack.capabilities.get(&opts.cap) else {
        say!("✗ 没有能力 `{}`", opts.cap);
        return 1;
    };

    let dir = crate::settings::backup_dir();
    let path = dir.join(format!("backup-{}-{}.txt", pack.pack.id, opts.cap));
    let Ok(text) = std::fs::read_to_string(&path) else {
        say!("✗ 没有找到备份文件 {}", path.display());
        say!("  （写入设备时会自动生成；也可以手动放一个）");
        return 1;
    };
    let backup = match parse_backup(&text) {
        Ok(b) => b,
        Err(e) => {
            say!("✗ {e}");
            return 1;
        }
    };

    let Some(wire_write) = pack.wire.get("write") else {
        say!("✗ 设备包缺少 [wire.write]");
        return 1;
    };
    let Some(flow_write) = cap.flow_write.clone() else {
        say!("✗ 能力 {} 缺少 flow_write", opts.cap);
        return 1;
    };
    let Some(write_len) = cap.write_payload.as_ref().map(|p| p.len) else {
        say!("✗ 能力 {} 缺少 write_payload", opts.cap);
        return 1;
    };
    let read_prefix_len = cap.read_prefix_len.unwrap_or(4);
    if backup.payload.len() != write_len {
        say!(
            "✗ 备份载荷长度 {} 与能力声明 {} 不一致",
            backup.payload.len(),
            write_len
        );
        return 1;
    }

    let safety = safety_flags(&pack);
    let Ok(win) = pack.transport_here() else {
        say!("✗ 缺少当前系统的 transport");
        return 1;
    };
    let frame_len = win.frame_len.unwrap_or(0);
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);
    let cs_write = cs_of(&pack, &wire_write.checksum).unwrap_or(None);

    say!("回滚 {}  ←  {}", opts.cap, path.display());
    say!("    addr 0x{:04X}", backup.addr);
    say!("    载荷 {}", hex(&backup.payload));
    if safety.any_disabled() {
        say!(
            "⚠ [safety]：备份={} 回读={} 回滚={}",
            on_off(safety.backup),
            on_off(safety.verify),
            on_off(safety.rollback)
        );
    }
    if !opts.yes {
        say!("\n（未加 --yes，已停在写入前。）");
        return 0;
    }

    let frame = match wire::build(
        "wire.write(restore)",
        wire_write,
        &FrameParams {
            addr: Some(backup.addr),
            payload: backup.payload.clone(),
            vars: Default::default(),
        },
        body_len,
        report_id,
        cs_write
            .as_ref()
            .map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
    ) {
        Ok(f) => f,
        Err(e) => {
            say!("✗ 构造写帧失败: {e}");
            return 1;
        }
    };
    // L1 帧长由 wire::build 保证；L2 校验和再独立验一次
    if let Some((algo, span, target)) = cs_write {
        if let Err(e) = crate::guard::check_l2(&frame, &algo, &span, target) {
            say!("✗ {e}");
            return 1;
        }
    }

    let spec = match recv_spec(&pack, &flow_write) {
        Ok(s) => s,
        Err(e) => {
            say!("✗ {e}");
            return 1;
        }
    };
    let mut tx = match HidTransport::open(&pack) {
        Ok(t) => t,
        Err(e) => {
            say!("✗ {e}");
            return 1;
        }
    };
    match flow::exchange(&mut tx, &frame, &spec) {
        Ok(Some(r)) => say!("    写应答 {}", hex(&r)),
        Ok(None) => {
            say!("✗ 写入无应答");
            return 1;
        }
        Err(e) => {
            say!("✗ 写入失败: {e}");
            return 1;
        }
    }

    // 回读比对（可选）：直接把配置区整段与备份比
    if safety.verify && cap.field.is_some() {
        if let (Some(wire_read), Some(flow_read), Some(read_addr)) =
            (pack.wire.get("read"), cap.flow_read.clone(), cap.read_addr)
        {
            let read_len = cap.read_len.unwrap_or(write_len);
            let cs_read = cs_of(&pack, &wire_read.checksum).unwrap_or(None);
            if let Ok(read_frame) = wire::build(
                "wire.read(restore-verify)",
                wire_read,
                &FrameParams {
                    addr: Some(read_addr as u16),
                    payload: vec![0u8; read_len],
                    vars: Default::default(),
                },
                body_len,
                report_id,
                cs_read
                    .as_ref()
                    .map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
            ) {
                std::thread::sleep(std::time::Duration::from_millis(60));
                if let Ok(Some(resp)) = flow::exchange(
                    &mut tx,
                    &read_frame,
                    &recv_spec(&pack, &flow_read).unwrap_or(spec),
                ) {
                    if resp.len() >= read_prefix_len + backup.payload.len() {
                        let got = &resp[read_prefix_len..read_prefix_len + backup.payload.len()];
                        if got == backup.payload.as_slice() {
                            say!("    回读一致 ✓");
                        } else {
                            say!("✗ 回读与备份不一致: {}", hex(got));
                            return 1;
                        }
                    }
                }
            }
        }
    } else if !safety.verify {
        say!("    已跳过回读校验（[safety] verify_after_write = false）");
    }

    say!("\n✓ 已回滚到备份状态");
    0
}

#[cfg(test)]
mod backup_tests {
    use super::tests::PACK;
    use super::*;

    fn sample_backup() -> &'static str {
        "saved_at: 2026-10-28 10:00:00
pack: rapoo.vt9pro
capability: dpi_gear
addr: 0x0888
payload_before: 90 01 20 03 00
"
    }

    #[test]
    fn parse_backup_reads_addr_and_payload() {
        let b = parse_backup(sample_backup()).expect("应能解析");
        assert_eq!(b.addr, 0x0888);
        assert_eq!(b.payload, vec![0x90, 0x01, 0x20, 0x03, 0x00]);
    }

    #[test]
    fn parse_backup_rejects_missing_or_empty() {
        assert!(
            parse_backup(
                "addr: 0x0888
"
            )
            .is_err(),
            "缺 payload 应报错"
        );
        assert!(
            parse_backup(
                "payload_before: 90
"
            )
            .is_err(),
            "缺 addr 应报错"
        );
        assert!(
            parse_backup(
                "addr: 0x0888
payload_before: 
"
            )
            .is_err(),
            "空载荷应报错"
        );
        assert!(
            parse_backup(
                "addr: 0xZZ
payload_before: 90
"
            )
            .is_err(),
            "非法 addr 应报错"
        );
    }

    #[test]
    fn safety_defaults_to_all_on() {
        let p: DevicePack = toml::from_str(PACK).expect("测试包应能解析");
        let f = safety_flags(&p);
        assert!(f.backup && f.verify && f.rollback);
        assert!(!f.any_disabled());
    }

    #[test]
    fn safety_can_only_tighten() {
        let text = format!(
            "{PACK}
[safety]
backup_before_write = false
verify_after_write = false
rollback_on_mismatch = false
"
        );
        let p: DevicePack = toml::from_str(&text).expect("带 safety 的包应能解析");
        let f = safety_flags(&p);
        assert!(!f.backup && !f.verify && !f.rollback);
    }
}

// ================================================================ 表格型能力（table）
//
// 一段固定长度的配置区（item_len × count），按列解释。
// 典型场景：手柄按键映射、摇杆曲线、多套 profile。
// 容器只知道"每行多少字节、每列在哪、什么类型"，不知道列的业务含义。

fn col_width(c: &pack::Column) -> usize {
    c.len.max(1)
}

fn col_type(c: &pack::Column) -> &str {
    c.r#type.as_deref().unwrap_or("u8")
}

/// 把整段载荷解成一张表（行 → 列名 → 值）。
pub fn decode_table(t: &pack::TableSpec, blob: &[u8]) -> Vec<BTreeMap<String, i64>> {
    let mut rows = Vec::with_capacity(t.count);
    for row in 0..t.count {
        let mut m = BTreeMap::new();
        for (name, c) in &t.columns {
            let off = row * t.item_len + c.offset;
            if off + col_width(c) > blob.len() {
                continue;
            }
            let v = match col_type(c) {
                "u16le" => u16::from_le_bytes([blob[off], blob[off + 1]]) as i64,
                _ => blob[off] as i64,
            };
            m.insert(name.clone(), v);
        }
        rows.push(m);
    }
    rows
}

/// 把一行的若干列写进载荷，返回被改动的字节偏移（交给 L3 校验）。
pub fn apply_table_updates(
    t: &pack::TableSpec,
    blob: &mut [u8],
    row: usize,
    updates: &BTreeMap<String, i64>,
) -> Result<Vec<usize>, String> {
    if row >= t.count {
        return Err(format!("行号 {row} 越界（有效范围 0..{}）", t.count));
    }
    let mut allowed = Vec::new();
    for (name, value) in updates {
        let Some(c) = t.columns.get(name) else {
            let names: Vec<&str> = t.columns.keys().map(|s| s.as_str()).collect();
            return Err(format!("没有列 {name}（可选：{}）", names.join(", ")));
        };
        let off = row * t.item_len + c.offset;
        let width = col_width(c);
        if off + width > blob.len() {
            return Err(format!("列 {name} 的偏移超出配置区"));
        }
        match col_type(c) {
            "u16le" => {
                if *value < 0 || *value > 0xFFFF {
                    return Err(format!("{name} 超出 u16 范围: {value}"));
                }
                blob[off..off + 2].copy_from_slice(&(*value as u16).to_le_bytes());
            }
            _ => {
                if *value < 0 || *value > 0xFF {
                    return Err(format!("{name} 超出 u8 范围: {value}"));
                }
                blob[off] = *value as u8;
            }
        }
        allowed.extend(off..off + width);
    }
    allowed.sort_unstable();
    allowed.dedup();
    Ok(allowed)
}

/// 读一段 table 能力的配置区。
fn read_table_blob(
    pack_dir: &str,
    cap_name: &str,
) -> Result<(DevicePack, pack::TableSpec, Vec<u8>), String> {
    let toml_path = format!("{}/device.toml", pack_dir.trim_end_matches(['/', '\\']));
    let pack = pack::load(&toml_path)?;
    let cap = pack
        .capabilities
        .get(cap_name)
        .ok_or_else(|| format!("没有能力 {cap_name}"))?;
    let spec = cap
        .table
        .clone()
        .ok_or_else(|| format!("能力 {cap_name} 不是 table 类型"))?;
    let (Some(wire_read), Some(flow_read), Some(read_addr)) =
        (pack.wire.get("read"), cap.flow_read.clone(), cap.read_addr)
    else {
        return Err(format!(
            "能力 {cap_name} 缺少 wire.read / flow_read / read_addr"
        ));
    };
    let len = cap.read_len.unwrap_or_else(|| spec.bytes());
    let read_prefix_len = cap.read_prefix_len.unwrap_or(4);

    let win = pack.transport_here()?;
    let frame_len = win.frame_len.unwrap_or(0);
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);
    let cs = cs_of(&pack, &wire_read.checksum)?;
    let frame = wire::build(
        "wire.read(table)",
        wire_read,
        &FrameParams {
            addr: Some(read_addr as u16),
            payload: vec![0u8; len],
            vars: Default::default(),
        },
        body_len,
        report_id,
        cs.as_ref().map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
    )?;
    let spec_recv = recv_spec(&pack, &flow_read)?;
    let mut tx = HidTransport::open(&pack)?;
    let resp =
        flow::exchange(&mut tx, &frame, &spec_recv)?.ok_or_else(|| "读配置区无应答".to_string())?;
    let blob = payload_after_prefix(&resp, read_prefix_len, spec.bytes())?;
    Ok((pack, spec, blob))
}

/// 读一张表（CLI: crosshid table --pack … --cap …）。
pub fn table_read(pack_dir: &str, cap_name: &str) -> Result<Vec<BTreeMap<String, i64>>, String> {
    let (_pack, spec, blob) = read_table_blob(pack_dir, cap_name)?;
    Ok(decode_table(&spec, &blob))
}

/// 改一行里的若干列：读整表 → 只改目标字节（L3）→ 写回 → 回读整表比对。
pub fn table_set(
    pack_dir: &str,
    cap_name: &str,
    row: usize,
    updates: &BTreeMap<String, i64>,
) -> Result<(), String> {
    let (pack, spec, old_blob) = read_table_blob(pack_dir, cap_name)?;
    let cap = pack
        .capabilities
        .get(cap_name)
        .ok_or_else(|| format!("没有能力 {cap_name}"))?;
    let (Some(wire_write), Some(flow_write), Some(write_addr)) = (
        pack.wire.get("write"),
        cap.flow_write.clone(),
        cap.write_addr,
    ) else {
        return Err(format!(
            "能力 {cap_name} 缺少 wire.write / flow_write / write_addr"
        ));
    };
    let len = spec.bytes();
    let mut new_blob = old_blob.clone();
    let allowed = apply_table_updates(&spec, &mut new_blob, row, updates)?;

    // L0：地址与长度必须在设备包声明范围内（table 能力已纳入 L0 白名单）
    if let Err(e) = crate::guard::check_l0(&pack, write_addr as u16, len) {
        return Err(format!("L0 {e}"));
    }
    // L3：只允许改动目标行目标列覆盖的字节
    match crate::guard::check_l3(&old_blob, &new_blob, &allowed) {
        Ok(changed) => say!("    L3 差异校验通过：改动字节 {:?}", changed),
        Err(e) => return Err(format!("L3 {e}")),
    }

    let win = pack.transport_here()?;
    let frame_len = win.frame_len.unwrap_or(0);
    let body_len = frame_len.saturating_sub(usize::from(win.report_id.is_some()));
    let report_id = win.report_id.map(|v| v as u8);
    let cs = cs_of(&pack, &wire_write.checksum)?;
    let frame = wire::build(
        "wire.write(table)",
        wire_write,
        &FrameParams {
            addr: Some(write_addr as u16),
            payload: new_blob.clone(),
            vars: Default::default(),
        },
        body_len,
        report_id,
        cs.as_ref().map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
    )?;
    if let Err(e) = crate::guard::check_l1(&frame, frame_len) {
        return Err(format!("L1 {e}"));
    }
    if let Some((algo, span, target)) = cs_of(&pack, &wire_write.checksum).unwrap_or(None) {
        if let Err(e) = crate::guard::check_l2(&frame, &algo, &span, target) {
            return Err(format!("L2 {e}"));
        }
    }

    let spec_recv = recv_spec(&pack, &flow_write)?;
    let mut tx = HidTransport::open(&pack)?;
    match flow::exchange(&mut tx, &frame, &spec_recv)? {
        Some(_) => say!("    写应答已收到"),
        None => return Err("写入无应答".into()),
    }

    // 回读整表比对（[safety] verify_after_write）
    let safety = safety_flags(&pack);
    if safety.verify {
        std::thread::sleep(std::time::Duration::from_millis(60));
        let (_p, _s, got) = read_table_blob(pack_dir, cap_name)?;
        if got != new_blob {
            if safety.rollback {
                say!("    ✗ 回读不一致，尝试回滚…");
                if let Ok(rb) = wire::build(
                    "wire.write(table-rollback)",
                    wire_write,
                    &FrameParams {
                        addr: Some(write_addr as u16),
                        payload: old_blob,
                        vars: Default::default(),
                    },
                    body_len,
                    report_id,
                    cs.as_ref().map(|(a, s, t)| (a.as_str(), s.as_str(), *t)),
                ) {
                    let _ = flow::exchange(&mut tx, &rb, &spec_recv);
                }
                return Err("回读不一致，已回滚".into());
            }
            return Err("回读不一致".into());
        }
        say!("    回读整表一致 ✓");
    } else {
        say!("    已跳过回读校验（[safety] verify_after_write = false）");
    }
    Ok(())
}

#[cfg(test)]
mod table_decode_tests {
    use super::*;
    use crate::pack::{Column, TableSpec};

    fn spec() -> TableSpec {
        let mut cols = std::collections::BTreeMap::new();
        cols.insert(
            "key".to_string(),
            Column {
                offset: 0,
                len: 1,
                r#type: None,
                labels: Default::default(),
            },
        );
        cols.insert(
            "action".to_string(),
            Column {
                offset: 1,
                len: 2,
                r#type: Some("u16le".into()),
                labels: Default::default(),
            },
        );
        TableSpec {
            item_len: 4,
            count: 2,
            columns: cols,
        }
    }

    #[test]
    fn decode_rows() {
        let blob: Vec<u8> = (0..8).collect();
        let rows = decode_table(&spec(), &blob);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["key"], 0);
        assert_eq!(rows[0]["action"], 0x0201);
        assert_eq!(rows[1]["key"], 4);
        assert_eq!(rows[1]["action"], 0x0605);
    }

    #[test]
    fn apply_updates_only_touches_target_row() {
        let mut blob: Vec<u8> = (0..8).collect();
        let mut updates = std::collections::BTreeMap::new();
        updates.insert("key".to_string(), 0xAB_i64);
        updates.insert("action".to_string(), 0x1234_i64);
        let allowed = apply_table_updates(&spec(), &mut blob, 1, &updates).expect("应成功");
        assert_eq!(allowed, vec![4, 5, 6]);
        assert_eq!(blob[0..4], [0, 1, 2, 3], "第 0 行不能被改动");
        assert_eq!(blob[4], 0xAB);
        assert_eq!(u16::from_le_bytes([blob[5], blob[6]]), 0x1234);
        assert_eq!(blob[7], 7, "列之外的字节不能被动");
    }

    #[test]
    fn rejects_bad_row_column_and_value() {
        let mut blob = vec![0u8; 8];
        let mut u = std::collections::BTreeMap::new();
        assert!(
            apply_table_updates(&spec(), &mut blob, 2, &u).is_err(),
            "行越界"
        );

        u.insert("nope".to_string(), 1);
        let e = apply_table_updates(&spec(), &mut blob, 0, &u).unwrap_err();
        assert!(e.contains("没有列"), "未知列应报错: {e}");

        let mut u = std::collections::BTreeMap::new();
        u.insert("action".to_string(), 0x1_0000);
        assert!(
            apply_table_updates(&spec(), &mut blob, 0, &u).is_err(),
            "u16 越界"
        );

        let mut u = std::collections::BTreeMap::new();
        u.insert("key".to_string(), 256);
        assert!(
            apply_table_updates(&spec(), &mut blob, 0, &u).is_err(),
            "u8 越界"
        );
    }
}

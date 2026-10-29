//! `crosshid pcap` —— 抓包探查（逆向新设备用）。
//!
//! 这是 Python 时代 `analyze_pcap.py` 的替代品，定位区别很重要：
//!
//! * `verify` / `replay` 要求**已经有设备包**，验证"我写的描述对不对"
//! * `pcap` 不需要任何描述，回答"这台设备到底在说什么"
//!
//! 新设备的第一步永远是：抓包 → 看清厂商驱动发了什么 → 再写设备包。
//!
//! 实现上刻意**不假设任何帧长/报告 ID/传输类型**：未知设备这些都不知道，
//! 只能按 irp 把"发出"和"返回"配对后原样呈现。

use std::collections::HashMap;

use crate::capture;

fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

const TRANSFER: [&str; 4] = ["ISO", "INTERRUPT", "CONTROL", "BULK"];

pub struct Options {
    pub file: String,
    /// 只看指定 VID:PID（格式 24ae:14a9）
    pub filter: Option<(u16, u16)>,
    /// 最多打印多少个 irp
    pub limit: usize,
}

struct Ev {
    transfer: u8,
    endpoint: u8,
    out: Option<Vec<u8>>,
    inp: Option<Vec<u8>>,
}

pub fn run(opts: &Options) -> i32 {
    let records = match capture::read_usbpcap(&opts.file) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("✗ 读取失败: {e}");
            return 1;
        }
    };
    println!("抓包  {}  共 {} 条记录", opts.file, records.len());

    // ---------- 设备清单 ----------
    let descs = capture::descriptors(&records);
    println!("\n设备（从描述符恢复）:");
    if descs.is_empty() {
        println!("  （没抓到设备描述符，只按 bus/device 列出）");
        for (b, d) in capture::devices(&records) {
            println!("  bus={b} dev={d}");
        }
    } else {
        for ((bus, dev), (vid, pid)) in &descs {
            let mark = match opts.filter {
                Some((v, p)) if v == *vid && p == *pid => "  ← 目标",
                _ => "",
            };
            println!("  bus={bus} dev={dev}  {vid:04x}:{pid:04x}{mark}");
        }
    }

    // ---------- 选目标 ----------
    // 不指定 filter 时选"流量最大"的设备——抓包里通常混着集线器/键盘/鼠标，
    // 第一个设备往往是集线器，看它没意义。
    let mut counts: std::collections::BTreeMap<(u16, u16), usize> = Default::default();
    for r in &records {
        *counts.entry((r.bus, r.device)).or_insert(0) += 1;
    }
    let target = match opts.filter {
        Some((vid, pid)) => descs
            .iter()
            .find(|(_, (v, p))| *v == vid && *p == pid)
            .map(|(a, _)| *a),
        None => descs
            .iter()
            .map(|(a, _)| *a)
            .max_by_key(|a| counts.get(a).copied().unwrap_or(0)),
    };
    let Some((bus, dev)) = target else {
        println!("\n✗ 抓包里没有可分析的目标设备（可用 --filter vid:pid 指定）");
        return 1;
    };
    let vidpid = descs
        .iter()
        .find(|(a, _)| *a == (bus, dev))
        .map(|(_, v)| *v);
    match vidpid {
        Some((v, p)) => println!("\n分析目标  bus={bus} dev={dev}  {v:04x}:{p:04x}"),
        None => println!("\n分析目标  bus={bus} dev={dev}  （VID:PID 未知）"),
    }

    // ---------- 端点分布 ----------
    println!("\n端点分布:");
    let mut stat: std::collections::BTreeMap<(u8, u8), (usize, usize)> = Default::default();
    for r in &records {
        if r.bus != bus || r.device != dev {
            continue;
        }
        let e = stat.entry((r.transfer, r.endpoint)).or_insert((0, 0));
        if r.info & 1 == 0 {
            e.0 += 1;
        } else {
            e.1 += 1;
        }
    }
    for ((tr, ep), (out_n, in_n)) in &stat {
        let name = TRANSFER.get(*tr as usize).copied().unwrap_or("?");
        println!("  {name:<9} ep=0x{ep:02x}   发出 {out_n:>7} / 返回 {in_n:>7}");
    }

    // ---------- 按 irp 配对并打印 ----------
    let mut order: Vec<u64> = Vec::new();
    let mut evs: HashMap<u64, Ev> = HashMap::new();
    for r in &records {
        if r.bus != bus || r.device != dev || r.data.is_empty() {
            continue;
        }
        let e = evs.entry(r.irp).or_insert_with(|| {
            order.push(r.irp);
            Ev {
                transfer: r.transfer,
                endpoint: r.endpoint,
                out: None,
                inp: None,
            }
        });
        if r.info & 1 == 0 {
            e.out = Some(r.data.clone());
        } else {
            e.inp = Some(r.data.clone());
        }
    }

    println!("\n传输明细（按 irp 配对，「发出」含 SETUP）:");
    let mut shown = 0usize;
    for irp in &order {
        if shown >= opts.limit {
            break;
        }
        let Some(e) = evs.get(irp) else { continue };
        let name = TRANSFER.get(e.transfer as usize).copied().unwrap_or("?");
        let mut any = false;
        if let Some(out) = &e.out {
            // 控制传输的发出载荷 = 8 字节 SETUP + 数据
            if e.transfer == 2 && out.len() > 8 {
                println!(
                    "  {name:<9} ep=0x{:02x}  OUT  setup=[{}]  data={}",
                    e.endpoint,
                    hex(&out[..8]),
                    hex(&out[8..])
                );
            } else {
                println!("  {name:<9} ep=0x{:02x}  OUT  {}", e.endpoint, hex(out));
            }
            any = true;
        }
        if let Some(inp) = &e.inp {
            println!(
                "  {name:<9} ep=0x{:02x}  IN            {}",
                e.endpoint,
                hex(inp)
            );
            any = true;
        }
        if any {
            shown += 1;
        }
    }
    if order.len() > shown {
        println!(
            "  … 另有 {} 个 irp 未显示（--limit 调整）",
            order.len() - shown
        );
    }

    0
}

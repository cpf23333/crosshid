//! crosshid —— 跨品牌键鼠配置工具
//!
//! 设计原则：容器不含任何设备知识，协议全部由 devices/<id>/device.toml 描述。
//! 详见 docs/设备描述规范.md。

// 引擎在库 crate 里（`src/lib.rs`），这里只做 CLI 分发。
use crosshid::{build, checksum, device, guard, hid, pcap, replay, tray, verify, win_tray};
use std::collections::BTreeMap;
use std::process::ExitCode;

const USAGE: &str = "\
crosshid-cli —— 跨品牌键鼠配置工具

用法:
  crosshid-cli verify  --pack <设备包目录> [--fixture <抓包.pcap>]... [--strict]
  crosshid-cli replay  --pack <设备包目录> --fixture <抓包.pcap>
                   [--var k=v]... [--addr 0x0400] [--len 0x18] [--payload <hex>]
  crosshid-cli read    --pack <设备包目录> [--cap 能力名] [--addr 0x0400] [--len 0x18]
  crosshid-cli set     --pack <设备包目录> --cap <能力名> --value <值> [--yes]
  crosshid-cli guard-selftest
  crosshid-cli promote-icon
  crosshid-cli menu [--pack <目录>]...
  crosshid-cli pcap --file <抓包.pcap> [--filter 24ae:14a9] [--limit N]
  crosshid-cli build --src <设备库源码> --out <输出目录> [--with-fixtures]
  crosshid-cli action  --pack <设备包目录> --cap <能力名> [--var k=v]... [--print-frame]
  crosshid-cli tray [--pack <设备包目录>]...
  crosshid-cli settings [--show] [--data-dir <路径>] [--portable on|off] [--scan [目录]]
                    [--add-devices-dir <路径>] [--remove-devices-dir <路径>]
  crosshid-cli reset --pack <设备包目录> --slot <状态槽>
  crosshid-cli forget --pack <设备包目录>
  crosshid-cli restore --pack <设备包目录> --cap <能力名> [--yes]
  crosshid-cli lock --check [--devices <设备包目录>]
  crosshid-cli table --pack <设备包目录> --cap <能力名>
                 [--row <行号> --set <列>=<值>... --yes]
  crosshid-cli hidscan [--page 0xFF00] [--bus usb|bluetooth]
  crosshid-cli algos

子命令:
  verify    校验设备包（schema / 帧匹配 / 校验和 / 覆盖率）——离线静态检查
  replay    用抓包回放，跑设备包的流程——验证引擎行为与官方驱动一致
  settings  查看/修改数据目录（设备包、状态、备份都在它下面）
  reset     把设备包的初始状态（[initial.<slot>]）发给设备——用户显式重置
  forget    清除该设备包在 state.toml 中的全部记忆（仅容器状态，不改设备）
  restore   把 <数据目录>/backup 里的备份载荷写回设备（回滚）
  lock      校验 devices.lock 与实际设备包是否一致（可复现构建）
  table     读/改表格型能力（按键映射、曲线、profile 等）
  algos     列出内置校验和算法

数据目录:
  默认 %APPDATA%\\crosshid，可用 settings 子命令或环境变量 CROSSHID_DATA_DIR 覆盖。
  设备包放在 <数据目录>\\devices\\ 下（安装包不携带设备包）。
";

/// 自动发现设备包：优先 `devices/`，其次 `../devices/`。
///
/// 容器不认识具体设备，所以这里只按目录结构扫描。
fn discover_packs() -> Vec<String> {
    crosshid::pack::discover_dirs()
}

/// 启动托盘。这是**双击启动时的默认行为**。
///
/// 双击运行时没有控制台（release 构建是 windows 子系统），
/// 所以出错不能只 `eprintln`，必须落盘。
fn launch_tray(pack_dirs: Vec<String>, from_double_click: bool) -> ExitCode {
    let dirs = if pack_dirs.is_empty() {
        discover_packs()
    } else {
        pack_dirs
    };
    if dirs.is_empty() {
        let here = crosshid::settings::devices_dir();
        let msg = format!(
            "没有找到任何设备包。设备包目录: {}（把设备包放进去，或用 `crosshid-cli settings --data-dir <路径>` 改数据目录）",
            here.display()
        );
        if from_double_click {
            write_error_log(&msg);
        } else {
            eprintln!("{msg}");
        }
        return ExitCode::from(2);
    }
    match tray::run(tray::TrayOptions { pack_dirs: dirs }) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if from_double_click {
                write_error_log(&format!("托盘启动失败: {e}"));
            } else {
                eprintln!("托盘启动失败: {e}");
            }
            ExitCode::from(1)
        }
    }
}

/// 无控制台时的错误落盘（双击启动用）
fn write_error_log(msg: &str) {
    let path = std::env::temp_dir().join("crosshid-error.txt");
    let _ = std::fs::write(&path, format!("{msg}\n"));
    // 有控制台时也打一份，方便从终端启动时排查
    eprintln!("{msg}（已写入 {}）", path.display());
}

fn parse_num(s: &str) -> Option<u32> {
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(h, 16).ok()
    } else {
        s.parse().ok()
    }
}

fn parse_hex_bytes(s: &str) -> Option<Vec<u8>> {
    let cleaned: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if !cleaned.len().is_multiple_of(2) {
        return None;
    }
    (0..cleaned.len() / 2)
        .map(|i| u8::from_str_radix(&cleaned[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

/// `crosshid settings`：查看/修改数据目录（设备包、状态、备份都在它下面）。
fn run_settings(args: &[String]) -> ExitCode {
    use crosshid::settings;

    let mut show = args.is_empty();
    let mut new_data: Option<String> = None;
    let mut new_portable: Option<bool> = None;
    // Some(None) = 扫描当前数据目录；Some(Some(path)) = 扫描指定目录
    let mut do_scan: Option<Option<String>> = None;
    let mut add_dir: Option<String> = None;
    let mut remove_dir: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--show" => {
                show = true;
                i += 1;
            }
            "--data-dir" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("--data-dir 需要一个路径");
                    return ExitCode::from(2);
                };
                new_data = Some(v.clone());
                i += 2;
            }
            "--scan" => {
                // 只读：看看这个目录里有哪些设备包
                let next = args.get(i + 1).filter(|v| !v.starts_with('-')).cloned();
                i += if next.is_some() { 2 } else { 1 };
                do_scan = Some(next);
            }
            "--add-devices-dir" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("--add-devices-dir 需要一个路径");
                    return ExitCode::from(2);
                };
                add_dir = Some(v.clone());
                i += 2;
            }
            "--remove-devices-dir" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("--remove-devices-dir 需要一个路径");
                    return ExitCode::from(2);
                };
                remove_dir = Some(v.clone());
                i += 2;
            }
            "--portable" => {
                match args.get(i + 1).map(|s| s.as_str()) {
                    Some("on") | Some("true") | Some("1") => new_portable = Some(true),
                    Some("off") | Some("false") | Some("0") => new_portable = Some(false),
                    _ => {
                        eprintln!("--portable 需要 on 或 off");
                        return ExitCode::from(2);
                    }
                }
                i += 2;
            }
            other => {
                eprintln!("未知参数: {other}");
                return ExitCode::from(2);
            }
        }
    }

    if new_data.is_some() || new_portable.is_some() {
        let mut s = settings::load();
        if let Some(d) = new_data {
            s.data_dir = Some(d);
        }
        if let Some(p) = new_portable {
            s.portable = p;
        }
        if let Err(e) = settings::save(&s) {
            eprintln!("✗ {e}");
            return ExitCode::from(1);
        }
        println!("已写入 {}", settings::settings_path().display());
    }

    if add_dir.is_some() || remove_dir.is_some() {
        let mut st = settings::load();
        if let Some(d) = &add_dir {
            let d = d.trim().to_string();
            if !st.extra_devices_dirs.iter().any(|x| x == &d) {
                st.extra_devices_dirs.push(d);
            }
        }
        if let Some(d) = &remove_dir {
            st.extra_devices_dirs.retain(|x| x != d.trim());
        }
        if let Err(e) = settings::save(&st) {
            eprintln!("✗ {e}");
            return ExitCode::from(1);
        }
        println!("已更新额外设备包目录（{} 个）", st.extra_devices_dirs.len());
    }

    if show {
        let sp = settings::settings_path();
        let exists = if sp.is_file() {
            "存在"
        } else {
            "不存在，使用默认值"
        };
        println!("配置文件  {}  （{exists}）", sp.display());
        println!(
            "数据目录  {}  ← {}",
            settings::data_dir().display(),
            settings::data_dir_source()
        );
        println!(
            "设备包    {}  （{} 个）",
            settings::devices_dir().display(),
            settings::pack_count()
        );
        println!("备份目录  {}", settings::backup_dir().display());
        println!("状态文件  {}", settings::state_path().display());
        let extras = settings::extra_devices_dirs();
        if extras.is_empty() {
            println!("额外目录  （无）");
        } else {
            for e in &extras {
                println!("额外目录  {}/devices", e.display());
            }
        }
        if settings::pack_count() == 0 {
            println!(
                "\n提示：把设备包放到上面「设备包」目录下（每个设备一个子目录，含 device.toml）。"
            );
        }
    }
    if let Some(target) = do_scan {
        let dir = target.unwrap_or_else(|| settings::data_dir().to_string_lossy().to_string());
        let r = crosshid::pack::scan_data_dir(&dir);
        println!(
            "
扫描  {}",
            r.data_dir
        );
        println!("  设备包目录  {}", r.devices_dir);
        if let Some(e) = &r.error {
            println!("  ⚠ {e}");
        }
        for p in &r.packs {
            match &p.error {
                Some(e) => println!(
                    "  ✗ {}  {e}",
                    if p.id.is_empty() {
                        "(无法解析)"
                    } else {
                        p.id.as_str()
                    }
                ),
                None => println!(
                    "  ✓ {}  {}  v{}  {}  平台: {}  {}",
                    p.name,
                    p.id,
                    p.version,
                    if p.readable {
                        "可回读"
                    } else {
                        "只写（显示上次设置）"
                    },
                    p.platforms.join(","),
                    if p.supported_here {
                        "当前系统支持"
                    } else {
                        "当前系统不支持"
                    }
                ),
            }
        }
        println!(
            "  state.toml  {}",
            if r.state_file {
                "已存在（沿用）"
            } else {
                "不存在"
            }
        );
    }

    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // 双击启动（没有参数）→ 直接拉起托盘，这是主入口。
    // 打印 usage 然后退出是错的：用户看到的是黑框一闪而过。
    if args.is_empty() {
        // 双击这个 exe 会看到一个控制台窗口——它是**命令行工具**，不是给普通用户双击的。
        // 图形界面/托盘请用 crosshid-gui.exe（或安装包快捷方式）。
        print!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    // 这里是**控制台**程序：标准输出天然可用，PowerShell/CI 会等待并捕获。
    // 托盘/图形界面在 crosshid-gui.exe（Tauri，GUI 子系统，双击无黑框）。

    match args[0].as_str() {
        "verify" => {
            let mut pack_dir = None;
            let mut fixtures: Vec<String> = Vec::new();
            let mut strict = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--strict" => {
                        strict = true;
                        i += 1;
                    }
                    "--pack" => {
                        pack_dir = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--fixture" => {
                        if let Some(v) = args.get(i + 1) {
                            fixtures.push(v.clone());
                        }
                        i += 2;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let Some(pack_dir) = pack_dir else {
                eprintln!("缺少 --pack <设备包目录>");
                return ExitCode::from(2);
            };
            ExitCode::from(verify::run(&verify::Options {
                pack_dir,
                fixtures,
                strict,
            }) as u8)
        }

        "replay" => {
            let mut pack_dir = None;
            let mut fixtures: Vec<String> = Vec::new();
            let mut vars: BTreeMap<String, u8> = BTreeMap::new();
            let mut addr: Option<u16> = None;
            let mut len: Option<usize> = None;
            let mut payload: Option<Vec<u8>> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--pack" => {
                        pack_dir = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--fixture" => {
                        if let Some(v) = args.get(i + 1) {
                            fixtures.push(v.clone());
                        }
                        i += 2;
                    }
                    "--var" => {
                        if let Some(kv) = args.get(i + 1) {
                            if let Some((k, v)) = kv.split_once('=') {
                                match parse_num(v) {
                                    Some(n) => {
                                        vars.insert(k.to_string(), n as u8);
                                    }
                                    None => {
                                        eprintln!("--var 值非法: {kv}");
                                        return ExitCode::from(2);
                                    }
                                }
                            }
                        }
                        i += 2;
                    }
                    "--addr" => {
                        addr = args.get(i + 1).and_then(|s| parse_num(s)).map(|v| v as u16);
                        i += 2;
                    }
                    "--len" => {
                        len = args
                            .get(i + 1)
                            .and_then(|s| parse_num(s))
                            .map(|v| v as usize);
                        i += 2;
                    }
                    "--payload" => {
                        payload = args.get(i + 1).and_then(|s| parse_hex_bytes(s));
                        i += 2;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let Some(pack_dir) = pack_dir else {
                eprintln!("replay 需要 --pack");
                return ExitCode::from(2);
            };
            if fixtures.is_empty() {
                eprintln!("replay 至少需要一个 --fixture");
                return ExitCode::from(2);
            }
            let code = replay::run(&replay::Options {
                pack_dir,
                fixtures,
                vars,
                addr,
                len,
                payload,
            });
            ExitCode::from(code as u8)
        }

        "read" => {
            let mut pack_dir = None;
            let mut cap = None;
            let mut addr = None;
            let mut len = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--pack" => {
                        pack_dir = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--cap" => {
                        cap = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--addr" => {
                        addr = args.get(i + 1).and_then(|s| parse_num(s)).map(|v| v as u16);
                        i += 2;
                    }
                    "--len" => {
                        len = args
                            .get(i + 1)
                            .and_then(|s| parse_num(s))
                            .map(|v| v as usize);
                        i += 2;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let Some(pack_dir) = pack_dir else {
                eprintln!("read 需要 --pack");
                return ExitCode::from(2);
            };
            let code = device::run_read(&device::ReadOptions {
                pack_dir,
                cap,
                addr,
                len,
            });
            ExitCode::from(code as u8)
        }

        "set" => {
            let mut pack_dir = None;
            let mut cap = None;
            let mut value = None;
            let mut yes = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--pack" => {
                        pack_dir = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--cap" => {
                        cap = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--value" => {
                        value = args.get(i + 1).and_then(|s| s.parse::<i64>().ok());
                        i += 2;
                    }
                    "--yes" => {
                        yes = true;
                        i += 1;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let (Some(pack_dir), Some(cap), Some(value)) = (pack_dir, cap, value) else {
                eprintln!("set 需要 --pack / --cap / --value");
                return ExitCode::from(2);
            };
            let code = device::run_set(&device::SetOptions {
                pack_dir,
                cap,
                value,
                yes,
            });
            ExitCode::from(code as u8)
        }

        "action" => {
            let mut pack_dir = None;
            let mut cap = None;
            let mut vars: BTreeMap<String, u8> = BTreeMap::new();
            let mut print_frame = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--pack" => {
                        pack_dir = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--cap" => {
                        cap = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--var" => {
                        if let Some(kv) = args.get(i + 1) {
                            if let Some((k, v)) = kv.split_once('=') {
                                if let Some(n) = parse_num(v) {
                                    vars.insert(k.to_string(), n as u8);
                                }
                            }
                        }
                        i += 2;
                    }
                    "--print-frame" => {
                        print_frame = true;
                        i += 1;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let (Some(pack_dir), Some(cap)) = (pack_dir, cap) else {
                eprintln!("action 需要 --pack 和 --cap");
                return ExitCode::from(2);
            };
            if print_frame {
                match device::preview_action(&pack_dir, &cap, vars) {
                    Ok(p) => {
                        println!("设备  {} ({})", p.pack_name, p.pack_id);
                        println!("能力  {}", p.cap);
                        println!("帧    {}  flow={}", p.frame_name, p.flow_name);
                        if !p.vars.is_empty() {
                            let vs = p
                                .vars
                                .iter()
                                .map(|(k, v)| format!("{k}={v}"))
                                .collect::<Vec<_>>()
                                .join(" ");
                            println!("参数  {vs}");
                        }
                        println!("字节  {}", p.frame_hex);
                        println!("\n（--print-frame：未打开/写入设备，未修改 state.toml）");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("✗ 构造预览帧失败: {e}");
                        ExitCode::from(1)
                    }
                }
            } else {
                match device::run_action(&pack_dir, &cap, vars) {
                    Ok(()) => {
                        println!("✓ {cap} 执行成功");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("✗ {cap}: {e}");
                        ExitCode::from(1)
                    }
                }
            }
        }

        "tray" => {
            // 设备包目录可重复指定；容器不认识具体设备
            let mut pack_dirs: Vec<String> = Vec::new();
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--pack" => {
                        if let Some(v) = args.get(i + 1) {
                            pack_dirs.push(v.clone());
                        }
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            launch_tray(pack_dirs, false)
        }

        "pcap" => {
            let mut file = None;
            let mut filter = None;
            let mut limit = 40usize;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--file" => {
                        file = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--filter" => {
                        if let Some(s) = args.get(i + 1) {
                            if let Some((v, p)) = s.split_once(':') {
                                let vv = u16::from_str_radix(v, 16).ok();
                                let pp = u16::from_str_radix(p, 16).ok();
                                if let (Some(vv), Some(pp)) = (vv, pp) {
                                    filter = Some((vv, pp));
                                }
                            }
                        }
                        i += 2;
                    }
                    "--limit" => {
                        limit = args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(40);
                        i += 2;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let Some(file) = file else {
                eprintln!("pcap 需要 --file <抓包.pcap>");
                return ExitCode::from(2);
            };
            ExitCode::from(pcap::run(&pcap::Options {
                file,
                filter,
                limit,
            }) as u8)
        }

        "build" => {
            let mut src = None;
            let mut out = None;
            let mut with_fixtures = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--src" => {
                        src = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--out" => {
                        out = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--with-fixtures" => {
                        with_fixtures = true;
                        i += 1;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let (Some(src), Some(out)) = (src, out) else {
                eprintln!("build 需要 --src 和 --out");
                return ExitCode::from(2);
            };
            ExitCode::from(build::run(&build::Options {
                src,
                out,
                with_fixtures,
            }) as u8)
        }

        "menu" => {
            // 无头查看托盘菜单结构（不启动图形界面），用于校验生成逻辑
            let mut pack_dirs: Vec<String> = Vec::new();
            let mut i = 1;
            while i < args.len() {
                if args[i] == "--pack" {
                    if let Some(v) = args.get(i + 1) {
                        pack_dirs.push(v.clone());
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
            let dirs = if pack_dirs.is_empty() {
                discover_packs()
            } else {
                pack_dirs
            };
            match tray::dump_menu(&dirs) {
                Ok(text) => {
                    print!("{text}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::from(1)
                }
            }
        }

        "promote-icon" => {
            // 等价于托盘菜单里的"固定到任务栏"
            let ok = win_tray::promote_current_exe();
            if ok {
                println!("✓ 已固定到任务栏（重新启动程序后生效）");
                ExitCode::SUCCESS
            } else {
                eprintln!("✗ 未找到本程序的托盘登记项（先启动一次托盘再试）");
                ExitCode::from(1)
            }
        }

        "guard-selftest" => {
            println!("写闸门回归测试:");
            ExitCode::from(guard::selftest() as u8)
        }

        "hidscan" => {
            let mut page = None;
            let mut bus: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                if args[i] == "--page" {
                    page = args.get(i + 1).and_then(|s| parse_num(s)).map(|v| v as u16);
                    i += 2;
                } else if args[i] == "--bus" {
                    bus = args.get(i + 1).cloned();
                    i += 2;
                } else {
                    i += 1;
                }
            }
            match hid::scan(page, bus.as_deref()) {
                Ok(list) => {
                    println!("HID 设备 {} 个:", list.len());
                    for l in list {
                        println!("  {l}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::from(1)
                }
            }
        }

        "algos" => {
            println!("内置校验和算法:");
            for a in checksum::ALGOS {
                println!("  {a}");
            }
            ExitCode::SUCCESS
        }
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        "lock" => {
            let mut check = false;
            let mut devices: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--check" => {
                        check = true;
                        i += 1;
                    }
                    "--devices" => {
                        devices = args.get(i + 1).cloned();
                        i += 2;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            if !check {
                eprintln!("用法: crosshid-cli lock --check [--devices <设备包目录>]");
                return ExitCode::from(2);
            }
            let dir = devices.unwrap_or_else(|| {
                crosshid::settings::devices_dir()
                    .to_string_lossy()
                    .to_string()
            });
            match build::check_lock(std::path::Path::new(&dir)) {
                Ok(problems) if problems.is_empty() => {
                    println!("✓ devices.lock 与设备包一致（{dir}）");
                    ExitCode::SUCCESS
                }
                Ok(problems) => {
                    println!("✗ 发现 {} 处不一致:", problems.len());
                    for p in problems {
                        println!("    {p}");
                    }
                    ExitCode::from(1)
                }
                Err(e) => {
                    eprintln!("✗ {e}");
                    ExitCode::from(1)
                }
            }
        }

        "table" => {
            let mut pack_dir = None;
            let mut cap = None;
            let mut row: Option<usize> = None;
            let mut updates: BTreeMap<String, i64> = BTreeMap::new();
            let mut yes = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--pack" => {
                        pack_dir = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--cap" => {
                        cap = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--row" => {
                        row = args.get(i + 1).and_then(|v| v.parse::<usize>().ok());
                        i += 2;
                    }
                    "--set" => {
                        if let Some(kv) = args.get(i + 1) {
                            if let Some((k, v)) = kv.split_once('=') {
                                match v.parse::<i64>() {
                                    Ok(n) => {
                                        updates.insert(k.to_string(), n);
                                    }
                                    Err(_) => {
                                        eprintln!("--set 值非法: {kv}");
                                        return ExitCode::from(2);
                                    }
                                }
                            } else {
                                eprintln!("--set 需要 列=值: {kv}");
                                return ExitCode::from(2);
                            }
                        }
                        i += 2;
                    }
                    "--yes" => {
                        yes = true;
                        i += 1;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let (Some(pack_dir), Some(cap)) = (pack_dir, cap) else {
                eprintln!("用法: crosshid-cli table --pack <目录> --cap <能力名> [--row N --set 列=值... --yes]");
                return ExitCode::from(2);
            };
            if row.is_some() || !updates.is_empty() {
                let Some(row) = row else {
                    eprintln!("写表格需要 --row <行号>");
                    return ExitCode::from(2);
                };
                if !yes {
                    eprintln!("写操作需要 --yes 确认");
                    return ExitCode::from(2);
                }
                match device::table_set(&pack_dir, &cap, row, &updates) {
                    Ok(()) => {
                        println!("✓ 表格 {cap} 第 {row} 行已更新");
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("✗ {e}");
                        ExitCode::from(1)
                    }
                }
            } else {
                match device::table_read(&pack_dir, &cap) {
                    Ok(rows) => {
                        println!("表格 {cap}：{} 行", rows.len());
                        for (idx, r) in rows.iter().enumerate() {
                            let kv: Vec<String> =
                                r.iter().map(|(k, v)| format!("{k}={v}")).collect();
                            println!("  [{idx}] {}", kv.join("  "));
                        }
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("✗ {e}");
                        ExitCode::from(1)
                    }
                }
            }
        }

        "restore" => {
            let mut pack_dir = None;
            let mut cap = None;
            let mut yes = false;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--pack" => {
                        pack_dir = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--cap" => {
                        cap = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--yes" => {
                        yes = true;
                        i += 1;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let (Some(pack_dir), Some(cap)) = (pack_dir, cap) else {
                eprintln!("用法: crosshid-cli restore --pack <设备包目录> --cap <能力名> [--yes]");
                return ExitCode::from(2);
            };
            ExitCode::from(
                device::run_restore(&device::RestoreOptions { pack_dir, cap, yes }) as u8,
            )
        }

        "reset" => {
            let mut pack_dir = None;
            let mut slot = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--pack" => {
                        pack_dir = args.get(i + 1).cloned();
                        i += 2;
                    }
                    "--slot" => {
                        slot = args.get(i + 1).cloned();
                        i += 2;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let (Some(pack_dir), Some(slot)) = (pack_dir, slot) else {
                eprintln!("用法: crosshid-cli reset --pack <设备包目录> --slot <状态槽>");
                return ExitCode::from(2);
            };
            match device::apply_initial(&pack_dir, &slot) {
                Ok(()) => {
                    println!("✓ 已恢复 initial.{slot}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("✗ {e}");
                    ExitCode::from(1)
                }
            }
        }

        "forget" => {
            let mut pack_dir = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--pack" => {
                        pack_dir = args.get(i + 1).cloned();
                        i += 2;
                    }
                    other => {
                        eprintln!("未知参数: {other}");
                        return ExitCode::from(2);
                    }
                }
            }
            let Some(pack_dir) = pack_dir else {
                eprintln!("用法: crosshid-cli forget --pack <设备包目录>");
                return ExitCode::from(2);
            };
            let toml_path = format!("{}/device.toml", pack_dir.trim_end_matches(['/', '\\']));
            let pack = match crosshid::pack::load(&toml_path) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("✗ 设备包加载失败: {e}");
                    return ExitCode::from(1);
                }
            };
            match crosshid::state::forget_pack(&pack.pack.id) {
                Ok(n) => {
                    println!(
                        "✓ 已清除 {} 的 {} 项状态记忆（仅容器 state.toml；不修改设备）",
                        pack.pack.id, n
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("✗ {e}");
                    ExitCode::from(1)
                }
            }
        }

        "settings" => run_settings(&args[1..]),

        other => {
            eprintln!("未知子命令: {other}\n");
            print!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

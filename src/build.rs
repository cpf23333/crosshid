//! `crosshid build` —— 把「设备库源码」编译成「容器运行时用的 devices 目录」。
//!
//! ## 为什么要分两套目录
//!
//! 设备库是**独立仓库**，里面会越来越多：每个设备的协议描述、界面源码、
//! 抓包夹具、文档。而运行时只需要其中一小部分。
//!
//! 源码仓库（devices-repo）           运行时（build 产物）
//! ─────────────────────────          ──────────────────
//! rapoo.vt9pro/device.toml      →    rapoo.vt9pro/device.toml
//! rapoo.vt9pro/ui/              →    rapoo.vt9pro/ui/（若存在）
//! rapoo.vt9pro/fixtures/*.pcap  →    ✗ 默认不带（几 MB 的抓包，运行时用不到）
//!
//! ## 构建时做校验
//!
//! 每个设备包都会过一遍 `pack::validate`，**任何一个包不合法就让构建失败**。
//! 这样设备库的 CI 可以只用容器这一个二进制，不需要额外脚本。

use std::path::{Path, PathBuf};

use crate::pack;

pub struct Options {
    /// 设备库源码目录（每个子目录一个设备包）
    pub src: String,
    /// 输出目录
    pub out: String,
    /// 是否把 fixtures/ 一起带过去（开发时可能需要）
    pub with_fixtures: bool,
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("创建 {}: {e}", to.display()))?;
    let rd = std::fs::read_dir(from).map_err(|e| format!("读取 {}: {e}", from.display()))?;
    for entry in rd.flatten() {
        let p = entry.path();
        let dst = to.join(entry.file_name());
        if p.is_dir() {
            copy_dir(&p, &dst)?;
        } else if std::fs::copy(&p, &dst).is_err() {
            // 单个文件失败不致命（例如被占用），但要说出来
            eprintln!("  ! 复制失败: {}", p.display());
        }
    }
    Ok(())
}

pub fn run(opts: &Options) -> i32 {
    let src = PathBuf::from(&opts.src);
    let out = PathBuf::from(&opts.out);
    if !src.is_dir() {
        eprintln!("✗ 源码目录不存在: {}", src.display());
        return 1;
    }

    println!("设备库源码  {}", src.display());
    println!("输出目录    {}", out.display());

    let rd = match std::fs::read_dir(&src) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("✗ 读取失败: {e}");
            return 1;
        }
    };

    let mut dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("device.toml").is_file())
        .collect();
    dirs.sort();

    if dirs.is_empty() {
        eprintln!("✗ {} 下没有找到任何含 device.toml 的子目录", src.display());
        return 1;
    }
    if out.exists() {
        // 只清理我们自己生成的内容：避免误删用户放在这里的其它文件
        for id in &dirs {
            if let Some(name) = id.file_name() {
                let stale = out.join(name);
                if stale.exists() {
                    let _ = std::fs::remove_dir_all(&stale);
                }
            }
        }
    }

    println!("\n构建:");
    let mut failed = 0usize;
    let mut built = 0usize;

    for dir in &dirs {
        let name = dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let toml = dir.join("device.toml");
        let pack = match pack::load(&toml.to_string_lossy()) {
            Ok(p) => p,
            Err(e) => {
                println!("  ✗ {name:<20} 解析失败: {e}");
                failed += 1;
                continue;
            }
        };
        let errs = pack::validate(&pack);
        if !errs.is_empty() {
            println!("  ✗ {name:<20} schema 校验失败:");
            for e in &errs {
                println!("        - {e}");
            }
            failed += 1;
            continue;
        }

        let dest = out.join(&name);
        if let Err(e) = std::fs::create_dir_all(&dest) {
            println!("  ✗ {name:<20} 创建目录失败: {e}");
            failed += 1;
            continue;
        }
        if let Err(e) = std::fs::copy(&toml, dest.join("device.toml")) {
            println!("  ✗ {name:<20} 复制 device.toml 失败: {e}");
            failed += 1;
            continue;
        }

        let mut extras = Vec::new();
        let ui = dir.join("ui");
        if ui.is_dir() {
            match copy_dir(&ui, &dest.join("ui")) {
                Ok(()) => extras.push("ui"),
                Err(e) => println!("  ! {name}: ui 复制失败 {e}"),
            }
        }
        let fixtures = dir.join("fixtures");
        if opts.with_fixtures && fixtures.is_dir() {
            match copy_dir(&fixtures, &dest.join("fixtures")) {
                Ok(()) => extras.push("fixtures"),
                Err(e) => println!("  ! {name}: fixtures 复制失败 {e}"),
            }
        }

        println!(
            "  ✓ {name:<20} {} v{}  {}{}",
            pack.pack.name,
            pack.pack.version.clone().unwrap_or_else(|| "?".into()),
            if extras.is_empty() {
                String::new()
            } else {
                format!("附带: {}", extras.join(", "))
            },
            ""
        );
        built += 1;
    }

    println!("\n构建完成: {built} 成功, {failed} 失败");
    if failed > 0 {
        1
    } else {
        0
    }
}

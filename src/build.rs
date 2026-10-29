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

/// FNV-1a 64 位（只用于"同一份 device.toml 是否变了"，不是安全哈希）
fn hash64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// 设备库源码的 git HEAD（不是 git 仓库/没装 git 时返回 None）
fn git_head(repo: &Path) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() || s.contains(' ') {
        None
    } else {
        Some(s)
    }
}

/// 生成/更新 `<out>/devices.lock`：记录设备库 commit 与每个包的版本/哈希。
///
/// 目的：让"容器 + 设备包"的组合可复现——出了问题能查出当时用的是哪个 commit、
/// 哪个版本的包；也让 `build` 能在包被手改后被发现。
pub fn write_lock(
    src: &Path,
    out: &Path,
    entries: &[(String, String, String)],
) -> Result<PathBuf, String> {
    let path = out.join("devices.lock");
    let mut text = String::from("# 由 crosshid build 生成，用来锁定设备包版本；不要手改。\n");
    text.push_str("schema = 1\n");
    if let Some(h) = git_head(src) {
        text.push_str(&format!("devices_repo_commit = \"{h}\"\n"));
    }
    text.push_str(&format!(
        "devices_dir = \"{}\"\n",
        out.to_string_lossy().replace('\\', "/")
    ));
    for (id, version, hash) in entries {
        text.push_str(&format!(
            "\n[pack.\"{id}\"]\nversion = \"{version}\"\nhash64 = \"{hash}\"\n"
        ));
    }
    std::fs::write(&path, text).map_err(|e| format!("写 {} 失败: {e}", path.display()))?;
    Ok(path)
}

/// 校验 `<out>/devices.lock` 与实际包是否一致（`crosshid lock --check`）。
pub fn check_lock(out: &Path) -> Result<Vec<String>, String> {
    let path = out.join("devices.lock");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "读取 {} 失败: {e}（先跑一次 crosshid build）",
            path.display()
        )
    })?;

    let mut problems = Vec::new();
    let mut current: Option<String> = None;
    let mut expect: std::collections::BTreeMap<String, (String, String)> =
        std::collections::BTreeMap::new();

    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("[pack.\"") {
            if let Some(id) = rest.strip_suffix("\"]") {
                current = Some(id.to_string());
                expect
                    .entry(id.to_string())
                    .or_insert((String::new(), String::new()));
            }
        } else if line.starts_with("version = ") {
            if let Some(id) = &current {
                let v = line
                    .trim_start_matches("version = ")
                    .trim_matches('"')
                    .to_string();
                if let Some(e) = expect.get_mut(id) {
                    e.0 = v;
                }
            }
        } else if line.starts_with("hash64 = ") {
            if let Some(id) = &current {
                let v = line
                    .trim_start_matches("hash64 = ")
                    .trim_matches('"')
                    .to_string();
                if let Some(e) = expect.get_mut(id) {
                    e.1 = v;
                }
            }
        }
    }

    for (id, (version, hash)) in &expect {
        let toml = out.join(id).join("device.toml");
        let Ok(bytes) = std::fs::read(&toml) else {
            problems.push(format!("{id}: 锁里有，但 {} 不存在", toml.display()));
            continue;
        };
        let actual = format!("{:016x}", hash64(&bytes));
        if &actual != hash {
            problems.push(format!(
                "{id}: device.toml 与锁不一致（锁 {hash}，实际 {actual}；版本 {version}）"
            ));
        }
    }
    Ok(problems)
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

    let mut lock_entries: Vec<(String, String, String)> = Vec::new();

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
        let name = dir
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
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
            "  ✓ {name:<20} {} v{}  {}",
            pack.pack.name,
            pack.pack.version.clone().unwrap_or_else(|| "?".into()),
            if extras.is_empty() {
                String::new()
            } else {
                format!("附带: {}", extras.join(", "))
            }
        );
        // 记录锁条目：包 id / 版本 / device.toml 哈希
        let toml_bytes = std::fs::read(&toml).unwrap_or_default();
        lock_entries.push((
            pack.pack.id.clone(),
            pack.pack.version.clone().unwrap_or_default(),
            format!("{:016x}", hash64(&toml_bytes)),
        ));
        built += 1;
    }

    if failed == 0 {
        match write_lock(&src, &out, &lock_entries) {
            Ok(p) => println!("  锁文件    {}", p.display()),
            Err(e) => println!("  ! 写锁文件失败: {e}"),
        }
    }

    println!("\n构建完成: {built} 成功, {failed} 失败");
    if failed > 0 {
        1
    } else {
        0
    }
}

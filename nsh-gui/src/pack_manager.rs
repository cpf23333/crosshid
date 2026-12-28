//! User-facing device-pack delivery.
//!
//! Device packs remain data-only files in `<data_dir>/devices/<pack-id>/`.
//! The app never embeds or writes pack copies into its install directory.
//! This module only implements the transport/install envelope:
//!   * import a user-selected ZIP (runtime device-pack archive)
//!   * fetch the official GitHub Releases runtime archive + index
//!   * validate packs with the normal container loader before switching
//!   * keep a timestamped backup of replaced packs and roll back on error

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crosshid::settings;

pub const OFFICIAL_INDEX_URL: &str =
    "https://github.com/cpf23333/crosshid-devices/releases/latest/download/packs-index.json";
pub const OFFICIAL_RELEASES_URL: &str = "https://github.com/cpf23333/crosshid-devices/releases";
const OFFICIAL_ARCHIVE_PREFIX: &str = "https://github.com/cpf23333/crosshid-devices/releases/";

const MAX_ZIP_ENTRIES: usize = 4096;
const MAX_ZIP_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ZIP_TOTAL_BYTES: u64 = 64 * 1024 * 1024;

const BLOCKED_EXTENSIONS: &[&str] = &[
    "exe", "dll", "sys", "msi", "msp", "com", "scr", "pif", "cpl", "msc", "bat", "cmd", "ps1",
    "psm1", "vbs", "vbe", "jse", "wsf", "wsh", "lnk", "url", "reg", "inf", "hta",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackIndex {
    pub schema: u32,
    #[serde(default)]
    pub release: String,
    #[serde(default)]
    pub generated_at: String,
    pub archive_url: String,
    pub archive_sha256: String,
    pub packs: Vec<IndexPack>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IndexPack {
    pub id: String,
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPackInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub old_version: Option<String>,
    pub updated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallOutcome {
    pub source: String,
    pub installed: Vec<InstalledPackInfo>,
    pub release: Option<String>,
    pub up_to_date: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackStatus {
    pub id: String,
    pub name: String,
    pub version: String,
    pub readable: bool,
    pub supported_here: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagerStatus {
    pub data_dir: String,
    pub devices_dir: String,
    pub official_index_url: String,
    pub app_version: String,
    pub installed: Vec<PackStatus>,
}

pub fn status() -> ManagerStatus {
    let data_dir = settings::data_dir();
    let devices_dir = settings::devices_dir();
    let mut installed = Vec::new();
    if let Ok(rd) = fs::read_dir(&devices_dir) {
        let mut dirs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("device.toml").is_file())
            .collect();
        dirs.sort();
        for dir in dirs {
            let id = dir
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let toml_path = dir.join("device.toml");
            match toml_path.to_str().map(crosshid::pack::load) {
                Some(Ok(pack)) => {
                    let errs = crosshid::pack::validate(&pack);
                    installed.push(PackStatus {
                        id: pack.pack.id.clone(),
                        name: pack.pack.name.clone(),
                        version: pack.pack.version.clone().unwrap_or_default(),
                        readable: pack.device.readable,
                        supported_here: crosshid::platform::supported_here(&pack),
                        error: if errs.is_empty() {
                            None
                        } else {
                            Some(errs.join("；"))
                        },
                    });
                }
                Some(Err(e)) => installed.push(PackStatus {
                    id,
                    name: String::new(),
                    version: String::new(),
                    readable: false,
                    supported_here: false,
                    error: Some(e),
                }),
                None => {}
            }
        }
    }
    ManagerStatus {
        data_dir: data_dir.to_string_lossy().to_string(),
        devices_dir: devices_dir.to_string_lossy().to_string(),
        official_index_url: OFFICIAL_INDEX_URL.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        installed,
    }
}

/// Import a runtime device-pack ZIP selected by the user.
pub fn import_zip_file(zip_path: &Path) -> Result<InstallOutcome, String> {
    let staging = temp_work_dir("packs-import-")?;
    let result = (|| -> Result<InstallOutcome, String> {
        let layout = extract_runtime_zip(zip_path, &staging)?;
        let outcome = install_staged(&layout, None, "zip", None)?;
        Ok(outcome)
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

pub fn open_official_releases() -> Result<(), String> {
    Command::new("explorer")
        .arg(OFFICIAL_RELEASES_URL)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开 GitHub Releases 失败：{e}"))
}

/// Download the latest official runtime archive listed by GitHub Releases and
/// install/update only the packs listed in that index. User-imported packs
/// with other ids are left untouched.
pub fn install_official() -> Result<InstallOutcome, String> {
    let staging = temp_work_dir("packs-official-")?;
    let result = (|| -> Result<InstallOutcome, String> {
        let index_path = staging.join("packs-index.json");
        download_file(OFFICIAL_INDEX_URL, &index_path).map_err(|e| {
            format!(
                "无法获取官方设备包目录（GitHub Releases）：{e}。请检查网络，或下载设备包 ZIP 后手动导入"
            )
        })?;
        let raw =
            fs::read_to_string(&index_path).map_err(|e| format!("读取设备包目录失败：{e}"))?;
        let index = parse_and_validate_index(&raw)?;

        let installed = installed_versions();
        let outdated: Vec<&IndexPack> = index
            .packs
            .iter()
            .filter(|want| {
                installed
                    .get(&want.id)
                    .is_none_or(|have| !version_ge(have, &want.version))
            })
            .collect();
        if outdated.is_empty() {
            let mut installed_out = Vec::new();
            for want in &index.packs {
                installed_out.push(InstalledPackInfo {
                    id: want.id.clone(),
                    name: want.name.clone(),
                    version: installed
                        .get(&want.id)
                        .cloned()
                        .unwrap_or_else(|| want.version.clone()),
                    old_version: installed.get(&want.id).cloned(),
                    updated: false,
                });
            }
            return Ok(InstallOutcome {
                source: "github".into(),
                installed: installed_out,
                release: Some(index.release.clone()),
                up_to_date: true,
                message: "官方设备包已是最新版本".into(),
            });
        }

        let archive_path = staging.join("device-packs.zip");
        download_file(&index.archive_url, &archive_path)
            .map_err(|e| format!("下载官方设备包失败：{e}"))?;
        let got_sha = sha256_file(&archive_path)?;
        if !got_sha.eq_ignore_ascii_case(&index.archive_sha256) {
            return Err(format!(
                "官方设备包校验失败：SHA256 不匹配（期望 {}，实际 {}），已放弃安装",
                index.archive_sha256, got_sha
            ));
        }
        let layout = extract_runtime_zip(&archive_path, &staging.join("extracted"))?;
        let allowed: HashSet<String> = index.packs.iter().map(|p| p.id.clone()).collect();
        let mut outcome = install_staged(&layout, Some(&allowed), "github", Some(&index.release))?;
        if outcome.installed.is_empty() {
            return Err("官方设备包压缩包中没有找到目录声明的设备包".into());
        }
        let names: Vec<String> = outcome
            .installed
            .iter()
            .map(|p| format!("{} {}", p.name, p.version))
            .collect();
        outcome.message = format!("官方设备包已安装/更新：{}", names.join("、"));
        Ok(outcome)
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}

fn parse_and_validate_index(raw: &str) -> Result<PackIndex, String> {
    let index: PackIndex =
        serde_json::from_str(raw).map_err(|e| format!("官方设备包目录格式错误：{e}"))?;
    if index.schema != 1 {
        return Err(format!(
            "官方设备包目录版本不支持：schema={}（当前支持 1）",
            index.schema
        ));
    }
    if !index.archive_url.starts_with("https://") {
        return Err("官方目录中的压缩包地址不是 HTTPS".into());
    }
    if !index.archive_url.starts_with(OFFICIAL_ARCHIVE_PREFIX) {
        return Err("官方目录中的压缩包必须来自 cpf23333/crosshid-devices GitHub Releases".into());
    }
    let sha = index.archive_sha256.trim();
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("官方目录中的 archive_sha256 不是 64 位十六进制".into());
    }
    if index.packs.is_empty() {
        return Err("官方目录没有列出任何设备包".into());
    }
    let mut seen = HashSet::new();
    for pack in &index.packs {
        if !valid_pack_id(&pack.id) {
            return Err(format!("官方目录包含非法设备包 id：{}", pack.id));
        }
        if !seen.insert(pack.id.clone()) {
            return Err(format!("官方目录包含重复设备包 id：{}", pack.id));
        }
        if pack.name.trim().is_empty() || pack.version.trim().is_empty() {
            return Err(format!("官方目录设备包 {} 缺少名称或版本", pack.id));
        }
    }
    Ok(index)
}

fn valid_pack_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
        && !id.starts_with('.')
}

fn installed_versions() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Ok(rd) = fs::read_dir(settings::devices_dir()) {
        for entry in rd.flatten() {
            let dir = entry.path();
            let toml = dir.join("device.toml");
            let Some(raw) = toml.to_str() else {
                continue;
            };
            if let Ok(pack) = crosshid::pack::load(raw)
                && crosshid::pack::validate(&pack).is_empty()
            {
                out.insert(
                    pack.pack.id,
                    pack.pack.version.unwrap_or_else(|| "0.0.0".into()),
                );
            }
        }
    }
    out
}

fn version_parts(s: &str) -> Vec<u64> {
    s.trim_start_matches(['v', 'V'])
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .map(|p| p.parse::<u64>().unwrap_or(0))
        .collect()
}

fn version_ge(a: &str, b: &str) -> bool {
    let (mut av, mut bv) = (version_parts(a), version_parts(b));
    let n = av.len().max(bv.len());
    av.resize(n, 0);
    bv.resize(n, 0);
    av >= bv
}

struct ExtractedLayout {
    root: PathBuf,
}

fn extract_runtime_zip(zip_path: &Path, dest: &Path) -> Result<ExtractedLayout, String> {
    let file = File::open(zip_path).map_err(|e| format!("打开 ZIP 失败：{e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("读取 ZIP 失败：{e}"))?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(format!(
            "ZIP 条目过多（{} > {}），已拒绝",
            archive.len(),
            MAX_ZIP_ENTRIES
        ));
    }
    fs::create_dir_all(dest).map_err(|e| format!("创建临时目录失败：{e}"))?;
    let mut total: u64 = 0;
    let mut planned: Vec<(usize, String)> = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index_raw(i)
            .map_err(|e| format!("读取 ZIP 条目失败：{e}"))?;
        let raw_name = entry.name().to_string();
        if entry.is_dir() {
            continue;
        }
        let Some(rel) = normalize_entry_path(&raw_name)? else {
            continue;
        };
        if let Some(mode) = entry.unix_mode()
            && mode & 0o170000 != 0
            && mode & 0o170000 != 0o100000
        {
            return Err(format!("ZIP 包含非普通文件（符号链接/设备）：{raw_name}"));
        }
        if let Some(ext) = Path::new(&rel).extension().and_then(|e| e.to_str())
            && BLOCKED_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
        {
            return Err(format!("ZIP 包含不允许的可执行/脚本类型文件：{rel}"));
        }
        let size = entry.size();
        if size > MAX_ZIP_FILE_BYTES {
            return Err(format!("ZIP 内文件过大：{rel}（{size} bytes）"));
        }
        total = total.saturating_add(size);
        if total > MAX_ZIP_TOTAL_BYTES {
            return Err("ZIP 解压后总大小超过 64 MiB，已拒绝".into());
        }
        planned.push((i, rel));
    }
    if planned.is_empty() {
        return Err("ZIP 是空的或不包含设备包文件".into());
    }
    for (i, rel) in planned {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("读取 ZIP 条目失败：{e}"))?;
        let out = dest.join(&rel);
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建解压目录失败：{e}"))?;
        }
        let mut file = File::create(&out).map_err(|e| format!("写入解压文件失败：{e}"))?;
        let mut limited = (&mut entry).take(MAX_ZIP_FILE_BYTES + 1);
        let copied = std::io::copy(&mut limited, &mut file)
            .map_err(|e| format!("解压文件失败 {rel}：{e}"))?;
        if copied > MAX_ZIP_FILE_BYTES {
            return Err(format!("ZIP 内文件解压后过大：{rel}"));
        }
    }
    let root = locate_pack_root(dest)?;
    Ok(ExtractedLayout { root })
}

/// Normalize a ZIP member name and strip the conventional `devices/` wrapper
/// (also when the release ZIP wraps it in one top-level directory).
fn normalize_entry_path(raw: &str) -> Result<Option<String>, String> {
    let normalized = raw.replace('\\', "/");
    if normalized.starts_with('/') || normalized.contains('\0') || normalized.contains(':') {
        return Err(format!("ZIP 包含非法路径：{raw}"));
    }
    let parts: Vec<&str> = normalized
        .split('/')
        .filter(|p| !p.is_empty() && *p != ".")
        .collect();
    if parts.is_empty() {
        return Ok(None);
    }
    if parts.contains(&"..") {
        return Err(format!("ZIP 包含路径穿越：{raw}"));
    }
    // Only strip a top-level devices wrapper (or <single-wrapper>/devices/).
    // Never search deeper: a pack's own UI can legitimately contain a folder
    // named "devices".
    let mut start = 0;
    if parts.first() == Some(&"devices") {
        start = 1;
    } else if parts.len() >= 3 && parts.get(1) == Some(&"devices") {
        start = 2;
    }
    if start >= parts.len() {
        return Ok(None);
    }
    Ok(Some(parts[start..].join("/")))
}

fn locate_pack_root(dest: &Path) -> Result<PathBuf, String> {
    let immediate_packs = dirs_with_manifest(dest);
    if !immediate_packs.is_empty() {
        return Ok(dest.to_path_buf());
    }
    let top_dirs: Vec<PathBuf> = fs::read_dir(dest)
        .map_err(|e| format!("读取解压目录失败：{e}"))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    if top_dirs.len() == 1 && !dirs_with_manifest(&top_dirs[0]).is_empty() {
        return Ok(top_dirs[0].clone());
    }
    Err("ZIP 中没有找到设备包（需要 <包名>/device.toml，或 devices/<包名>/device.toml）".into())
}

fn dirs_with_manifest(root: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("device.toml").is_file())
        .collect();
    out.sort();
    out
}

fn install_staged(
    layout: &ExtractedLayout,
    only_ids: Option<&HashSet<String>>,
    source: &str,
    release: Option<&str>,
) -> Result<InstallOutcome, String> {
    let pack_dirs = dirs_with_manifest(&layout.root);
    if pack_dirs.is_empty() {
        return Err("压缩包中没有找到任何设备包".into());
    }
    let mut selected = Vec::new();
    let mut seen = HashSet::new();
    for dir in pack_dirs {
        let dir_name = dir
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        if let Some(ids) = only_ids
            && !ids.contains(&dir_name)
        {
            continue;
        }
        let toml_path = dir.join("device.toml");
        let raw = toml_path
            .to_str()
            .ok_or_else(|| format!("设备包路径不是 UTF-8：{}", toml_path.display()))?;
        let pack =
            crosshid::pack::load(raw).map_err(|e| format!("设备包 {dir_name} 解析失败：{e}"))?;
        let errs = crosshid::pack::validate(&pack);
        if !errs.is_empty() {
            return Err(format!("设备包 {dir_name} 校验失败：{}", errs.join("；")));
        }
        if pack.pack.id != dir_name {
            return Err(format!(
                "设备包目录名与 pack.id 不一致：目录 {dir_name}，device.toml id {}",
                pack.pack.id
            ));
        }
        if !valid_pack_id(&pack.pack.id) {
            return Err(format!("设备包 id 非法：{}", pack.pack.id));
        }
        if !seen.insert(pack.pack.id.clone()) {
            return Err(format!("压缩包内设备包 id 重复：{}", pack.pack.id));
        }
        selected.push((dir_name, pack));
    }
    if selected.is_empty() {
        return Err("压缩包中没有匹配官方目录的设备包".into());
    }
    let devices = settings::devices_dir();
    fs::create_dir_all(&devices).map_err(|e| format!("创建 devices 目录失败：{e}"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let backup_root = settings::data_dir()
        .join("packs-backup")
        .join(format!("{stamp}"));
    let mut installed = Vec::new();
    let mut new_dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut backups: Vec<(String, PathBuf)> = Vec::new();
    for (dir_name, pack) in &selected {
        let src = layout.root.join(dir_name);
        let dest = devices.join(dir_name);
        let old_version = fs::read_to_string(dest.join("device.toml"))
            .ok()
            .and_then(|raw| toml::from_str::<toml::Value>(&raw).ok())
            .and_then(|v| v.get("pack")?.get("version")?.as_str().map(str::to_string));
        if dest.exists() {
            let backup_dir = backup_root.join(dir_name);
            if let Some(parent) = backup_dir.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("创建备份目录失败：{e}"))?;
            }
            fs::rename(&dest, &backup_dir)
                .map_err(|e| format!("备份旧设备包 {dir_name} 失败：{e}"))?;
            backups.push((dir_name.clone(), backup_dir));
        }
        if let Err(e) = fs::rename(&src, &dest) {
            for (id, path) in new_dirs.iter().rev() {
                let _ = fs::remove_dir_all(devices.join(id));
                if let Some((_, backup)) = backups.iter().find(|(bid, _)| bid == id) {
                    let _ = fs::rename(backup, devices.join(id));
                }
                let _ = path;
            }
            if let Some((_, backup)) = backups.iter().find(|(bid, _)| bid == dir_name) {
                let _ = fs::rename(backup, &dest);
            }
            return Err(format!("安装设备包 {dir_name} 失败：{e}"));
        }
        new_dirs.push((dir_name.clone(), dest));
        installed.push(InstalledPackInfo {
            id: pack.pack.id.clone(),
            name: pack.pack.name.clone(),
            version: pack.pack.version.clone().unwrap_or_else(|| "0.0.0".into()),
            old_version,
            updated: backups.iter().any(|(id, _)| id == dir_name),
        });
    }
    let names: Vec<String> = installed
        .iter()
        .map(|p| format!("{} {}", p.name, p.version))
        .collect();
    let message = if source == "github" {
        format!("官方设备包已安装/更新：{}", names.join("、"))
    } else {
        format!("设备包已导入：{}", names.join("、"))
    };
    Ok(InstallOutcome {
        source: source.into(),
        installed,
        release: release.map(str::to_string),
        up_to_date: false,
        message,
    })
}

fn temp_work_dir(prefix: &str) -> Result<PathBuf, String> {
    let base = settings::data_dir();
    fs::create_dir_all(&base).map_err(|e| format!("创建数据目录失败：{e}"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let dir = base.join(format!("{prefix}{}-{stamp}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| format!("创建临时目录失败：{e}"))?;
    Ok(dir)
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("打开文件失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("读取文件失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

fn curl_exe() -> String {
    if let Ok(root) = std::env::var("SystemRoot") {
        let p = PathBuf::from(root).join("System32").join("curl.exe");
        if p.is_file() {
            return p.to_string_lossy().to_string();
        }
    }
    "curl.exe".into()
}

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("拒绝下载非 HTTPS 地址".into());
    }
    let out = Command::new(curl_exe())
        .args([
            "--location",
            "--fail",
            "--silent",
            "--show-error",
            "--proto",
            "=https",
            "--tlsv1.2",
            "--connect-timeout",
            "15",
            "--max-time",
            "180",
            "--output",
        ])
        .arg(dest)
        .arg(url)
        .output()
        .map_err(|e| format!("无法启动 Windows 内置 curl：{e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let msg = err.trim().lines().last().unwrap_or("curl exit error");
        return Err(msg.to_string());
    }
    if !dest.is_file() {
        return Err("下载完成但没有生成文件".into());
    }
    Ok(())
}

#[cfg(windows)]
pub fn pick_zip_dialog() -> Result<Option<String>, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY,
        OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }
    let filter: Vec<u16> = wide("设备包 ZIP (*.zip)\0*.zip\0所有文件 (*.*)\0*.*\0\0");
    let mut file = [0u16; 2048];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file.as_mut_ptr();
    ofn.nMaxFile = file.len() as u32;
    ofn.Flags =
        OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR;
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        let err = unsafe { CommDlgExtendedError() };
        if err == 0 {
            return Ok(None);
        }
        return Err(format!("选择 ZIP 文件失败（commdlg error {err:#x}）"));
    }
    let len = file.iter().position(|c| *c == 0).unwrap_or(file.len());
    Ok(Some(String::from_utf16_lossy(&file[..len])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_zip_paths_and_rejects_traversal() {
        assert_eq!(
            normalize_entry_path("devices\\rapoo.vt9pro\\device.toml").unwrap(),
            Some("rapoo.vt9pro/device.toml".into())
        );
        assert_eq!(
            normalize_entry_path("crosshid-devices-runtime/devices/langtu.t88/device.toml")
                .unwrap(),
            Some("langtu.t88/device.toml".into())
        );
        assert_eq!(
            normalize_entry_path("rapoo.vt9pro/ui/devices/a.png").unwrap(),
            Some("rapoo.vt9pro/ui/devices/a.png".into())
        );
        assert!(normalize_entry_path("../evil.txt").is_err());
        assert!(normalize_entry_path("/absolute.txt").is_err());
        assert!(normalize_entry_path("C:/Windows/x.txt").is_err());
        assert!(normalize_entry_path("a\\..\\evil.txt").is_err());
    }

    #[test]
    fn compares_versions_numerically() {
        assert!(version_ge("0.5.0", "0.5.0"));
        assert!(version_ge("0.5.1", "0.5.0"));
        assert!(version_ge("0.10.0", "0.9.9"));
        assert!(!version_ge("0.4.0", "0.5.0"));
        assert!(version_ge("v1.2", "1.2.0"));
    }

    #[test]
    fn validates_official_index() {
        let mut index = PackIndex {
            schema: 1,
            release: "test".into(),
            generated_at: String::new(),
            archive_url: format!(
                "{OFFICIAL_ARCHIVE_PREFIX}download/test/crosshid-devices-runtime.zip"
            ),
            archive_sha256: "a".repeat(64),
            packs: vec![IndexPack {
                id: "langtu.t88".into(),
                name: "狼途 T88".into(),
                version: "0.5.0".into(),
            }],
        };
        let raw = serde_json::to_string(&index).unwrap();
        assert!(parse_and_validate_index(&raw).is_ok());
        index.archive_url = "https://example.com/evil.zip".into();
        let raw = serde_json::to_string(&index).unwrap();
        assert!(parse_and_validate_index(&raw).is_err());
        index.archive_url =
            format!("{OFFICIAL_ARCHIVE_PREFIX}download/test/crosshid-devices-runtime.zip");
        index.packs[0].id = "../evil".into();
        let raw = serde_json::to_string(&index).unwrap();
        assert!(parse_and_validate_index(&raw).is_err());
    }

    #[test]
    #[ignore = "hits the live GitHub Release; set CROSSHID_DATA_DIR to an empty temp dir"]
    fn live_official_release_downloads_installs_and_reports_up_to_date() {
        let first = install_official().expect("download/install official release");
        assert!(!first.up_to_date, "empty data dir must install packs");
        assert!(first.installed.iter().any(|p| p.id == "langtu.t88"));
        assert!(first.installed.iter().any(|p| p.id == "rapoo.vt9pro"));
        let st = status();
        assert!(
            st.installed
                .iter()
                .any(|p| p.id == "langtu.t88" && p.error.is_none())
        );
        assert!(
            st.installed
                .iter()
                .any(|p| p.id == "rapoo.vt9pro" && p.error.is_none())
        );
        let second = install_official().expect("second check");
        assert!(second.up_to_date, "second check should be up-to-date");
    }

    #[test]
    #[ignore = "needs CROSSHID_TEST_PACK_ZIP and an empty CROSSHID_DATA_DIR"]
    fn zip_import_installs_runtime_archive() {
        let zip = std::env::var("CROSSHID_TEST_PACK_ZIP").expect("CROSSHID_TEST_PACK_ZIP");
        let outcome = import_zip_file(Path::new(&zip)).expect("import runtime ZIP");
        assert!(!outcome.up_to_date);
        assert_eq!(outcome.source, "zip");
        assert!(outcome.installed.iter().any(|p| p.id == "langtu.t88"));
        assert!(outcome.installed.iter().any(|p| p.id == "rapoo.vt9pro"));
        let st = status();
        assert!(
            st.installed
                .iter()
                .any(|p| p.id == "langtu.t88" && p.error.is_none())
        );
        assert!(
            st.installed
                .iter()
                .any(|p| p.id == "rapoo.vt9pro" && p.error.is_none())
        );
    }
}

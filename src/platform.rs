//! 平台支持：`[device] platforms` + 按当前 OS 选择 transport。
//!
//! 本期只实现 Windows；契约允许设备包声明多个平台，但只有
//! `[transport.<os>]` 完整声明的平台才会被判定为支持。

use crate::pack::DevicePack;

pub const KNOWN_PLATFORMS: [&str; 3] = ["windows", "linux", "macos"];

/// 当前运行平台名（与 `device.toml` 的 `[transport.<os>]` 键一致）。
pub fn current_os() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// 设备包声明的平台；缺省 = `["windows"]`（兼容现有设备包）。
pub fn effective_platforms(pack: &DevicePack) -> Vec<String> {
    if pack.device.platforms.is_empty() {
        vec!["windows".to_string()]
    } else {
        pack.device.platforms.clone()
    }
}

/// 取指定 OS 的 transport；不存在时给出可读错误。
pub fn transport_for<'a>(
    pack: &'a DevicePack,
    os: &str,
) -> Result<&'a crate::pack::Transport, String> {
    pack.transport.get(os).ok_or_else(|| {
        format!(
            "设备包缺少 [transport.{os}]（声明平台: {}）",
            effective_platforms(pack).join(", ")
        )
    })
}

/// 取当前 OS 的 transport。
pub fn transport(pack: &DevicePack) -> Result<&crate::pack::Transport, String> {
    transport_for(pack, current_os())
}

impl DevicePack {
    /// 便捷写法：`pack.transport_here()`，对 `DevicePack`/`&DevicePack`/`Arc<DevicePack>` 都可自动引用。
    pub fn transport_here(&self) -> Result<&crate::pack::Transport, String> {
        transport(self)
    }
}

/// 当前 OS 是否在声明平台里且 transport 存在。
pub fn supported_here(pack: &DevicePack) -> bool {
    let os = current_os();
    effective_platforms(pack).iter().any(|p| p == os) && pack.transport.contains_key(os)
}

/// 不支持时的用户可读原因；支持时为 None。
pub fn unsupported_reason(pack: &DevicePack) -> Option<String> {
    if supported_here(pack) {
        return None;
    }
    Some(format!(
        "设备包只支持 {}，当前系统是 {}",
        effective_platforms(pack).join(", "),
        current_os()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(platforms: Option<&str>, extra_transport: &str) -> DevicePack {
        let platforms_line = platforms
            .map(|s| format!("platforms = {s}\n"))
            .unwrap_or_default();
        let text = format!(
            r#"
[pack]
id = "test.platform"
name = "测试"

[device]
vendor = "T"
model = "L"
{platforms_line}
[match]
vid = 0x1234
pid = 0x5678
product_regex = "^T"
usage_pages = [0xFF60]

[transport.windows]
frame_len = 32
recv_mode = "interrupt"
status = "unverified"
{extra_transport}
"#
        );
        toml::from_str(&text).expect("测试包应能解析")
    }

    #[test]
    fn defaults_to_windows_when_absent() {
        let p = pack(None, "");
        assert_eq!(effective_platforms(&p), vec!["windows"]);
    }

    #[test]
    fn transport_for_uses_requested_os() {
        let p = pack(Some(r#"["windows", "linux"]"#), "\n[transport.linux]\nframe_len = 32\nrecv_mode = \"interrupt\"\nstatus = \"unverified\"\n");
        assert!(transport_for(&p, "linux").is_ok());
        assert!(transport_for(&p, "macos").is_err());
    }

    #[test]
    fn current_os_is_known() {
        assert!(KNOWN_PLATFORMS.contains(&current_os()));
    }

    #[test]
    fn unsupported_platform_is_reported() {
        let p = pack(Some(r#"["linux"]"#), "");
        assert!(!supported_here(&p));
        let reason = unsupported_reason(&p).expect("应给出原因");
        assert!(reason.contains("linux"), "{reason}");
    }

    #[test]
    fn validate_rejects_missing_declared_transport() {
        let p = pack(Some(r#"["windows", "macos"]"#), "");
        let errs = crate::pack::validate(&p);
        assert!(
            errs.iter().any(|e| e.contains("transport.macos")),
            "{errs:?}"
        );
    }

    #[test]
    fn validate_rejects_unknown_platform() {
        let p = pack(Some(r#"["plan9"]"#), "");
        let errs = crate::pack::validate(&p);
        assert!(errs.iter().any(|e| e.contains("plan9")), "{errs:?}");
    }
}

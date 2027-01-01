//! Stable identity for physical displays.
//!
//! `\\.\DISPLAYn` is a GDI display number assigned by Windows and can change
//! when monitors are unplugged/replugged or the topology is rearranged.  For
//! taskbar selection we key secondary monitors by:
//!
//! 1. EDID identity `edid:<manufacturer>:<product>:<serial>` when the monitor
//!    exposes a useful serial number, otherwise
//! 2. `path:<manufacturer><product>:<hash>` derived from the CCD monitor device
//!    path (the monitor's PnP instance path), otherwise
//! 3. legacy `\\.\DISPLAYn` when even the device path is unavailable.
//!
//! The CCD API gives the current mapping from physical target -> GDI display
//! name.  Registry EDID is read through the device path returned by CCD.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::mem::size_of;
use std::ptr;
use windows_sys::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
    QueryDisplayConfig,
};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveDisplay {
    /// Current GDI name, e.g. `\\.\DISPLAY1` (unstable across topology changes).
    pub gdi_name: String,
    /// Persistent key stored in taskbar configuration.
    pub stable_id: String,
    /// Raw CCD monitor device path, e.g. `\\?\DISPLAY#DEL4098#5&...#{GUID}`.
    pub device_path: String,
    pub friendly_name: String,
    pub edid_manufacturer: String,
    pub edid_product: String,
    pub edid_serial: Option<String>,
}

impl ActiveDisplay {
    /// Human-readable short label for the settings monitor list.
    pub fn display_label(&self) -> String {
        let friendly = self.friendly_name.trim();
        if !friendly.is_empty() {
            friendly.to_string()
        } else {
            let m = self.edid_manufacturer.trim();
            let p = self.edid_product.trim();
            if !m.is_empty() || !p.is_empty() {
                format!("{m}{p}").trim().to_string()
            } else {
                self.gdi_name.clone()
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct EdidIdentity {
    manufacturer: String,
    product: String,
    serial: Option<String>,
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn edid_manufacturer(id: u16, fallback: &str) -> String {
    let letters = [
        ((id >> 10) & 0x1f) as u8,
        ((id >> 5) & 0x1f) as u8,
        (id & 0x1f) as u8,
    ];
    if letters.iter().all(|&n| (1..=26).contains(&n)) {
        letters
            .iter()
            .map(|&n| (b'A' + n - 1) as char)
            .collect::<String>()
    } else {
        fallback.trim().to_ascii_uppercase()
    }
}

fn useful_serial(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('\0').trim();
    if s.is_empty() || s.len() > 64 {
        return None;
    }
    // Many panels ship without a serial and fill the field with zeros or
    // spaces. Reject those placeholders instead of keying every unit alike.
    if s.chars().all(|c| matches!(c, '0' | ' ' | '-' | '_')) {
        return None;
    }
    if s.eq_ignore_ascii_case("FFFFFFFF") || s.eq_ignore_ascii_case("FFFFFFFFFFFFFFFF") {
        return None;
    }
    if !s.is_ascii() || s.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return None;
    }
    Some(s.to_string())
}

fn parse_edid(edid: &[u8]) -> Option<EdidIdentity> {
    if edid.len() < 128 || edid[..8] != [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00] {
        return None;
    }
    let mfg_raw = u16::from_be_bytes([edid[8], edid[9]]);
    let manufacturer = edid_manufacturer(mfg_raw, "");
    if manufacturer.len() != 3 {
        return None;
    }
    let product = format!("{:04X}", u16::from_le_bytes([edid[10], edid[11]]));

    // Display descriptors at 54, 72, 90 and 108. Tag 0xFF is the serial string.
    let mut serial: Option<String> = None;
    for offset in [54usize, 72, 90, 108] {
        if offset + 18 > edid.len() {
            break;
        }
        let desc = &edid[offset..offset + 18];
        if desc[0] == 0 && desc[1] == 0 && desc[3] == 0xff {
            let raw = &desc[5..18];
            let s = String::from_utf8_lossy(raw);
            // A descriptor may be terminated by 0x0A and space padded.
            let s = s.split('\n').next().unwrap_or("").trim();
            if let Some(found) = useful_serial(s) {
                serial = Some(found);
                break;
            }
        }
    }
    if serial.is_none() {
        let numeric = u32::from_le_bytes([edid[12], edid[13], edid[14], edid[15]]);
        if numeric != 0 && numeric != u32::MAX {
            serial = Some(format!("{numeric:08X}"));
        }
    }
    Some(EdidIdentity {
        manufacturer,
        product,
        serial,
    })
}

/// Convert `\\?\DISPLAY#DELA1B2#5&...#{GUID}` into the Enum registry subkey.
fn registry_edid_subkey(device_path: &str) -> Option<String> {
    let mut path = device_path.trim();
    if path.is_empty() {
        return None;
    }
    if let Some(idx) = path.find("#{") {
        path = &path[..idx];
    }
    for prefix in ["\\\\?\\", "\\??\\", "\\\\.\\"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            path = rest;
            break;
        }
    }
    let normalized = path.replace('#', "\\");
    if !normalized.to_ascii_uppercase().starts_with("DISPLAY\\") {
        return None;
    }
    Some(format!(
        "SYSTEM\\CurrentControlSet\\Enum\\{normalized}\\Device Parameters"
    ))
}

fn registry_edid_from_device_path(device_path: &str) -> Option<Vec<u8>> {
    let subkey = registry_edid_subkey(device_path)?;
    let wide_subkey = to_wide(&subkey);
    let value_name = to_wide("EDID");
    unsafe {
        let mut hkey: HKEY = ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            wide_subkey.as_ptr(),
            0,
            KEY_READ,
            &mut hkey,
        ) != 0
        {
            return None;
        }
        let mut value_type = 0u32;
        let mut len = 0u32;
        let mut result = None;
        if RegQueryValueExW(
            hkey,
            value_name.as_ptr(),
            ptr::null(),
            &mut value_type,
            ptr::null_mut(),
            &mut len,
        ) == 0
            && value_type == REG_BINARY
            && (128..=4096).contains(&len)
        {
            let mut buf = vec![0u8; len as usize];
            if RegQueryValueExW(
                hkey,
                value_name.as_ptr(),
                ptr::null(),
                &mut value_type,
                buf.as_mut_ptr(),
                &mut len,
            ) == 0
            {
                buf.truncate(len as usize);
                result = Some(buf);
            }
        }
        RegCloseKey(hkey);
        result
    }
}

fn short_hash(text: &str) -> String {
    let digest = Sha256::digest(text.to_ascii_lowercase().as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

fn serial_token(serial: &str) -> String {
    let cleaned: String = serial
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    if !cleaned.is_empty() && cleaned.len() == serial.len() && cleaned.len() <= 48 {
        cleaned
    } else {
        short_hash(serial)
    }
}

fn stable_id_for_serial(manufacturer: &str, product: &str, serial: &str) -> Option<String> {
    let serial = useful_serial(serial)?;
    let mfg: String = manufacturer
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let prod: String = product
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if mfg.is_empty() || prod.is_empty() {
        return None;
    }
    Some(format!(
        "edid:{}:{}:{}",
        mfg.to_ascii_uppercase(),
        prod.to_ascii_uppercase(),
        serial_token(&serial)
    ))
}

fn stable_id_for_path(manufacturer: &str, product: &str, device_path: &str) -> String {
    let mfg: String = manufacturer
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let prod: String = product
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    format!(
        "path:{}{}:{}",
        mfg.to_ascii_uppercase(),
        prod.to_ascii_uppercase(),
        short_hash(device_path.trim())
    )
}

struct RawDisplay {
    gdi_name: String,
    device_path: String,
    friendly_name: String,
    edid_manufacturer: String,
    edid_product: String,
    edid_serial: Option<String>,
}

fn assign_stable_ids(raw: Vec<RawDisplay>) -> Vec<ActiveDisplay> {
    let serial_keys: Vec<Option<String>> = raw
        .iter()
        .map(|r| {
            r.edid_serial.as_deref().and_then(|serial| {
                stable_id_for_serial(&r.edid_manufacturer, &r.edid_product, serial)
            })
        })
        .collect();
    let mut serial_counts: HashMap<String, usize> = HashMap::new();
    for key in serial_keys.iter().flatten() {
        *serial_counts.entry(key.clone()).or_insert(0) += 1;
    }
    raw.into_iter()
        .enumerate()
        .map(|(index, r)| {
            // Identical serials (e.g. cloned EDIDs) are not a usable unique
            // identity; fall back to the per-instance monitor device path.
            let stable_id = serial_keys[index]
                .as_ref()
                .filter(|key| serial_counts.get(*key).copied() == Some(1))
                .cloned()
                .unwrap_or_else(|| {
                    if r.device_path.trim().is_empty() {
                        format!("legacy:{}", r.gdi_name)
                    } else {
                        stable_id_for_path(&r.edid_manufacturer, &r.edid_product, &r.device_path)
                    }
                });
            ActiveDisplay {
                gdi_name: r.gdi_name,
                stable_id,
                device_path: r.device_path,
                friendly_name: r.friendly_name,
                edid_manufacturer: r.edid_manufacturer,
                edid_product: r.edid_product,
                edid_serial: r.edid_serial,
            }
        })
        .collect()
}

/// Enumerate currently active display targets and their stable identities.
pub fn active_displays() -> Vec<ActiveDisplay> {
    unsafe {
        for _ in 0..3 {
            let mut path_count = 0u32;
            let mut mode_count = 0u32;
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
                != 0
            {
                return Vec::new();
            }
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
            let mut modes = vec![Default::default(); mode_count as usize];
            let mut path_n = path_count;
            let mut mode_n = mode_count;
            let result = QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_n,
                paths.as_mut_ptr(),
                &mut mode_n,
                modes.as_mut_ptr(),
                ptr::null_mut(),
            );
            if result != 0 {
                // Topology changed between size query and query; retry with
                // fresh sizes. ERROR_INSUFFICIENT_BUFFER is 122.
                if result == 122 {
                    continue;
                }
                return Vec::new();
            }
            paths.truncate(path_n as usize);
            let mut raw = Vec::new();
            for path in paths {
                let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
                source.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
                source.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
                source.header.adapterId = path.sourceInfo.adapterId;
                source.header.id = path.sourceInfo.id;
                if DisplayConfigGetDeviceInfo(&mut source.header) != 0 {
                    continue;
                }
                let gdi_name = wide_string(&source.viewGdiDeviceName);
                if gdi_name.is_empty() {
                    continue;
                }
                let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
                target.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                target.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
                target.header.adapterId = path.targetInfo.adapterId;
                target.header.id = path.targetInfo.id;
                let target_ok = DisplayConfigGetDeviceInfo(&mut target.header) == 0;
                let device_path = if target_ok {
                    wide_string(&target.monitorDevicePath)
                } else {
                    String::new()
                };
                let friendly_name = if target_ok {
                    wide_string(&target.monitorFriendlyDeviceName)
                } else {
                    String::new()
                };
                let fallback_mfg = edid_manufacturer(target.edidManufactureId, "");
                let fallback_product = format!("{:04X}", target.edidProductCodeId);
                let edid =
                    registry_edid_from_device_path(&device_path).and_then(|b| parse_edid(&b));
                let (edid_manufacturer, edid_product, edid_serial) = match edid {
                    Some(e) => (e.manufacturer, e.product, e.serial),
                    None => (fallback_mfg, fallback_product, None),
                };
                raw.push(RawDisplay {
                    gdi_name,
                    device_path,
                    friendly_name,
                    edid_manufacturer,
                    edid_product,
                    edid_serial,
                });
            }
            return assign_stable_ids(raw);
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_edid(bytes: &mut [u8], mfg: u16, product: u16, numeric: u32, serial: &str) {
        bytes[..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
        bytes[8..10].copy_from_slice(&mfg.to_be_bytes());
        bytes[10..12].copy_from_slice(&product.to_le_bytes());
        bytes[12..16].copy_from_slice(&numeric.to_le_bytes());
        let desc = &mut bytes[72..90];
        desc.fill(0);
        if !serial.is_empty() {
            desc[3] = 0xff;
            desc[5..5 + serial.len()].copy_from_slice(serial.as_bytes());
        }
    }

    #[test]
    fn parses_edid_serial_descriptor_and_numeric_fallback() {
        let mut bytes = [0u8; 128];
        let mfg = ((b'L' - b'A' + 1) as u16) << 10
            | ((b'E' - b'A' + 1) as u16) << 5
            | (b'C' - b'A' + 1) as u16;
        sample_edid(&mut bytes, mfg, 0x2412, 123, "GG300001\n");
        let e = parse_edid(&bytes).unwrap();
        assert_eq!(e.manufacturer, "LEC");
        assert_eq!(e.product, "2412");
        assert_eq!(e.serial.as_deref(), Some("GG300001"));

        sample_edid(&mut bytes, mfg, 0x2412, 0x1234abcd, "");
        let e = parse_edid(&bytes).unwrap();
        assert_eq!(e.serial.as_deref(), Some("1234ABCD"));

        // Zeros / all-F serial placeholders are not usable identities.
        sample_edid(&mut bytes, mfg, 0x2412, 0, "0000000000000");
        assert_eq!(parse_edid(&bytes).unwrap().serial, None);
        bytes[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(parse_edid(&bytes).unwrap().serial, None);
    }

    #[test]
    fn registry_path_normalizes_ccd_monitor_device_path() {
        let path =
            r"\\?\DISPLAY#CSO1612#5&2c872894&1&UID4357#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert_eq!(
            registry_edid_subkey(path).as_deref(),
            Some(
                r"SYSTEM\CurrentControlSet\Enum\DISPLAY\CSO1612\5&2c872894&1&UID4357\Device Parameters"
            )
        );
        assert_eq!(registry_edid_subkey(""), None);
        assert_eq!(registry_edid_subkey(r"\\.\DISPLAY1"), None);
    }

    #[test]
    fn stable_ids_prefer_unique_serial_and_fall_back_to_path() {
        let mk = |gdi: &str, path: &str, serial: Option<&str>| RawDisplay {
            gdi_name: gdi.into(),
            device_path: path.into(),
            friendly_name: String::new(),
            edid_manufacturer: "LEC".into(),
            edid_product: "2412".into(),
            edid_serial: serial.map(str::to_string),
        };
        let displays = assign_stable_ids(vec![
            mk(
                r"\\.\DISPLAY1",
                r"\\?\DISPLAY#LEC2412#A#{g}",
                Some("GG300001"),
            ),
            mk(
                r"\\.\DISPLAY2",
                r"\\?\DISPLAY#CSO1612#B#{g}",
                Some("0000000000000"),
            ),
        ]);
        assert_eq!(displays[0].stable_id, "edid:LEC:2412:GG300001");
        assert!(displays[1].stable_id.starts_with("path:LEC2412:"));
        assert_eq!(
            displays[1].stable_id,
            stable_id_for_path("LEC", "2412", r"\\?\DISPLAY#CSO1612#B#{g}")
        );

        // Duplicate serials must not collide; both fall back to device paths.
        let dup = assign_stable_ids(vec![
            mk(r"\\.\DISPLAY1", r"\\?\DISPLAY#LEC2412#A#{g}", Some("SAME")),
            mk(r"\\.\DISPLAY2", r"\\?\DISPLAY#LEC2412#B#{g}", Some("SAME")),
        ]);
        assert!(dup.iter().all(|d| d.stable_id.starts_with("path:LEC2412:")));
        assert_ne!(dup[0].stable_id, dup[1].stable_id);
    }

    #[test]
    #[ignore = "requires a real Windows desktop with active displays"]
    fn probe_active_displays() {
        let displays = active_displays();
        eprintln!("active displays: {displays:#?}");
        assert!(!displays.is_empty());
    }
}

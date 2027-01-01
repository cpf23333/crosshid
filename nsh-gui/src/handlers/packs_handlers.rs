use super::*;

pub(crate) fn register(channel: &HostChannel, state: Arc<State>) {
    {
        let s = state.clone();
        channel.handle("packs.list", move |call| {
            call.resolve(serde_json::to_value(pack_list(&s)).unwrap_or_default());
        });
    }
    channel.handle("packs.manager", move |call| {
        call.resolve(serde_json::to_value(pack_manager::status()).unwrap_or_default());
    });
    {
        let s = state.clone();
        channel.handle("packs.reload", move |call| {
            let count = s.reload_packs();
            call.resolve(serde_json::json!({ "ok": true, "packCount": count }));
        });
    }
    channel.handle("packs.importZip", move |call| {
        let path = match str_arg(&call, "path").filter(|p| !p.trim().is_empty()) {
            Some(path) => std::path::PathBuf::from(path),
            None => match pack_manager::pick_zip_dialog() {
                Ok(Some(path)) => std::path::PathBuf::from(path),
                Ok(None) => {
                    return call.resolve(serde_json::json!({ "cancelled": true }));
                }
                Err(e) => return call.reject(e),
            },
        };
        match pack_manager::import_zip_file(&path) {
            Ok(outcome) => call.resolve(
                serde_json::to_value(outcome).unwrap_or_else(|_| serde_json::json!({"ok": true})),
            ),
            Err(e) => call.reject(e),
        }
    });
    channel.handle("packs.prepareZip", move |call| {
        let path = match str_arg(&call, "path").filter(|p| !p.trim().is_empty()) {
            Some(path) => std::path::PathBuf::from(path),
            None => match pack_manager::pick_zip_dialog() {
                Ok(Some(path)) => std::path::PathBuf::from(path),
                Ok(None) => {
                    return call.resolve(serde_json::json!({ "cancelled": true }));
                }
                Err(e) => return call.reject(e),
            },
        };
        match pack_manager::prepare_zip_file(&path) {
            Ok(prepared) => call.resolve(
                serde_json::to_value(prepared).unwrap_or_else(|_| serde_json::json!({"ok": true})),
            ),
            Err(e) => call.reject(e),
        }
    });
    channel.handle("packs.commitZip", move |call| {
        let Some(token) = str_arg(&call, "token") else {
            return call.reject("缺少 token");
        };
        let mode = str_arg(&call, "mode");
        match pack_manager::commit_zip_import(&token, mode.as_deref()) {
            Ok(outcome) => call.resolve(
                serde_json::to_value(outcome).unwrap_or_else(|_| serde_json::json!({"ok": true})),
            ),
            Err(e) => call.reject(e),
        }
    });
    channel.handle("packs.cancelZip", move |call| {
        let Some(token) = str_arg(&call, "token") else {
            return call.reject("缺少 token");
        };
        match pack_manager::cancel_zip_import(&token) {
            Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
            Err(e) => call.reject(e),
        }
    });
    channel.handle(
        "packs.installOfficial",
        move |call| match pack_manager::install_official() {
            Ok(outcome) => call.resolve(
                serde_json::to_value(outcome).unwrap_or_else(|_| serde_json::json!({"ok": true})),
            ),
            Err(e) => call.reject(e),
        },
    );
    channel.handle(
        "packs.openReleases",
        move |call| match pack_manager::open_official_releases() {
            Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
            Err(e) => call.reject(e),
        },
    );
    channel.handle("packs.trust", move |call| {
        let Some(pack) = str_arg(&call, "pack") else {
            return call.reject("缺少 pack");
        };
        let mode = str_arg(&call, "mode").unwrap_or_else(|| "version".to_string());
        match pack_manager::trust_pack(&pack, &mode) {
            Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
            Err(e) => call.reject(e),
        }
    });
    channel.handle("packs.untrust", move |call| {
        let Some(pack) = str_arg(&call, "pack") else {
            return call.reject("缺少 pack");
        };
        match pack_manager::untrust_pack(&pack) {
            Ok(()) => call.resolve(serde_json::json!({ "ok": true })),
            Err(e) => call.reject(e),
        }
    });
}

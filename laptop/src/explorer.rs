//! Windows File Explorer integration using the Cloud Files API (`cfapi`) + a per-user pinned
//! navigation-pane entry (`HKCU\Software\Classes\CLSID\{...}` with `System.IsPinnedToNameSpaceTree`).
//!
//! Zero kernel drivers, zero admin prompts:
//! - Appears in File Explorer's left pane above `This PC` with the phone's name and matching icon.
//! - Files appear as lightweight cloud placeholders (on-demand hydration when opened).
//! - Viewer (read-only) folders are marked read-only and never push changes back.
//! - Editor (read & write) folders sync new/edited/renamed/deleted files back to the phone.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::runtime::Handle;
use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Foundation::{NTSTATUS, STATUS_ACCESS_DENIED, STATUS_SUCCESS, STATUS_UNSUCCESSFUL},
        Storage::{
            CloudFilters::{
                CfConnectSyncRoot, CfDisconnectSyncRoot, CfExecute, CfRegisterSyncRoot,
                CfUnregisterSyncRoot, CF_CALLBACK_INFO, CF_CALLBACK_PARAMETERS,
                CF_CALLBACK_REGISTRATION, CF_CALLBACK_TYPE_FETCH_DATA,
                CF_CALLBACK_TYPE_FETCH_PLACEHOLDERS, CF_CALLBACK_TYPE_NONE,
                CF_CONNECT_FLAG_REQUIRE_FULL_FILE_PATH,
                CF_CONNECT_FLAG_REQUIRE_PROCESS_INFO, CF_CONNECTION_KEY, CF_FS_METADATA,
                CF_HARDLINK_POLICY_NONE, CF_HYDRATION_POLICY, CF_HYDRATION_POLICY_FULL,
                CF_HYDRATION_POLICY_MODIFIER_NONE,
                CF_INSYNC_POLICY_PRESERVE_INSYNC_FOR_SYNC_ENGINE, CF_OPERATION_INFO,
                CF_OPERATION_PARAMETERS, CF_OPERATION_PARAMETERS_0,
                CF_OPERATION_PARAMETERS_0_0, CF_OPERATION_PARAMETERS_0_4,
                CF_OPERATION_TRANSFER_DATA_FLAG_NONE,
                CF_OPERATION_TRANSFER_PLACEHOLDERS_FLAG_DISABLE_ON_DEMAND_POPULATION,
                CF_OPERATION_TRANSFER_PLACEHOLDERS_FLAG_NONE,
                CF_OPERATION_TYPE_TRANSFER_DATA, CF_OPERATION_TYPE_TRANSFER_PLACEHOLDERS,
                CF_PLACEHOLDER_CREATE_FLAG_MARK_IN_SYNC, CF_PLACEHOLDER_CREATE_INFO,
                CF_PLACEHOLDER_MANAGEMENT_POLICY_DEFAULT, CF_POPULATION_POLICY,
                CF_POPULATION_POLICY_FULL, CF_POPULATION_POLICY_MODIFIER_NONE,
                CF_REGISTER_FLAG_NONE,
                CF_SYNC_POLICIES, CF_SYNC_REGISTRATION,
            },
            FileSystem::{
                FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_READONLY,
                FILE_BASIC_INFO,
            },
        },
        UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST},
    },
};

const CLSID: &str = "{7F9C1E42-3A6B-4D8E-9C12-5B8E4A2F0196}";
const PROVIDER_GUID: GUID = GUID::from_u128(0x7f9c1e42_3a6b_4d8e_9c12_5b8e4a2f0197);
const UNIX_TO_FILETIME_SECS: i64 = 11_644_473_600;

#[derive(Clone, Serialize, Deserialize)]
struct FileId {
    /// Tree URI (`all://internal` or SAF `content://...`).
    t: String,
    /// Document ID / relative path inside the tree.
    d: String,
    /// Original display name.
    n: String,
    /// Access mode (`viewer` or `editor`).
    m: String,
}

#[derive(Default)]
struct State {
    handle: Option<Handle>,
    conn_key: Option<i64>,
    registered: bool,
    last_label: String,
    last_error: Option<String>,
    /// Tracks recently hydrated/written paths so the watcher does not echo them back to the phone.
    suppress: HashMap<PathBuf, Instant>,
    /// Maps relative folder paths under `sync_root` to `(tree, doc, mode)` for Editor writeback.
    dir_meta: HashMap<String, (String, String, String)>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State::default()))
}

fn off_flag() -> PathBuf {
    crate::state_dir().join("explorer-off")
}

pub fn is_enabled() -> bool {
    !off_flag().exists()
}

pub fn sync_root() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(crate::state_dir);
    base.join("phone-bridge").join("Phone")
}

fn icon_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(crate::state_dir);
    let p = base.join("phone-bridge").join("bin").join("icon.ico");
    if p.is_file() {
        return p;
    }
    let beside = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("icon.ico")));
    if let Some(b) = beside {
        if b.is_file() {
            return b;
        }
    }
    let fallback = crate::state_dir().join("icon.ico");
    if !fallback.is_file() {
        let _ = fs::write(&fallback, include_bytes!("../assets/icon.ico"));
    }
    fallback
}

pub fn current_label() -> String {
    if let Some(target) = crate::send_target() {
        let name = crate::device_display_name(&target);
        if !name.is_empty() && name != "Phone" {
            return name;
        }
    }
    "Phone Bridge Link".into()
}

pub fn status_json() -> Value {
    let st = state().lock().unwrap();
    serde_json::json!({
        "enabled": is_enabled(),
        "registered": st.registered,
        "connected": st.conn_key.is_some(),
        "path": sync_root().display().to_string(),
        "label": if st.last_label.is_empty() { current_label() } else { st.last_label.clone() },
        "error": st.last_error.clone(),
    })
}

pub fn start(handle: Handle) {
    state().lock().unwrap().handle = Some(handle);
    if is_enabled() {
        std::thread::spawn(|| {
            if let Err(e) = enable_inner() {
                crate::log(&format!("explorer sync: {e}"));
                state().lock().unwrap().last_error = Some(e);
            }
        });
    }
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    if on {
        let _ = fs::remove_file(off_flag());
        enable_inner()
    } else {
        let _ = fs::write(off_flag(), "");
        disable_inner();
        Ok(())
    }
}

pub fn update_label(label: &str) {
    if !is_enabled() {
        return;
    }
    let clean = crate::clean_label(label, 48);
    if clean.is_empty() {
        return;
    }
    let mut st = state().lock().unwrap();
    if st.last_label == clean {
        return;
    }
    st.last_label = clean.clone();
    drop(st);
    register_nav_pane(&clean, &sync_root(), &icon_path());
}

pub fn open_in_explorer() -> Result<(), String> {
    let root = sync_root();
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    std::process::Command::new("explorer.exe")
        .arg(&root)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Refreshes the top-level root placeholders when the phone connects or permissions change.
pub fn refresh_roots() {
    if !is_enabled() {
        return;
    }
    let label = current_label();
    update_label(&label);
    let root = sync_root();
    if root.is_dir() {
        let _ = fs::read_dir(&root); // triggers Explorer/cfapi population lazily
    }
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn ms_to_filetime(ms: i64) -> i64 {
    if ms <= 0 {
        return 0;
    }
    (ms / 1000 + UNIX_TO_FILETIME_SECS) * 10_000_000 + (ms % 1000) * 10_000
}

fn enable_inner() -> Result<(), String> {
    let root = sync_root();
    fs::create_dir_all(&root).map_err(|e| format!("create sync root: {e}"))?;
    let label = current_label();
    register_nav_pane(&label, &root, &icon_path());
    {
        let mut st = state().lock().unwrap();
        st.last_label = label;
        st.last_error = None;
    }

    let root_w = wide_z(&root.display().to_string());
    let prov_name = wide_z("Phone Bridge Link");
    let prov_ver = wide_z(env!("CARGO_PKG_VERSION"));
    let reg = CF_SYNC_REGISTRATION {
        StructSize: std::mem::size_of::<CF_SYNC_REGISTRATION>() as u32,
        ProviderName: PCWSTR(prov_name.as_ptr()),
        ProviderVersion: PCWSTR(prov_ver.as_ptr()),
        ProviderId: PROVIDER_GUID,
        ..Default::default()
    };
    let policies = CF_SYNC_POLICIES {
        StructSize: std::mem::size_of::<CF_SYNC_POLICIES>() as u32,
        Hydration: CF_HYDRATION_POLICY {
            Primary: CF_HYDRATION_POLICY_FULL,
            Modifier: CF_HYDRATION_POLICY_MODIFIER_NONE,
        },
        Population: CF_POPULATION_POLICY {
            Primary: CF_POPULATION_POLICY_FULL,
            Modifier: CF_POPULATION_POLICY_MODIFIER_NONE,
        },
        InSync: CF_INSYNC_POLICY_PRESERVE_INSYNC_FOR_SYNC_ENGINE,
        HardLink: CF_HARDLINK_POLICY_NONE,
        PlaceholderManagement: CF_PLACEHOLDER_MANAGEMENT_POLICY_DEFAULT,
    };

    unsafe {
        // Re-register cleanly if an earlier version/path registered it.
        let _ = CfRegisterSyncRoot(PCWSTR(root_w.as_ptr()), &reg, &policies, CF_REGISTER_FLAG_NONE);
        state().lock().unwrap().registered = true;

        let table = [
            CF_CALLBACK_REGISTRATION {
                Type: CF_CALLBACK_TYPE_FETCH_PLACEHOLDERS,
                Callback: Some(on_fetch_placeholders),
            },
            CF_CALLBACK_REGISTRATION {
                Type: CF_CALLBACK_TYPE_FETCH_DATA,
                Callback: Some(on_fetch_data),
            },
            CF_CALLBACK_REGISTRATION {
                Type: CF_CALLBACK_TYPE_NONE,
                Callback: None,
            },
        ];
        match CfConnectSyncRoot(
            PCWSTR(root_w.as_ptr()),
            table.as_ptr(),
            None,
            CF_CONNECT_FLAG_REQUIRE_PROCESS_INFO | CF_CONNECT_FLAG_REQUIRE_FULL_FILE_PATH,
        ) {
            Ok(key) => {
                let mut st = state().lock().unwrap();
                if let Some(old) = st.conn_key.take() {
                    let _ = CfDisconnectSyncRoot(CF_CONNECTION_KEY(old));
                }
                st.conn_key = Some(key.0);
                crate::log("explorer cloud files sync connected");
            }
            Err(e) => {
                let msg = format!("cfapi connect skipped ({e}); pinned folder remains active");
                crate::log(&msg);
                state().lock().unwrap().last_error = Some(msg);
            }
        }
    }
    start_watcher();
    Ok(())
}

/// Maps a relative path under `sync_root` to its nearest tracked parent `(tree, parent_doc, mode, rel_name)`.
fn lookup_parent_meta(rel_path: &str) -> Option<(String, String, String, String)> {
    let norm = rel_path.replace('\\', "/").trim_matches('/').to_string();
    let (parent, name) = match norm.rsplit_once('/') {
        Some((p, n)) => (p, n),
        None => return None,
    };
    let st = state().lock().unwrap();
    let (tree, doc, mode) = st.dir_meta.get(parent)?.clone();
    Some((tree, doc, mode, name.to_string()))
}

fn is_suppressed(full_path: &Path) -> bool {
    let mut st = state().lock().unwrap();
    let now = Instant::now();
    st.suppress.retain(|_, until| *until > now);
    st.suppress.contains_key(full_path)
}

fn start_watcher() {
    static STARTED: OnceLock<()> = OnceLock::new();
    if STARTED.get().is_some() {
        return;
    }
    let _ = STARTED.set(());
    std::thread::spawn(|| {
        use windows::Win32::{
            Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
            Storage::FileSystem::{
                CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED,
                FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
                FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME,
                FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
                FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
                OPEN_EXISTING,
            },
        };
        let root = sync_root();
        let root_w = wide_z(&root.display().to_string());
        let dir_handle = unsafe {
            CreateFileW(
                PCWSTR(root_w.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                None,
            )
        };
        let Ok(h) = dir_handle else { return };
        if h == INVALID_HANDLE_VALUE {
            return;
        }
        let mut buf = vec![0u8; 64 * 1024];
        let mut pending_rename_old: Option<String> = None;
        while is_enabled() {
            let mut bytes_ret = 0u32;
            let ok = unsafe {
                ReadDirectoryChangesW(
                    h,
                    buf.as_mut_ptr() as *mut core::ffi::c_void,
                    buf.len() as u32,
                    true,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_LAST_WRITE,
                    Some(&mut bytes_ret),
                    None,
                    None,
                )
            };
            if ok.is_err() || bytes_ret == 0 {
                std::thread::sleep(Duration::from_millis(400));
                continue;
            }
            let Some(rt) = state().lock().unwrap().handle.clone() else { continue };
            let mut offset = 0usize;
            while offset + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() <= bytes_ret as usize {
                let info = unsafe { &*(buf.as_ptr().add(offset) as *const FILE_NOTIFY_INFORMATION) };
                let name_bytes = info.FileNameLength as usize;
                if offset + 12 + name_bytes > bytes_ret as usize {
                    break;
                }
                let name_len = name_bytes / 2;
                let name_slice = unsafe { std::slice::from_raw_parts(info.FileName.as_ptr(), name_len) };
                let rel = String::from_utf16_lossy(name_slice);
                let full = root.join(&rel);
                if !is_suppressed(&full) && !rel.ends_with(".part") && !rel.ends_with(".tmp") {
                    match info.Action {
                        FILE_ACTION_RENAMED_OLD_NAME => {
                            pending_rename_old = Some(rel);
                        }
                        FILE_ACTION_RENAMED_NEW_NAME => {
                            if let Some(old_rel) = pending_rename_old.take() {
                                handle_rename(&rt, &old_rel, &rel);
                            }
                        }
                        FILE_ACTION_ADDED | FILE_ACTION_MODIFIED => {
                            handle_upsert(&rt, &rel, &full);
                        }
                        FILE_ACTION_REMOVED => {
                            handle_remove(&rt, &rel);
                        }
                        _ => {}
                    }
                }
                if info.NextEntryOffset == 0 {
                    break;
                }
                offset += info.NextEntryOffset as usize;
            }
        }
        unsafe {
            let _ = CloseHandle(h);
        }
    });
}

fn handle_upsert(rt: &Handle, rel: &str, full: &Path) {
    let Some((tree, parent_doc, mode, name)) = lookup_parent_meta(rel) else { return };
    if mode != "editor" {
        return;
    }
    let Ok(meta) = fs::metadata(full) else { return };
    if meta.is_dir() {
        let rt = rt.clone();
        let rel_key = rel.replace('\\', "/");
        std::thread::spawn(move || {
            if let Ok(raw) = rt.block_on(crate::pfs::request_mkdir(&tree, &parent_doc, &name)) {
                if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                    if let Some(id) = v.get("id").and_then(|x| x.as_str()) {
                        let mut st = state().lock().unwrap();
                        if st.dir_meta.len() > 2000 {
                            st.dir_meta.clear();
                        }
                        st.dir_meta.insert(rel_key, (tree, id.to_string(), mode));
                    }
                }
            }
        });
        return;
    }
    if !meta.is_file() {
        return;
    }
    // Skip unhydrated cloud placeholders (recall-on-data-access attribute = 0x0040_0000).
    use std::os::windows::fs::MetadataExt;
    if meta.file_attributes() & 0x0040_0000 != 0 {
        return;
    }
    // Coalesce burst modify events for the same file (500 ms debounce).
    let full_buf = full.to_path_buf();
    let should_spawn = {
        let mut st = state().lock().unwrap();
        let now = Instant::now();
        if st.suppress.get(&full_buf).is_some_and(|until| *until > now) {
            false
        } else {
            st.suppress.insert(full_buf.clone(), now + Duration::from_millis(600));
            true
        }
    };
    if !should_spawn {
        return;
    }
    let rt = rt.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        let _ = rt.block_on(crate::pfs::request_put_path(&tree, &parent_doc, &name, full_buf, true, false));
    });
}

fn handle_rename(rt: &Handle, old_rel: &str, new_rel: &str) {
    let Some((tree, _parent_doc, mode, _old_name)) = lookup_parent_meta(old_rel) else { return };
    if mode != "editor" {
        return;
    }
    let old_key = old_rel.replace('\\', "/");
    let new_name = new_rel.replace('\\', "/").rsplit('/').next().unwrap_or("").to_string();
    let doc = state().lock().unwrap().dir_meta.get(&old_key).map(|x| x.1.clone());
    if let Some(d) = doc {
        let rt = rt.clone();
        std::thread::spawn(move || {
            let _ = rt.block_on(crate::pfs::request_rename(&tree, &d, &new_name));
        });
    }
}

fn handle_remove(rt: &Handle, rel: &str) {
    let key = rel.replace('\\', "/");
    let entry = state().lock().unwrap().dir_meta.remove(&key);
    if let Some((tree, doc, mode)) = entry {
        if mode == "editor" {
            let rt = rt.clone();
            std::thread::spawn(move || {
                let _ = rt.block_on(crate::pfs::request_delete(&tree, &doc));
            });
        }
    }
}

fn disable_inner() {
    let key = state().lock().unwrap().conn_key.take();
    if let Some(k) = key {
        unsafe {
            let _ = CfDisconnectSyncRoot(CF_CONNECTION_KEY(k));
        }
    }
    let root = sync_root();
    let root_w = wide_z(&root.display().to_string());
    unsafe {
        let _ = CfUnregisterSyncRoot(PCWSTR(root_w.as_ptr()));
    }
    state().lock().unwrap().registered = false;
    unregister_nav_pane();
    crate::log("explorer sync disabled");
}

fn reg_add(key: &str, name: Option<&str>, kind: &str, val: &str) {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new("reg");
    c.creation_flags(0x0800_0000);
    c.args(["add", key, "/f", "/t", kind, "/d", val]);
    match name {
        Some(n) => c.args(["/v", n]),
        None => c.arg("/ve"),
    };
    let _ = c.output();
}

fn reg_del(key: &str, name: Option<&str>) {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new("reg");
    c.creation_flags(0x0800_0000);
    c.args(["delete", key, "/f"]);
    if let Some(n) = name {
        c.args(["/v", n]);
    }
    let _ = c.output();
}

/// Pins the phone folder into File Explorer's left navigation pane (just like OPPO Find X9 / OneDrive)
/// while hiding it from the Desktop so it stays tidy. Strictly per-user (`HKCU`).
fn register_nav_pane(display_name: &str, root: &Path, icon: &Path) {
    let base = format!(r"HKCU\Software\Classes\CLSID\{CLSID}");
    reg_add(&base, None, "REG_SZ", display_name);
    reg_add(&base, Some("System.IsPinnedToNameSpaceTree"), "REG_DWORD", "1");
    reg_add(&base, Some("SortOrderIndex"), "REG_DWORD", "66");
    reg_add(&format!(r"{base}\DefaultIcon"), None, "REG_SZ", &format!("{},0", icon.display()));
    reg_add(&format!(r"{base}\InProcServer32"), None, "REG_EXPAND_SZ", r"%SystemRoot%\System32\shell32.dll");
    reg_add(&format!(r"{base}\InProcServer32"), Some("ThreadingModel"), "REG_SZ", "Both");
    reg_add(&format!(r"{base}\Instance"), Some("CLSID"), "REG_SZ", "{0E5AAE11-A475-4c5b-AB00-C66DE400274E}");
    reg_add(&format!(r"{base}\Instance\InitPropertyBag"), Some("Attributes"), "REG_DWORD", "17");
    reg_add(&format!(r"{base}\Instance\InitPropertyBag"), Some("TargetFolderPath"), "REG_SZ", &root.display().to_string());
    reg_add(&format!(r"{base}\ShellFolder"), Some("FolderValueFlags"), "REG_DWORD", "40");
    reg_add(&format!(r"{base}\ShellFolder"), Some("Attributes"), "REG_DWORD", "4034920525"); // 0xf080004d
    reg_add(&format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace\{CLSID}"), None, "REG_SZ", display_name);
    reg_add(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel", Some(CLSID), "REG_DWORD", "1");
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

fn unregister_nav_pane() {
    reg_del(&format!(r"HKCU\Software\Classes\CLSID\{CLSID}"), None);
    reg_del(&format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace\{CLSID}"), None);
    reg_del(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel", Some(CLSID));
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
}

unsafe fn pcwstr_to_string(p: PCWSTR) -> String {
    if p.0.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *p.0.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p.0, len))
}

unsafe fn read_file_id(info: &CF_CALLBACK_INFO) -> Option<FileId> {
    if info.FileIdentity.is_null() || info.FileIdentityLength == 0 {
        return None;
    }
    let bytes = std::slice::from_raw_parts(info.FileIdentity as *const u8, info.FileIdentityLength as usize);
    serde_json::from_slice(bytes).ok()
}

fn exec_placeholders_err(conn: CF_CONNECTION_KEY, transfer_key: i64, status: NTSTATUS) {
    let op_info = CF_OPERATION_INFO {
        StructSize: std::mem::size_of::<CF_OPERATION_INFO>() as u32,
        Type: CF_OPERATION_TYPE_TRANSFER_PLACEHOLDERS,
        ConnectionKey: conn,
        TransferKey: transfer_key,
        ..Default::default()
    };
    let mut op_params = CF_OPERATION_PARAMETERS {
        ParamSize: std::mem::size_of::<CF_OPERATION_PARAMETERS>() as u32,
        Anonymous: CF_OPERATION_PARAMETERS_0 {
            TransferPlaceholders: CF_OPERATION_PARAMETERS_0_4 {
                Flags: CF_OPERATION_TRANSFER_PLACEHOLDERS_FLAG_NONE,
                CompletionStatus: status,
                PlaceholderTotalCount: 0,
                PlaceholderArray: std::ptr::null_mut(),
                PlaceholderCount: 0,
                EntriesProcessed: 0,
            },
        },
    };
    unsafe {
        let _ = CfExecute(&op_info, &mut op_params);
    }
}

unsafe extern "system" fn on_fetch_placeholders(
    info: *const CF_CALLBACK_INFO,
    _params: *const CF_CALLBACK_PARAMETERS,
) {
    if info.is_null() {
        return;
    }
    let info = &*info;
    let conn = info.ConnectionKey;
    let tkey = info.TransferKey;
    let parent_id = read_file_id(info);
    let norm_path = pcwstr_to_string(info.NormalizedPath);
    let Some(handle) = state().lock().unwrap().handle.clone() else {
        exec_placeholders_err(conn, tkey, STATUS_UNSUCCESSFUL);
        return;
    };

    std::thread::spawn(move || {
        let json_res = handle.block_on(async {
            match parent_id {
                None => crate::pfs::request_roots().await,
                Some(ref fid) => crate::pfs::request_list(&fid.t, &fid.d).await,
            }
        });
        let raw = match json_res {
            Ok(s) => s,
            Err(_) => {
                exec_placeholders_err(conn, tkey, STATUS_UNSUCCESSFUL);
                return;
            }
        };
        let Ok(arr) = serde_json::from_str::<Vec<Value>>(&raw) else {
            exec_placeholders_err(conn, tkey, STATUS_UNSUCCESSFUL);
            return;
        };

        let root_str = sync_root().display().to_string();
        let rel_dir = norm_path
            .strip_prefix(&root_str)
            .unwrap_or("")
            .trim_start_matches(['\\', '/'])
            .replace('\\', "/");

        let mut names_w: Vec<Vec<u16>> = Vec::with_capacity(arr.len());
        let mut ids_b: Vec<Vec<u8>> = Vec::with_capacity(arr.len());
        let mut meta_updates: Vec<(String, String, String, String)> = Vec::new();
        let mut entries: Vec<(bool, u64, i64, bool)> = Vec::with_capacity(arr.len());

        for item in arr {
            let name = item.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            let tree = item.get("tree").and_then(|v| v.as_str()).unwrap_or("");
            let doc = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
            let dir = item.get("dir").and_then(|v| v.as_bool()).unwrap_or(false);
            let mode = item.get("mode").and_then(|v| v.as_str()).unwrap_or("viewer");
            let size = item.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            let mod_ms = item.get("modified").and_then(|v| v.as_i64()).unwrap_or(0);
            if name.is_empty() || tree.is_empty() || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
                continue;
            }
            if !dir && crate::pfs::is_blocked(name) {
                continue;
            }
            let fid = FileId { t: tree.into(), d: doc.into(), n: name.into(), m: mode.into() };
            let Ok(id_bytes) = serde_json::to_vec(&fid) else { continue };
            if dir {
                let child_rel = if rel_dir.is_empty() { name.to_string() } else { format!("{rel_dir}/{name}") };
                meta_updates.push((child_rel, tree.into(), doc.into(), mode.into()));
            }
            names_w.push(wide_z(name));
            ids_b.push(id_bytes);
            entries.push((dir, size, mod_ms, mode != "editor"));
        }

        if !meta_updates.is_empty() {
            let mut st = state().lock().unwrap();
            for (k, t, d, m) in meta_updates {
                st.dir_meta.insert(k, (t, d, m));
            }
        }

        let mut placeholders: Vec<CF_PLACEHOLDER_CREATE_INFO> = Vec::with_capacity(entries.len());
        for i in 0..entries.len() {
            let (dir, size, mod_ms, ro) = entries[i];
            let mut attr = if dir { FILE_ATTRIBUTE_DIRECTORY.0 } else { FILE_ATTRIBUTE_NORMAL.0 };
            if ro {
                attr |= FILE_ATTRIBUTE_READONLY.0;
            }
            let ft = ms_to_filetime(mod_ms);
            placeholders.push(CF_PLACEHOLDER_CREATE_INFO {
                RelativeFileName: PCWSTR(names_w[i].as_ptr()),
                FsMetadata: CF_FS_METADATA {
                    BasicInfo: FILE_BASIC_INFO {
                        CreationTime: ft,
                        LastAccessTime: ft,
                        LastWriteTime: ft,
                        ChangeTime: ft,
                        FileAttributes: attr,
                    },
                    FileSize: if dir { 0 } else { size as i64 },
                },
                FileIdentity: ids_b[i].as_ptr() as *const core::ffi::c_void,
                FileIdentityLength: ids_b[i].len() as u32,
                Flags: CF_PLACEHOLDER_CREATE_FLAG_MARK_IN_SYNC,
                Result: windows::core::HRESULT(0),
                CreateUsn: 0,
            });
        }

        let count = placeholders.len() as u32;
        let op_info = CF_OPERATION_INFO {
            StructSize: std::mem::size_of::<CF_OPERATION_INFO>() as u32,
            Type: CF_OPERATION_TYPE_TRANSFER_PLACEHOLDERS,
            ConnectionKey: conn,
            TransferKey: tkey,
            ..Default::default()
        };
        let mut op_params = CF_OPERATION_PARAMETERS {
            ParamSize: std::mem::size_of::<CF_OPERATION_PARAMETERS>() as u32,
            Anonymous: CF_OPERATION_PARAMETERS_0 {
                TransferPlaceholders: CF_OPERATION_PARAMETERS_0_4 {
                    Flags: CF_OPERATION_TRANSFER_PLACEHOLDERS_FLAG_DISABLE_ON_DEMAND_POPULATION,
                    CompletionStatus: STATUS_SUCCESS,
                    PlaceholderTotalCount: count as i64,
                    PlaceholderArray: if placeholders.is_empty() { std::ptr::null_mut() } else { placeholders.as_mut_ptr() },
                    PlaceholderCount: count,
                    EntriesProcessed: 0,
                },
            },
        };
        let _ = CfExecute(&op_info, &mut op_params);
    });
}

fn exec_data_err(conn: CF_CONNECTION_KEY, transfer_key: i64, offset: i64, length: i64, status: NTSTATUS) {
    let op_info = CF_OPERATION_INFO {
        StructSize: std::mem::size_of::<CF_OPERATION_INFO>() as u32,
        Type: CF_OPERATION_TYPE_TRANSFER_DATA,
        ConnectionKey: conn,
        TransferKey: transfer_key,
        ..Default::default()
    };
    let mut op_params = CF_OPERATION_PARAMETERS {
        ParamSize: std::mem::size_of::<CF_OPERATION_PARAMETERS>() as u32,
        Anonymous: CF_OPERATION_PARAMETERS_0 {
            TransferData: CF_OPERATION_PARAMETERS_0_0 {
                Flags: CF_OPERATION_TRANSFER_DATA_FLAG_NONE,
                CompletionStatus: status,
                Buffer: std::ptr::null(),
                Offset: offset,
                Length: length,
            },
        },
    };
    unsafe {
        let _ = CfExecute(&op_info, &mut op_params);
    }
}

unsafe extern "system" fn on_fetch_data(
    info: *const CF_CALLBACK_INFO,
    params: *const CF_CALLBACK_PARAMETERS,
) {
    if info.is_null() || params.is_null() {
        return;
    }
    let info = &*info;
    let conn = info.ConnectionKey;
    let tkey = info.TransferKey;
    let req = (*params).Anonymous.FetchData;
    let req_off = req.RequiredFileOffset;
    let req_len = req.RequiredLength;
    let file_size = info.FileSize.max(0) as u64;
    let norm = pcwstr_to_string(info.NormalizedPath);
    let Some(fid) = read_file_id(info) else {
        exec_data_err(conn, tkey, req_off, req_len, STATUS_UNSUCCESSFUL);
        return;
    };
    if crate::pfs::is_blocked(&fid.n) {
        exec_data_err(conn, tkey, req_off, req_len, STATUS_ACCESS_DENIED);
        return;
    }
    let Some(handle) = state().lock().unwrap().handle.clone() else {
        exec_data_err(conn, tkey, req_off, req_len, STATUS_UNSUCCESSFUL);
        return;
    };

    std::thread::spawn(move || {
        let res = handle.block_on(crate::pfs::request_fetch_temp(&fid.t, &fid.d, &fid.n, file_size));
        let Ok((_tok, path, actual_len)) = res else {
            exec_data_err(conn, tkey, req_off, req_len, STATUS_UNSUCCESSFUL);
            return;
        };
        if !norm.is_empty() {
            state().lock().unwrap().suppress.insert(PathBuf::from(&norm), Instant::now() + Duration::from_secs(6));
        }
        let Ok(mut f) = fs::File::open(&path) else {
            exec_data_err(conn, tkey, req_off, req_len, STATUS_UNSUCCESSFUL);
            return;
        };
        use std::io::{Read, Seek, SeekFrom};
        let end = (req_off + req_len).min(actual_len as i64);
        let mut pos = req_off;
        if f.seek(SeekFrom::Start(pos as u64)).is_err() {
            exec_data_err(conn, tkey, req_off, req_len, STATUS_UNSUCCESSFUL);
            return;
        }
        let mut buf = vec![0u8; 256 * 1024];
        while pos < end {
            let want = ((end - pos) as usize).min(buf.len());
            let Ok(n) = f.read(&mut buf[..want]) else {
                exec_data_err(conn, tkey, pos, end - pos, STATUS_UNSUCCESSFUL);
                return;
            };
            if n == 0 {
                break;
            }
            let op_info = CF_OPERATION_INFO {
                StructSize: std::mem::size_of::<CF_OPERATION_INFO>() as u32,
                Type: CF_OPERATION_TYPE_TRANSFER_DATA,
                ConnectionKey: conn,
                TransferKey: tkey,
                ..Default::default()
            };
            let mut op_params = CF_OPERATION_PARAMETERS {
                ParamSize: std::mem::size_of::<CF_OPERATION_PARAMETERS>() as u32,
                Anonymous: CF_OPERATION_PARAMETERS_0 {
                    TransferData: CF_OPERATION_PARAMETERS_0_0 {
                        Flags: CF_OPERATION_TRANSFER_DATA_FLAG_NONE,
                        CompletionStatus: STATUS_SUCCESS,
                        Buffer: buf.as_ptr() as *const core::ffi::c_void,
                        Offset: pos,
                        Length: n as i64,
                    },
                },
            };
            if CfExecute(&op_info, &mut op_params).is_err() {
                return;
            }
            pos += n as i64;
        }
    });
}

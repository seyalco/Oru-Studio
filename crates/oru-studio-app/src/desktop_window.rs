//! Native standalone desktop window shell for Oru Studio.
//!
//! On Linux (Wayland/X11, KDE Plasma, GNOME, etc.), dynamically loads the system's installed
//! GTK3 + WebKit2GTK (`libwebkit2gtk-4.1.so.0` / `libwebkit2gtk-4.0.so.37`) at runtime with zero
//! compile-time `-devel` header requirements, opening a dedicated native OS window with:
//! - Proper Wayland `app_id` & X11 `WM_CLASS` (`oru-studio`) matching `oru-studio.desktop`
//! - Persistent `localStorage` & cache directory under `~/.local/share/oru-studio/webview/`
//! - Hardware-accelerated compositing & smooth scrolling (override with `ORU_HW_ACCEL=0`)
//! - External links (`https://...`, `target="_blank"`) routed immediately to `xdg-open`
//! - Native GTK Save File dialog for `<a download>` and attachment downloads
//! - Built-in microphone/WebAudio permissions for live voice memo recording on `127.0.0.1`
//! - Clean server shutdown the instant the native window is closed (zero lingering ports!)

use std::path::Path;

#[derive(Debug)]
#[allow(dead_code)]
pub enum NativeWindowOutcome {
    /// Native desktop window opened and was closed cleanly by the user.
    ClosedByUser,
    /// Native WebView runtime was unavailable on this host (caller may fall back to browser/headless).
    Unavailable(String),
}

#[cfg(target_os = "linux")]
pub fn run_native_window(url: &str, title: &str, data_dir: &Path) -> NativeWindowOutcome {
    linux_webkit::run(url, title, data_dir)
}

#[cfg(not(target_os = "linux"))]
pub fn run_native_window(_url: &str, _title: &str, _data_dir: &Path) -> NativeWindowOutcome {
    NativeWindowOutcome::Unavailable(
        "native inline GTK/WebKit window is Linux-only; use platform bundle or --web on this OS"
            .to_string(),
    )
}

#[cfg(target_os = "linux")]
mod linux_webkit {
    use super::NativeWindowOutcome;
    use std::ffi::{c_char, c_int, c_ulong, c_void, CStr, CString};
    use std::path::Path;
    use std::ptr;
    use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
    use std::sync::OnceLock;

    const RTLD_LAZY: c_int = 0x0001;
    const RTLD_GLOBAL: c_int = 0x0100;
    const GTK_WINDOW_TOPLEVEL: c_int = 0;
    const GTK_WIN_POS_CENTER: c_int = 1;
    const GTK_FILE_CHOOSER_ACTION_SAVE: c_int = 1;
    const GTK_RESPONSE_ACCEPT: c_int = -3;
    const GTK_RESPONSE_CANCEL: c_int = -6;

    extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    static ALLOWED_ORIGIN: OnceLock<String> = OnceLock::new();
    static DOWNLOADS_DIR: OnceLock<CString> = OnceLock::new();

    static GTK_WINDOW_PTR: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static GTK_MAIN_QUIT_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static G_SIGNAL_CONNECT_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static G_FREE_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

    static WEBKIT_ALLOW_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static G_TYPE_IS_A_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static USER_MEDIA_GTYPE: AtomicUsize = AtomicUsize::new(0);

    static NAV_DECISION_GET_ACTION_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static NAV_ACTION_GET_REQUEST_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static URI_REQUEST_GET_URI_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static POLICY_IGNORE_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static POLICY_DOWNLOAD_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static RESP_MIME_SUPPORTED_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

    static DOWNLOAD_SET_DEST_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static DOWNLOAD_CANCEL_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static FILE_CHOOSER_NEW_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static FILE_CHOOSER_SET_NAME_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static FILE_CHOOSER_SET_FOLDER_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static FILE_CHOOSER_SET_OVERWRITE_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static FILE_CHOOSER_GET_URI_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static GTK_DIALOG_RUN_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static GTK_WIDGET_DESTROY_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

    fn open_external_url(uri: &str) {
        let trimmed = uri.trim();
        if trimmed.is_empty() {
            return;
        }
        let owned = trimmed.to_string();
        std::thread::spawn(move || {
            let _ = std::process::Command::new("xdg-open").arg(&owned).spawn();
        });
    }

    fn is_internal_uri(uri: &str) -> bool {
        let lower = uri.trim().to_ascii_lowercase();
        if lower.is_empty()
            || lower == "about:blank"
            || lower.starts_with("blob:")
            || lower.starts_with("data:")
        {
            return true;
        }
        if let Some(allowed) = ALLOWED_ORIGIN.get() {
            let prefix = format!("{allowed}/");
            return lower == *allowed || lower.starts_with(&prefix);
        }
        lower.starts_with("http://127.0.0.1:") || lower.starts_with("http://localhost:")
    }

    unsafe fn extract_uri_from_nav_action(nav_action: *mut c_void) -> Option<String> {
        if nav_action.is_null() {
            return None;
        }
        let get_req_p = NAV_ACTION_GET_REQUEST_FN.load(Ordering::Relaxed);
        let get_uri_p = URI_REQUEST_GET_URI_FN.load(Ordering::Relaxed);
        if get_req_p.is_null() || get_uri_p.is_null() {
            return None;
        }
        let get_req: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
            std::mem::transmute(get_req_p);
        let get_uri: unsafe extern "C" fn(*mut c_void) -> *const c_char =
            std::mem::transmute(get_uri_p);
        let req = get_req(nav_action);
        if req.is_null() {
            return None;
        }
        let raw = get_uri(req);
        if raw.is_null() {
            return None;
        }
        CStr::from_ptr(raw).to_str().ok().map(str::to_owned)
    }

    unsafe extern "C" fn on_window_destroy(_widget: *mut c_void, _data: *mut c_void) {
        GTK_WINDOW_PTR.store(ptr::null_mut(), Ordering::Relaxed);
        let f = GTK_MAIN_QUIT_FN.load(Ordering::Relaxed);
        if !f.is_null() {
            let quit: unsafe extern "C" fn() = std::mem::transmute(f);
            quit();
        }
    }

    unsafe extern "C" fn on_webview_close(_webview: *mut c_void, _data: *mut c_void) {
        let win = GTK_WINDOW_PTR.load(Ordering::Relaxed);
        let destroy_p = GTK_WIDGET_DESTROY_FN.load(Ordering::Relaxed);
        if !win.is_null() && !destroy_p.is_null() {
            let destroy: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(destroy_p);
            destroy(win);
        }
    }

    unsafe extern "C" fn on_create_webview(
        _webview: *mut c_void,
        nav_action: *mut c_void,
        _data: *mut c_void,
    ) -> *mut c_void {
        if let Some(uri) = extract_uri_from_nav_action(nav_action) {
            open_external_url(&uri);
        }
        ptr::null_mut()
    }

    unsafe extern "C" fn on_decide_policy(
        _webview: *mut c_void,
        decision: *mut c_void,
        decision_type: c_int,
        _data: *mut c_void,
    ) -> c_int {
        // 0 = NAVIGATION_ACTION, 1 = NEW_WINDOW_ACTION, 2 = RESPONSE
        if decision_type == 0 || decision_type == 1 {
            let get_act_p = NAV_DECISION_GET_ACTION_FN.load(Ordering::Relaxed);
            let ignore_p = POLICY_IGNORE_FN.load(Ordering::Relaxed);
            if !get_act_p.is_null() && !ignore_p.is_null() && !decision.is_null() {
                let get_act: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
                    std::mem::transmute(get_act_p);
                let action = get_act(decision);
                if let Some(uri) = extract_uri_from_nav_action(action) {
                    if decision_type == 1 || !is_internal_uri(&uri) {
                        open_external_url(&uri);
                        let ignore: unsafe extern "C" fn(*mut c_void) =
                            std::mem::transmute(ignore_p);
                        ignore(decision);
                        return 1;
                    }
                }
            }
            return 0;
        }
        if decision_type == 2 {
            let mime_ok_p = RESP_MIME_SUPPORTED_FN.load(Ordering::Relaxed);
            let dl_p = POLICY_DOWNLOAD_FN.load(Ordering::Relaxed);
            if !mime_ok_p.is_null() && !dl_p.is_null() && !decision.is_null() {
                let mime_ok: unsafe extern "C" fn(*mut c_void) -> c_int =
                    std::mem::transmute(mime_ok_p);
                if mime_ok(decision) == 0 {
                    let dl: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(dl_p);
                    dl(decision);
                    return 1;
                }
            }
        }
        0
    }

    unsafe extern "C" fn on_download_decide_destination(
        download: *mut c_void,
        suggested_filename: *const c_char,
        _data: *mut c_void,
    ) -> c_int {
        let set_dest_p = DOWNLOAD_SET_DEST_FN.load(Ordering::Relaxed);
        let cancel_p = DOWNLOAD_CANCEL_FN.load(Ordering::Relaxed);
        let new_dlg_p = FILE_CHOOSER_NEW_FN.load(Ordering::Relaxed);
        let run_dlg_p = GTK_DIALOG_RUN_FN.load(Ordering::Relaxed);
        let get_uri_p = FILE_CHOOSER_GET_URI_FN.load(Ordering::Relaxed);
        let destroy_p = GTK_WIDGET_DESTROY_FN.load(Ordering::Relaxed);
        let g_free_p = G_FREE_FN.load(Ordering::Relaxed);
        if download.is_null()
            || set_dest_p.is_null()
            || cancel_p.is_null()
            || new_dlg_p.is_null()
            || run_dlg_p.is_null()
            || get_uri_p.is_null()
            || destroy_p.is_null()
            || g_free_p.is_null()
        {
            return 0;
        }

        let new_dlg: unsafe extern "C" fn(
            *const c_char,
            *mut c_void,
            c_int,
            *const c_char,
            c_int,
            *const c_char,
            c_int,
            *const c_char,
        ) -> *mut c_void = std::mem::transmute(new_dlg_p);
        let run_dlg: unsafe extern "C" fn(*mut c_void) -> c_int = std::mem::transmute(run_dlg_p);
        let get_uri: unsafe extern "C" fn(*mut c_void) -> *mut c_char =
            std::mem::transmute(get_uri_p);
        let set_dest: unsafe extern "C" fn(*mut c_void, *const c_char) =
            std::mem::transmute(set_dest_p);
        let cancel: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(cancel_p);
        let destroy: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(destroy_p);
        let g_free: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(g_free_p);

        let title_c = CString::new("Save File").unwrap();
        let cancel_c = CString::new("Cancel").unwrap();
        let save_c = CString::new("Save").unwrap();
        let parent = GTK_WINDOW_PTR.load(Ordering::Relaxed);

        let dlg = new_dlg(
            title_c.as_ptr(),
            parent,
            GTK_FILE_CHOOSER_ACTION_SAVE,
            cancel_c.as_ptr(),
            GTK_RESPONSE_CANCEL,
            save_c.as_ptr(),
            GTK_RESPONSE_ACCEPT,
            ptr::null(),
        );
        if dlg.is_null() {
            return 0;
        }

        let ov_p = FILE_CHOOSER_SET_OVERWRITE_FN.load(Ordering::Relaxed);
        if !ov_p.is_null() {
            let set_ov: unsafe extern "C" fn(*mut c_void, c_int) = std::mem::transmute(ov_p);
            set_ov(dlg, 1);
        }
        let folder_p = FILE_CHOOSER_SET_FOLDER_FN.load(Ordering::Relaxed);
        if !folder_p.is_null() {
            if let Some(dir_c) = DOWNLOADS_DIR.get() {
                let set_folder: unsafe extern "C" fn(*mut c_void, *const c_char) -> c_int =
                    std::mem::transmute(folder_p);
                set_folder(dlg, dir_c.as_ptr());
            }
        }
        let name_p = FILE_CHOOSER_SET_NAME_FN.load(Ordering::Relaxed);
        if !name_p.is_null() && !suggested_filename.is_null() {
            let set_name: unsafe extern "C" fn(*mut c_void, *const c_char) =
                std::mem::transmute(name_p);
            set_name(dlg, suggested_filename);
        }

        let resp = run_dlg(dlg);
        if resp == GTK_RESPONSE_ACCEPT {
            let uri_ptr = get_uri(dlg);
            if !uri_ptr.is_null() {
                set_dest(download, uri_ptr);
                g_free(uri_ptr as *mut c_void);
            } else {
                cancel(download);
            }
        } else {
            cancel(download);
        }
        destroy(dlg);
        1
    }

    unsafe extern "C" fn on_download_started(
        _web_ctx: *mut c_void,
        download: *mut c_void,
        _data: *mut c_void,
    ) {
        let conn_p = G_SIGNAL_CONNECT_FN.load(Ordering::Relaxed);
        if !download.is_null() && !conn_p.is_null() {
            let g_signal_connect_data: unsafe extern "C" fn(
                *mut c_void,
                *const c_char,
                *mut c_void,
                *mut c_void,
                *mut c_void,
                c_int,
            ) -> c_ulong = std::mem::transmute(conn_p);
            if let Ok(sig) = CString::new("decide-destination") {
                g_signal_connect_data(
                    download,
                    sig.as_ptr(),
                    on_download_decide_destination as *mut c_void,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    0,
                );
            }
        }
    }

    unsafe extern "C" fn on_permission_request(
        _webview: *mut c_void,
        request: *mut c_void,
        _data: *mut c_void,
    ) -> c_int {
        let allow_ptr = WEBKIT_ALLOW_FN.load(Ordering::Relaxed);
        let is_a_ptr = G_TYPE_IS_A_FN.load(Ordering::Relaxed);
        let media_type = USER_MEDIA_GTYPE.load(Ordering::Relaxed);
        if !allow_ptr.is_null() && !is_a_ptr.is_null() && media_type != 0 && !request.is_null() {
            let is_a: unsafe extern "C" fn(*mut c_void, usize) -> c_int =
                std::mem::transmute(is_a_ptr);
            if is_a(request, media_type) != 0 {
                let allow: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(allow_ptr);
                allow(request);
                return 1;
            }
        }
        0
    }

    unsafe fn load_any(names: &[&str]) -> Option<*mut c_void> {
        for name in names {
            if let Ok(c) = CString::new(*name) {
                let h = dlopen(c.as_ptr(), RTLD_LAZY | RTLD_GLOBAL);
                if !h.is_null() {
                    return Some(h);
                }
            }
        }
        None
    }

    unsafe fn sym(handle: *mut c_void, name: &str) -> Option<*mut c_void> {
        let c = CString::new(name).ok()?;
        let p = dlsym(handle, c.as_ptr());
        if p.is_null() {
            None
        } else {
            Some(p)
        }
    }

    pub fn run(url: &str, title: &str, data_dir: &Path) -> NativeWindowOutcome {
        let has_display = std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var_os("DISPLAY").is_some();
        if !has_display {
            return NativeWindowOutcome::Unavailable(
                "no DISPLAY or WAYLAND_DISPLAY environment detected".to_string(),
            );
        }

        let _ = ALLOWED_ORIGIN.set(url.trim_end_matches('/').to_ascii_lowercase());
        if let Some(dl_dir) = dirs::download_dir().or_else(dirs::home_dir) {
            if let Ok(c) = CString::new(dl_dir.to_string_lossy().as_ref()) {
                let _ = DOWNLOADS_DIR.set(c);
            }
        }

        let webview_data = data_dir.join("webview/data");
        let webview_cache = data_dir.join("webview/cache");
        let _ = std::fs::create_dir_all(&webview_data);
        let _ = std::fs::create_dir_all(&webview_cache);

        unsafe {
            let glib = match load_any(&["libglib-2.0.so.0", "libglib-2.0.so"]) {
                Some(h) => h,
                None => return NativeWindowOutcome::Unavailable("libglib-2.0 not found".into()),
            };
            let gobject = match load_any(&["libgobject-2.0.so.0", "libgobject-2.0.so"]) {
                Some(h) => h,
                None => return NativeWindowOutcome::Unavailable("libgobject-2.0 not found".into()),
            };
            let gtk = match load_any(&["libgtk-3.so.0", "libgtk-3.so"]) {
                Some(h) => h,
                None => return NativeWindowOutcome::Unavailable("libgtk-3 not found".into()),
            };
            let webkit = match load_any(&[
                "libwebkit2gtk-4.1.so.0",
                "libwebkit2gtk-4.1.so",
                "libwebkit2gtk-4.0.so.37",
                "libwebkit2gtk-4.0.so",
            ]) {
                Some(h) => h,
                None => {
                    return NativeWindowOutcome::Unavailable(
                        "libwebkit2gtk-4.1 / 4.0 not found".into(),
                    )
                }
            };

            macro_rules! load_fn {
                ($lib:expr, $name:expr, $ty:ty) => {
                    match sym($lib, $name) {
                        Some(p) => std::mem::transmute::<*mut c_void, $ty>(p),
                        None => {
                            return NativeWindowOutcome::Unavailable(format!(
                                "missing native symbol: {}",
                                $name
                            ))
                        }
                    }
                };
            }

            let g_set_prgname = load_fn!(glib, "g_set_prgname", unsafe extern "C" fn(*const c_char));
            let g_set_app_name =
                load_fn!(glib, "g_set_application_name", unsafe extern "C" fn(*const c_char));
            if let Some(p) = sym(glib, "g_free") {
                G_FREE_FN.store(p, Ordering::Relaxed);
            }
            let g_signal_connect_ptr = match sym(gobject, "g_signal_connect_data") {
                Some(p) => p,
                None => return NativeWindowOutcome::Unavailable("missing g_signal_connect_data".into()),
            };
            G_SIGNAL_CONNECT_FN.store(g_signal_connect_ptr, Ordering::Relaxed);
            let g_signal_connect_data: unsafe extern "C" fn(
                *mut c_void,
                *const c_char,
                *mut c_void,
                *mut c_void,
                *mut c_void,
                c_int,
            ) -> c_ulong = std::mem::transmute(g_signal_connect_ptr);

            let gtk_init_check = load_fn!(
                gtk,
                "gtk_init_check",
                unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) -> c_int
            );
            let gtk_window_new =
                load_fn!(gtk, "gtk_window_new", unsafe extern "C" fn(c_int) -> *mut c_void);
            let gtk_window_set_title = load_fn!(
                gtk,
                "gtk_window_set_title",
                unsafe extern "C" fn(*mut c_void, *const c_char)
            );
            let gtk_window_set_default_size = load_fn!(
                gtk,
                "gtk_window_set_default_size",
                unsafe extern "C" fn(*mut c_void, c_int, c_int)
            );
            let gtk_window_set_position = load_fn!(
                gtk,
                "gtk_window_set_position",
                unsafe extern "C" fn(*mut c_void, c_int)
            );
            let gtk_window_set_icon_name = load_fn!(
                gtk,
                "gtk_window_set_icon_name",
                unsafe extern "C" fn(*mut c_void, *const c_char)
            );
            let gtk_container_add = load_fn!(
                gtk,
                "gtk_container_add",
                unsafe extern "C" fn(*mut c_void, *mut c_void)
            );
            let gtk_widget_show_all =
                load_fn!(gtk, "gtk_widget_show_all", unsafe extern "C" fn(*mut c_void));
            let gtk_main = load_fn!(gtk, "gtk_main", unsafe extern "C" fn());
            let gtk_main_quit_ptr = match sym(gtk, "gtk_main_quit") {
                Some(p) => p,
                None => return NativeWindowOutcome::Unavailable("missing gtk_main_quit".into()),
            };
            GTK_MAIN_QUIT_FN.store(gtk_main_quit_ptr, Ordering::Relaxed);

            // Optional GTK file-chooser symbols for native Save dialog on downloads.
            if let Some(p) = sym(gtk, "gtk_file_chooser_dialog_new") {
                FILE_CHOOSER_NEW_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(gtk, "gtk_file_chooser_set_current_name") {
                FILE_CHOOSER_SET_NAME_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(gtk, "gtk_file_chooser_set_current_folder") {
                FILE_CHOOSER_SET_FOLDER_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(gtk, "gtk_file_chooser_set_do_overwrite_confirmation") {
                FILE_CHOOSER_SET_OVERWRITE_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(gtk, "gtk_file_chooser_get_uri") {
                FILE_CHOOSER_GET_URI_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(gtk, "gtk_dialog_run") {
                GTK_DIALOG_RUN_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(gtk, "gtk_widget_destroy") {
                GTK_WIDGET_DESTROY_FN.store(p, Ordering::Relaxed);
            }

            let webkit_web_view_new =
                load_fn!(webkit, "webkit_web_view_new", unsafe extern "C" fn() -> *mut c_void);
            let webkit_web_view_load_uri = load_fn!(
                webkit,
                "webkit_web_view_load_uri",
                unsafe extern "C" fn(*mut c_void, *const c_char)
            );
            let webkit_web_view_get_settings = load_fn!(
                webkit,
                "webkit_web_view_get_settings",
                unsafe extern "C" fn(*mut c_void) -> *mut c_void
            );

            // Policy, external-link, and download symbols.
            if let Some(p) = sym(webkit, "webkit_navigation_policy_decision_get_navigation_action") {
                NAV_DECISION_GET_ACTION_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(webkit, "webkit_navigation_action_get_request") {
                NAV_ACTION_GET_REQUEST_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(webkit, "webkit_uri_request_get_uri") {
                URI_REQUEST_GET_URI_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(webkit, "webkit_policy_decision_ignore") {
                POLICY_IGNORE_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(webkit, "webkit_policy_decision_download") {
                POLICY_DOWNLOAD_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(webkit, "webkit_response_policy_decision_is_mime_type_supported") {
                RESP_MIME_SUPPORTED_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(webkit, "webkit_download_set_destination") {
                DOWNLOAD_SET_DEST_FN.store(p, Ordering::Relaxed);
            }
            if let Some(p) = sym(webkit, "webkit_download_cancel") {
                DOWNLOAD_CANCEL_FN.store(p, Ordering::Relaxed);
            }

            // Set Wayland app_id & X11 WM_CLASS before gtk_init_check.
            if let Ok(prg) = CString::new("oru-studio") {
                g_set_prgname(prg.as_ptr());
            }
            if let Ok(app_name) = CString::new(title) {
                g_set_app_name(app_name.as_ptr());
            }

            if gtk_init_check(ptr::null_mut(), ptr::null_mut()) == 0 {
                return NativeWindowOutcome::Unavailable("gtk_init_check returned false".into());
            }

            let mut web_ctx: *mut c_void = ptr::null_mut();
            let webview: *mut c_void = match (
                sym(webkit, "webkit_website_data_manager_new"),
                sym(webkit, "webkit_web_context_new_with_website_data_manager"),
                sym(webkit, "webkit_web_view_new_with_context"),
            ) {
                (Some(dm_new_p), Some(ctx_new_p), Some(wv_ctx_p)) => {
                    let dm_new: unsafe extern "C" fn(
                        *const c_char,
                        *const c_char,
                        *const c_char,
                        *const c_char,
                        *const c_char,
                    ) -> *mut c_void = std::mem::transmute(dm_new_p);
                    let ctx_new: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
                        std::mem::transmute(ctx_new_p);
                    let wv_ctx: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
                        std::mem::transmute(wv_ctx_p);

                    let k_data = CString::new("base-data-directory").unwrap();
                    let k_cache = CString::new("base-cache-directory").unwrap();
                    let v_data = CString::new(webview_data.to_string_lossy().as_ref()).unwrap();
                    let v_cache = CString::new(webview_cache.to_string_lossy().as_ref()).unwrap();

                    let dm = dm_new(
                        k_data.as_ptr(),
                        v_data.as_ptr(),
                        k_cache.as_ptr(),
                        v_cache.as_ptr(),
                        ptr::null(),
                    );
                    if !dm.is_null() {
                        web_ctx = ctx_new(dm);
                        if !web_ctx.is_null() {
                            wv_ctx(web_ctx)
                        } else {
                            webkit_web_view_new()
                        }
                    } else {
                        webkit_web_view_new()
                    }
                }
                _ => webkit_web_view_new(),
            };

            if webview.is_null() {
                return NativeWindowOutcome::Unavailable("failed to create WebKitWebView".into());
            }
            if web_ctx.is_null() {
                if let Some(p) = sym(webkit, "webkit_web_view_get_context") {
                    let get_ctx: unsafe extern "C" fn(*mut c_void) -> *mut c_void =
                        std::mem::transmute(p);
                    web_ctx = get_ctx(webview);
                }
            }

            // Configure WebKit settings for media, microphone, smooth scrolling, and GPU acceleration.
            let settings = webkit_web_view_get_settings(webview);
            if !settings.is_null() {
                for name in [
                    "webkit_settings_set_enable_media_stream",
                    "webkit_settings_set_enable_webaudio",
                    "webkit_settings_set_enable_developer_extras",
                    "webkit_settings_set_enable_media",
                    "webkit_settings_set_enable_smooth_scrolling",
                    "webkit_settings_set_javascript_can_access_clipboard",
                ] {
                    if let Some(p) = sym(webkit, name) {
                        let f: unsafe extern "C" fn(*mut c_void, c_int) = std::mem::transmute(p);
                        f(settings, 1);
                    }
                }
                if let Some(p) =
                    sym(webkit, "webkit_settings_set_media_playback_requires_user_gesture")
                {
                    let f: unsafe extern "C" fn(*mut c_void, c_int) = std::mem::transmute(p);
                    f(settings, 0);
                }
                if let Some(p) =
                    sym(webkit, "webkit_settings_set_hardware_acceleration_policy")
                {
                    // 0 = ON_DEMAND, 1 = ALWAYS, 2 = NEVER
                    let policy = if std::env::var("ORU_HW_ACCEL").as_deref() == Ok("0") {
                        2
                    } else {
                        1
                    };
                    let f: unsafe extern "C" fn(*mut c_void, c_int) = std::mem::transmute(p);
                    f(settings, policy);
                }
            }

            // Connect download handler on WebContext
            if !web_ctx.is_null() {
                let sig = CString::new("download-started").unwrap();
                g_signal_connect_data(
                    web_ctx,
                    sig.as_ptr(),
                    on_download_started as *mut c_void,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    0,
                );
            }

            // Connect external link & navigation policy handlers + window.close()
            for (sig_name, cb) in [
                ("create", on_create_webview as *mut c_void),
                ("decide-policy", on_decide_policy as *mut c_void),
                ("close", on_webview_close as *mut c_void),
            ] {
                let sig = CString::new(sig_name).unwrap();
                g_signal_connect_data(webview, sig.as_ptr(), cb, ptr::null_mut(), ptr::null_mut(), 0);
            }

            // Grant WebKitUserMediaPermissionRequest automatically for localhost voice memos
            if let (Some(allow_p), Some(is_a_p), Some(get_type_p)) = (
                sym(webkit, "webkit_permission_request_allow"),
                sym(gobject, "g_type_check_instance_is_a"),
                sym(webkit, "webkit_user_media_permission_request_get_type"),
            ) {
                let get_type: unsafe extern "C" fn() -> usize = std::mem::transmute(get_type_p);
                USER_MEDIA_GTYPE.store(get_type(), Ordering::Relaxed);
                WEBKIT_ALLOW_FN.store(allow_p, Ordering::Relaxed);
                G_TYPE_IS_A_FN.store(is_a_p, Ordering::Relaxed);
                let sig = CString::new("permission-request").unwrap();
                g_signal_connect_data(
                    webview,
                    sig.as_ptr(),
                    on_permission_request as *mut c_void,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    0,
                );
            }

            let window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
            if window.is_null() {
                return NativeWindowOutcome::Unavailable("failed to create GtkWindow".into());
            }
            GTK_WINDOW_PTR.store(window, Ordering::Relaxed);

            let title_c = CString::new(title).unwrap_or_else(|_| CString::new("Oru Studio").unwrap());
            let icon_c = CString::new("oru-studio").unwrap();
            let destroy_sig = CString::new("destroy").unwrap();
            let uri_c = CString::new(url).unwrap();

            gtk_window_set_title(window, title_c.as_ptr());
            gtk_window_set_icon_name(window, icon_c.as_ptr());
            if let Some(set_icon_file_p) = sym(gtk, "gtk_window_set_icon_from_file") {
                if let Some(icon_dir) = dirs::data_local_dir() {
                    let png = icon_dir.join("icons/hicolor/256x256/apps/oru-studio.png");
                    if png.is_file() {
                        if let Ok(c) = CString::new(png.to_string_lossy().as_ref()) {
                            let set_icon_file: unsafe extern "C" fn(
                                *mut c_void,
                                *const c_char,
                                *mut *mut c_void,
                            ) -> c_int = std::mem::transmute(set_icon_file_p);
                            set_icon_file(window, c.as_ptr(), ptr::null_mut());
                        }
                    }
                }
            }
            gtk_window_set_default_size(window, 1380, 860);
            gtk_window_set_position(window, GTK_WIN_POS_CENTER);
            gtk_container_add(window, webview);

            g_signal_connect_data(
                window,
                destroy_sig.as_ptr(),
                on_window_destroy as *mut c_void,
                ptr::null_mut(),
                ptr::null_mut(),
                0,
            );

            webkit_web_view_load_uri(webview, uri_c.as_ptr());
            gtk_widget_show_all(window);
            gtk_main();

            GTK_WINDOW_PTR.store(ptr::null_mut(), Ordering::Relaxed);
            NativeWindowOutcome::ClosedByUser
        }
    }
}

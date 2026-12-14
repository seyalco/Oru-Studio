//! Native standalone desktop window shell for Oru Studio.
//!
//! On Linux (Wayland/X11, KDE Plasma, GNOME, etc.), dynamically loads the system's installed
//! GTK3 + WebKit2GTK (`libwebkit2gtk-4.1.so.0` / `libwebkit2gtk-4.0.so.37`) at runtime with zero
//! compile-time `-devel` header requirements, opening a dedicated native OS window with:
//! - Proper Wayland `app_id` & X11 `WM_CLASS` (`oru-studio`) matching `oru-studio.desktop`
//! - Persistent `localStorage` & cache directory under `~/.local/share/oru-studio/webview/`
//! - Built-in microphone/WebAudio permissions for live voice memo recording on `127.0.0.1`
//! - Clean server shutdown the instant the native window is closed (zero lingering ports!)

use std::path::Path;

#[derive(Debug)]
pub enum NativeWindowOutcome {
    /// Native desktop window opened and was closed cleanly by the user.
    // Only the Linux WebKit path builds this variant; the non-Linux fallback
    // always reports `Unavailable`, so on macOS/Windows it is never constructed
    // even though `main` still matches on it.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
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
        "native inline GTK/WebKit window is Linux-only; use Tauri bundle or --web on this OS"
            .to_string(),
    )
}

#[cfg(target_os = "linux")]
mod linux_webkit {
    use super::NativeWindowOutcome;
    use std::ffi::{c_char, c_int, c_ulong, c_void, CString};
    use std::path::Path;
    use std::ptr;
    use std::sync::atomic::{AtomicPtr, Ordering};

    const RTLD_LAZY: c_int = 0x0001;
    const RTLD_GLOBAL: c_int = 0x0100;
    const GTK_WINDOW_TOPLEVEL: c_int = 0;
    const GTK_WIN_POS_CENTER: c_int = 1;

    extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    static GTK_MAIN_QUIT_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static WEBKIT_ALLOW_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static G_TYPE_IS_A_FN: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
    static USER_MEDIA_GTYPE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    unsafe extern "C" fn on_window_destroy(_widget: *mut c_void, _data: *mut c_void) {
        let f = GTK_MAIN_QUIT_FN.load(Ordering::Relaxed);
        if !f.is_null() {
            let quit: unsafe extern "C" fn() = std::mem::transmute(f);
            quit();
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
                return 1; // handled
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
        // Ensure DISPLAY or WAYLAND_DISPLAY is present before touching GTK.
        let has_display = std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var_os("DISPLAY").is_some();
        if !has_display {
            return NativeWindowOutcome::Unavailable(
                "no DISPLAY or WAYLAND_DISPLAY environment detected".to_string(),
            );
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
            let g_signal_connect_data = load_fn!(
                gobject,
                "g_signal_connect_data",
                unsafe extern "C" fn(
                    *mut c_void,
                    *const c_char,
                    *mut c_void,
                    *mut c_void,
                    *mut c_void,
                    c_int,
                ) -> c_ulong
            );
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

            // Set Wayland app_id & X11 WM_CLASS before gtk_init_check so KDE/GNOME matches oru-studio.desktop!
            if let Ok(prg) = CString::new("oru-studio") {
                g_set_prgname(prg.as_ptr());
            }
            if let Ok(app_name) = CString::new(title) {
                g_set_app_name(app_name.as_ptr());
            }

            if gtk_init_check(ptr::null_mut(), ptr::null_mut()) == 0 {
                return NativeWindowOutcome::Unavailable("gtk_init_check returned false".into());
            }

            // Build persistent WebKitWebsiteDataManager when available so localStorage persists!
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
                        let ctx = ctx_new(dm);
                        if !ctx.is_null() {
                            wv_ctx(ctx)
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

            // Configure WebKit settings for microphone recording, WebAudio, and DevTools
            let settings = webkit_web_view_get_settings(webview);
            if !settings.is_null() {
                if let Some(p) = sym(webkit, "webkit_settings_set_enable_media_stream") {
                    let f: unsafe extern "C" fn(*mut c_void, c_int) = std::mem::transmute(p);
                    f(settings, 1);
                }
                if let Some(p) = sym(webkit, "webkit_settings_set_enable_webaudio") {
                    let f: unsafe extern "C" fn(*mut c_void, c_int) = std::mem::transmute(p);
                    f(settings, 1);
                }
                if let Some(p) = sym(webkit, "webkit_settings_set_enable_developer_extras") {
                    let f: unsafe extern "C" fn(*mut c_void, c_int) = std::mem::transmute(p);
                    f(settings, 1);
                }
                if let Some(p) = sym(webkit, "webkit_settings_set_enable_media") {
                    let f: unsafe extern "C" fn(*mut c_void, c_int) = std::mem::transmute(p);
                    f(settings, 1);
                }
                if let Some(p) =
                    sym(webkit, "webkit_settings_set_media_playback_requires_user_gesture")
                {
                    let f: unsafe extern "C" fn(*mut c_void, c_int) = std::mem::transmute(p);
                    f(settings, 0);
                }
            }

            // Grant WebKitUserMediaPermissionRequest automatically for localhost Oru Studio voice memos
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

            let title_c = CString::new(title).unwrap_or_else(|_| CString::new("Oru Studio").unwrap());
            let icon_c = CString::new("oru-studio").unwrap();
            let destroy_sig = CString::new("destroy").unwrap();
            let uri_c = CString::new(url).unwrap();

            gtk_window_set_title(window, title_c.as_ptr());
            gtk_window_set_icon_name(window, icon_c.as_ptr());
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

            NativeWindowOutcome::ClosedByUser
        }
    }
}

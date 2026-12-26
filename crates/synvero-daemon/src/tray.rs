use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use synvero_engine::RuntimeManager;

/// Spawns a lightweight native System Tray icon owned by `synvero-daemon` so the user
/// always sees Synvero in the Windows notification area even when the UI window is closed.
#[cfg(windows)]
pub fn spawn_daemon_tray(runtime: Arc<RuntimeManager>, shutdown: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        win_tray::run_tray_loop(runtime, shutdown);
    });
}

#[cfg(not(windows))]
pub fn spawn_daemon_tray(_runtime: Arc<RuntimeManager>, _shutdown: Arc<AtomicBool>) {}

#[cfg(windows)]
mod win_tray {
    use std::ffi::c_void;
    use std::mem::{size_of, zeroed};
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, OnceLock};

    use synvero_engine::RuntimeManager;

    type Hwnd = isize;
    type Hinstance = isize;
    type Hicon = isize;
    type Hmenu = isize;
    type Wparam = usize;
    type Lparam = isize;
    type Lresult = isize;

    const WM_DESTROY: u32 = 0x0002;
    const WM_COMMAND: u32 = 0x0111;
    const WM_USER: u32 = 0x0400;
    const WM_TRAYICON: u32 = WM_USER + 1;
    const WM_LBUTTONUP: isize = 0x0202;
    const WM_LBUTTONDBLCLK: isize = 0x0203;
    const WM_RBUTTONUP: isize = 0x0205;

    const NIM_ADD: u32 = 0x0000_0000;
    const NIM_DELETE: u32 = 0x0000_0002;
    const NIF_MESSAGE: u32 = 0x0000_0001;
    const NIF_ICON: u32 = 0x0000_0002;
    const NIF_TIP: u32 = 0x0000_0004;

    const IMAGE_ICON: u32 = 1;
    const LR_DEFAULTSIZE: u32 = 0x0040;
    const MF_STRING: u32 = 0x0000_0000;
    const MF_SEPARATOR: u32 = 0x0000_0800;
    const TPM_BOTTOMALIGN: u32 = 0x0020;
    const TPM_LEFTALIGN: u32 = 0x0000;

    const ID_OPEN_UI: usize = 1001;
    const ID_TOGGLE_PAUSE: usize = 1002;
    const ID_QUIT_DAEMON: usize = 1003;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        w_param: Wparam,
        l_param: Lparam,
        time: u32,
        pt: Point,
        l_private: u32,
    }

    #[repr(C)]
    struct WndClassW {
        style: u32,
        lpfn_wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: Hinstance,
        h_icon: Hicon,
        h_cursor: isize,
        h_br_background: isize,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
    }

    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        hwnd: Hwnd,
        u_id: u32,
        u_flags: u32,
        u_callback_message: u32,
        h_icon: Hicon,
        sz_tip: [u16; 128],
        dw_state: u32,
        dw_state_mask: u32,
        sz_info: [u16; 256],
        u_timeout_or_version: u32,
        sz_info_title: [u16; 64],
        dw_info_flags: u32,
        guid_item: [u8; 16],
        h_balloon_icon: Hicon,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(lp_module_name: *const u16) -> Hinstance;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(lp_wnd_class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            dw_ex_style: u32,
            lp_class_name: *const u16,
            lp_window_name: *const u16,
            dw_style: u32,
            x: i32,
            y: i32,
            n_width: i32,
            n_height: i32,
            hwnd_parent: Hwnd,
            h_menu: Hmenu,
            h_instance: Hinstance,
            lp_param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, w_param: Wparam, l_param: Lparam) -> Lresult;
        fn GetMessageW(lp_msg: *mut Msg, hwnd: Hwnd, w_msg_filter_min: u32, w_msg_filter_max: u32) -> i32;
        fn PeekMessageW(
            lp_msg: *mut Msg,
            hwnd: Hwnd,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
            w_remove_msg: u32,
        ) -> i32;
        fn TranslateMessage(lp_msg: *const Msg) -> i32;
        fn DispatchMessageW(lp_msg: *const Msg) -> Lresult;
        fn PostQuitMessage(n_exit_code: i32);
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn LoadImageW(
            h_inst: Hinstance,
            name: *const u16,
            img_type: u32,
            cx: i32,
            cy: i32,
            fu_load: u32,
        ) -> Hicon;
        fn CreatePopupMenu() -> Hmenu;
        fn AppendMenuW(h_menu: Hmenu, u_flags: u32, u_id_new_item: usize, lp_new_item: *const u16) -> i32;
        fn TrackPopupMenu(
            h_menu: Hmenu,
            u_flags: u32,
            x: i32,
            y: i32,
            n_reserved: i32,
            hwnd: Hwnd,
            prc_rect: *const c_void,
        ) -> i32;
        fn DestroyMenu(h_menu: Hmenu) -> i32;
        fn GetCursorPos(lp_point: *mut Point) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(dw_message: u32, lp_data: *const NotifyIconDataW) -> i32;
    }

    struct TrayCtx {
        runtime: Arc<RuntimeManager>,
        shutdown: Arc<AtomicBool>,
    }

    static TRAY_CTX: OnceLock<TrayCtx> = OnceLock::new();

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn launch_synvero_ui() {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let ui_exe = dir.join("synvero.exe");
                if ui_exe.exists() {
                    const DETACHED_PROCESS: u32 = 0x0000_0008;
                    let _ = Command::new(ui_exe).creation_flags(DETACHED_PROCESS).spawn();
                }
            }
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: Hwnd,
        msg: u32,
        w_param: Wparam,
        l_param: Lparam,
    ) -> Lresult {
        match msg {
            WM_TRAYICON => {
                if l_param == WM_LBUTTONUP || l_param == WM_LBUTTONDBLCLK {
                    launch_synvero_ui();
                } else if l_param == WM_RBUTTONUP {
                    let menu = CreatePopupMenu();
                    if menu != 0 {
                        let open_lbl = wide("Open Synvero");
                        let paused = TRAY_CTX
                            .get()
                            .is_some_and(|c| c.runtime.is_paused());
                        let pause_lbl = if paused {
                            wide("Resume Auto-Sync")
                        } else {
                            wide("Pause Auto-Sync")
                        };
                        let quit_lbl = wide("Quit Synvero Daemon");

                        AppendMenuW(menu, MF_STRING, ID_OPEN_UI, open_lbl.as_ptr());
                        AppendMenuW(menu, MF_STRING, ID_TOGGLE_PAUSE, pause_lbl.as_ptr());
                        AppendMenuW(menu, MF_SEPARATOR, 0, null());
                        AppendMenuW(menu, MF_STRING, ID_QUIT_DAEMON, quit_lbl.as_ptr());

                        let mut pt = Point { x: 0, y: 0 };
                        GetCursorPos(&mut pt);
                        SetForegroundWindow(hwnd);
                        TrackPopupMenu(
                            menu,
                            TPM_LEFTALIGN | TPM_BOTTOMALIGN,
                            pt.x,
                            pt.y,
                            0,
                            hwnd,
                            null(),
                        );
                        DestroyMenu(menu);
                    }
                }
                0
            }
            WM_COMMAND => {
                let cmd_id = w_param & 0xFFFF;
                match cmd_id {
                    ID_OPEN_UI => launch_synvero_ui(),
                    ID_TOGGLE_PAUSE => {
                        if let Some(ctx) = TRAY_CTX.get() {
                            let next = !ctx.runtime.is_paused();
                            ctx.runtime.set_paused(next);
                        }
                    }
                    ID_QUIT_DAEMON => {
                        if let Some(ctx) = TRAY_CTX.get() {
                            ctx.shutdown.store(true, Ordering::Relaxed);
                        }
                        PostQuitMessage(0);
                    }
                    _ => {}
                }
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w_param, l_param),
        }
    }

    pub fn run_tray_loop(runtime: Arc<RuntimeManager>, shutdown: Arc<AtomicBool>) {
        let _ = TRAY_CTX.set(TrayCtx {
            runtime,
            shutdown: Arc::clone(&shutdown),
        });

        unsafe {
            let h_instance = GetModuleHandleW(null());
            let class_name = wide("SynveroDaemonTrayClass");
            let wc = WndClassW {
                style: 0,
                lpfn_wnd_proc: Some(wnd_proc),
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance,
                h_icon: 0,
                h_cursor: 0,
                h_br_background: 0,
                lpsz_menu_name: null(),
                lpsz_class_name: class_name.as_ptr(),
            };
            RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                h_instance,
                null_mut(),
            );
            if hwnd == 0 {
                return;
            }

            // Load embedded icon resource #1 (MAKEINTRESOURCEW(1), written by build.rs via winresource).
            #[allow(clippy::manual_dangling_ptr)]
            let icon_resource_id = 1usize as *const u16;
            let h_icon = LoadImageW(
                h_instance,
                icon_resource_id,
                IMAGE_ICON,
                16,
                16,
                LR_DEFAULTSIZE,
            );

            let mut nid: NotifyIconDataW = zeroed();
            nid.cb_size = size_of::<NotifyIconDataW>() as u32;
            nid.hwnd = hwnd;
            nid.u_id = 1;
            nid.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.u_callback_message = WM_TRAYICON;
            nid.h_icon = h_icon;
            let tip = wide("Synvero — Background Sync Active");
            for (dst, src) in nid.sz_tip.iter_mut().zip(tip.iter()) {
                *dst = *src;
            }
            Shell_NotifyIconW(NIM_ADD, &nid);

            const PM_REMOVE: u32 = 0x0001;
            let mut msg: Msg = zeroed();
            while !shutdown.load(Ordering::Relaxed) {
                while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
                    if msg.message == 0x0012 {
                        // WM_QUIT
                        shutdown.store(true, Ordering::Relaxed);
                        break;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(80));
            }

            Shell_NotifyIconW(NIM_DELETE, &nid);
            DestroyWindow(hwnd);
        }
        // Keep GetMessageW referenced without dead_code warnings on Windows.
        let _ = GetMessageW as *const ();
    }
}

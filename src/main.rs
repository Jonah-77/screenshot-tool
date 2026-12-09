#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(static_mut_refs)]

mod ops;
mod ui;

use std::path::PathBuf;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// 全局状态。整个程序单线程、单实例，窗口过程里直接取用。
pub struct App {
    pub hinst: HINSTANCE,
    pub save_dir: PathBuf,
    pub count: u32,
    pub notches: i32,
    pub show_border: bool,
    pub busy: bool,
    pub auto: bool,
    pub last_thumb: Option<Vec<u8>>,
    pub bbox: RECT,
    pub overlay: HWND,
    pub frame: [HWND; 4],
    pub panel: HWND,
    pub drag_start: Option<POINT>,
    pub drag_cur: Option<POINT>,
    pub panel_drag: Option<POINT>,
    pub hover: i32,
    pub pressed: i32,
    pub flash: bool,
    pub note: String,
    pub auto_timer: usize,
    pub end_timer: usize,
    pub flash_timer: usize,
}

pub static mut APP: *mut App = std::ptr::null_mut();

/// 取全局状态。只在 UI 线程调用。
pub unsafe fn app<'a>() -> &'a mut App {
    &mut *APP
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn main() {
    unsafe {
        let args: Vec<String> = std::env::args().collect();
        if let Some(pos) = args.iter().position(|a| a == "--render-panel") {
            let out = args
                .get(pos + 1)
                .cloned()
                .unwrap_or_else(|| "panel.png".to_string());
            let ok = ui::render_preview(&out, 0, false, false);
            println!("RENDER {}", if ok { "OK" } else { "FAIL" });
            return;
        }
        if args.iter().any(|a| a == "--selftest") {
            ops::selftest();
            return;
        }
        // 必须在建任何窗口之前：Per-Monitor V2，保证坐标就是物理像素。
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        let hinst = GetModuleHandleW(std::ptr::null());

        let state = Box::new(App {
            hinst,
            save_dir: PathBuf::new(),
            count: 0,
            notches: 3,
            show_border: true,
            busy: false,
            auto: false,
            last_thumb: None,
            bbox: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            overlay: std::ptr::null_mut(),
            frame: [std::ptr::null_mut(); 4],
            panel: std::ptr::null_mut(),
            drag_start: None,
            drag_cur: None,
            panel_drag: None,
            hover: 0,
            pressed: 0,
            flash: false,
            note: String::new(),
            auto_timer: 0,
            end_timer: 0,
            flash_timer: 0,
        });
        APP = Box::into_raw(state);
        app().save_dir = ops::default_save_dir();
        let dir = app().save_dir.clone();
        app().count = ops::count_existing(&dir);

        ui::register_classes(hinst);
        ui::show_overlay();

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// 虚拟屏幕矩形（多显示器时为并集）。
pub unsafe fn virtual_screen() -> (i32, i32, i32, i32) {
    let x = GetSystemMetrics(SM_XVIRTUALSCREEN);
    let y = GetSystemMetrics(SM_YVIRTUALSCREEN);
    let mut w = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    let mut h = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    if w <= 0 || h <= 0 {
        w = GetSystemMetrics(SM_CXSCREEN);
        h = GetSystemMetrics(SM_CYSCREEN);
        return (0, 0, w, h);
    }
    (x, y, w, h)
}

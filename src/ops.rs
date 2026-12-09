//! 截图、滚动、连拍、存盘等动作。

use std::ffi::c_void;
use std::path::PathBuf;
use std::time::Duration;

use image::{ImageFormat, RgbaImage};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{ShellExecuteW, SHGetFolderPathW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::ui;
use crate::{app, wide};

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// 桌面\截图，兼容 OneDrive 重定向桌面。
pub fn default_save_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("SHOT_SAVE_DIR") {
        let dir = PathBuf::from(dir);
        let _ = std::fs::create_dir_all(&dir);
        return dir;
    }
    unsafe {
        let mut buf = [0u16; 260];
        let hr = SHGetFolderPathW(
            std::ptr::null_mut(),
            0x0010, // CSIDL_DESKTOPDIRECTORY
            std::ptr::null_mut(),
            0,
            buf.as_mut_ptr(),
        );
        let s = if hr == 0 {
            let len = buf.iter().position(|c| *c == 0).unwrap_or(0);
            String::from_utf16_lossy(&buf[..len])
        } else {
            let home = std::env::var("USERPROFILE").unwrap_or_default();
            format!("{}\\Desktop", home)
        };
        let dir = PathBuf::from(s).join("截图");
        let _ = std::fs::create_dir_all(&dir);
        dir
    }
}

pub unsafe fn on_click(id: i32) {
    let a = app();
    match id {
        ui::ID_CAPTURE => capture(true),
        ui::ID_SINGLE => capture(false),
        ui::ID_AUTO => toggle_auto(),
        ui::ID_BORDER => {
            a.show_border = !a.show_border;
            ui::frame_visible(a.show_border);
            ui::repaint_panel();
        }
        ui::ID_MINUS => {
            a.notches = (a.notches - 1).clamp(0, 20);
            ui::repaint_panel();
        }
        ui::ID_PLUS => {
            a.notches = (a.notches + 1).clamp(0, 20);
            ui::repaint_panel();
        }
        ui::ID_RESELECT => reselect(),
        ui::ID_OPEN => open_folder(),
        ui::ID_CLOSE => close_panel(),
        _ => {}
    }
}

pub unsafe fn capture(scroll: bool) {
    let a = app();
    if a.busy {
        return;
    }
    a.busy = true;
    let origin = cursor_pos().or_else(|| button_center());

    let shot = capture_once();
    let ok = shot.is_some();
    if !ok {
        a.busy = false;
        return;
    }
    a.flash = true;
    if !a.panel.is_null() {
        SetTimer(a.panel, ui::TIMER_FLASH, 260, None);
    }
    ui::repaint_panel();

    if scroll {
        sleep(110);
        do_scroll(origin);
    } else {
        a.busy = false;
    }
}

/// 藏遮挡 → 抓屏 → 存盘。
unsafe fn capture_once() -> Option<(PathBuf, RgbaImage)> {
    let a = app();
    let bbox = a.bbox;
    let panel_overlap = overlaps_panel(bbox);
    let path = next_path();

    ui::set_frame_alpha(0);
    if panel_overlap {
        ui::set_panel_alpha(0);
    }
    RedrawWindow(
        std::ptr::null_mut(),
        std::ptr::null(),
        std::ptr::null_mut(),
        RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN,
    );
    sleep(70);

    let img = grab(bbox);

    if a.show_border {
        ui::set_frame_alpha(255);
    }
    if panel_overlap {
        ui::set_panel_alpha(255);
    }
    if !a.panel.is_null() {
        SetWindowPos(
            a.panel,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }

    let img = img?;
    if img.save_with_format(&path, ImageFormat::Png).is_err() {
        MessageBoxW(
            std::ptr::null_mut(),
            wide("保存截图失败，请检查桌面「截图」文件夹的写入权限。").as_ptr(),
            wide("截图工具").as_ptr(),
            MB_OK | MB_ICONERROR | MB_TOPMOST,
        );
        return None;
    }
    a.note.clear();
    ui::repaint_panel();
    Some((path, img))
}

unsafe fn grab(rc: RECT) -> Option<RgbaImage> {
    let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    let screen = GetDC(std::ptr::null_mut());
    if screen.is_null() {
        return None;
    }
    let mem = CreateCompatibleDC(screen);
    let bmp = CreateCompatibleBitmap(screen, w, h);
    let old = SelectObject(mem, bmp as HGDIOBJ);
    let ok = BitBlt(mem, 0, 0, w, h, screen, rc.left, rc.top, SRCCOPY);

    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h; // 负数=自上而下
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = 0; // BI_RGB

    let mut buf = vec![0u8; (w * h * 4) as usize];
    GetDIBits(
        mem,
        bmp,
        0,
        h as u32,
        buf.as_mut_ptr() as *mut c_void,
        &mut bi,
        0,
    );

    SelectObject(mem, old);
    DeleteObject(bmp as HGDIOBJ);
    DeleteDC(mem);
    ReleaseDC(std::ptr::null_mut(), screen);

    if ok == 0 {
        return None;
    }
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
    RgbaImage::from_raw(w as u32, h as u32, buf)
}

unsafe fn next_path() -> PathBuf {
    let a = app();
    loop {
        a.count += 1;
        let p = a.save_dir.join(format!("{:03}.png", a.count));
        if !p.exists() {
            return p;
        }
    }
}

pub fn count_existing(dir: &PathBuf) -> u32 {
    let mut max = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("png"))
                == Some(true)
            {
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    if let Ok(n) = stem.parse::<u32>() {
                        max = max.max(n);
                    }
                }
            }
        }
    }
    max
}

pub unsafe fn toggle_auto() {
    let a = app();
    if a.auto {
        stop_auto("已停止");
        return;
    }
    a.auto = true;
    a.last_thumb = None;
    a.note.clear();
    let panel = a.panel;
    SetTimer(panel, ui::TIMER_AUTO, 220, None);
    SetTimer(panel, ui::TIMER_END, 70, None);
    ui::repaint_panel();
}

pub unsafe fn stop_auto(reason: &str) {
    let a = app();
    a.auto = false;
    a.last_thumb = None;
    let panel = a.panel;
    if !panel.is_null() {
        KillTimer(panel, ui::TIMER_AUTO);
        KillTimer(panel, ui::TIMER_END);
    }
    if !reason.is_empty() {
        a.note = format!("{} · {} 张", reason, a.count);
    }
    ui::repaint_panel();
}

pub unsafe fn auto_step() {
    let a = app();
    if !a.auto || a.busy {
        return;
    }
    a.busy = true;
    let origin = cursor_pos().or_else(|| button_center());
    let shot = capture_once();
    let (_, img) = match shot {
        Some(v) => v,
        None => {
            a.busy = false;
            stop_auto("截图出错");
            return;
        }
    };

    let thumb = thumbnail(&img);
    if let Some(last) = &a.last_thumb {
        if same(last, &thumb) {
            a.busy = false;
            stop_auto("已到底部");
            return;
        }
    }
    a.last_thumb = Some(thumb);
    a.note = format!("连拍中 {} 张", a.count);
    ui::repaint_panel();

    do_scroll(origin);
}

pub unsafe fn poll_end() {
    let a = app();
    if !a.auto {
        if !a.panel.is_null() {
            KillTimer(a.panel, ui::TIMER_END);
        }
        return;
    }
    if GetAsyncKeyState(VK_END as i32) as u16 & 0x8000 != 0 {
        stop_auto("End 停止");
    }
}

unsafe fn do_scroll(origin: Option<POINT>) {
    let a = app();
    let notches = a.notches;
    if notches <= 0 {
        a.busy = false;
        return;
    }

    let mut panel_hidden = false;
    let point = match scroll_point() {
        Some(p) => p,
        None => {
            ui::set_panel_alpha(0);
            panel_hidden = true;
            POINT {
                x: (a.bbox.left + a.bbox.right) / 2,
                y: (a.bbox.top + a.bbox.bottom) / 2,
            }
        }
    };

    SetCursorPos(point.x, point.y);
    sleep(50);
    for _ in 0..notches {
        mouse_event(MOUSEEVENTF_WHEEL, 0, 0, -120, 0);
        sleep(45);
    }
    sleep(300);

    if let Some(o) = origin {
        SetCursorPos(o.x, o.y);
    }
    if panel_hidden {
        ui::set_panel_alpha(255);
        if !a.panel.is_null() {
            SetWindowPos(
                a.panel,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
    a.busy = false;
}

/// 选一个在选区内、又不被面板遮住的点来接滚轮。
unsafe fn scroll_point() -> Option<POINT> {
    let a = app();
    let (l, t, r, b) = (a.bbox.left, a.bbox.top, a.bbox.right, a.bbox.bottom);
    let (cx, cy) = ((l + r) / 2, (t + b) / 2);
    let candidates = [
        (cx, cy),
        (cx, t + (b - t) / 4),
        (cx, t + (b - t) * 3 / 4),
        (l + (r - l) / 4, cy),
        (l + (r - l) * 3 / 4, cy),
    ];
    for (x, y) in candidates {
        if !ui::panel_covers(x, y) {
            return Some(POINT { x, y });
        }
    }
    None
}

unsafe fn overlaps_panel(bbox: RECT) -> bool {
    match ui::panel_window_rect() {
        Some(wr) => !(wr.right < bbox.left
            || wr.left > bbox.right
            || wr.bottom < bbox.top
            || wr.top > bbox.bottom),
        None => false,
    }
}

unsafe fn cursor_pos() -> Option<POINT> {
    let mut pt = POINT { x: 0, y: 0 };
    if GetCursorPos(&mut pt) != 0 {
        Some(pt)
    } else {
        None
    }
}

/// 主按钮中心，取不到鼠标位置时用它兜底，避免把指针甩到 (0,0)。
unsafe fn button_center() -> Option<POINT> {
    let a = app();
    if a.panel.is_null() {
        return None;
    }
    let mut wr: RECT = std::mem::zeroed();
    GetWindowRect(a.panel, &mut wr);
    let l = ui::layout();
    Some(POINT {
        x: wr.left + (l.capture.left + l.capture.right) / 2,
        y: wr.top + (l.capture.top + l.capture.bottom) / 2,
    })
}

fn thumbnail(img: &RgbaImage) -> Vec<u8> {
    let (w, h) = (img.width(), img.height());
    let mut out = vec![0u8; 48 * 48];
    for ty in 0..48u32 {
        for tx in 0..48u32 {
            let sx = tx * w / 48;
            let sy = ty * h / 48;
            let p = img.get_pixel(sx.min(w - 1), sy.min(h - 1));
            let l = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
            out[(ty * 48 + tx) as usize] = l as u8;
        }
    }
    out
}

/// 两帧是否几乎一样：按“差异明显的像素占比”判断，滚一两行不会被抹平。
fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let changed = a
        .iter()
        .zip(b.iter())
        .filter(|(x, y)| (**x as i32 - **y as i32).abs() > 12)
        .count();
    (changed as f64 / a.len() as f64) < 0.005
}

pub unsafe fn reselect() {
    let a = app();
    a.auto = false;
    a.last_thumb = None;
    ui::destroy_frame();
    ui::destroy_panel();
    a.bbox = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    ui::show_overlay();
}

pub unsafe fn close_panel() {
    let a = app();
    a.auto = false;
    ui::destroy_frame();
    ui::destroy_panel();
    PostQuitMessage(0);
}

pub unsafe fn quit() {
    ui::destroy_frame();
    ui::destroy_panel();
    PostQuitMessage(0);
}

pub unsafe fn open_folder() {    let a = app();
    let path = wide(&a.save_dir.to_string_lossy());
    let verb = wide("open");
    ShellExecuteW(
        std::ptr::null_mut(),
        verb.as_ptr(),
        path.as_ptr(),
        std::ptr::null(),
        std::ptr::null(),
        SW_SHOWNORMAL,
    );
}

/// 隐藏自检：抓 64×64 屏、存 PNG、再读回来核对，用于无交互环境验证抓屏与编码链路。
pub fn selftest() {
    unsafe {
        let rc = RECT {
            left: 0,
            top: 0,
            right: 64,
            bottom: 64,
        };
        let img = match grab(rc) {
            Some(i) => i,
            None => {
                println!("SELFTEST FAIL: grab returned none");
                std::process::exit(1);
            }
        };
        let tmp = std::env::temp_dir().join("screenshot-tool-selftest.png");
        if img.save_with_format(&tmp, ImageFormat::Png).is_err() {
            println!("SELFTEST FAIL: save failed");
            std::process::exit(1);
        }
        match image::open(&tmp) {
            Ok(back) => {
                println!("SELFTEST OK {}x{}", back.width(), back.height());
                let _ = std::fs::remove_file(&tmp);
            }
            Err(e) => {
                println!("SELFTEST FAIL: reopen {}", e);
                std::process::exit(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnail_is_grayscale_and_stable() {
        let img = RgbaImage::from_pixel(96, 96, image::Rgba([10, 200, 30, 255]));
        let t = thumbnail(&img);
        assert_eq!(t.len(), 48 * 48);
        // 10*0.299 + 200*0.587 + 30*0.114 ≈ 123
        assert!((t[0] as i32 - 123).abs() <= 2);
        assert!(same(&t, &t));
    }

    #[test]
    fn same_detects_real_change() {
        let a = vec![100u8; 48 * 48];
        let mut b = a.clone();
        for v in b.iter_mut().take(300) {
            *v = 200; // 13% 的像素变了，视为滚动了
        }
        assert!(!same(&a, &b));
        let mut c = a.clone();
        c[0] = 200; // 单个像素抖动，视为没动
        assert!(same(&a, &c));
        assert!(!same(&a, &vec![100u8; 10]));
    }

    #[test]
    fn count_existing_picks_max_number() {
        let dir = std::env::temp_dir().join("shot-count-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["001.png", "012.png", "0007.PNG", "note.png", "013.jpg"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        assert_eq!(count_existing(&dir), 12);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

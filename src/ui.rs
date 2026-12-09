//! 窗口注册、绘制与消息处理。
//!
//! 三个窗口角色：overlay（全屏遮罩框选）、frame（四边红框）、panel（控制面板）。
//! 全部用 GDI 自绘，这样中文字体直接吃系统字体，不用打包字体文件。

use crate::ops;
use std::ffi::c_void;

use image::{ImageFormat, RgbaImage};

use crate::{app, wide};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const OVERLAY_CLASS: &str = "SSShotOverlay";
const FRAME_CLASS: &str = "SSShotFrame";
const PANEL_CLASS: &str = "SSShotPanel";

pub const PW: i32 = 420;
pub const PH: i32 = 258;

pub const ID_NONE: i32 = 0;
pub const ID_CAPTURE: i32 = 1;
pub const ID_AUTO: i32 = 2;
pub const ID_SINGLE: i32 = 3;
pub const ID_BORDER: i32 = 4;
pub const ID_MINUS: i32 = 5;
pub const ID_PLUS: i32 = 6;
pub const ID_RESELECT: i32 = 7;
pub const ID_OPEN: i32 = 8;
pub const ID_CLOSE: i32 = 9;

pub const TIMER_AUTO: usize = 1;
pub const TIMER_END: usize = 2;
pub const TIMER_FLASH: usize = 3;

fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

const BG: u32 = 0xf8f6f5; // #f5f6f8
const INK: u32 = 0x33271f;
const MUTED: u32 = 0x98867c;
const ACCENT: u32 = 0xeb6325;
const ACCENT_HOVER: u32 = 0xd84e1d;
const BAR: u32 = 0x3a2b24;
const WHITE: u32 = 0xffffff;
const SUCCESS: u32 = 0x5ca015;
const DANGER: u32 = 0x4b4be1;
const DANGER_HOVER: u32 = 0x3c3cc9;
const SOFT: u32 = 0xffeee8;
const SOFT_HOVER: u32 = 0xffe4db;

/// 面板内各控件的位置（客户区坐标）。
pub struct Layout {
    pub bar: RECT,
    pub close: RECT,
    pub size_rc: RECT,
    pub count_rc: RECT,
    pub capture: RECT,
    pub auto: RECT,
    pub single: RECT,
    pub checkbox: RECT,
    pub minus: RECT,
    pub plus: RECT,
    pub reselect: RECT,
    pub open: RECT,
}

fn rect(l: i32, t: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: l,
        top: t,
        right: l + w,
        bottom: t + h,
    }
}

pub fn layout() -> Layout {
    Layout {
        bar: rect(0, 0, PW, 38),
        close: rect(PW - 40, 0, 40, 38),
        size_rc: rect(16, 46, 240, 28),
        count_rc: rect(170, 54, PW - 16 - 170, 18),
        capture: rect(16, 80, PW - 32, 52),
        auto: rect(16, 140, 250, 42),
        single: rect(276, 140, PW - 16 - 276, 42),
        checkbox: rect(16, 192, 64, 24),
        minus: rect(130, 192, 26, 24),
        plus: rect(184, 192, 26, 24),
        reselect: rect(16, 226, 70, 18),
        open: rect(96, 226, 84, 18),
    }
}

fn inside(rc: &RECT, x: i32, y: i32) -> bool {
    x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom
}

pub fn hit(x: i32, y: i32) -> i32 {
    let l = layout();
    if inside(&l.capture, x, y) {
        ID_CAPTURE
    } else if inside(&l.auto, x, y) {
        ID_AUTO
    } else if inside(&l.single, x, y) {
        ID_SINGLE
    } else if inside(&l.checkbox, x, y) {
        ID_BORDER
    } else if inside(&l.minus, x, y) {
        ID_MINUS
    } else if inside(&l.plus, x, y) {
        ID_PLUS
    } else if inside(&l.reselect, x, y) {
        ID_RESELECT
    } else if inside(&l.open, x, y) {
        ID_OPEN
    } else if inside(&l.close, x, y) {
        ID_CLOSE
    } else {
        ID_NONE
    }
}

struct Fonts {
    title: HFONT,
    size: HFONT,
    count: HFONT,
    btn: HFONT,
    btn_small: HFONT,
    small: HFONT,
    num: HFONT,
}

static mut FONTS: Option<Fonts> = None;

unsafe fn make_font(px: i32, bold: bool) -> HFONT {
    let face = wide("Microsoft YaHei UI");
    let weight = if bold { 700 } else { 400 };
    CreateFontW(
        -px,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        face.as_ptr(),
    )
}

unsafe fn fonts() -> &'static Fonts {
    if FONTS.is_none() {
        FONTS = Some(Fonts {
            title: make_font(16, true),
            size: make_font(20, true),
            count: make_font(11, false),
            btn: make_font(17, true),
            btn_small: make_font(14, true),
            small: make_font(12, false),
            num: make_font(14, true),
        });
    }
    FONTS.as_ref().unwrap()
}

unsafe fn text(hdc: HDC, s: &str, mut rc: RECT, font: HFONT, color: u32, flags: u32) {
    let w = wide(s);
    let old = SelectObject(hdc, font as HGDIOBJ);
    SetTextColor(hdc, color);
    SetBkMode(hdc, 1);
    DrawTextW(hdc, w.as_ptr(), -1, &mut rc, flags);
    SelectObject(hdc, old);
}

unsafe fn round_fill(hdc: HDC, rc: RECT, radius: i32, fill: u32) {
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(0, 0, fill); // PS_NULL
    let ob = SelectObject(hdc, brush as HGDIOBJ);
    let op = SelectObject(hdc, pen as HGDIOBJ);
    RoundRect(
        hdc,
        rc.left,
        rc.top,
        rc.right,
        rc.bottom,
        radius * 2,
        radius * 2,
    );
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(brush as HGDIOBJ);
    DeleteObject(pen as HGDIOBJ);
}

unsafe fn fill(hdc: HDC, rc: RECT, color: u32) {
    let brush = CreateSolidBrush(color);
    FillRect(hdc, &rc, brush);
    DeleteObject(brush as HGDIOBJ);
}

unsafe fn frame_rect(hdc: HDC, rc: RECT, color: u32, width: i32) {
    let brush = CreateSolidBrush(color);
    let pen = CreatePen(0, width, color);
    let ob = SelectObject(hdc, brush as HGDIOBJ);
    let op = SelectObject(hdc, pen as HGDIOBJ);
    Rectangle(hdc, rc.left, rc.top, rc.right, rc.bottom);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    DeleteObject(brush as HGDIOBJ);
    DeleteObject(pen as HGDIOBJ);
}

pub unsafe fn register_classes(hinst: HINSTANCE) {
    let entries: [(&str, WNDPROC); 3] = [
        (OVERLAY_CLASS, Some(overlay_proc)),
        (FRAME_CLASS, Some(frame_proc)),
        (PANEL_CLASS, Some(panel_proc)),
    ];
    for (name, proc) in entries {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.style = CS_HREDRAW | CS_VREDRAW;
        wc.lpfnWndProc = proc;
        wc.hInstance = hinst;
        wc.hCursor = LoadCursorW(std::ptr::null_mut(), IDC_ARROW as usize as *const u16);
        let cls = wide(name);
        wc.lpszClassName = cls.as_ptr();
        RegisterClassW(&wc);
    }
}

// ── 全屏遮罩 ─────────────────────────────────────────────────────────

pub unsafe fn show_overlay() {
    let a = app();
    let (vx, vy, vw, vh) = crate::virtual_screen();
    let cls = wide(OVERLAY_CLASS);
    let empty = wide("");
    let hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        cls.as_ptr(),
        empty.as_ptr(),
        WS_POPUP,
        vx,
        vy,
        vw,
        vh,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        a.hinst,
        std::ptr::null(),
    );
    a.overlay = hwnd;
    SetLayeredWindowAttributes(hwnd, 0, 71, LWA_ALPHA);
    ShowWindow(hwnd, SW_SHOW);
    SetForegroundWindow(hwnd);
    SetFocus(hwnd);
}

unsafe fn paint_overlay(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    fill(hdc, rc, 0x000000);

    let f = fonts();
    let hint = "按住鼠标左键拖出要截取的区域，松开完成    （按 Esc 退出）";
    let mut line = rect(0, 30, rc.right, 40);
    text(
        hdc,
        hint,
        line,
        f.title,
        WHITE,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
    );

    if let (Some(s), Some(c)) = (app().drag_start, app().drag_cur) {
        let x = s.x.min(c.x);
        let y = s.y.min(c.y);
        let w = (s.x - c.x).abs();
        let h = (s.y - c.y).abs();
        let pen = CreatePen(PS_DOT, 1, WHITE);
        let old = SelectObject(hdc, pen as HGDIOBJ);
        let brush = GetStockObject(HOLLOW_BRUSH);
        let ob = SelectObject(hdc, brush);
        Rectangle(hdc, x, y, x + w, y + h);
        SelectObject(hdc, ob);
        SelectObject(hdc, old);
        DeleteObject(pen as HGDIOBJ);
        line = rect(x + 6, y + 6, 200, 20);
        text(
            hdc,
            &format!("{} × {}", w, h),
            line,
            f.count,
            WHITE,
            DT_LEFT | DT_SINGLELINE,
        );
    }
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn overlay_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_overlay(hwnd);
            0
        }
        WM_LBUTTONDOWN => {
            let pt = POINT {
                x: low(lp),
                y: high(lp),
            };
            let a = app();
            a.drag_start = Some(pt);
            a.drag_cur = Some(pt);
            SetCapture(hwnd);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let a = app();
            if a.drag_start.is_some() {
                a.drag_cur = Some(POINT {
                    x: low(lp),
                    y: high(lp),
                });
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            let a = app();
            ReleaseCapture();
            let end = POINT {
                x: low(lp),
                y: high(lp),
            };
            let start = match a.drag_start.take() {
                Some(p) => p,
                None => return 0,
            };
            a.drag_cur = None;
            let (vx, vy, _, _) = crate::virtual_screen();
            let bbox = RECT {
                left: vx + start.x.min(end.x),
                top: vy + start.y.min(end.y),
                right: vx + start.x.max(end.x),
                bottom: vy + start.y.max(end.y),
            };
            if bbox.right - bbox.left < 5 || bbox.bottom - bbox.top < 5 {
                warn("区域太小", "拖出的区域太小了，请重新拖一次。");
                InvalidateRect(hwnd, std::ptr::null(), 0);
                return 0;
            }
            a.bbox = bbox;
            DestroyWindow(hwnd);
            a.overlay = std::ptr::null_mut();
            build_frame(bbox);
            build_panel(bbox);
            0
        }
        WM_RBUTTONUP => {
            ops::quit();
            0
        }
        WM_KEYDOWN => {
            if wp as u16 == VK_ESCAPE as u16 {
                ops::quit();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn low(v: LPARAM) -> i32 {
    (v as u32 & 0xFFFF) as u16 as i16 as i32
}

fn high(v: LPARAM) -> i32 {
    ((v as u32 >> 16) & 0xFFFF) as u16 as i16 as i32
}

unsafe fn warn(title: &str, body: &str) {
    let t = wide(title);
    let b = wide(body);
    MessageBoxW(
        std::ptr::null_mut(),
        b.as_ptr(),
        t.as_ptr(),
        MB_OK | MB_ICONWARNING | MB_TOPMOST,
    );
}

// ── 红框（四条边各一个窗口，天然不挡鼠标）─────────────────────────────

pub unsafe fn build_frame(bbox: RECT) {
    let a = app();
    let cls = wide(FRAME_CLASS);
    let empty = wide("");
    let edges = [
        rect(bbox.left - 1, bbox.top - 1, bbox.right - bbox.left + 2, 3),
        rect(
            bbox.left - 1,
            bbox.bottom - 1,
            bbox.right - bbox.left + 2,
            3,
        ),
        rect(bbox.left - 1, bbox.top - 1, 3, bbox.bottom - bbox.top + 2),
        rect(bbox.right - 1, bbox.top - 1, 3, bbox.bottom - bbox.top + 2),
    ];
    for (i, e) in edges.iter().enumerate() {
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            cls.as_ptr(),
            empty.as_ptr(),
            WS_POPUP,
            e.left,
            e.top,
            e.right - e.left,
            e.bottom - e.top,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            a.hinst,
            std::ptr::null(),
        );
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        a.frame[i] = hwnd;
    }
}

pub unsafe fn set_frame_alpha(alpha: u8) {
    let a = app();
    for h in a.frame.iter() {
        if !h.is_null() {
            SetLayeredWindowAttributes(*h, 0, alpha, LWA_ALPHA);
        }
    }
}

unsafe extern "system" fn frame_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            fill(hdc, rc, rgb(255, 45, 45));
            EndPaint(hwnd, &ps);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ── 控制面板 ─────────────────────────────────────────────────────────

pub unsafe fn build_panel(bbox: RECT) {
    let a = app();
    let (vx, vy, vw, vh) = crate::virtual_screen();
    let mut x = bbox.left;
    let mut y = bbox.bottom + 10;
    if y + PH > vy + vh {
        y = (bbox.top - PH).max(vy + 8);
    }
    x = x.min(vx + vw - PW - 8).max(vx + 8);

    let cls = wide(PANEL_CLASS);
    let title = wide("截图工具");
    let hwnd = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        cls.as_ptr(),
        title.as_ptr(),
        WS_POPUP,
        x,
        y,
        PW,
        PH,
        std::ptr::null_mut(),
        std::ptr::null_mut(),
        a.hinst,
        std::ptr::null(),
    );
    a.panel = hwnd;
    a.note.clear();
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    InvalidateRect(hwnd, std::ptr::null(), 0);
}

pub unsafe fn repaint_panel() {
    let a = app();
    if !a.panel.is_null() {
        InvalidateRect(a.panel, std::ptr::null(), 0);
        UpdateWindow(a.panel);
    }
}

/// 面板绘制所需的全部状态。抽出来是为了能离屏渲染成 PNG 做视觉核对。
pub struct PanelState {
    pub count: u32,
    pub notches: i32,
    pub hover: i32,
    pub flash: bool,
    pub auto: bool,
    pub show_border: bool,
    pub note: String,
    pub bw: i32,
    pub bh: i32,
}

unsafe fn paint_panel(hwnd: HWND) {
    let a = app();
    let s = PanelState {
        count: a.count,
        notches: a.notches,
        hover: a.hover,
        flash: a.flash,
        auto: a.auto,
        show_border: a.show_border,
        note: a.note.clone(),
        bw: a.bbox.right - a.bbox.left,
        bh: a.bbox.bottom - a.bbox.top,
    };
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    draw_panel(hdc, &s, rc);
}

unsafe fn draw_panel(hdc: HDC, s: &PanelState, rc: RECT) {
    let l = layout();
    let f = fonts();
    fill(hdc, rc, BG);

    // 顶条
    fill(hdc, l.bar, BAR);
    let mut t = rect(16, 0, 200, 38);
    text(
        hdc,
        "截图工具",
        t,
        f.title,
        WHITE,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
    );
    let close_color = if s.hover == ID_CLOSE {
        rgb(255, 107, 107)
    } else {
        rgb(150, 160, 181)
    };
    t = rect(PW - 40, 0, 30, 38);
    text(
        hdc,
        "✕",
        t,
        f.title,
        close_color,
        DT_RIGHT | DT_SINGLELINE | DT_VCENTER,
    );

    // 尺寸 + 张数
    let (w, h) = (s.bw, s.bh);
    let sr = l.size_rc;
    text(
        hdc,
        &format!("{} × {}", w, h),
        sr,
        f.size,
        INK,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
    );
    let count_text = if s.note.is_empty() {
        format!("已截 {} 张", s.count)
    } else {
        s.note.clone()
    };
    let cr = l.count_rc;
    text(
        hdc,
        &count_text,
        cr,
        f.count,
        MUTED,
        DT_RIGHT | DT_SINGLELINE | DT_VCENTER,
    );

    // 主动作
    let cap_bg = if s.flash {
        SUCCESS
    } else if s.hover == ID_CAPTURE {
        ACCENT_HOVER
    } else {
        ACCENT
    };
    round_fill(hdc, l.capture, 9, cap_bg);
    let tr = l.capture;
    text(
        hdc,
        "截图并下滚",
        tr,
        f.btn,
        WHITE,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
    );

    // 自动连拍
    let (auto_bg, auto_fg) = if s.auto {
        if s.hover == ID_AUTO {
            (DANGER_HOVER, WHITE)
        } else {
            (DANGER, WHITE)
        }
    } else if s.hover == ID_AUTO {
        (SOFT_HOVER, ACCENT)
    } else {
        (SOFT, ACCENT)
    };
    round_fill(hdc, l.auto, 9, auto_bg);
    let ar = l.auto;
    text(
        hdc,
        if s.auto { "停止连拍" } else { "自动连拍" },
        ar,
        f.btn_small,
        auto_fg,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
    );

    // 单张
    round_fill(
        hdc,
        l.single,
        9,
        if s.hover == ID_SINGLE {
            rgb(233, 235, 239)
        } else {
            WHITE
        },
    );
    let sgr = l.single;
    text(
        hdc,
        "单张",
        sgr,
        f.small,
        rgb(74, 83, 101),
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
    );

    // 红框勾选
    let box_rc = rect(l.checkbox.left, l.checkbox.top + 5, 14, 14);
    fill(hdc, box_rc, WHITE);
    frame_rect(hdc, box_rc, rgb(200, 205, 215), 1);
    if s.show_border {
        let mut pen_rc = box_rc;
        pen_rc.left += 3;
        pen_rc.top += 3;
        pen_rc.right -= 3;
        pen_rc.bottom -= 3;
        fill(hdc, pen_rc, ACCENT);
    }
    let bl = rect(l.checkbox.left + 20, l.checkbox.top, 44, 24);
    text(
        hdc,
        "红框",
        bl,
        f.small,
        rgb(74, 83, 101),
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
    );

    // 下滚档位
    let ll = rect(100, l.checkbox.top, 28, 24);
    text(
        hdc,
        "下滚",
        ll,
        f.small,
        MUTED,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
    );
    round_fill(
        hdc,
        l.minus,
        6,
        if s.hover == ID_MINUS {
            rgb(233, 235, 239)
        } else {
            WHITE
        },
    );
    let mr = l.minus;
    text(
        hdc,
        "−",
        mr,
        f.num,
        rgb(74, 83, 101),
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
    );
    let nr = rect(l.minus.right + 2, l.checkbox.top, 26, 24);
    text(
        hdc,
        &s.notches.to_string(),
        nr,
        f.num,
        INK,
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
    );
    round_fill(
        hdc,
        l.plus,
        6,
        if s.hover == ID_PLUS {
            rgb(233, 235, 239)
        } else {
            WHITE
        },
    );
    let pr = l.plus;
    text(
        hdc,
        "＋",
        pr,
        f.num,
        rgb(74, 83, 101),
        DT_CENTER | DT_SINGLELINE | DT_VCENTER,
    );
    let dr = rect(l.plus.right + 5, l.checkbox.top, 20, 24);
    text(
        hdc,
        "档",
        dr,
        f.count,
        MUTED,
        DT_LEFT | DT_SINGLELINE | DT_VCENTER,
    );

    // 底部文字按钮
    for (rect_rc, label, id) in [
        (l.reselect, "重选区域", ID_RESELECT),
        (l.open, "打开文件夹", ID_OPEN),
    ] {
        let rr = rect_rc;
        let color = if s.hover == id { ACCENT } else { MUTED };
        text(hdc, label, rr, f.count, color, DT_LEFT | DT_SINGLELINE);
    }

}

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            paint_panel(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            let a = app();
            let (x, y) = (low(lp), high(lp));
            if let Some(off) = a.panel_drag {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                let (vx, vy, vw, vh) = crate::virtual_screen();
                let nx = (pt.x - off.x).clamp(vx - PW + 80, vx + vw - 80);
                let ny = (pt.y - off.y).clamp(vy, vy + vh - 40);
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    nx,
                    ny,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                return 0;
            }
            let h = hit(x, y);
            if h != a.hover {
                a.hover = h;
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let a = app();
            let (x, y) = (low(lp), high(lp));
            let id = hit(x, y);
            a.pressed = id;
            if id == ID_NONE {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                let mut wr: RECT = std::mem::zeroed();
                GetWindowRect(hwnd, &mut wr);
                if y < 38 {
                    a.panel_drag = Some(POINT {
                        x: pt.x - wr.left,
                        y: pt.y - wr.top,
                    });
                    SetCapture(hwnd);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            let a = app();
            ReleaseCapture();
            a.panel_drag = None;
            let (x, y) = (low(lp), high(lp));
            let id = hit(x, y);
            if id != ID_NONE && id == a.pressed {
                ops::on_click(id);
            }
            a.pressed = ID_NONE;
            0
        }
        WM_KEYDOWN => {
            if wp as u16 == VK_ESCAPE as u16 {
                ops::close_panel();
            }
            0
        }
        WM_TIMER => {
            match wp {
                TIMER_AUTO => ops::auto_step(),
                TIMER_END => ops::poll_end(),
                TIMER_FLASH => {
                    let a = app();
                    a.flash = false;
                    KillTimer(hwnd, TIMER_FLASH);
                    a.flash_timer = 0;
                    repaint_panel();
                }
                _ => {}
            }
            0
        }
        WM_SETCURSOR => {
            let a = app();
            if a.hover != ID_NONE {
                SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND as usize as *const u16));
                return 1;
            }
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        WM_DESTROY => {
            ops::quit();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// 面板是否压在选区上（压住了截图时就得让路）。
pub unsafe fn panel_covers(x: i32, y: i32) -> bool {
    let a = app();
    if a.panel.is_null() {
        return false;
    }
    let mut wr: RECT = std::mem::zeroed();
    if GetWindowRect(a.panel, &mut wr) == 0 {
        return false;
    }
    x >= wr.left && x <= wr.right && y >= wr.top && y <= wr.bottom
}

pub unsafe fn panel_window_rect() -> Option<RECT> {
    let a = app();
    if a.panel.is_null() {
        return None;
    }
    let mut wr: RECT = std::mem::zeroed();
    if GetWindowRect(a.panel, &mut wr) == 0 {
        return None;
    }
    Some(wr)
}

pub unsafe fn set_panel_alpha(alpha: u8) {
    let a = app();
    if !a.panel.is_null() {
        let ex = GetWindowLongPtrW(a.panel, GWL_EXSTYLE) as u32;
        if ex & WS_EX_LAYERED == 0 {
            SetWindowLongPtrW(a.panel, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as isize);
        }
        SetLayeredWindowAttributes(a.panel, 0, alpha, LWA_ALPHA);
    }
}

pub unsafe fn destroy_frame() {
    let a = app();
    for h in a.frame.iter_mut() {
        if !h.is_null() {
            DestroyWindow(*h);
            *h = std::ptr::null_mut();
        }
    }
}

pub unsafe fn destroy_panel() {
    let a = app();
    if !a.panel.is_null() {
        let h = a.panel;
        a.panel = std::ptr::null_mut();
        DestroyWindow(h);
    }
}

pub unsafe fn frame_visible(visible: bool) {
    let a = app();
    for h in a.frame.iter() {
        if !h.is_null() {
            ShowWindow(*h, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
}

/// 离屏渲染面板成 PNG。不开窗口，用来核对字体、间距、配色是否走样。
pub unsafe fn render_preview(path: &str, hover: i32, auto: bool, flash: bool) -> bool {
    let screen = GetDC(std::ptr::null_mut());
    let mem = CreateCompatibleDC(screen);

    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = PW;
    bi.bmiHeader.biHeight = -PH;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = 0;

    let mut bits: *mut c_void = std::ptr::null_mut();
    let dib = CreateDIBSection(mem, &bi, 0, &mut bits, std::ptr::null_mut(), 0);
    if dib.is_null() || bits.is_null() {
        return false;
    }
    let old = SelectObject(mem, dib as HGDIOBJ);

    let s = PanelState {
        count: 12,
        notches: 3,
        hover,
        flash,
        auto,
        show_border: true,
        note: String::new(),
        bw: 980,
        bh: 620,
    };
    draw_panel(mem, &s, rect(0, 0, PW, PH));

    let raw = std::slice::from_raw_parts(bits as *const u8, (PW * PH * 4) as usize);
    let mut buf = vec![0u8; (PW * PH * 4) as usize];
    for i in 0..(PW * PH) as usize {
        buf[i * 4] = raw[i * 4 + 2];
        buf[i * 4 + 1] = raw[i * 4 + 1];
        buf[i * 4 + 2] = raw[i * 4];
        buf[i * 4 + 3] = 255;
    }

    SelectObject(mem, old);
    DeleteObject(dib as HGDIOBJ);
    DeleteDC(mem);
    ReleaseDC(std::ptr::null_mut(), screen);

    match RgbaImage::from_raw(PW as u32, PH as u32, buf) {
        Some(img) => img.save_with_format(path, ImageFormat::Png).is_ok(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn center(rc: &RECT) -> (i32, i32) {
        ((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2)
    }

    #[test]
    fn layout_hits_land_on_expected_controls() {
        let l = layout();
        let (x, y) = center(&l.capture);
        assert_eq!(hit(x, y), ID_CAPTURE);
        let (x, y) = center(&l.auto);
        assert_eq!(hit(x, y), ID_AUTO);
        let (x, y) = center(&l.single);
        assert_eq!(hit(x, y), ID_SINGLE);
        let (x, y) = center(&l.minus);
        assert_eq!(hit(x, y), ID_MINUS);
        let (x, y) = center(&l.plus);
        assert_eq!(hit(x, y), ID_PLUS);
        let (x, y) = center(&l.checkbox);
        assert_eq!(hit(x, y), ID_BORDER);
        let (x, y) = center(&l.reselect);
        assert_eq!(hit(x, y), ID_RESELECT);
        let (x, y) = center(&l.open);
        assert_eq!(hit(x, y), ID_OPEN);
        assert_eq!(hit(PW - 20, 19), ID_CLOSE);
        assert_eq!(hit(PW - 2, PH - 2), ID_NONE);
        assert_eq!(hit(0, PH - 2), ID_NONE);
    }

    #[test]
    fn controls_stay_inside_panel_without_overlap() {
        let l = layout();
        assert!(l.capture.right <= PW - 16);
        assert!(l.auto.right < l.single.left);
        assert!(l.single.right <= PW - 16);
        assert!(l.checkbox.right < l.minus.left);
        assert!(l.minus.right < l.plus.left);
        assert!(l.bar.bottom <= l.size_rc.top);
        assert!(l.capture.bottom < l.auto.top);
        assert!(l.auto.bottom < l.checkbox.top);
        assert!(l.checkbox.bottom <= l.reselect.top);
        assert!(l.reselect.bottom <= PH);
        assert!(l.open.bottom <= PH);
    }
}




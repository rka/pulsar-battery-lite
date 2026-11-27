use crate::{
    history::{self, Sample, MAX_GAP},
    model::Battery,
    tray::wide,
};
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::LibraryLoader::*,
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_FOCUS},
        HiDpi::*,
        WindowsAndMessaging::*,
    },
};

const BG: u32 = 0x0b0c0c;
const FG: u32 = 0xe8e9e5;
const MUTED: u32 = 0x989c97;
const GRID: u32 = 0x2b2e2b;
const GOLD: u32 = 0xe5c76b;
pub const REFRESH_MESSAGE: u32 = WM_APP + 10;
const RANGE24: usize = 201;
const RANGE7: usize = 202;
const RANGE30: usize = 203;
const REFRESH: usize = 204;
const HIDE: usize = 205;

pub struct Snapshot {
    pub current: Option<Battery>,
    pub stale: bool,
    pub samples: Vec<Sample>,
    pub note: Option<String>,
    pub demo: bool,
}
struct State {
    snapshot: Snapshot,
    hours: u64,
    owner: HWND,
    buttons: [HWND; 5],
}
pub struct Panel {
    hwnd: HWND,
}

impl Panel {
    pub fn new(owner: HWND) -> Result<Self, String> {
        unsafe {
            let instance = GetModuleHandleW(null());
            let name = wide("PulsarBatteryLitePanel");
            let mut wc: WNDCLASSW = zeroed();
            wc.hInstance = instance;
            wc.lpfnWndProc = Some(proc);
            wc.lpszClassName = name.as_ptr();
            wc.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            if RegisterClassW(&wc) == 0 {
                return Err("Cannot register battery window".into());
            }
            let dpi = GetDpiForSystem().max(96);
            let scale = dpi as f64 / 96.0;
            let mut r = RECT {
                left: 0,
                top: 0,
                right: (640.0 * scale) as i32,
                bottom: (594.0 * scale) as i32,
            };
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            AdjustWindowRectExForDpi(&mut r, style, 0, WS_EX_TOOLWINDOW, dpi);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                name.as_ptr(),
                wide("Pulsar Battery Lite").as_ptr(),
                style,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                r.right - r.left,
                r.bottom - r.top,
                owner,
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err("Cannot create battery window".into());
            }
            let mut state = Box::new(State {
                snapshot: Snapshot {
                    current: None,
                    stale: true,
                    samples: Vec::new(),
                    note: None,
                    demo: false,
                },
                hours: 24,
                owner,
                buttons: [null_mut(); 5],
            });
            for (i, (id, label)) in [
                (RANGE24, "24H"),
                (RANGE7, "7D"),
                (RANGE30, "30D"),
                (REFRESH, "REFRESH"),
                (HIDE, "HIDE"),
            ]
            .iter()
            .enumerate()
            {
                state.buttons[i] = CreateWindowExW(
                    0,
                    wide("BUTTON").as_ptr(),
                    wide(label).as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
                    0,
                    0,
                    1,
                    1,
                    hwnd,
                    *id as HMENU,
                    instance,
                    null(),
                );
            }
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            let dark = 1i32;
            DwmSetWindowAttribute(hwnd, 20, (&dark as *const i32).cast(), 4);
            layout(hwnd);
            Ok(Self { hwnd })
        }
    }
    pub fn set(&self, snapshot: Snapshot) {
        unsafe {
            let ptr = GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) as *mut State;
            if !ptr.is_null() {
                (*ptr).snapshot = snapshot;
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }
    pub fn show(&self) {
        unsafe {
            if IsWindowVisible(self.hwnd) == 0 {
                let mut point: POINT = zeroed();
                GetCursorPos(&mut point);
                let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
                let mut info: MONITORINFO = zeroed();
                info.cbSize = size_of::<MONITORINFO>() as u32;
                GetMonitorInfoW(monitor, &mut info);
                let mut r: RECT = zeroed();
                GetWindowRect(self.hwnd, &mut r);
                let x = (point.x - (r.right - r.left)).clamp(
                    info.rcWork.left,
                    (info.rcWork.right - (r.right - r.left)).max(info.rcWork.left),
                );
                let y = (info.rcWork.bottom - (r.bottom - r.top) - 12).max(info.rcWork.top);
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOZORDER | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            ShowWindow(self.hwnd, SW_SHOWNORMAL);
            SetForegroundWindow(self.hwnd);
        }
    }
    pub fn dialog_message(&self, msg: &MSG) -> bool {
        unsafe { IsWindowVisible(self.hwnd) != 0 && IsDialogMessageW(self.hwnd, msg) != 0 }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.hwnd) != 0 {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

unsafe fn layout(hwnd: HWND) {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    if ptr.is_null() {
        return;
    }
    let s = GetDpiForWindow(hwnd).max(96) as f64 / 96.0;
    for (i, (x, y, w, h)) in [
        (424, 264, 54, 27),
        (482, 264, 46, 27),
        (532, 264, 60, 27),
        (396, 542, 114, 30),
        (520, 542, 72, 30),
    ]
    .iter()
    .enumerate()
    {
        MoveWindow(
            (*ptr).buttons[i],
            (*x as f64 * s) as i32,
            (*y as f64 * s) as i32,
            (*w as f64 * s) as i32,
            (*h as f64 * s) as i32,
            1,
        );
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if !p.is_null() {
            drop(Box::from_raw(p));
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    match msg {
        WM_CLOSE => {
            if !p.is_null() && (*p).owner.is_null() {
                DestroyWindow(hwnd);
            } else {
                ShowWindow(hwnd, SW_HIDE);
            }
            return 0;
        }
        WM_DESTROY if !p.is_null() && (*p).owner.is_null() => {
            PostQuitMessage(0);
            return 0;
        }
        WM_KEYDOWN if wp == 0x1b => {
            SendMessageW(hwnd, WM_CLOSE, 0, 0);
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_DPICHANGED => {
            let rect = &*(lp as *const RECT);
            SetWindowPos(
                hwnd,
                null_mut(),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            layout(hwnd);
            InvalidateRect(hwnd, null(), 1);
            return 0;
        }
        WM_SIZE => {
            layout(hwnd);
            return 0;
        }
        WM_COMMAND if !p.is_null() => {
            let command = wp & 0xffff;
            match command {
                RANGE24 => (*p).hours = 24,
                RANGE7 => (*p).hours = 7 * 24,
                RANGE30 => (*p).hours = 30 * 24,
                REFRESH => {
                    PostMessageW((*p).owner, REFRESH_MESSAGE, 0, 0);
                }
                HIDE => {
                    ShowWindow(hwnd, SW_HIDE);
                }
                _ => (),
            }
            InvalidateRect(hwnd, null(), 0);
            for b in (*p).buttons {
                InvalidateRect(b, null(), 0);
            }
            return 0;
        }
        WM_DRAWITEM if !p.is_null() => {
            let item = &*(lp as *const DRAWITEMSTRUCT);
            let selected = matches!(
                (item.CtlID as usize, (*p).hours),
                (RANGE24, 24) | (RANGE7, 168) | (RANGE30, 720)
            );
            let dpi = GetDpiForWindow(hwnd).max(96) as f64 / 96.0;
            let painter = Painter {
                dc: item.hDC,
                scale: dpi,
            };
            let w = ((item.rcItem.right - item.rcItem.left) as f64 / dpi) as i32;
            let h = ((item.rcItem.bottom - item.rcItem.top) as f64 / dpi) as i32;
            painter.fill(0, 0, w, h, if selected { FG } else { BG });
            painter.border(
                0,
                0,
                w,
                h,
                if selected || item.itemState & ODS_FOCUS != 0 {
                    FG
                } else {
                    GRID
                },
            );
            let label = match item.CtlID as usize {
                RANGE24 => "24H",
                RANGE7 => "7D",
                RANGE30 => "30D",
                REFRESH => "REFRESH",
                _ => "HIDE",
            };
            painter.text(
                label,
                0,
                0,
                w,
                h,
                11,
                if selected { BG } else { FG },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            return 1;
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let screen = BeginPaint(hwnd, &mut ps);
            let mut rect: RECT = zeroed();
            GetClientRect(hwnd, &mut rect);
            let dc = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, rect.right.max(1), rect.bottom.max(1));
            if !dc.is_null() && !bitmap.is_null() {
                let old = SelectObject(dc, bitmap);
                let scale = GetDpiForWindow(hwnd).max(96) as f64 / 96.0;
                let painter = Painter { dc, scale };
                painter.fill(0, 0, 640, 594, BG);
                if !p.is_null() {
                    paint(&painter, &*p);
                }
                BitBlt(screen, 0, 0, rect.right, rect.bottom, dc, 0, 0, SRCCOPY);
                SelectObject(dc, old);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            if !dc.is_null() {
                DeleteDC(dc);
            }
            EndPaint(hwnd, &ps);
            return 0;
        }
        WM_PRINTCLIENT if !p.is_null() => {
            let painter = Painter {
                dc: wp as HDC,
                scale: GetDpiForWindow(hwnd).max(96) as f64 / 96.0,
            };
            painter.fill(0, 0, 640, 594, BG);
            paint(&painter, &*p);
            return 0;
        }
        _ => (),
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn color(rgb: u32) -> u32 {
    ((rgb & 255) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 255)
}
struct Painter {
    dc: HDC,
    scale: f64,
}
impl Painter {
    fn px(&self, n: i32) -> i32 {
        (n as f64 * self.scale).round() as i32
    }
    unsafe fn fill(&self, x: i32, y: i32, w: i32, h: i32, rgb: u32) {
        let b = CreateSolidBrush(color(rgb));
        let r = RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        };
        FillRect(self.dc, &r, b);
        DeleteObject(b);
    }
    unsafe fn line(&self, x: i32, y: i32, x2: i32, y2: i32, rgb: u32, dotted: bool) {
        let pen = CreatePen(
            if dotted { PS_DOT } else { PS_SOLID },
            self.px(1).max(1),
            color(rgb),
        );
        let old = SelectObject(self.dc, pen);
        MoveToEx(self.dc, self.px(x), self.px(y), null_mut());
        LineTo(self.dc, self.px(x2), self.px(y2));
        SelectObject(self.dc, old);
        DeleteObject(pen);
    }
    unsafe fn border(&self, x: i32, y: i32, w: i32, h: i32, rgb: u32) {
        self.line(x, y, x + w, y, rgb, false);
        self.line(x + w - 1, y, x + w - 1, y + h, rgb, false);
        self.line(x, y + h - 1, x + w, y + h - 1, rgb, false);
        self.line(x, y, x, y + h, rgb, false);
    }
    #[allow(clippy::too_many_arguments)]
    unsafe fn text(
        &self,
        text: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        size: i32,
        rgb: u32,
        flags: u32,
    ) {
        let font = CreateFontW(
            -self.px(size),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            CLEARTYPE_QUALITY as u32,
            FIXED_PITCH as u32,
            wide("Consolas").as_ptr(),
        );
        let old = SelectObject(self.dc, font);
        SetBkMode(self.dc, TRANSPARENT as i32);
        SetTextColor(self.dc, color(rgb));
        let mut r = RECT {
            left: self.px(x),
            top: self.px(y),
            right: self.px(x + w),
            bottom: self.px(y + h),
        };
        let mut value = wide(text);
        DrawTextW(self.dc, value.as_mut_ptr(), -1, &mut r, flags | DT_NOPREFIX);
        SelectObject(self.dc, old);
        DeleteObject(font);
    }
}

unsafe fn paint(p: &Painter, s: &State) {
    let snap = &s.snapshot;
    let at = if snap.demo {
        snap.samples.last().map_or(history::now(), |s| s.at)
    } else {
        history::now()
    };
    p.text("PB / BATTERY TERMINAL", 28, 22, 420, 20, 13, FG, 0);
    p.text(
        if snap.demo {
            "[ DEMO DATA ]"
        } else if snap.stale {
            "[ OFFLINE ]"
        } else {
            "[ LIVE ]"
        },
        440,
        22,
        172,
        20,
        12,
        if snap.stale { MUTED } else { GOLD },
        DT_RIGHT,
    );
    p.line(28, 54, 612, 54, GRID, false);
    p.text("PULSAR X2 CRAZYLIGHT", 28, 72, 420, 20, 12, MUTED, 0);
    let percentage = snap
        .current
        .map_or("--".into(), |b| format!("{}%", b.percent));
    p.text(&percentage, 24, 96, 310, 102, 84, FG, DT_SINGLELINE);
    let charge = if snap.stale {
        "LAST KNOWN / UNAVAILABLE"
    } else if snap.current.is_some_and(|b| b.charging) {
        "CHARGING / USB CONNECTED"
    } else {
        "DISCHARGING / WIRELESS"
    };
    p.text(charge, 28, 202, 325, 20, 11, MUTED, 0);
    let estimate = if !snap.stale {
        history::estimate(&snap.samples, at)
    } else {
        None
    };
    p.line(330, 102, 330, 221, GRID, false);
    p.text("EST. TIME TO EMPTY", 356, 108, 240, 18, 11, MUTED, 0);
    let time = if let Some(e) = estimate {
        if e.hours >= 48.0 {
            format!("~{:.1} DAYS", e.hours / 24.0)
        } else {
            format!(
                "~{:.0}H {:02}M",
                e.hours.floor(),
                ((e.hours.fract() * 60.0).floor() as u64).min(59)
            )
        }
    } else {
        "--".into()
    };
    p.text(&time, 354, 138, 250, 42, 30, FG, DT_SINGLELINE);
    let explanation = if snap.stale {
        "Waiting for a live reading"
    } else if snap.current.is_some_and(|b| b.charging) {
        "Available when discharging"
    } else if estimate.is_some() {
        "If this drain rate continues"
    } else {
        "Learning your discharge rate"
    };
    p.text(explanation, 356, 188, 250, 35, 11, MUTED, DT_WORDBREAK);
    for i in 0..40 {
        let filled = snap
            .current
            .is_some_and(|b| i * 100 < b.percent as i32 * 40);
        p.fill(
            28 + i * 14,
            237,
            11,
            4,
            if filled {
                if snap.stale {
                    MUTED
                } else {
                    FG
                }
            } else {
                GRID
            },
        );
    }
    p.text("CHARGE HISTORY", 28, 270, 270, 18, 12, FG, 0);
    graph(p, s, at);
    p.text("DISCHARGE", 44, 494, 104, 17, 10, MUTED, 0);
    p.line(28, 501, 38, 501, FG, false);
    p.text("CHARGING", 171, 494, 100, 17, 10, MUTED, 0);
    p.line(155, 501, 165, 501, GOLD, false);
    let rate = estimate.map_or("RATE: LEARNING".into(), |e| {
        format!("{:.1}%/H  /  {:.1}H OBSERVED", e.rate, e.observed_hours)
    });
    p.text(&rate, 302, 494, 310, 17, 10, MUTED, DT_RIGHT);
    p.line(28, 526, 612, 526, GRID, false);
    let note = if snap.demo {
        "ILLUSTRATIVE HISTORY / NOT YOUR DATA"
    } else if snap.note.is_some() {
        "HISTORY SAVE UNAVAILABLE"
    } else {
        "LOCAL HISTORY / 2 MIN UPDATES"
    };
    p.text(note, 28, 549, 356, 18, 10, MUTED, 0);
    if let Some(note) = &snap.note {
        p.text(note, 28, 574, 584, 15, 9, GOLD, DT_END_ELLIPSIS);
    }
}

unsafe fn graph(p: &Painter, s: &State, at: u64) {
    let x0 = 60;
    let x1 = 608;
    let y0 = 314;
    let y1 = 462;
    let start = at.saturating_sub(s.hours * 3600);
    for v in [0, 25, 50, 75, 100] {
        let y = y1 - (y1 - y0) * v / 100;
        p.line(x0, y, x1, y, GRID, true);
        p.text(&format!("{v}"), 24, y - 6, 27, 16, 10, MUTED, DT_RIGHT);
    }
    for i in 0..=4 {
        let x = x0 + (x1 - x0) * i / 4;
        p.line(x, y0, x, y1, GRID, true);
    }
    let points: Vec<_> = s
        .snapshot
        .samples
        .iter()
        .filter(|v| v.at >= start && v.at <= at)
        .collect();
    let mut prev: Option<(i32, i32, &Sample)> = None;
    for point in &points {
        let x =
            x0 + ((point.at - start) as f64 / (s.hours * 3600) as f64 * (x1 - x0) as f64) as i32;
        let y = y1 - (y1 - y0) * point.percent as i32 / 100;
        let rgb = if point.charging { GOLD } else { FG };
        if let Some((px, py, old)) = prev {
            if point.at - old.at <= MAX_GAP {
                p.line(px, py, x, py, if old.charging { GOLD } else { FG }, false);
                p.line(x, py, x, y, rgb, false);
            }
        }
        prev = Some((x, y, point));
    }
    if let Some((x, y, last)) = prev {
        p.fill(x - 2, y - 2, 5, 5, if last.charging { GOLD } else { FG });
    }
    if points.len() < 2 {
        p.fill(126, 367, 418, 39, BG);
        p.text(
            "COLLECTING BATTERY HISTORY",
            126,
            366,
            418,
            19,
            12,
            FG,
            DT_CENTER,
        );
        p.text(
            "Keep the monitor running to see your trend.",
            126,
            387,
            418,
            18,
            10,
            MUTED,
            DT_CENTER,
        );
    }
    let ago = if s.hours == 24 {
        "24 HOURS AGO"
    } else if s.hours == 168 {
        "7 DAYS AGO"
    } else {
        "30 DAYS AGO"
    };
    p.text(ago, x0, 472, 180, 16, 10, MUTED, 0);
    p.text("NOW", 528, 472, 80, 16, 10, MUTED, DT_RIGHT);
}

pub fn demo() -> Snapshot {
    let at = history::now();
    let mut samples = Vec::new();
    for i in 0..=720u64 {
        samples.push(Sample {
            at: at - 86400 + i * 120,
            percent: (96 - i / 18) as u8,
            charging: false,
        });
    }
    let last = *samples.last().unwrap();
    Snapshot {
        current: Some(Battery {
            percent: last.percent,
            charging: false,
            millivolts: None,
        }),
        stale: false,
        samples,
        note: None,
        demo: true,
    }
}

pub fn preview() -> Result<(), String> {
    let panel = Panel::new(null_mut())?;
    panel.set(demo());
    panel.show();
    unsafe {
        let mut message: MSG = zeroed();
        loop {
            let r = GetMessageW(&mut message, null_mut(), 0, 0);
            if r <= 0 {
                break;
            }
            if !panel.dialog_message(&message) {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    Ok(())
}

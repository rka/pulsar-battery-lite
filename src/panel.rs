//! Battery window drawn on a character grid in the visual language of
//! WALLHACK Terminal's default "monochrome" theme: black ground, white text,
//! opacity tiers instead of extra colours, hairline panel borders, uppercase
//! monospace labels, dot leaders, bracketed key hints and ● battery cells.
//! Everything is painted with GDI; there are no child controls.
use crate::{
    history::{self, Estimate, Sample},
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
    System::{LibraryLoader::*, Time::*},
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

// Monochrome theme: #FFF text on #000, with Tailwind-style text/NN tiers
// flattened onto black. Colour only carries state, as in WALLHACK Terminal.
const BG: u32 = 0x000000;
const TEXT: u32 = 0xffffff;
const T90: u32 = 0xe6e6e6;
const T75: u32 = 0xbfbfbf;
const T50: u32 = 0x808080;
const T40: u32 = 0x666666;
const T20: u32 = 0x333333;
const T10: u32 = 0x1a1a1a;
const GREEN: u32 = 0x00c950; // connected ◆
const YELLOW: u32 = 0xfac800; // syncing ◆, charging
const YELLOW_DIM: u32 = 0x3e3200;
const RED: u32 = 0xfb2c36; // low battery cells

const COLS: i32 = 66;
const ROWS: i32 = 28;
const FONT_PX: f64 = 14.0;
const ROW_PX: f64 = 18.0;
const RIGHT: i32 = COLS - 1; // exclusive end column of the content area
const GRAPH_TOP: i32 = 14;
const GRAPH_ROWS: i32 = 10;
const PLOT_COL: i32 = 7;
const FOOTER: i32 = ROWS - 1;
const FACES: [&str; 4] = [
    "JetBrains Mono",
    "JetBrainsMono NFM",
    "JetBrainsMono Nerd Font Mono",
    "Consolas",
];
pub const REFRESH_MESSAGE: u32 = WM_APP + 10;
const WM_MOUSELEAVE: u32 = 0x02a3;

pub struct Snapshot {
    pub current: Option<Battery>,
    pub stale: bool,
    pub syncing: bool,
    pub read_at: Option<u64>,
    pub error: Option<String>,
    pub samples: Vec<Sample>,
    pub note: Option<String>,
    pub demo: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Metric {
    Charge,
    Voltage,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Close,
    Refresh,
    Range(u64),
    Metric(Metric),
}
const RANGES: [(u64, &str, &str); 3] = [
    (24, "24H", "24H AGO"),
    (7 * 24, "7D", "7D AGO"),
    (30 * 24, "30D", "30D AGO"),
];

struct State {
    snapshot: Snapshot,
    hours: u64,
    metric: Metric,
    owner: HWND,
    font: HFONT,
    cw: i32,
    rh: i32,
    ty: i32,
    line: i32,
    hover: Option<Action>,
    tracking: bool,
    hits: Vec<(RECT, Action)>,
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
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                name.as_ptr(),
                wide("Pulsar Battery Lite").as_ptr(),
                WS_POPUP,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                1,
                1,
                owner,
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return Err("Cannot create battery window".into());
            }
            let state = Box::new(State {
                snapshot: Snapshot {
                    current: None,
                    stale: true,
                    syncing: false,
                    read_at: None,
                    error: None,
                    samples: Vec::new(),
                    note: None,
                    demo: false,
                },
                hours: 24,
                metric: Metric::Charge,
                owner,
                font: null_mut(),
                cw: 8,
                rh: 16,
                ty: 0,
                line: 1,
                hover: None,
                tracking: false,
                hits: Vec::new(),
            });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
            // Square corners: WALLHACK panels have no radius.
            let square = 1i32; // DWMWCP_DONOTROUND
            DwmSetWindowAttribute(hwnd, 33, (&square as *const i32).cast(), 4);
            resize(hwnd, None);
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
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let x = (point.x - w).clamp(
                    info.rcWork.left,
                    (info.rcWork.right - w).max(info.rcWork.left),
                );
                let y = (info.rcWork.bottom - h - 12).max(info.rcWork.top);
                // Moving can cross monitors; WM_DPICHANGED then re-measures the grid.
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
            SetFocus(self.hwnd);
        }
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

unsafe extern "system" fn font_found(
    _: *const LOGFONTW,
    _: *const TEXTMETRICW,
    _: u32,
    found: LPARAM,
) -> i32 {
    *(found as *mut bool) = true;
    0
}

pub(crate) unsafe fn has_font(dc: HDC, face: &str) -> bool {
    let mut lf: LOGFONTW = zeroed();
    lf.lfCharSet = DEFAULT_CHARSET;
    for (d, c) in lf.lfFaceName.iter_mut().take(31).zip(face.encode_utf16()) {
        *d = c;
    }
    let mut found = false;
    EnumFontFamiliesExW(
        dc,
        &lf,
        Some(font_found),
        &mut found as *mut bool as LPARAM,
        0,
    );
    found
}

/// Measures the character grid for the window's DPI and sizes the window to it.
/// `origin` keeps a position suggested by WM_DPICHANGED.
unsafe fn resize(hwnd: HWND, origin: Option<(i32, i32)>) {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    if ptr.is_null() {
        return;
    }
    let s = &mut *ptr;
    let scale = GetDpiForWindow(hwnd).max(96) as f64 / 96.0;
    let dc = GetDC(hwnd);
    let face = FACES
        .iter()
        .find(|f| has_font(dc, f))
        .copied()
        .unwrap_or("Consolas");
    if !s.font.is_null() {
        DeleteObject(s.font);
    }
    s.font = CreateFontW(
        -((FONT_PX * scale).round() as i32),
        0,
        0,
        0,
        FW_NORMAL as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_TT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        FIXED_PITCH as u32,
        wide(face).as_ptr(),
    );
    let old = SelectObject(dc, s.font);
    let mut tm: TEXTMETRICW = zeroed();
    GetTextMetricsW(dc, &mut tm);
    let mut size: SIZE = zeroed();
    GetTextExtentPoint32W(dc, wide("0").as_ptr(), 1, &mut size);
    SelectObject(dc, old);
    ReleaseDC(hwnd, dc);
    s.cw = size.cx.max(1);
    s.rh = (ROW_PX * scale).round() as i32;
    // Like CSS line-height: 1, centre the font's ascent+descent box in the row.
    s.ty = (s.rh - tm.tmHeight) / 2;
    s.line = scale.round().max(1.0) as i32;
    let w = COLS * s.cw + 2 * s.line;
    let h = ROWS * s.rh + 2 * s.line;
    let (x, y, flags) = match origin {
        Some((x, y)) => (x, y, SWP_NOZORDER | SWP_NOACTIVATE),
        None => (0, 0, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOMOVE),
    };
    SetWindowPos(hwnd, null_mut(), x, y, w, h, flags);
    InvalidateRect(hwnd, null(), 0);
}

unsafe fn hit(s: &State, lp: LPARAM) -> Option<Action> {
    let x = (lp & 0xffff) as i16 as i32;
    let y = ((lp >> 16) & 0xffff) as i16 as i32;
    s.hits
        .iter()
        .find(|(r, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
        .map(|(_, a)| *a)
}

unsafe fn perform(hwnd: HWND, s: &mut State, action: Action) {
    match action {
        Action::Close => {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        Action::Refresh => {
            if !s.owner.is_null() && !s.snapshot.syncing {
                PostMessageW(s.owner, REFRESH_MESSAGE, 0, 0);
            }
        }
        Action::Range(hours) => s.hours = hours,
        Action::Metric(metric) => s.metric = metric,
    }
    InvalidateRect(hwnd, null(), 0);
}

fn step_range(hours: u64, by: isize) -> u64 {
    let i = RANGES.iter().position(|r| r.0 == hours).unwrap_or(0) as isize;
    RANGES[(i + by).rem_euclid(RANGES.len() as isize) as usize].0
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCDESTROY {
        let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if !p.is_null() {
            let state = Box::from_raw(p);
            if !state.font.is_null() {
                DeleteObject(state.font);
            }
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    if p.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let s = &mut *p;
    match msg {
        WM_CLOSE => {
            if s.owner.is_null() {
                DestroyWindow(hwnd);
            } else {
                ShowWindow(hwnd, SW_HIDE);
            }
            return 0;
        }
        WM_DESTROY if s.owner.is_null() => {
            PostQuitMessage(0);
            return 0;
        }
        WM_KEYDOWN => {
            let ctrl_or_alt = GetKeyState(VK_CONTROL as i32) < 0 || GetKeyState(VK_MENU as i32) < 0;
            match wp as u16 {
                VK_ESCAPE => perform(hwnd, s, Action::Close),
                VK_LEFT => perform(hwnd, s, Action::Range(step_range(s.hours, -1))),
                VK_RIGHT => perform(hwnd, s, Action::Range(step_range(s.hours, 1))),
                VK_TAB | 0x56 /* V */ => {
                    let next = if s.metric == Metric::Charge { Metric::Voltage } else { Metric::Charge };
                    perform(hwnd, s, Action::Metric(next));
                }
                VK_F5 | 0x52 /* R */ if !ctrl_or_alt => perform(hwnd, s, Action::Refresh),
                k @ 0x31..=0x33 => perform(hwnd, s, Action::Range(RANGES[(k - 0x31) as usize].0)),
                _ => return DefWindowProcW(hwnd, msg, wp, lp),
            }
            return 0;
        }
        WM_NCHITTEST => {
            // The header row (except its [X]) drags the borderless window.
            let mut pt = POINT {
                x: (lp & 0xffff) as i16 as i32,
                y: ((lp >> 16) & 0xffff) as i16 as i32,
            };
            ScreenToClient(hwnd, &mut pt);
            let client = ((pt.y as u32 & 0xffff) << 16 | (pt.x as u32 & 0xffff)) as LPARAM;
            if pt.y >= 0 && pt.y < s.line + s.rh && hit(s, client).is_none() {
                return HTCAPTION as LRESULT;
            }
            return HTCLIENT as LRESULT;
        }
        WM_MOUSEMOVE => {
            if !s.tracking {
                let mut t: TRACKMOUSEEVENT = zeroed();
                t.cbSize = size_of::<TRACKMOUSEEVENT>() as u32;
                t.dwFlags = TME_LEAVE;
                t.hwndTrack = hwnd;
                s.tracking = TrackMouseEvent(&mut t) != 0;
            }
            let over = hit(s, lp);
            if over != s.hover {
                s.hover = over;
                InvalidateRect(hwnd, null(), 0);
            }
            return 0;
        }
        WM_MOUSELEAVE => {
            s.tracking = false;
            if s.hover.take().is_some() {
                InvalidateRect(hwnd, null(), 0);
            }
            return 0;
        }
        WM_SETCURSOR if (lp & 0xffff) as u32 == HTCLIENT && s.hover.is_some() => {
            SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            return 1;
        }
        WM_LBUTTONUP => {
            if let Some(action) = hit(s, lp) {
                perform(hwnd, s, action);
            }
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_DPICHANGED => {
            let rect = &*(lp as *const RECT);
            resize(hwnd, Some((rect.left, rect.top)));
            return 0;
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
                paint(s, dc, &rect);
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
        WM_PRINTCLIENT => {
            let mut rect: RECT = zeroed();
            GetClientRect(hwnd, &mut rect);
            paint(s, wp as HDC, &rect);
            return 0;
        }
        _ => (),
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Pixel helpers on the character grid: (col, row) cells inside a hairline frame.
struct Grid {
    dc: HDC,
    cw: i32,
    rh: i32,
    ty: i32,
    line: i32,
}
impl Grid {
    fn x(&self, col: i32) -> i32 {
        self.line + col * self.cw
    }
    fn y(&self, row: i32) -> i32 {
        self.line + row * self.rh
    }
    fn cell(&self, col: i32, row: i32, cols: i32) -> RECT {
        RECT {
            left: self.x(col),
            top: self.y(row),
            right: self.x(col + cols),
            bottom: self.y(row + 1),
        }
    }
    unsafe fn fill(&self, r: RECT, rgb: u32) {
        SetDCBrushColor(self.dc, color(rgb));
        FillRect(self.dc, &r, GetStockObject(DC_BRUSH));
    }
    unsafe fn frame(&self, r: RECT, rgb: u32) {
        let l = self.line;
        self.fill(
            RECT {
                bottom: r.top + l,
                ..r
            },
            rgb,
        );
        self.fill(
            RECT {
                top: r.bottom - l,
                ..r
            },
            rgb,
        );
        self.fill(
            RECT {
                right: r.left + l,
                ..r
            },
            rgb,
        );
        self.fill(
            RECT {
                left: r.right - l,
                ..r
            },
            rgb,
        );
    }
    unsafe fn text_at(&self, x: i32, y: i32, text: &str, rgb: u32) {
        SetTextColor(self.dc, color(rgb));
        let w: Vec<u16> = text.encode_utf16().collect();
        TextOutW(self.dc, x, y + self.ty, w.as_ptr(), w.len() as i32);
    }
    unsafe fn text(&self, col: i32, row: i32, text: &str, rgb: u32) {
        self.text_at(self.x(col), self.y(row), text, rgb);
    }
    /// Right-aligns so the last character sits just before `end`.
    unsafe fn text_end(&self, end: i32, row: i32, text: &str, rgb: u32) -> i32 {
        let col = end - text.chars().count() as i32;
        self.text(col, row, text, rgb);
        col
    }
    /// `LABEL ........ VALUE`, the row style of WALLHACK option lists.
    unsafe fn leader(&self, col: i32, end: i32, row: i32, label: &str, value: &str, rgb: u32) {
        self.text(col, row, label, T90);
        let start = col + label.chars().count() as i32 + 1;
        let value_col = self.text_end(end, row, value, rgb);
        let dots = (value_col - 1 - start).max(0) as usize;
        self.text(start, row, &".".repeat(dots), T40);
    }
}

fn color(rgb: u32) -> u32 {
    ((rgb & 255) << 16) | (rgb & 0xff00) | ((rgb >> 16) & 255)
}

// 5×7 dot-matrix glyphs for the large percentage readout.
const GLYPHS: [(char, [u8; 7]); 13] = [
    ('0', [0x0e, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0e]),
    ('1', [0x04, 0x0c, 0x04, 0x04, 0x04, 0x04, 0x0e]),
    ('2', [0x0e, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1f]),
    ('3', [0x1f, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0e]),
    ('4', [0x02, 0x06, 0x0a, 0x12, 0x1f, 0x02, 0x02]),
    ('5', [0x1f, 0x10, 0x1e, 0x01, 0x01, 0x11, 0x0e]),
    ('6', [0x06, 0x08, 0x10, 0x1e, 0x11, 0x11, 0x0e]),
    ('7', [0x1f, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08]),
    ('8', [0x0e, 0x11, 0x11, 0x0e, 0x11, 0x11, 0x0e]),
    ('9', [0x0e, 0x11, 0x11, 0x0f, 0x01, 0x02, 0x0c]),
    ('%', [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03]),
    ('-', [0x00, 0x00, 0x00, 0x1f, 0x00, 0x00, 0x00]),
    (' ', [0; 7]),
];

/// Draws `text` as dot-matrix glyphs, one cell wide per dot, spanning `rows` rows.
/// Unlit dots stay faintly visible, like an LED panel.
unsafe fn matrix(g: &Grid, col: i32, row: i32, rows: i32, text: &str, rgb: u32) {
    let dot_h = (rows * g.rh) as f64 / 7.0;
    let gap = g.line;
    for (i, ch) in text.chars().enumerate() {
        let bits = GLYPHS
            .iter()
            .find(|(c, _)| *c == ch)
            .map_or([0; 7], |(_, b)| *b);
        let gx = col + i as i32 * 6;
        for (y, line) in bits.iter().enumerate() {
            for x in 0..5 {
                let lit = line & (0x10 >> x) != 0;
                let top = g.y(row) + (y as f64 * dot_h).round() as i32;
                let bottom = g.y(row) + ((y + 1) as f64 * dot_h).round() as i32 - gap;
                g.fill(
                    RECT {
                        left: g.x(gx + x),
                        top,
                        right: g.x(gx + x + 1) - gap,
                        bottom,
                    },
                    if lit { rgb } else { T10 },
                );
            }
        }
    }
}

unsafe fn diamond(g: &Grid, col: i32, row: i32, rgb: u32) {
    let cx = g.x(col) + g.cw / 2;
    let cy = g.y(row) + g.rh / 2;
    let r = (g.cw / 2).max(4);
    let points = [
        POINT { x: cx, y: cy - r },
        POINT { x: cx + r, y: cy },
        POINT { x: cx, y: cy + r },
        POINT { x: cx - r, y: cy },
    ];
    let old_pen = SelectObject(g.dc, GetStockObject(NULL_PEN));
    let old_brush = SelectObject(g.dc, GetStockObject(DC_BRUSH));
    SetDCBrushColor(g.dc, color(rgb));
    Polygon(g.dc, points.as_ptr(), 4);
    SelectObject(g.dc, old_brush);
    SelectObject(g.dc, old_pen);
}

/// WALLHACK's battery meter: five ● cells half a character apart,
/// lit = ceil(percent / 20), red when low. Returns the column after the meter.
unsafe fn cells(g: &Grid, col: i32, row: i32, percent: u8) -> i32 {
    let lit = (percent as i32 * 5 + 99) / 100;
    for i in 0..5 {
        let rgb = if i >= lit {
            T20
        } else if percent <= 20 {
            RED
        } else {
            TEXT
        };
        g.text_at(g.x(col) + i * g.cw * 3 / 2, g.y(row), "●", rgb);
    }
    col + 8
}

fn duration(hours: f64) -> String {
    if hours >= 48.0 {
        format!("~{:.1} DAYS", hours / 24.0)
    } else {
        let minutes = (hours * 60.0).round() as u64;
        format!("~{}H {:02}M", minutes / 60, minutes % 60)
    }
}

fn clock(epoch: u64) -> String {
    unsafe {
        let t = (epoch + 11_644_473_600) * 10_000_000;
        let ft = FILETIME {
            dwLowDateTime: t as u32,
            dwHighDateTime: (t >> 32) as u32,
        };
        let mut utc: SYSTEMTIME = zeroed();
        let mut local: SYSTEMTIME = zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0
        {
            return "--".into();
        }
        format!(
            "{:02}:{:02}:{:02}",
            local.wHour, local.wMinute, local.wSecond
        )
    }
}

fn fit(text: &str, cols: i32) -> String {
    let cols = cols.max(1) as usize;
    if text.chars().count() <= cols {
        text.into()
    } else {
        text.chars().take(cols - 1).chain(Some('…')).collect()
    }
}

unsafe fn paint(s: &mut State, dc: HDC, client: &RECT) {
    let g = Grid {
        dc,
        cw: s.cw,
        rh: s.rh,
        ty: s.ty,
        line: s.line,
    };
    let old_font = SelectObject(dc, s.font);
    SetBkMode(dc, TRANSPARENT as i32);
    g.fill(*client, BG);
    g.frame(*client, TEXT);
    s.hits.clear();
    let snap = &s.snapshot;
    let at = if snap.demo {
        snap.samples.last().map_or(history::now(), |s| s.at)
    } else {
        history::now()
    };
    let live = !snap.stale && snap.current.is_some();
    let charging = live && snap.current.is_some_and(|b| b.charging);
    let estimate = if live && !charging {
        history::estimate(&snap.samples, at)
    } else {
        None
    };

    // ── Panel header: title and [X], separated by hairlines.
    g.text(1, 0, "PULSAR BATTERY LITE", TEXT);
    let close = RECT {
        left: g.x(RIGHT - 2),
        right: client.right - g.line,
        ..g.cell(0, 0, 1)
    };
    let hot = s.hover == Some(Action::Close);
    if hot {
        g.fill(close, TEXT);
    }
    g.fill(
        RECT {
            right: close.left + g.line,
            ..close
        },
        TEXT,
    );
    g.text(RIGHT - 1, 0, "X", if hot { BG } else { TEXT });
    s.hits.push((close, Action::Close));
    g.fill(
        RECT {
            left: 0,
            top: g.y(1) - g.line,
            right: client.right,
            bottom: g.y(1),
        },
        TEXT,
    );

    // ── Device row: ◆ NAME ●●●●● STATE ........ LIVE
    diamond(
        &g,
        1,
        2,
        if snap.syncing {
            YELLOW
        } else if live {
            GREEN
        } else {
            T40
        },
    );
    g.text(3, 2, "PULSAR X2 CRAZYLIGHT", TEXT);
    match snap.current {
        Some(b) if live => {
            let next = cells(&g, 24, 2, b.percent);
            g.text(
                next,
                2,
                if b.charging { "CHARGING" } else { "ON BATTERY" },
                T75,
            );
        }
        _ => g.text(24, 2, "OFFLINE", T40),
    }
    let (status, status_color) = if snap.syncing {
        ("SYNCING", YELLOW)
    } else if snap.demo {
        ("DEMO DATA", YELLOW)
    } else if live {
        ("LIVE", T50)
    } else {
        ("LAST KNOWN", T40)
    };
    g.text_end(RIGHT, 2, status, status_color);

    // ── Readout: dot-matrix percentage beside key/value rows.
    let percent = snap
        .current
        .map_or("--".into(), |b| format!("{}%", b.percent));
    matrix(
        &g,
        1,
        4,
        5,
        &format!("{percent:>4}"),
        if live { TEXT } else { T40 },
    );
    let volts = snap
        .current
        .and_then(|b| b.millivolts)
        .map_or("--".into(), |mv| format!("{:.3} V", mv as f64 / 1000.0));
    let trend = if live {
        history::voltage_trend(&snap.samples, at)
    } else {
        None
    }
    .map_or("--".into(), |mvh| format!("{:+.0} MV/H", mvh));
    let left = if charging {
        "CHARGING".into()
    } else if !live {
        "--".into()
    } else {
        estimate.map_or("LEARNING".into(), |e: Estimate| duration(e.hours))
    };
    let rate = estimate.map_or("--".into(), |e| format!("{:.1}%/H", e.rate));
    let read = snap.read_at.map_or("--".into(), clock);
    let value_color = if live { TEXT } else { T50 };
    for (i, (label, value)) in [
        ("VOLTAGE", volts),
        ("VOLTAGE TREND", trend),
        ("TIME TO EMPTY", left),
        ("DRAIN RATE", rate),
        ("LAST READING", read),
    ]
    .iter()
    .enumerate()
    {
        g.leader(28, RIGHT, 4 + i as i32, label, value, value_color);
    }

    // ── Context line.
    let (note, note_color) = if snap.demo {
        ("ILLUSTRATIVE HISTORY / NOT YOUR DATA".to_string(), YELLOW)
    } else if let Some(note) = &snap.note {
        (note.to_uppercase(), YELLOW)
    } else if !live {
        (
            snap.error
                .as_deref()
                .map_or("WAITING FOR A LIVE READING".into(), str::to_uppercase),
            T50,
        )
    } else if charging {
        (
            "TIME TO EMPTY RETURNS WHEN THE MOUSE IS UNPLUGGED".into(),
            T50,
        )
    } else if let Some(e) = estimate {
        (
            format!(
                "IF THIS DRAIN CONTINUES / FIT OVER {:.1}H OBSERVED",
                e.observed_hours
            ),
            T50,
        )
    } else {
        (
            "LEARNING DISCHARGE / NEEDS 30 MIN AND A 5% FALL".into(),
            T50,
        )
    };
    g.text(1, 10, &fit(&note, RIGHT - 1), note_color);

    // ── Tabs: graph metric on the left, time range on the right.
    let mut tab = |col: i32, label: &str, action: Action, selected: bool| -> i32 {
        let w = label.chars().count() as i32 + 2;
        let r = g.cell(col, 12, w);
        let hot = s.hover == Some(action);
        if selected || hot {
            g.frame(r, if selected { TEXT } else { T50 });
        }
        g.text(col + 1, 12, label, if selected || hot { TEXT } else { T50 });
        s.hits.push((r, action));
        w
    };
    let mut col = 1;
    for (metric, label) in [(Metric::Charge, "CHARGE"), (Metric::Voltage, "VOLTAGE")] {
        col += tab(col, label, Action::Metric(metric), s.metric == metric) + 2;
    }
    let mut col = RIGHT - RANGES.iter().map(|r| r.1.len() as i32 + 2).sum::<i32>() - 4;
    for (hours, label, _) in RANGES {
        col += tab(col, label, Action::Range(hours), s.hours == hours) + 2;
    }

    graph(&g, s, at);

    // ── Panel footer: key hints left, actions right.
    let footer_top = g.y(FOOTER);
    g.fill(
        RECT {
            left: 0,
            top: footer_top,
            right: client.right,
            bottom: footer_top + g.line,
        },
        TEXT,
    );
    g.text(1, FOOTER, "[←→] RANGE  [TAB] GRAPH", T50);
    let mut end = client.right - g.line;
    for (label, action) in [
        ("[ESC] HIDE", Action::Close),
        ("[R] REFRESH", Action::Refresh),
    ] {
        let w = (label.chars().count() as i32 + 2) * g.cw;
        let r = RECT {
            left: end - w,
            top: footer_top,
            right: end,
            bottom: client.bottom - g.line,
        };
        let disabled = action == Action::Refresh && (snap.syncing || s.owner.is_null());
        let hot = s.hover == Some(action) && !disabled;
        if hot {
            g.fill(r, TEXT);
        }
        g.fill(
            RECT {
                right: r.left + g.line,
                ..r
            },
            TEXT,
        );
        g.text_at(
            r.left + g.cw,
            footer_top,
            label,
            if hot {
                BG
            } else if disabled {
                T40
            } else {
                TEXT
            },
        );
        s.hits.push((r, action));
        end = r.left;
    }
    SelectObject(dc, old_font);
}

/// One bar per character column: a bright cap on a dim body, like a terminal
/// chart built from block characters. Empty columns had no readings.
unsafe fn graph(g: &Grid, s: &State, at: u64) {
    let snap = &s.snapshot;
    let span = s.hours * 3600;
    let start = at.saturating_sub(span);
    let columns = (RIGHT - PLOT_COL) as usize;
    let voltage = s.metric == Metric::Voltage;
    let value = |p: &Sample| -> Option<f64> {
        if voltage {
            p.millivolts.map(f64::from)
        } else {
            Some(p.percent as f64)
        }
    };
    let mut buckets: Vec<Option<(f64, bool)>> = vec![None; columns];
    let mut count = 0;
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for p in snap.samples.iter().filter(|p| p.at >= start && p.at <= at) {
        let Some(v) = value(p) else { continue };
        let i = (((p.at - start) as u128 * columns as u128) / span.max(1) as u128) as usize;
        let slot = &mut buckets[i.min(columns - 1)];
        *slot = Some((v, slot.is_some_and(|b| b.1) || p.charging));
        count += 1;
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let (lo, hi) = if voltage {
        let lo = (lo / 10.0).floor() * 10.0;
        let hi = ((hi / 10.0).ceil() * 10.0).max(lo + 50.0);
        (lo, hi)
    } else {
        (0.0, 100.0)
    };
    let top = g.y(GRAPH_TOP);
    let bottom = g.y(GRAPH_TOP + GRAPH_ROWS);
    let x0 = g.x(PLOT_COL);
    let x1 = g.x(RIGHT);
    // Dotted guides at the top, middle and bottom of the scale.
    for (i, y) in [top, (top + bottom) / 2, bottom - g.line]
        .iter()
        .enumerate()
    {
        let mut x = x0;
        while x < x1 {
            g.fill(
                RECT {
                    left: x,
                    top: *y,
                    right: x + g.line,
                    bottom: *y + g.line,
                },
                T20,
            );
            x += 3 * g.line;
        }
        let label = if count == 0 && voltage {
            String::new()
        } else if voltage {
            format!("{:.3}", (hi - (hi - lo) * i as f64 / 2.0) / 1000.0)
        } else {
            format!("{}", 100 - 50 * i)
        };
        let col = PLOT_COL - 1 - label.chars().count() as i32;
        g.text_at(g.x(col), y - g.rh / 2, &label, T50);
    }
    let eighth = g.rh as f64 / 8.0;
    let height = (bottom - top) as f64;
    for (i, bucket) in buckets.iter().enumerate() {
        let Some((v, charging)) = bucket else {
            continue;
        };
        let f = ((v - lo) / (hi - lo)).clamp(0.0, 1.0);
        let h = ((f * height / eighth).round() * eighth).max(eighth).round() as i32;
        let left = x0 + i as i32 * g.cw;
        let bar = RECT {
            left,
            top: bottom - h,
            right: left + g.cw - g.line,
            bottom,
        };
        let (cap, body) = if *charging {
            (YELLOW, YELLOW_DIM)
        } else {
            (TEXT, T20)
        };
        g.fill(bar, body);
        g.fill(
            RECT {
                bottom: bar.top + (2 * g.line).min(h),
                ..bar
            },
            cap,
        );
    }
    if count < 2 {
        let (title, detail) = if voltage && count == 0 {
            (
                "NO VOLTAGE HISTORY YET",
                "VOLTAGE IS RECORDED FROM V0.3 ONWARDS",
            )
        } else {
            (
                "COLLECTING BATTERY HISTORY",
                "KEEP THE MONITOR RUNNING TO SEE YOUR TREND",
            )
        };
        for (row, text, rgb) in [(GRAPH_TOP + 4, title, TEXT), (GRAPH_TOP + 5, detail, T50)] {
            let w = text.chars().count() as i32;
            let col = PLOT_COL + (RIGHT - PLOT_COL - w) / 2;
            g.fill(g.cell(col - 1, row, w + 2), BG);
            g.text(col, row, text, rgb);
        }
    }
    let ago = RANGES.iter().find(|r| r.0 == s.hours).map_or("", |r| r.2);
    g.text(PLOT_COL, GRAPH_TOP + GRAPH_ROWS, ago, T50);
    g.text_end(RIGHT, GRAPH_TOP + GRAPH_ROWS, "NOW", T50);
    // Legend.
    let row = GRAPH_TOP + GRAPH_ROWS + 2;
    let mut col = PLOT_COL;
    for (cap, body, label) in [(TEXT, T20, "DISCHARGE"), (YELLOW, YELLOW_DIM, "CHARGING")] {
        let r = g.cell(col, row, 1);
        let mid = (r.top + r.bottom) / 2;
        g.fill(
            RECT {
                top: mid - 2 * g.line,
                bottom: mid + 3 * g.line,
                right: r.right - g.line,
                ..r
            },
            body,
        );
        g.fill(
            RECT {
                top: mid - 2 * g.line,
                bottom: mid,
                right: r.right - g.line,
                ..r
            },
            cap,
        );
        g.text(col + 2, row, label, T50);
        col += label.len() as i32 + 5;
    }
    g.text_end(
        RIGHT,
        row,
        if voltage {
            "1 MV RESOLUTION"
        } else {
            "MOUSE REPORTS WHOLE %"
        },
        T40,
    );
}

pub fn demo() -> Snapshot {
    let at = history::now();
    let mut samples = Vec::new();
    let mut push = |t: u64, percent: f64, charging: bool| {
        let p = percent.round().clamp(0.0, 100.0) as u8;
        // Plausible Li-ion curve: ~3.55 V empty to ~4.18 V full, slightly
        // higher while charging, with sub-percent movement.
        let mv = 3550.0 + percent * 6.3 + if charging { 40.0 } else { 0.0 };
        samples.push(Sample {
            at: at - 86400 + t,
            percent: p,
            charging,
            millivolts: Some(mv.round() as u16),
        });
    };
    for i in 0..=300u64 {
        push(i * 120, 64.0 - i as f64 * 0.14, false); // 10 h discharge
    }
    for i in 0..=60u64 {
        push(39600 + i * 120, 22.0 + i as f64 * 1.3, true); // charge after a sleep gap
    }
    for i in 0..=350u64 {
        push(46800 + i * 112, 100.0 - i as f64 * 0.045, false);
    }
    let last = *samples.last().unwrap();
    Snapshot {
        current: Some(Battery {
            percent: last.percent,
            charging: false,
            millivolts: last.millivolts,
        }),
        stale: false,
        syncing: false,
        read_at: Some(last.at),
        error: None,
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
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    Ok(())
}

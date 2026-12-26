use crate::{
    hid,
    history::{self, History},
    model::{Battery, Notice, Reminders},
    panel::{self, Panel, Snapshot},
    update::{self, Release},
};
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::mpsc,
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::*, Registry::*, Threading::*},
    UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*},
};

const CALLBACK: u32 = WM_APP + 1;
const READING: u32 = WM_APP + 2;
const UPDATE: u32 = WM_APP + 3;
/// Posted by a second launch with `--update`.
const UPDATE_NOW: u32 = WM_APP + 4;
const POLL: usize = 1;
const UPDATE_TIMER: usize = 4;
const UPDATE_FIRST_MS: u32 = 30_000; // let the network come up after sign-in
const UPDATE_RETRY_MS: u32 = 3_600_000;
const UPDATE_EVERY_S: u64 = 86_400;
const REFRESH: u32 = 100;
const TEST: u32 = 101;
const STARTUP: u32 = 102;
const EXIT: u32 = 103;
const OPEN: u32 = 104;
const UPDATES: u32 = 105;
const STARTUP_VALUE: &str = "PulsarBatteryLite";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn fill<const N: usize>(dst: &mut [u16; N], s: &str) {
    *dst = [0; N];
    for (d, c) in dst.iter_mut().take(N - 1).zip(s.encode_utf16()) {
        *d = c;
    }
}

enum UpdateEvent {
    /// What was found, and whether the user asked.
    Checked(Result<Option<Release>, String>, bool),
    Downloaded(Result<(), String>),
}

#[derive(Default)]
struct Updates {
    available: Option<Release>,
    busy: bool,
    checked_at: u64,
    /// Install as soon as the check that is running finds something.
    install: bool,
    /// Set once the new exe is in place: start it after this process lets go.
    relaunch: Option<std::path::PathBuf>,
}

struct App {
    hwnd: HWND,
    icon: HICON,
    last: Option<Battery>,
    last_time: Option<Instant>,
    last_at: Option<u64>,
    stale: bool,
    error: String,
    busy: bool,
    tx: mpsc::Sender<Result<Battery, String>>,
    rx: mpsc::Receiver<Result<Battery, String>>,
    reminders: Reminders,
    taskbar_created: u32,
    smoke_output: Option<std::path::PathBuf>,
    icon_registered: bool,
    history: History,
    panel: Panel,
    updates: Updates,
    update_tx: mpsc::Sender<UpdateEvent>,
    update_rx: mpsc::Receiver<UpdateEvent>,
}

impl App {
    fn data(&self) -> NOTIFYICONDATAW {
        let mut n: NOTIFYICONDATAW = unsafe { zeroed() };
        n.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        n.hWnd = self.hwnd;
        n.uID = 1;
        n
    }
    fn status(&self) -> String {
        match self.last {
            Some(b) if !self.stale => format!(
                "{}: {}% - {}",
                b.model,
                b.percent,
                if b.charging {
                    panel::charging_status(&self.history.samples, history::now())
                } else {
                    "on battery".into()
                }
            ),
            Some(b) => format!(
                "{}: last known {}% ({} min ago); unavailable",
                b.model,
                b.percent,
                self.last_time.map_or(0, |t| t.elapsed().as_secs() / 60)
            ),
            None => format!("Pulsar: {}", self.error),
        }
    }
    fn update(&mut self, add: bool) {
        let text = self.last.map_or("?".into(), |b| b.percent.to_string());
        let color = if self.stale {
            0x909090
        } else if self.last.is_some_and(|b| b.charging) {
            0x40c060
        } else if self.last.is_some_and(|b| b.percent <= 20) {
            0xff7538
        } else if light_taskbar() {
            0x000000
        } else {
            0xffffff
        };
        let icon = unsafe { make_icon(&text, color) };
        if !icon.is_null() {
            let old = self.icon;
            self.icon = icon;
            let mut n = self.data();
            n.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP;
            n.hIcon = icon;
            n.uCallbackMessage = CALLBACK;
            fill(&mut n.szTip, &self.status());
            unsafe {
                self.icon_registered =
                    Shell_NotifyIconW(if add { NIM_ADD } else { NIM_MODIFY }, &n) != 0;
                if add {
                    n.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                    Shell_NotifyIconW(NIM_SETVERSION, &n);
                }
                if !old.is_null() {
                    DestroyIcon(old);
                }
            }
        }
    }
    fn notify(&self, icon: NOTIFY_ICON_INFOTIP_FLAGS, title: &str, text: &str) -> bool {
        let mut n = self.data();
        n.uFlags = NIF_INFO;
        n.dwInfoFlags = icon | NIIF_RESPECT_QUIET_TIME;
        fill(&mut n.szInfoTitle, title);
        fill(&mut n.szInfo, text);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &n) != 0 }
    }
    fn poll(&mut self) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.sync_panel();
        let tx = self.tx.clone();
        let hwnd = self.hwnd as usize;
        std::thread::spawn(move || {
            let result = hid::read_battery();
            if tx.send(result).is_ok() {
                unsafe {
                    PostMessageW(hwnd as HWND, READING, 0, 0);
                }
            }
        });
    }
    fn receive(&mut self) {
        while let Ok(result) = self.rx.try_recv() {
            self.busy = false;
            match result {
                Ok(b) => {
                    let at = history::now();
                    self.history.record(at, b);
                    self.last = Some(b);
                    self.last_at = Some(at);
                    self.last_time = Some(Instant::now());
                    self.stale = false;
                    self.error.clear();
                    if let Some(notice) = self.reminders.observe(Some(b)) {
                        let (icon, title, advice) = match notice {
                            Notice::Critical => (
                                NIIF_WARNING,
                                "Mouse battery critical",
                                "Connect its USB cable to charge.",
                            ),
                            Notice::Low => (
                                NIIF_WARNING,
                                "Time to charge your mouse",
                                "Connect its USB cable to charge.",
                            ),
                            Notice::Full => (
                                NIIF_INFO,
                                "Mouse fully charged",
                                "You can unplug the USB cable.",
                            ),
                        };
                        self.notify(
                            icon,
                            title,
                            &format!("Your Pulsar {} is at {}%. {advice}", b.model, b.percent),
                        );
                    }
                }
                Err(e) => {
                    self.stale = true;
                    self.error = e;
                    self.reminders.observe(None);
                }
            }
            self.update(false);
            self.sync_panel();
            if let Some(output) = self.smoke_output.take() {
                let notification = self.notify(NIIF_INFO, "Pulsar Battery Lite - test",
                    "Native Windows charge reminder test. Your real battery level has not triggered this notification.");
                let report = format!(
                    "{}\nLive reading: {}\nTray API accepted: {}\nNotification API accepted: {}\n",
                    self.status(),
                    !self.stale,
                    self.icon_registered,
                    notification
                );
                if let Err(e) = std::fs::write(output, report) {
                    self.error = e.to_string();
                }
                unsafe {
                    SetTimer(self.hwnd, 3, 4000, None);
                }
            }
        }
    }
    fn in_background(&mut self, work: impl FnOnce() -> UpdateEvent + Send + 'static) {
        self.updates.busy = true;
        let tx = self.update_tx.clone();
        let hwnd = self.hwnd as usize;
        std::thread::spawn(move || {
            if tx.send(work()).is_ok() {
                unsafe {
                    PostMessageW(hwnd as HWND, UPDATE, 0, 0);
                }
            }
        });
    }
    fn check_for_updates(&mut self, asked: bool) {
        if !self.updates.busy {
            self.in_background(move || UpdateEvent::Checked(update::check(), asked));
        }
    }
    fn install_update(&mut self) {
        if self.updates.busy {
            return;
        }
        let Some(release) = self.updates.available.clone() else {
            return;
        };
        self.in_background(move || {
            UpdateEvent::Downloaded(
                std::env::current_exe()
                    .map_err(|e| e.to_string())
                    .and_then(|exe| update::download(&release, &exe)),
            )
        });
    }
    fn receive_update(&mut self) {
        while let Ok(event) = self.update_rx.try_recv() {
            self.updates.busy = false;
            match event {
                UpdateEvent::Checked(Ok(found), asked) => {
                    self.updates.checked_at = history::now();
                    let new = found.is_some() && found != self.updates.available;
                    self.updates.available = found;
                    let install = std::mem::take(&mut self.updates.install);
                    match &self.updates.available {
                        Some(_) if install => self.install_update(),
                        Some(r) if new || asked => {
                            self.notify(
                                NIIF_INFO,
                                &format!("Pulsar Battery Lite {} is available", r.version),
                                "Right-click the tray icon and choose Update to install it.",
                            );
                        }
                        None if asked => {
                            self.notify(
                                NIIF_INFO,
                                "Pulsar Battery Lite is up to date",
                                &format!("You have version {}.", update::CURRENT),
                            );
                        }
                        _ => (),
                    }
                }
                UpdateEvent::Checked(Err(e), asked) => {
                    self.updates.install = false;
                    // Background checks retry quietly.
                    if asked {
                        self.notify(NIIF_WARNING, "Could not check for updates", &e);
                    }
                }
                UpdateEvent::Downloaded(result) => {
                    self.updates.install = false;
                    let result = result.and_then(|()| {
                        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                        update::swap(&exe).map_err(|e| e.to_string())?;
                        Ok(exe)
                    });
                    match result {
                        Ok(exe) => {
                            self.updates.relaunch = Some(exe);
                            unsafe {
                                DestroyWindow(self.hwnd);
                            }
                            return;
                        }
                        Err(e) => {
                            self.notify(NIIF_WARNING, "Update not installed", &e);
                        }
                    }
                }
            }
        }
    }
    fn update_label(&self) -> String {
        match &self.updates.available {
            Some(r) if self.updates.busy => format!("Updating to {}...", r.version),
            Some(r) => format!("Update to {}", r.version),
            None => "Check for updates".into(),
        }
    }
    fn sync_panel(&self) {
        self.panel.set(Snapshot {
            current: self.last,
            stale: self.stale,
            syncing: self.busy,
            read_at: self.last_at,
            error: (!self.error.is_empty()).then(|| self.error.clone()),
            samples: self.history.samples.clone(),
            note: self.history.error.clone(),
            demo: false,
        });
    }
    fn menu(hwnd: HWND, status_text: &str, update_text: &str, update_busy: bool) -> u32 {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return 0;
            }
            let status = wide(status_text);
            AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, status.as_ptr());
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(
                menu,
                MF_STRING,
                OPEN as usize,
                wide("Battery status and history...").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                REFRESH as usize,
                wide("Refresh battery now").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                TEST as usize,
                wide("Test Windows charge reminder").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING
                    | if startup_enabled() {
                        MF_CHECKED
                    } else {
                        MF_UNCHECKED
                    },
                STARTUP as usize,
                wide("Start with Windows").as_ptr(),
            );
            AppendMenuW(
                menu,
                MF_STRING | if update_busy { MF_GRAYED } else { 0 },
                UPDATES as usize,
                wide(update_text).as_ptr(),
            );
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
            AppendMenuW(menu, MF_STRING, EXIT as usize, wide("Exit").as_ptr());
            let mut p: POINT = zeroed();
            GetCursorPos(&mut p);
            SetForegroundWindow(hwnd);
            let chosen = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                p.x,
                p.y,
                0,
                hwnd,
                null(),
            );
            DestroyMenu(menu);
            PostMessageW(hwnd, WM_NULL, 0, 0);
            chosen as u32
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            let n = self.data();
            Shell_NotifyIconW(NIM_DELETE, &n);
            if !self.icon.is_null() {
                DestroyIcon(self.icon);
            }
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_DESTROY {
        PostQuitMessage(0);
        return 0;
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut App;
    if !ptr.is_null() {
        // Popup menus and error dialogs pump nested messages. Do not hold a Rust
        // reference to App while either runs; a battery result can arrive meanwhile.
        if msg == CALLBACK {
            let event = (lp as u32) & 0xffff;
            if event == WM_LBUTTONDBLCLK || event == (NIN_SELECT | 1) {
                (*ptr).panel.show();
                (*ptr).poll();
                return 0;
            }
            if event == WM_CONTEXTMENU {
                let status = (*ptr).status();
                let label = (*ptr).update_label();
                let command = App::menu(hwnd, &status, &label, (*ptr).updates.busy);
                match command {
                    OPEN => {
                        (*ptr).panel.show();
                        (*ptr).poll();
                    }
                    REFRESH => (*ptr).poll(),
                    TEST => {
                        (*ptr).notify(NIIF_INFO, "Mouse charge reminder (test)",
                        "This is a test. Real reminders appear at 20%, at 5% and when fully charged.");
                    }
                    STARTUP => {
                        if let Err(e) = set_startup(!startup_enabled()) {
                            crate::show_error(&e);
                        }
                    }
                    UPDATES if (*ptr).updates.available.is_some() => (*ptr).install_update(),
                    UPDATES => (*ptr).check_for_updates(true),
                    EXIT => {
                        DestroyWindow(hwnd);
                    }
                    _ => (),
                }
            }
            return 0;
        }
        let app = &mut *ptr;
        if msg == app.taskbar_created {
            app.update(true);
            return 0;
        }
        match msg {
            WM_TIMER if wp == POLL => {
                app.poll();
                return 0;
            }
            READING => {
                app.receive();
                return 0;
            }
            panel::REFRESH_MESSAGE => {
                app.poll();
                return 0;
            }
            WM_POWERBROADCAST if wp as u32 == 0x12 || wp as u32 == 7 => {
                app.poll();
                return 1;
            }
            WM_DEVICECHANGE => {
                SetTimer(hwnd, 2, 1500, None);
                return 0;
            }
            WM_TIMER if wp == 2 => {
                KillTimer(hwnd, 2);
                app.poll();
                return 0;
            }
            UPDATE => {
                app.receive_update();
                return 0;
            }
            UPDATE_NOW => {
                app.updates.install = true;
                app.check_for_updates(true);
                return 0;
            }
            WM_TIMER if wp == UPDATE_TIMER => {
                // An hourly tick rather than a daily one: failed checks retry soon
                // and sleep cannot postpone the next check for long.
                SetTimer(hwnd, UPDATE_TIMER, UPDATE_RETRY_MS, None);
                if history::now().saturating_sub(app.updates.checked_at) >= UPDATE_EVERY_S {
                    app.check_for_updates(false);
                }
                return 0;
            }
            WM_TIMER if wp == 3 => {
                DestroyWindow(hwnd);
                return 0;
            }
            _ => (),
        }
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

pub struct Options {
    pub smoke_output: Option<std::path::PathBuf>,
    pub open: bool,
    /// Check for an update and install it.
    pub update: bool,
    /// This version was restored because its update did not start.
    pub update_failed: bool,
}

pub fn run(options: Options) -> Result<(), String> {
    let Options {
        smoke_output,
        open,
        update,
        update_failed,
    } = options;
    unsafe {
        let mutex = CreateMutexW(null(), 0, wide("Local\\PulsarBatteryLite-rka").as_ptr());
        if mutex.is_null() {
            return Err("Cannot create application lock".into());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if open || update {
                let existing = FindWindowW(wide("PulsarBatteryLiteWindow").as_ptr(), null());
                if !existing.is_null() {
                    // This process was just launched by the user, so it may hand
                    // foreground rights to the running monitor's window.
                    let mut pid = 0;
                    GetWindowThreadProcessId(existing, &mut pid);
                    AllowSetForegroundWindow(pid);
                    if open {
                        PostMessageW(existing, CALLBACK, 0, WM_LBUTTONDBLCLK as isize);
                    }
                    if update {
                        PostMessageW(existing, UPDATE_NOW, 0, 0);
                    }
                }
            }
            CloseHandle(mutex);
            return Ok(());
        }
        let instance = GetModuleHandleW(null());
        let class = wide("PulsarBatteryLiteWindow");
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(window_proc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        if RegisterClassW(&wc) == 0 {
            CloseHandle(mutex);
            return Err("Cannot register tray window".into());
        }
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Pulsar Battery Lite").as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            CloseHandle(mutex);
            return Err("Cannot create tray window".into());
        }
        let (tx, rx) = mpsc::channel();
        let (update_tx, update_rx) = mpsc::channel();
        let testing = smoke_output.is_some();
        let panel = match Panel::new(hwnd) {
            Ok(p) => p,
            Err(e) => {
                DestroyWindow(hwnd);
                CloseHandle(mutex);
                return Err(e);
            }
        };
        let mut app = Box::new(App {
            hwnd,
            icon: null_mut(),
            last: None,
            last_time: None,
            last_at: None,
            stale: true,
            error: "checking battery...".into(),
            busy: false,
            tx,
            rx,
            reminders: Reminders::default(),
            taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            smoke_output,
            icon_registered: false,
            history: History::load(),
            panel,
            updates: Updates::default(),
            update_tx,
            update_rx,
        });
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut *app as *mut App) as isize);
        app.update(true);
        if !app.icon_registered {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DestroyWindow(hwnd);
            drop(app);
            CloseHandle(mutex);
            return Err("Windows could not add the tray icon".into());
        }
        update::report_started();
        if update_failed {
            app.notify(
                NIIF_WARNING,
                "Update undone",
                &format!(
                    "The new version did not start, so {} was restored.",
                    update::CURRENT
                ),
            );
        }
        app.poll();
        app.sync_panel();
        if open {
            app.panel.show();
        }
        SetTimer(hwnd, POLL, 120_000, None);
        if update {
            PostMessageW(hwnd, UPDATE_NOW, 0, 0);
        }
        if !testing {
            SetTimer(hwnd, UPDATE_TIMER, UPDATE_FIRST_MS, None);
        }
        let mut message: MSG = zeroed();
        let result = loop {
            let r = GetMessageW(&mut message, null_mut(), 0, 0);
            if r <= 0 {
                break r;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        };
        KillTimer(hwnd, POLL);
        KillTimer(hwnd, 2);
        KillTimer(hwnd, 3);
        KillTimer(hwnd, UPDATE_TIMER);
        let relaunch = app.updates.relaunch.take();
        drop(app);
        CloseHandle(mutex);
        if let Some(exe) = relaunch {
            return update::relaunch(&exe);
        }
        if result < 0 {
            Err("Windows message loop failed".into())
        } else {
            Ok(())
        }
    }
}

fn startup_enabled() -> bool {
    let mut buf = [0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(STARTUP_VALUE).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return false;
    }
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    let value = String::from_utf16_lossy(&buf[..len]);
    std::env::current_exe()
        .is_ok_and(|path| value.eq_ignore_ascii_case(&format!("\"{}\"", path.display())))
}

fn set_startup(enable: bool) -> Result<(), String> {
    unsafe {
        let mut key = null_mut();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        );
        if status != 0 {
            return Err(format!("Cannot open Windows startup settings ({status})"));
        }
        let status = if enable {
            let path = std::env::current_exe().map_err(|e| e.to_string())?;
            let value = wide(&format!("\"{}\"", path.display()));
            RegSetValueExW(
                key,
                wide(STARTUP_VALUE).as_ptr(),
                0,
                REG_SZ,
                value.as_ptr().cast(),
                (value.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(key, wide(STARTUP_VALUE).as_ptr())
        };
        RegCloseKey(key);
        if status == 0 || (!enable && status == ERROR_FILE_NOT_FOUND) {
            Ok(())
        } else {
            Err(format!("Cannot change startup setting ({status})"))
        }
    }
}

fn light_taskbar() -> bool {
    let mut value = 0u32;
    let mut size = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize").as_ptr(),
            wide("SystemUsesLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        );
    }
    value == 1
}

/// The notification area shows icons at the small-icon size for the system DPI
/// (16 px at 100%). Drawing at exactly that size avoids a blurry downscale.
fn tray_icon_size() -> i32 {
    unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()).clamp(16, 64) }
}

/// Renders `text` as large as it fits in a `size`×`size` icon. Each candidate font
/// is drawn into a scratch bitmap and its real ink bounds measured, so digits use
/// the whole square instead of the font's padded line box. Readings use
/// a condensed face because the square is limited by width.
pub(crate) unsafe fn make_icon_sized(text: &str, rgb: u32, size: i32) -> HICON {
    let (sw, sh) = (size * 4, size * 3);
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return null_mut();
    }
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = sw;
    info.bmiHeader.biHeight = -sh;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let mut bits = null_mut();
    let scratch = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if scratch.is_null() {
        DeleteDC(dc);
        return null_mut();
    }
    let ink = std::slice::from_raw_parts_mut(bits as *mut u32, (sw * sh) as usize);
    let old_bitmap = SelectObject(dc, scratch);
    // Condensed digits are taller for the same width; the icon is width-bound.
    let faces = [
        "Bahnschrift Bold Condensed",
        "Bahnschrift SemiBold Condensed",
        "Bahnschrift Condensed",
        "Arial Narrow",
        "Segoe UI",
    ];
    let face = faces
        .iter()
        .find(|f| crate::panel::has_font(dc, f))
        .copied()
        .unwrap_or("Segoe UI");
    let face = wide(face);
    let mut text16: Vec<u16> = text.encode_utf16().collect();
    let coverage = |p: u32| (p & 255).max((p >> 8) & 255).max((p >> 16) & 255);
    let mut bounds = None;
    // Largest font whose ink fits; em sizes are ~1.4× the digit height.
    for em in (size / 2..=size * 2).rev() {
        let font = CreateFontW(
            -em,
            0,
            0,
            0,
            FW_BOLD as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_TT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            DEFAULT_PITCH as u32,
            face.as_ptr(),
        );
        let old_font = SelectObject(dc, font);
        ink.fill(0);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, 0xffffff);
        TextOutW(
            dc,
            size / 2,
            size / 4,
            text16.as_mut_ptr(),
            text16.len() as i32,
        );
        GdiFlush();
        SelectObject(dc, old_font);
        DeleteObject(font);
        let (mut x0, mut y0, mut x1, mut y1) = (sw, sh, -1, -1);
        for y in 0..sh {
            for x in 0..sw {
                if coverage(ink[(y * sw + x) as usize]) > 24 {
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
        if x1 < 0 {
            continue;
        }
        if x1 - x0 < size && y1 - y0 < size {
            bounds = Some((x0, y0, x1, y1));
            break;
        }
    }
    SelectObject(dc, old_bitmap);
    DeleteDC(dc);
    let Some((x0, y0, x1, y1)) = bounds else {
        DeleteObject(scratch);
        return null_mut();
    };
    // Centre the measured ink with whole-pixel offsets (no resampling blur).
    let ox = x0 - (size - (x1 - x0 + 1)) / 2;
    let oy = y0 - (size - (y1 - y0 + 1)) / 2;
    let mut pixels = vec![0u32; (size * size) as usize];
    for y in 0..size {
        for x in 0..size {
            let (sx, sy) = (x + ox, y + oy);
            if sx < 0 || sy < 0 || sx >= sw || sy >= sh {
                continue;
            }
            let a = coverage(ink[(sy * sw + sx) as usize]);
            pixels[(y * size + x) as usize] = (a << 24)
                | ((((rgb >> 16) & 255) * a / 255) << 16)
                | ((((rgb >> 8) & 255) * a / 255) << 8)
                | ((rgb & 255) * a / 255);
        }
    }
    DeleteObject(scratch);
    let color = CreateBitmap(size, size, 1, 32, pixels.as_ptr().cast());
    let mask_bits = vec![0u8; (((size + 15) / 16) * 2 * size) as usize];
    let mask = CreateBitmap(size, size, 1, 1, mask_bits.as_ptr().cast());
    if color.is_null() || mask.is_null() {
        DeleteObject(color);
        DeleteObject(mask);
        return null_mut();
    }
    let icon_info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask,
        hbmColor: color,
    };
    let icon = CreateIconIndirect(&icon_info);
    DeleteObject(mask);
    DeleteObject(color);
    icon
}

unsafe fn make_icon(text: &str, rgb: u32) -> HICON {
    make_icon_sized(text, rgb, tray_icon_size())
}

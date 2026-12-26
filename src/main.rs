#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod hid;
mod history;
mod model;
mod panel;
mod tray;
mod update;

fn main() {
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--preview-window") {
        if let Err(e) = panel::preview(args.iter().any(|a| a == "--charging")) {
            show_error(&e);
        }
        return;
    }
    #[cfg(debug_assertions)]
    if let Some(i) = args.iter().position(|a| a == "--icon-sheet") {
        icon_sheet(args.get(i + 1).map_or("icons.bmp", String::as_str));
        return;
    }
    if args.iter().any(|a| a == "--check") {
        let result = hid::read_battery();
        let text = match &result {
            Ok(b) => format!(
                "Pulsar {}: {}% | {} | {} mV",
                b.model,
                b.percent,
                if b.charging { "charging" } else { "on battery" },
                b.millivolts.map_or("unknown".into(), |v| v.to_string())
            ),
            Err(e) => format!("Battery unavailable: {e}"),
        };
        if let Some(index) = args.iter().position(|a| a == "--output") {
            if let Some(path) = args.get(index + 1) {
                if let Err(e) = std::fs::write(path, &text) {
                    show_error(&e.to_string());
                    std::process::exit(2);
                }
            } else {
                show_error("--output needs a file path");
                std::process::exit(2);
            }
        } else {
            unsafe {
                windows_sys::Win32::System::Console::AttachConsole(u32::MAX);
            }
            println!("{text}");
        }
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        show_error("Pulsar Battery Lite\n\nDouble-click the tray percentage for battery history.\n--open: show the battery window immediately\n--update: install the latest version now\n--check: read once\n--check --output FILE: save a diagnostic reading\n--preview-window: illustrative UI demo (no history saved)\n\nRight-click the tray icon for reminders, startup and Exit.");
        return;
    }
    let smoke_output = if args.iter().any(|a| a == "--smoke-test") {
        args.iter()
            .position(|a| a == "--output")
            .and_then(|i| args.get(i + 1))
            .map(std::path::PathBuf::from)
    } else {
        None
    };
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if let Err(e) = tray::run(tray::Options {
        smoke_output,
        open: has("--open"),
        update: has("--update"),
        update_failed: has("--update-failed"),
    }) {
        show_error(&e);
    }
}

fn show_error(text: &str) {
    let text = tray::wide(text);
    let title = tray::wide("Pulsar Battery Lite");
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            0,
        );
    }
}

/// Debug aid: draws tray icons at 100–200% sizes on dark and light taskbar colours.
#[cfg(debug_assertions)]
fn icon_sheet(path: &str) {
    use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};
    let cases = [
        ("100", 0xffffff),
        ("84", 0xffffff),
        ("7", 0xff7538),
        ("19", 0xff7538),
        ("62", 0x40c060),
        ("?", 0x909090),
        ("100", 0x000000),
    ];
    let sizes = [16, 20, 24, 32];
    let (cell, w) = (40, 40 * 7);
    let h = cell * sizes.len() as i32;
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(
            dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        SelectObject(dc, bmp);
        for (row, size) in sizes.iter().enumerate() {
            for (col, (text, rgb)) in cases.iter().enumerate() {
                let bg = if *rgb == 0 { 0xf3f3f3 } else { 0x1c1c1c };
                let r = windows_sys::Win32::Foundation::RECT {
                    left: col as i32 * cell,
                    top: row as i32 * cell,
                    right: (col as i32 + 1) * cell,
                    bottom: (row as i32 + 1) * cell,
                };
                let brush = CreateSolidBrush(bg);
                FillRect(dc, &r, brush);
                DeleteObject(brush);
                let icon = tray::make_icon_sized(text, *rgb, *size);
                DrawIconEx(
                    dc,
                    r.left + (cell - size) / 2,
                    r.top + (cell - size) / 2,
                    icon,
                    *size,
                    *size,
                    0,
                    std::ptr::null_mut(),
                    DI_NORMAL,
                );
                DestroyIcon(icon);
            }
        }
        GdiFlush();
        let data = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize);
        let mut file = Vec::new();
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&(54 + data.len() as u32).to_le_bytes());
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&54u32.to_le_bytes());
        file.extend_from_slice(&40u32.to_le_bytes());
        file.extend_from_slice(&w.to_le_bytes());
        file.extend_from_slice(&h.to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&32u16.to_le_bytes());
        file.extend_from_slice(&[0; 24]);
        file.extend_from_slice(data);
        let _ = std::fs::write(path, file);
    }
}

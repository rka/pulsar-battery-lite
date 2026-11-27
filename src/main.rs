#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod hid;
mod history;
mod model;
mod panel;
mod tray;

fn main() {
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--preview-window") {
        if let Err(e) = panel::preview() {
            show_error(&e);
        }
        return;
    }
    if args.iter().any(|a| a == "--check") {
        let result = hid::read_battery();
        let text = match &result {
            Ok(b) => format!(
                "Pulsar X2 CrazyLight: {}% | {} | {} mV",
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
        show_error("Pulsar Battery Lite\n\nDouble-click the tray percentage for battery history.\n--open: show the battery window immediately\n--check: read once\n--check --output FILE: save a diagnostic reading\n--preview-window: illustrative UI demo (no history saved)\n\nRight-click the tray icon for reminders, startup and Exit.");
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
    if let Err(e) = tray::run(smoke_output, args.iter().any(|a| a == "--open")) {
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

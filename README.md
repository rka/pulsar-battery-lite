# Pulsar Battery Lite

A battery-only Rust app for the Pulsar X2 CrazyLight on Windows 10/11 (x64).
It uses Windows HID APIs, a native tray icon, and Windows notification balloons.
No web view, .NET runtime, HID driver, administrator access, installer, or network
connection is needed to run it.

## Run

Double-click `pulsar-battery-lite.exe`. The battery percentage appears in the
notification area beside the clock. It may initially be under the **^** overflow
arrow; drag it onto the taskbar if desired. Hover for charge status, **double-click
the percentage** for the compact battery window, or right-click for the native
Windows menu:

- **Refresh battery now**: request a new reading.
- **Battery status and history**: open the battery window.
- **Test Windows charge reminder**: show a clearly labeled test notification.
- **Start with Windows**: optional, off by default. This adds this executable to
  your current user's Windows startup registry key; click again to remove it.
- **Exit**: stop monitoring and remove the tray icon.

Keep the executable in a permanent location before enabling startup. The source
folder and Cargo are not needed to run the release executable. The executable
does not install itself or create desktop shortcuts. Only one monitor runs per
Windows session.

## Battery window and history

The window follows WALLHACK Terminal's default monochrome theme: a borderless
black panel with a white hairline frame, uppercase monospaced text on a character
grid, opacity tiers instead of extra colours, dot-leader value rows, bracketed key
hints and the five-cell ● battery meter. Colour only carries state: green ◆ live,
yellow ◆ syncing and charging, red cells at 20% or below. It is drawn entirely
with GDI, with no child controls, browser engine or font download. It uses
JetBrains Mono when it is installed and otherwise Windows' built-in Consolas.

- Dot-matrix percentage, connection state and the ● meter.
- **Voltage** to the millivolt, plus its **trend** in mV/h over the last hour of
  discharge. The mouse reports charge only as a whole percentage, so voltage is
  the finer measurement: it keeps falling while the percentage sits on one number.
- Estimated time to empty, drain rate and the time of the last reading.
- **CHARGE / VOLTAGE** graphs with **24H**, **7D** and **30D** ranges: one bar
  per character column. Charging bars are yellow; empty columns had no reading.
- Drag the window by its header row. Click a tab or action, or use the keyboard:
  **←/→** or **1–3** range, **Tab** or **V** graph, **R**/**F5** refresh,
  **Esc** hide. Hiding leaves the tray monitor running; choose **Exit** in the
  tray menu to stop it.

The countdown is approximate and assumes the recent drain rate continues. It
needs at least 30 minutes, a five-percentage-point fall, and three distinct charge
levels in a continuous discharge segment. A linear fit uses at most the most
recent six hours and is withheld for an inconsistent trend. Charging, an upward
battery reading, or a gap over ten minutes starts a new segment. No countdown is
shown while charging or when a live reading is unavailable.

History begins when this version starts monitoring; earlier battery use is not
invented. Voltage is recorded from 0.3.0 onwards; older rows have charge only. Readings are stored only on this PC in
`%LOCALAPPDATA%\PulsarBatteryLite\battery.csv`. The in-memory history retains 30
days, capped at 21,601 samples. A small CSV row (`epoch,percent,charging,millivolts`) is appended per successful reading;
the file is compacted at startup and daily. This history stays local and is not
sent to GitHub. To clear it, exit the app and delete that file.

Run with `--open` to show the window immediately. If another instance is already
running, this opens its window instead of starting a second monitor.

## Battery and reminders

- Reads every two minutes, with another read after resume or a device change.
- Normal percentage follows the taskbar light/dark theme. Charging is green;
  20% or below is orange. Gray means a last-known reading, not a live one.
- Warns at 20%, and once more at 5% if you have not charged yet. Warnings do not
  repeat on every poll. Charging or a reading above 25% rearms reminders.
- Warning state lasts for the running app session. Restarting the app while
  already low can show the warning again.
- Sleeping, disconnected, zero/unreachable, invalid, or timed-out replies do not
  cause a low-battery notification. A '?' means no valid reading yet.
- Windows notification preferences / Do Not Disturb control whether Windows
  shows or sounds the reminder. This app does not bypass those settings.

The native Settings device-row battery display is not modified. This is a
portable app using Windows UI, rather than a Windows Settings extension.

Only battery/identity/reachability queries are implemented. There is no code to
write DPI, polling rate, firmware, pairing, or other mouse settings. Shared
receivers are checked for an X2 CrazyLight identity before battery data is used.
Tested on this PC's `3710:5406` receiver (CID 87 / MID 4). Other X2CL variants in
the same CID/MID family are recognized but have not been hardware tested here.

## Diagnostics and build

In PowerShell, read once and save the result (the release exe has no console):

```powershell
Start-Process .\pulsar-battery-lite.exe -ArgumentList '--check --output reading.txt' -Wait
Get-Content .\reading.txt
```

Build from this source directory with Rust and a Windows linker:

```powershell
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked --release
```

The sole direct dependency is `windows-sys`, providing Windows API declarations;
`windows-link` is its transitive dependency. Release builds use size optimization,
LTO, one codegen unit, stripped symbols and abort-on-panic.

Developer UI check (shows one test reminder, records API acceptance and a real
mouse reading, then exits):

```powershell
Start-Process .\pulsar-battery-lite.exe -ArgumentList '--smoke-test --output native-ui-check.txt' -Wait
Get-Content .\native-ui-check.txt
```

For an explicitly labeled visual demo with illustrative history, run
`pulsar-battery-lite.exe --preview-window`. The demo does not read the mouse, write
history, or create a tray monitor. Closing its window exits the demo.

## Remove

If enabled, uncheck **Start with Windows**, choose **Exit**, then delete the
executable. You can also delete `%LOCALAPPDATA%\PulsarBatteryLite` to remove saved
battery history. If the executable was removed first,
remove the `PulsarBatteryLite` value from
`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

## References

The battery packet layout was verified with the earlier native PowerShell probe
on this mouse. Protocol and Windows HID references:

- https://terminal.wallhack.com/ (visual inspiration; no assets or fonts copied)
- https://github.com/darthsoup/PulsarBattery
- https://github.com/ryanlewis/mousebatt
- https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shell_notifyiconw

Third-party license notices are included in `THIRD_PARTY_NOTICES.txt`.

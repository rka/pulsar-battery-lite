# Pulsar Battery Lite

Tiny Windows tray app that shows the battery level of a Pulsar X2 CrazyLight.
One portable exe, no installer, driver or runtime.

![Battery window (demo data)](docs/battery-window.png)

## Use

Run `pulsar-battery-lite.exe`. The percentage appears in the tray (check the **^**
overflow). Green means charging, orange means 20% or below, and grey means the
last known value.

- **Double-click** the tray icon to open the battery window with the estimated
  time to empty and 24H / 7D / 30D history. Keys: **←/→** range, **R** refresh,
  **Esc** hide.
- **Right-click** for refresh, **Start with Windows** and **Exit**.
- Reminders appear at 20% and 5%.

History is saved locally in `%LOCALAPPDATA%\PulsarBatteryLite\battery.csv`
(30 days). The app only reads from the mouse; it never changes its settings.

## Build

```powershell
cargo test
cargo build --release
```

`--check` reads the battery once, and `--preview-window` shows the window with demo data.

## Remove

Uncheck **Start with Windows**, choose **Exit**, then delete the exe and
`%LOCALAPPDATA%\PulsarBatteryLite`.

Protocol reference: [darthsoup/PulsarBattery](https://github.com/darthsoup/PulsarBattery).
Visual style inspired by [WALLHACK Terminal](https://terminal.wallhack.com/).
Third-party notices: `THIRD_PARTY_NOTICES.txt`.

# Pulsar Battery Lite

Tiny Windows tray app that shows the battery level of a Pulsar CrazyLight
wireless mouse. One portable exe, no installer, driver or runtime.

![Battery window (demo data)](docs/battery-window.png)

## Use

Download `pulsar-battery-lite.exe` from the
[latest release](https://github.com/rka/pulsar-battery-lite/releases/latest) and
run it. It is not code-signed, so Windows SmartScreen may ask for confirmation.
The percentage appears in the tray (check the **^** overflow). Green means
charging, orange means 20% or below, and grey means the last known value.

- **Hover** over the tray icon while charging to see how much longer to keep the
  cable connected.
- **Double-click** the tray icon to open the battery window with the estimated
  time to empty (or to full while charging) and 24H / 7D / 30D history. Keys: **←/→** range, **R** refresh,
  **Esc** hide.
  Estimates are learned from your own history and read **LEARNING** until about a
  quarter of a charge has been recorded.
- **Right-click** for refresh, updates, **Start with Windows** and **Exit**.
- Reminders appear at 20% and 5%, and when the mouse is fully charged.

History is saved locally in `%LOCALAPPDATA%\PulsarBatteryLite\battery.csv`
(30 days). The app only reads from the mouse; it never changes its settings.

## Updates

The app checks this project's GitHub releases shortly after it starts and once a
day. When there is a new version you get a notification and an **Update to ...**
item in the tray menu; nothing is installed until you choose it. The previous exe
is kept beside the new one as `*.old.exe` and restored if the new one does not start.
The check is a plain download that contains no data about you or your mouse. It is
the only time the app uses the network.

## Supported mice

Pulsar's 8K CrazyLight family, all read through the same receiver protocol:

| Line | Models |
| --- | --- |
| X2 | X2 CrazyLight **(tested)**, X2H, X2N, X2A, X2F, Lab X2F (Mini/Medium) |
| Xlite / X3 | Xlite CrazyLight, X3 CrazyLight, X3 LHD CrazyLight (Mini/Medium/Large) |
| X4 / X5 / LA-2 | X4, X5, CrazyLight LA-2 |
| Signature | TenZ 1.0/2.0, Susanto-X 1.0/2.0, JV-X 1.0/2.0, ZywOo Gen.2, BUZZ-X, STA-X, CARPE-X, JINGGG-X, eS FS1 |
| Editions | Pulsar By You XS-1, VSPO!, T1, PRX, The Finals, Bruce Lee, Pokémon, Blue Archive, Wild Scape, Rock/Volcano, BadseedTech, Feinmann F01 Noctua and others |

Only the X2 CrazyLight has been tested. The others use the same read-only query
and should work; if yours shows *unsupported mouse*, please open an issue.
Older non-CrazyLight Pulsar mice are not supported.

## Build

```powershell
cargo test
cargo build --release
```

`--check` reads the battery once, and `--preview-window` shows the window with demo data
(add `--charging` for the charging view).

To release, update the version in `Cargo.toml` and `CHANGELOG.md`, then push a
matching tag such as `v0.6.0`; GitHub Actions tests, builds and publishes it.

## Remove

Uncheck **Start with Windows**, choose **Exit**, then delete the exe and
`%LOCALAPPDATA%\PulsarBatteryLite`.

Protocol reference: [darthsoup/PulsarBattery](https://github.com/darthsoup/PulsarBattery).
Visual style inspired by [WALLHACK Terminal](https://terminal.wallhack.com/).
MIT licensed. Third-party notices: `THIRD_PARTY_NOTICES.txt`.

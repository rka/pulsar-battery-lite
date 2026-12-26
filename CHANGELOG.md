# Changes

## 0.9.0

- Notify once per charge when the mouse is fully charged and can be unplugged.
- Show a warning icon only on low battery and failed updates, not on every
  notification.

## 0.8.0

- The time to full is now a live countdown and includes the time to unplug, such
  as "~21M, UNTIL 15:40".
- Hover over the tray icon while charging to see it without opening the window.

## 0.7.0

- Show the time to full while charging, learned from your earlier charges. It
  allows for the slow last step: 95% to 100% alone can take 40 minutes.

## 0.6.0

- One-click updates: the app checks this project's GitHub releases once a day and
  offers **Update to ...** in the tray menu. Nothing is installed until you
  choose it. Downloads are checked against the release's SHA-256, and the previous
  version is restored if the new one does not start.
- `--update` installs the latest version from the command line.
- Released under the MIT license.

## 0.5.0

- Fix the drain rate and time to empty, which almost never appeared and were far
  off when they did. They expected smooth readings, but the mouse reports uneven
  5% steps. The app now learns how long each part of the charge lasts from its
  own history, and shows the drain rate while charging too.
- Time to empty is now in calendar time at your usual daily use. The new
  "Use left" row is hours of actual use; time asleep does not count.
- Keep the history file if it cannot be read at startup (it was overwritten), and
  skip damaged rows instead of rejecting the whole file.
- Dim the % sign in the large readout so 100% no longer looks like 1002.

## 0.4.0

- Support the whole Pulsar CrazyLight family (identity CID 87, models 1-125),
  not just the X2 CrazyLight. The window header, tooltip and reminders show the
  detected model. Only the X2 CrazyLight has been tested on hardware.

## 0.3.1

- Simplify the battery window: remove the voltage rows, voltage graph, legend and
  explanatory lines. Time to empty, drain rate and last reading remain; text
  appears only for problems, in the footer. Voltage is no longer in the tooltip
  but is still recorded in history.

## 0.3.0

- Redesign the battery window in WALLHACK Terminal's monochrome design language:
  a borderless, character-grid panel with a dot-matrix percentage, ● battery cells,
  dot-leader rows, tabs and key hints.
- Show battery voltage (millivolts) and its mV/h trend; store voltage in history
  and add a VOLTAGE graph.
- Show a SYNCING state while a reading is in progress instead of OFFLINE.
- Keyboard: Esc now hides the window (it was swallowed by dialog-message handling);
  arrows/1–3 change range, Tab/V switch graph, R/F5 refresh.
- Bucket the graph per column so the 30-day view no longer creates tens of
  thousands of GDI pens per repaint, and cache the font instead of creating one
  per text draw.
- `--open` on a second launch can now bring the running window to the front.
- Remove the minimize button that could strand the tool window with no taskbar entry.
- Larger, sharper tray number: drawn at the real tray icon size (no 32→16 px
  downscale) in Bahnschrift Bold Condensed, sized to fill the square by measured
  ink bounds. Normal readings are pure white (black on a light taskbar).

## 0.2.0

- Double-click the tray percentage to open a compact native battery window.
- Show current charge, charging state, and local 24-hour / 7-day / 30-day history.
- Estimate remaining runtime from a recent continuous discharge trend, with
  explicit learning/unavailable states when the data does not justify an estimate.
- Retain up to 30 days of local CSV readings across restarts.
- Keep the app small with native GDI rendering, Windows controls and built-in fonts.
- Add `--open` and a clearly labeled `--preview-window` UI demo.

## 0.1.0

- Native Windows HID battery queries for the Pulsar X2 CrazyLight.
- Tray battery percentage, 20%/5% charge reminders and optional Windows startup.

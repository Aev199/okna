# Okna

Okna is an early Windows window manager fork based on [Astur](https://github.com/Page011/Astur). The initial goal is a reliable portable setup for two monitors, with separately controlled workspaces on each display.

## Current state

The repository begins from Astur commit `04e043342eca65ca0903e3c69e671c843399a8f8` (version 3.0.1). Okna includes the upstream advanced settings editor adapted for shared Okna profiles, a guided first run and independent workspace controls. The multi-monitor controls and engineering-app compatibility still need Windows testing.

This is a development snapshot, not a supported release.

[Первый запуск и настройка двух экранов](FIRST_RUN_RU.md) · [Windows acceptance checklist](TESTING.md)

## Portable data

Place the empty `okna.portable` marker beside `okna.exe`. On launch, Okna creates `data` next to it and routes configuration, window recovery state, launcher history, logs, wallpapers and diagnostics into that folder. It checks that the folder is writable before installing window hooks. If it cannot write there, it exits before hiding windows.

Without the marker, the app stores data under `%APPDATA%\\Okna` (or `%USERPROFILE%\\.okna` when AppData is unavailable). The fork therefore keeps a separate profile alongside an Astur installation. Portable state also stays separate from the installed Okna profile.

## Build

Build the window manager on Windows with the Rust MSVC toolchain and Visual Studio C++ Build Tools:

```powershell
cargo build --release -p okna -p okna-settings
```

Keep `target\release\okna.exe` and `target\release\okna-settings.exe` together. The editor includes a Russian guided setup for new profiles and can also be opened from the tray or via `okna.exe --settings`. The checked-in marker file enables portable mode when placed beside the executable. The built-in legacy bar works without a separate settings app or status-bar executable. Treat test ZIPs as pre-release builds.

For Windows checks and a local test ZIP, run [`scripts/check-portable.ps1`](scripts/check-portable.ps1) from the repository root. It does not upload anything.

## Upstream and license

Okna retains the Apache-2.0 license and third-party notices from Astur. See [UPSTREAM.md](UPSTREAM.md) for source attribution and fork notes.

# Bootstick Maker — Automated Windows 11 Setup

[![CI](https://github.com/Troggi1/bootstick-maker/actions/workflows/ci.yml/badge.svg)](https://github.com/Troggi1/bootstick-maker/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Troggi1/bootstick-maker)](https://github.com/Troggi1/bootstick-maker/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

A lightweight, pure-Rust desktop application (`eframe`/`egui`) for creating automated, UEFI-bootable Windows 11 (x64) USB flash drives — complete with driver backup, app installation, bloatware cleanup, reversible privacy policies, and a personalized click-by-click reinstall guide.

![Bootstick Maker — Start & Media](docs/screenshots/01-start-and-media.png)

## Screenshots

| PC & Drives (Hardware Check & Target Drive Plan) | Apps (60+ Curated WinGet Apps & Search) |
| :---: | :---: |
| ![PC & Drives](docs/screenshots/02-pc-and-drives.png) | ![Apps](docs/screenshots/03-apps.png) |

| Privacy & Tweaks (3-Level Presets & Popular Extras) |
| :---: |
| ![Privacy & Tweaks](docs/screenshots/04-privacy-and-tweaks.png) |

## Highlights

- **Bootstick for This Computer or Another Computer** — Choose *Bootstick for this Computer* to back up your working drivers, auto-match your Windows 11 edition, and generate a personal drive guide — or *Bootstick for another Computer* for a clean generic Windows 11 installer (automatically hiding host-specific hardware/driver steps).
- **Official Windows 11 ISO Inspection (No Admin Needed to Inspect)** — Native pure-Rust WIM/ESD/SWM header inspection detects Windows 11 by build number, rejects Windows 10 ISOs clearly, reads all editions (`EditionID` auto-matched to your PC), syncs `UILanguage` to the ISO, and checks Secure Boot `Windows Production PCA 2011` / `Windows UEFI CA 2023` bootloader signatures (plus host UEFI `db`/`dbx` when elevated).
- **Fast, Silent & Safe USB Creation** — Single FAT32 GPT layout with fast local SSD staging (`%TEMP%`) for `DISM /Split-Image`, smoothed live `MB/s` and per-step ETA, Win32 volume lock/dismount with Restart Manager blocker reporting, a `YES` confirmation guard for external/fixed drives (`> 128 GB` or `FixedMedia`), optional unbuffered SHA-256 verification, `sources\ei.cfg` edition pinning, and zero Explorer/AutoPlay popups.
- **Guide-Only Target Drive Plan** — Pick which internal drive to install Windows 11 onto, which drives to leave untouched, or which secondary drive to wipe. Bootstick **never wipes internal PC drives automatically** — Windows Setup always pauses safely at the drive screen, and your guide lists exact GB sizes (with warnings if two drives share the same size).
- **Categorized Apps & One-Click Detection** — 60+ curated WinGet apps across 9 categories with live search, one-click detection of already-installed catalog apps, plus custom WinGet IDs / `winget.run` lists, local `.exe`/`.msi` installers, or HTTPS URLs.
- **Simple 3-Level Bloatware & Privacy Tuning** — Choose *No Changes*, *Recommended*, or *Full Customization* for bloatware removal and privacy policies (local-only Start search without Bing or Search Highlights, Recall, Copilot, WPBT BIOS bloatware, Edge popups, automatic BitLocker prevention), plus 18 popularity-sorted *Extras & Quality of Life* toggles.
- **Reliable Post-Install Agent (`bootstick-agent.exe`)** — Compiled Rust agent using DirectX 12 (`wgpu` + Windows WARP software rendering so the GUI opens even without GPU drivers) with automatic console fallback, atomic `state.json` resume (plus automatic retry of failed steps at the next sign-in), both Local Account and Microsoft Account support, automatic System Restore Point, verified `Undo_Bootstick_Tweaks.ps1`, missing drivers from Windows Update, and a Desktop `Setup_Report.txt` with a Device Manager driver check and Microsoft Update Catalog links.

## Security, Transparency & Safety Guarantees

Because a Windows installation tool touches boot media and system configuration, Bootstick Maker is built around verifiability and minimal risk:

- **100% Open Source (MIT) & Zero Telemetry:** No hidden installers, no analytics, no closed-source blobs. You can inspect every line of code and compile directly from source with `--locked`.
- **Which online services the agent contacts:** After setup, `bootstick-agent.exe` asks **Windows Update** (Microsoft) for signed device drivers — only for devices without a driver on *Bootstick for this Computer*, or all recommended (non-optional) drivers on *Bootstick for another Computer* — and uses **WinGet** to install the apps you selected. No data is sent to the Bootstick project; this is not telemetry. Optional updates, license prompts and restarts are never accepted automatically.
- **Official Unmodified Microsoft ISO:** Bootstick never patches `boot.wim` or injects unsigned system binaries. It uses Microsoft's official Windows 11 ISO together with a documented `autounattend.xml` and the compiled `bootstick-agent.exe`.
- **Never Wipes Internal PC Drives Automatically:** Windows Setup always stops at the disk selection screen so you stay in full control of your data drives.
- **Inspect Before Writing:** Use **Preview `autounattend.xml`** and **Dry-Run Test to Folder (No USB)** under *Create & Guide → Advanced Options* to inspect every generated file and command before touching any USB drive.
- **Password Hygiene:** Choose *"Set password at next Windows sign-in"* to store zero password on the USB drive, or tick *"Erase the password from the USB drive after setup"* (Account & Settings → Advanced Options, off by default) to wipe it from the stick right after installation. Cached copies on the installed PC (`C:\Windows\Panther`) are always removed.
- **Fully Reversible Tweaks:** Before applying tweaks, the agent creates a Windows System Restore Point and generates `Undo_Bootstick_Tweaks.ps1` so every registry change can be reverted cleanly.

## Quick Start (Release ZIP)

1. Download `Bootstick-v1.1.0-win64.zip` and verify its hash against `SHA256SUMS.txt` (`Get-FileHash Bootstick-v1.1.0-win64.zip -Algorithm SHA256`).
2. Extract **both** `BootstickMaker.exe` and `bootstick-agent.exe` into the same folder.
3. Download the official Windows 11 Disk Image (ISO) from Microsoft and plug in a USB flash drive (16 GB+ recommended).
4. Launch `BootstickMaker.exe` (approve the Windows UAC prompt when asked so it can format the USB drive and export drivers). `bootstick-agent.exe` only has to be in the same folder: Windows Setup starts it on the new PC, and opening it yourself just shows a notice.
5. Follow the sidebar steps, click **Create Bootstick**, and follow your generated **Reinstall Guide**.

## Requirements & Build from Source

- **OS:** Windows 11 (x64)
- **Toolchain:** Rust **1.89+** (`rust-version = "1.89"`)

Using the build script:

```powershell
# Run tests and build release binaries
powershell -ExecutionPolicy Bypass -File .\build.ps1 -Test -Release

# Build release binaries + create dist\Bootstick-v1.1.0-win64.zip & SHA256SUMS.txt
powershell -ExecutionPolicy Bypass -File .\build.ps1 -Test -Release -Package
```

Or directly via Cargo (always pass `--locked` to preserve the verified `Cargo.lock` dependency graph):

```powershell
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --workspace --release
```

Output binaries (keep both in the same folder):
- `target\release\BootstickMaker.exe`
- `target\release\bootstick-agent.exe`

## Support

Bootstick Maker is 100% free and open source. If it saved you time, you can optionally support development on [Ko-fi](https://ko-fi.com/troggi1).

## License

Licensed under the [MIT License](LICENSE).

# Bootstick Maker — Automated Windows 11 & Windows 10 Setup

A lightweight, pure-Rust desktop application (`eframe`/`egui`) for creating automated, UEFI-bootable Windows 11 and Windows 10 (64-bit) USB drives in under 5 minutes.

## Highlights

- **Windows 11 & Windows 10 (x64, UEFI)** — Official Microsoft ISO validation (native pure-Rust WIM/ESD parser, no admin required to inspect ISOs).
- **Silent Background USB Creation** — Single FAT32 + automatic DISM WIM split (default) or Dual-Partition GPT (FAT32 Boot + NTFS Data), `sources\ei.cfg` edition pinning, live cancellation, and zero Explorer/AutoPlay popups.
- **Automatic Hardware Detection & Driver Backup** — Detects CPU, GPU (DXGI), motherboard, BIOS/UEFI, Secure Boot, TPM, storage, and network; backs up selected drivers cleanly (boot-critical Network/Storage into `$WinPEDriver$`, GPU/Chipset/Audio into `\bootstick\drivers\` with `DriverVer` deduplication).
- **Categorized Software & Custom Apps** — 60+ curated WinGet apps across 9 categories, Quick Presets (Essentials / Gaming / Productivity), plus custom WinGet IDs, local `.exe`/`.msi` installers, or HTTPS URLs.
- **Simple 3-Level Bloatware & Privacy Tuning** — Choose *No Changes*, *Recommended*, or *Full Customization*, including WinUtil-inspired safe tweaks (WPBT BIOS bloatware blocker, device companion blocker, Taskbar End Task, Delivery Optimization P2P off, Edge policy cleanup, Clipboard-safe Activity History).
- **Safe & Reversible Post-Install Agent** — Compiled Rust agent (`bootstick-agent.exe`) with live progress GUI, automatic System Restore Point, generated `Undo_Bootstick_Tweaks.ps1`, non-elevated WinGet fallback (e.g. Spotify), automatic `AutoAdminLogon` / XML password cleanup, and Desktop `Setup_Report.txt`.

## Build & Test

```powershell
.\build.ps1
```

Or directly via Cargo:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace --release
```

Output binaries (zero external runtime DLL dependencies):
- `target\release\bootstick-gui.exe`
- `target\release\bootstick-agent.exe`

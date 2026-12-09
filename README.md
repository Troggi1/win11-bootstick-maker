# Bootstick Maker — Automated Windows 11 Setup

A lightweight, pure-Rust desktop application (`eframe`/`egui`) for creating automated, UEFI-bootable Windows 11 (64-bit) USB drives in minutes.

## Highlights

- **Windows 11 (x64, UEFI)** — Official Microsoft ISO validation via native pure-Rust WIM/ESD/SWM header inspection (build-number OS detection with clear rejection of unsupported Windows 10 ISOs, canonical `EditionID` auto-matching to your host PC, pre-split `install*.swm` support, and no Administrator rights required just to inspect ISOs).
- **Automatic ISO Language Sync & PC Defaults** — Automatically matches Windows display language (`UILanguage`) to the selected ISO while keeping region, keyboard layout, and canonical Windows timezone freely selectable (pre-filled from your current PC on startup).
- **Secure Boot CA 2011 / CA 2023 Inspection** — Checks `efi\boot\bootx64.efi` signing authority (plus host UEFI `db`/`dbx` when elevated) and warns clearly in both directions during the 2026 Microsoft Secure Boot certificate transition.
- **Silent & Safe USB Creation** — Single FAT32 GPT + automatic cancellable `DISM /Split-Image` with fast local SSD staging in `%TEMP%`, Win32 volume lock/dismount with best-effort Restart Manager blocker reporting, `YES`-confirmation guard for external/fixed drives (`> 128 GB` / `FixedMedia`), optional unbuffered SHA-256 post-copy verification, `sources\ei.cfg` edition pinning, and zero Explorer/AutoPlay popups.
- **Target PC Mode & Driver Backup** — Choose *Reinstall This PC* (backs up matching Network/Storage drivers into `$WinPEDriver$`, GPU/Chipset/Audio into `\bootstick\drivers\` with `DriverVer` deduplication, matches your Windows 11 edition, and writes a personal GB-based target drive guide) or *Install on Another PC* (clean generic Windows 11 installer).
- **Categorized Software & Custom Apps** — 60+ curated WinGet apps across 9 categories, one-click detection of already-installed catalog apps, plus custom WinGet IDs / `winget.run` commands, local `.exe`/`.msi` installers, or HTTPS URLs.
- **Simple 3-Level Bloatware & Privacy Tuning** — Choose *No Changes*, *Recommended*, or *Full Customization*, including documented `specialize` BitLocker encryption prevention, WPBT BIOS bloatware blocking, Copilot/Teams Chat/CloudContent/Edge policy tweaks, and personal *Extras* toggles.
- **Safe & Reversible Post-Install Agent** — Compiled Rust agent (`bootstick-agent.exe`, DirectX 12 / WARP `wgpu` GUI with automatic console fallback + `--headless` CLI) with atomic `state.json` persistence, batched bloatware cleanup, automatic System Restore Point, generated `Undo_Bootstick_Tweaks.ps1`, non-elevated WinGet fallback (e.g. Spotify), automatic `AutoAdminLogon` / XML password cleanup, optional *"Set password at next sign-in"* mode (zero password stored on USB), and Desktop `Setup_Report.txt`.

## Requirements & Build

- Windows 11 (x64)
- Rust **1.89+** (`rust-version = "1.89"`)

```powershell
.\build.ps1
```

Or directly via Cargo:

```powershell
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace --release
```

Output binaries (keep both in the same folder):
- `target\release\bootstick-gui.exe`
- `target\release\bootstick-agent.exe`

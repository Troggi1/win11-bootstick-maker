# Changelog

All notable changes to Bootstick Maker are documented in this file.

## [1.0.0] - 2026-12-10

Initial public release of **Bootstick Maker** for Windows 11 (x64, UEFI).

### Highlights
- **Windows 11 x64 UEFI USB Creator (`bootstick-gui.exe`):**
  - Fluent dark desktop UI (`eframe`/`egui` with DirectX 12 `wgpu` renderer, native `Segoe UI` typography, and dynamic 7-tab / 5-tab navigation).
  - **Target PC modes:** *Stick for this Computer* (backs up your PC's drivers, auto-matches your Windows 11 edition, and creates a personal drive guide) or *Stick for another Computer* (clean generic Windows 11 installer).
  - **Pure-Rust ISO & WIM inspection:** reads `install.wim`, `install.esd`, and pre-split `install*.swm` metadata directly without requiring Administrator rights, detects Windows 11 by build number, rejects Windows 10 ISOs clearly, auto-syncs `UILanguage` to the ISO, and checks Secure Boot `Windows Production PCA 2011` / `Windows UEFI CA 2023` signatures.
  - **Fast & safe USB creation:** single FAT32 GPT layout with cancellable local SSD staging (`%TEMP%`) for `DISM /Split-Image`, smoothed live `MB/s` + per-step ETA, Win32 volume lock/dismount with Restart Manager blocker reporting, `YES` guard for external/fixed drives (`> 128 GB` / `FixedMedia`), optional unbuffered SHA-256 post-copy verification, and silent AutoPlay suppression.
  - **Guide-only Target Drive Plan:** identifies internal drives by total GB size (never volatile Windows Setup disk numbers), highlights equal-sized drives, and never wipes any internal drive automatically.
  - **Personalized click-by-click Reinstall Guide:** saved as printable HTML and plain text with your motherboard's Boot Menu / BIOS keys and separated safety notes.
- **Automated Post-Install Agent (`bootstick-agent.exe`):**
  - Runs automatically in `specialize` and `first-logon` (DirectX 12 + Windows WARP software renderer so it works before GPU drivers are installed, plus automatic console fallback and `--headless` mode).
  - Supports both **Local Account** (including *"Set password at next sign-in"* with zero password stored on USB) and **Microsoft Account** (via elevated logon task).
  - Installs backed-up hardware drivers (verified against hardware identity so drivers are never forced onto a different PC), 60+ curated WinGet apps + custom WinGet / `.exe` / `.msi` / HTTPS installers, safe batched bloatware cleanup (protecting Store, WinGet, Security, Photos, Notepad, Calculator), and reversible privacy/QoL policies (local-only Start search without Bing or Search Highlights, Recall/Copilot/WPBT/Edge/BitLocker policies, and 18 popularity-sorted Extras).
  - Creates a System Restore Point, writes `Undo_Bootstick_Tweaks.ps1`, wipes plaintext passwords from the USB stick after setup, and saves `Setup_Report.txt` on the Desktop.

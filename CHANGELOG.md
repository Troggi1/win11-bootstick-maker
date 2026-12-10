# Changelog

All notable changes to Bootstick Maker are documented in this file.

## [1.0.1] - 2026-12-10

Security, reliability, and usability hardening release addressing all findings from external code audit:

### Fixed
- **USB wipe confirmation safety:** Track full physical drive identity (`disk_number`, `friendly_name`, `serial_number`, `unique_id`, `size_bytes`) and poll drive changes on both *Start & Media* and *Create & Guide* so swapping a USB stick on the same disk number always resets wipe confirmation.
- **Retail generic product keys for Home N & Pro N:** Replaced KMS GVLK keys for `CoreN` and `ProfessionalN` with Microsoft's retail generic default install keys so OEM/retail reactivation works cleanly.
- **PC identity verification for driver restore:** Reject mismatched valid SMBIOS UUIDs immediately instead of falling back to motherboard model, and reject generic OEM SMBIOS placeholders (e.g. `"Default string"`, `"To be filled by O.E.M."`).
- **OOBE `defaultuser0` guard (Microsoft Account mode):** Skip `first-logon` cleanly without deleting the scheduled task if Windows ever triggers logon under `defaultuser0`.
- **System Restore Point creation:** Pass `"$($Env:SystemDrive)\"` (with trailing backslash) to `Enable-ComputerRestore -Drive` so System Protection actually enables on fresh Windows 11 installs.
- **Multi-window safety & clean window close:** Only delete stale `bootstick_dism_*` temp folders whose owning PID is no longer running; intercept closing the window during active USB builds with a confirmation prompt that cancels cleanly, dismounts the ISO, and cleans up temp files before exiting.
- **LocalAccount elevated auto-resume & single-instance lock:** Register an elevated one-time `BootstickPostInstall` Scheduled Task (`-RunLevel Highest`, scoped to the active user) during `first-logon` and remove it on completion so an unexpected reboot mid-setup resumes elevated via `state.json` without a UAC prompt; guard `first-logon` with a named `Global\BootstickAgentFirstLogon` mutex so two instances never run concurrently.
- **Profile loading & legacy v1 compatibility:** Reconcile `image_index`/`edition_id` against the currently loaded ISO when importing a profile; preserve `ui_language` as `user_locale` and honor legacy `driver_export` when loading older v1 profiles.
- **Active driver export safety:** Do not prune actively bound PnP drivers exported per category (keeping deduplication only for legacy `pnputil /export-driver *`).
- **Custom installers & catalogs:** Strip query strings (`?...`) before extracting filenames from direct HTTPS URLs, pass custom installer switches via `CommandExt::raw_arg` on Windows to preserve embedded quotes, use UTF-8 output encoding in PowerShell helpers, update Windows 11 Xbox app package to `Microsoft.GamingApp`, set `SearchboxTaskbarMode` undo default to `2`, and show active Extras in the Create summary card even when Privacy is set to Default.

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

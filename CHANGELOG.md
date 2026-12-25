# Changelog

All notable changes to Bootstick Maker are documented in this file.

## [2.0.0] - 2026-12-25

A big rework: new pages, a new look and a clearer guide. Bootstick also removes itself from your PC when it is done. Tested with a full installation on a laptop.

### Added
- **More popular apps,** 85 in total, sorted into clearer groups with the most popular ones first. New groups: *Cloud & Downloads* and *AI & Assistants*. Tools that hardly anybody uses are gone; you can still add any app yourself with *Add Another App*.
- **Scan Computer Hardware:** *PC & Drivers* starts with one button. Then you see your PC, choose where Windows goes, and install all drivers with one check mark. You can still choose single drivers.
- **Every app on the desktop:** each installed app gets a desktop shortcut, also those that do not create one. Delete the ones you don't need.
- **Matching Windows design:** once Windows is activated, you get the light Windows design, or the dark one with *Dark mode*.
- **AMD graphics cards** get the same help as NVIDIA: tick *AMD Software* and the download page becomes a step of *Next Steps*.
- **Boot menu keys** for Samsung, LG, Huawei, Honor, Toshiba, Dynabook, Fujitsu and Biostar.
- **Skip and finish:** if one app does not install, you can finish without it.

### Changed
- **Bloatware, Privacy and Tweaks** are three separate pages now. The best choice is already selected, and there is nothing to confirm with *Apply* anymore.
- **Microsoft Teams stays** unless you select it, because many people need it for school or work.
- **Easier to see what is on:** selected settings and apps have a blue box and bright text, the others step back.
- **Less scrolling and tidier pages:** *Account & Settings* is more compact, the password box has an eye to show it, and *Create Bootstick* is at the bottom right, where *Next* is on the other pages.
- **Calmer look:** notices look like the rest of the program. The donation box has a new design and only shows up while your stick is being created and when your new PC is ready.
- **Bootstick removes itself from your PC** when the setup is done. To add apps or change settings later, open *Bootstick Setup* on the stick.
- **Clearer guide:** choosing the drive is explained in short steps with a warning on top, and a new part says what to do *if something stops*. It shows the real name of your stick as in the boot menu.
- **What's next is now called Next Steps** and is orange, so it is not overlooked. It is also clearer: *Install your NVIDIA graphics driver* says what to do, and the Windows updates come last because they need a restart. There are no more check marks, and no Windows page opens by itself.
- **Cleaner Start menu** for everyone: only your browser and a few everyday tools are pinned.

### Fixed
- **Ads and removed apps in the Start menu** (Solitaire, WhatsApp, LinkedIn and others) stayed if *No ads in Start and Settings* was off.
- **Windows activation:** if Windows could not activate itself because the Wi-Fi was not connected yet, it now tries again.
- **More reliable:** a stuck Windows step can no longer block the setup forever, a reading error of the stick is tried again, and saved progress survives a power cut.
- **Honest messages** if the drivers or the Wi-Fi could not be copied to the stick, if a setting could not be turned off, or if a password could not be removed.
- **Safer erasing:** if Windows cannot say for sure which drive is the stick, Bootstick stops.
- **Apps that open themselves after their installation,** such as Discord or Battle.net, are closed again during the setup. This works for every app, also your own. New apps that start with Windows also wait until the setup is done.
- **Start menu:** Windows opens it by itself at the first sign-in, on top of the setup. It is closed now.
- **No extra folder window** opens during the setup on slower PCs.
- **Hide widgets** is set earlier, because Windows locks this setting after a while. If it is locked already, *Next Steps* shows you where to do it yourself.
- **Tell me about new startup apps** stayed off, because Windows turned it off again after five minutes.

## [1.3.1] - 2026-12-23

### Changed
- **Always tidy:** every setup now gets a clean taskbar, and your own browser instead of Edge. These two are no longer options.
- **Search only my PC, not the web** is back in *Extras and Tweaks*.
- **Clearer titles:** *Remove Microsoft Bloatware*, *Disable Tracking and Improve Privacy*, and *Extras and Tweaks*.
- **Custom Settings** is the new name for *Advanced Settings*. They start empty: you select exactly what you want. Every list has the same buttons: *Recommended*, *Select All* and *Select None*.
- **Normal checkboxes for apps:** a selected app still gets the red trash bin and is crossed out.

### Fixed
- **Remove Microsoft Bloatware → Custom Settings:** the *Apply* button is now also right below the list of apps.

## [1.3.0] - 2026-12-23

Cleaner, more private and easier to understand.

### Added
- **No ads in Start and Settings:** the tiles for WhatsApp, Adobe Express and others are gone too, and there is no more *Finish setting up your PC* reminder.
- **More privacy:** no personalized offers, no cloud search, typing and voice stay private, and Windows doesn't track which apps you open. Optional: turn off the data collection service.
- **Clipboard history** (Windows + V) and a message when an app adds itself to startup.
- **LinkedIn, Dev Home and Family** can be removed. LinkedIn and Dev Home go by default.
- **Install Windows updates** is now part of *What's next* after the setup.
- **Clean up again** in *Bootstick Setup → Settings* removes apps that a big Windows update brought back.

### Changed
- **Only one program to open:** the ZIP shows just `BootstickMaker.exe`. Everything else is in the `files` folder.
- **Same three choices everywhere:** Windows Default Settings, Recommended Settings and Advanced Settings. *Apply* closes the list again.
- **Three clear groups:** Bloat, Privacy and Extras. Extras are sorted by topic, and the most useful settings come first.
- **Every explanation is rewritten** in simple words, including what you give up.
- **OneDrive:** *Turn off OneDrive sync* and removing OneDrive are now one switch.
- **Older profiles** with all recommended settings get the new ones too. Your own choices stay as they are.

## [1.2.0] - 2026-12-23

Improvements after the first real installation on a laptop.

### Added
- **Your Wi-Fi comes along:** the new Windows connects to your network by itself (*Account & Settings → Connect to my Wi-Fi by itself*, local accounts only). The Wi-Fi password is saved on the stick; *Erase passwords from the stick after setup* removes it again. On by default for *this Computer*, off for *another Computer*.
- **No internet? The setup waits** and shows a *Choose Wi-Fi* button, then goes on by itself.
- **Bootstick Setup in the Start menu:** open the window again anytime to finish the setup, add apps, or turn settings on and off.
- **What's next:** after the setup you see what only you can do: pick the default browser, install the graphics driver in the NVIDIA App and choose which apps start with Windows (that page opens by itself once).
- **Tidy taskbar** (Extras, on by default): only Explorer and your browser stay on the taskbar, no Store or Copilot.
- **Use my browser instead of Edge** (Extras, on by default): removes the Edge icons from the taskbar and the desktop if you picked another browser.

### Changed
- **New setup window:** shows with a small animation which app is being installed, with app icons and one tile per app.
- **Honest progress:** the bar and the number only count what is really done, and match the list below.
- **No more `Setup_Report.txt` on the desktop.** Open it with *Open report* in the setup window.

### Fixed
- **Copilot was not removed.** It is now part of the preinstalled apps that go, also when Windows installs it a little later.
- **No black console window** while Windows is being installed.

## [1.1.1] - 2026-12-22

### Changed
- **Classic right-click menu** and **No mouse acceleration** are now recommended and on by default.
- **Mistakes are easier to see:** the wrong box turns red and the reason is shown right below it, in plain words.
- **Download from Microsoft** opens the page right at the ISO section, with a red hint so nobody downloads the wrong file.
- **Square checkboxes** everywhere, so they look like checkboxes.

## [1.1.0] - 2026-12-22

Driver and reliability release, verified end to end in Hyper-V VM tests (UEFI, Secure Boot, vTPM; online, fully offline, forced reboot mid-setup).

### Added
- **Missing drivers via Windows Update:** New `first-logon` step searches Windows Update (`Microsoft.Update.Session`, Windows Update source only) for signed drivers. *Bootstick for another Computer* installs all non-optional driver offers; *Bootstick for this Computer* only runs when devices without a driver (Code 28) remain after the backed-up drivers and installs offers for exactly those devices. Optional offers are only used when they fix a Code 28 device, license prompts are never accepted, busy/shutting-down Windows Update is retried, the step is capped at 45 minutes, and a needed restart is only recommended. Without internet the step fails with the usual *Retry Failed* prompt.
- **Driver check in `Setup_Report.txt`:** After setup the agent lists every device that still reports a Device Manager problem (no driver, Code 10/31/43, …) with its short hardware ID and a Microsoft Update Catalog search link.
- **AI coding tools in the app catalog:** Claude Code, Codex CLI and Google Antigravity (Development).
- **More apps in the catalog:** Claude (Desktop App), NanaZip, Malwarebytes and qBittorrent. Removed rarely used entries: Rufus, Element (Matrix), TreeSize Free and Joplin.
- **Windows Edition & Language card** (*Account & Settings*): edition, Windows display language (limited to the languages inside the ISO), keyboard layout and region format with timezone in one place, pre-filled from this PC.
- **Optional password erase from the stick:** *Erase the password from the stick after setup* (More options, off by default) — by default the stick stays reusable.
- **Redesigned reinstall guide:** printable HTML with key caps for the boot/BIOS keys, numbered step cards, icons, colored drive tags (*INSTALL HERE*, *DO NOT TOUCH*, *WIPE*) and drawn illustrations of the boot menu, the Setup drive list (with your real drive sizes) and the finished Bootstick window. Self-contained, no external resources.
- **Photo view for the guide:** *Photo for My Phone* fits the whole guide on one screen, so it can be photographed instead of printed. The saved guide has the same button.
- **High-resolution app icon:** sharp in the taskbar and title bar; the `.exe` files now show it in Explorer too.

### Changed
- **Project renamed on GitHub to *Win11 Bootstick Maker*,** because it is only for Windows 11. Old links still work.
- **Simpler app:** short, plain texts on every screen; technical options moved to *More options*.
- **Clearer bloatware list:** a red trash bin and a crossed-out name mean the app will be removed; grey means it stays. *All Safe* is gone; choose *Recommended*, *Remove All* or *Keep All*.
- **Time left for the whole stick:** the percentage and the remaining time now cover every step (e.g. *About 4 min left*) instead of only the file being copied.
- **Tidier page while creating a stick:** progress first, with a button to read your guide while you wait.
- **Better sorted Extras:** the most popular ones are at the top. *Search only my PC, not the web*, drive encryption, OneDrive sync, power plan and long file paths moved there, so they no longer depend on the Privacy choice.
- **New *Add Another App* form:** find online, a file on this PC, or a download link. The name is filled in automatically.
- **Main program renamed to `BootstickMaker.exe`** (was `bootstick-gui.exe`) so it is not confused with `bootstick-agent.exe`.
- **The agent no longer starts by double-click:** without an explicit `--phase` it only shows a notice. Previously, opening it with a finished stick plugged in applied that stick's setup to the current PC.
- Both programs now declare Windows 10/11 support in their manifest, so the Program Compatibility Assistant no longer asks whether they ran correctly.
- **Stop Setup button** in the agent window: finishes the current step, then stops; *Continue Setup* resumes.
- **New tab order:** USB & ISO → Account & Settings → PC & Drivers → Apps & Programs → Privacy & Tweaks → Create & Guide. *PC & Drivers* combines drive plan, hardware and driver backup on one page and is hidden for *Bootstick for another Computer*.
- **Calmer build progress:** new progress card; MB/s is the average since the start of each copy/verify phase (the first seconds of OS write caching are excluded), so it no longer jumps around.
- **Secure Boot switched off** is shown as a short info line instead of a warning; it is common on self-built PCs and does not stop Windows 11 Setup. Bootstick skips Setup's Secure Boot check automatically on such PCs. A missing TPM 2.0 still shows a warning.
- The guide no longer has an *Important Notes* block; the useful hints (recognise drives by size, unplug one of two equal-sized drives) are part of the steps.
- Start page cards are now called *This PC* / *Another PC*.
- The hardware check in the GUI offers a *Search Update Catalog* button for missing/problem drivers.
- **Automatic retry at next sign-in:** If steps failed (e.g. no internet yet), the `BootstickPostInstall` task now stays and the agent retries the failed steps at the next sign-in, up to 3 times; `Setup_Report.txt` shows the attempt or that automatic retries stopped.
- Removed the obsolete *Block Teams Chat auto-install* tweak (Windows 11 24H2+ no longer auto-installs Chat; the key is protected and could not be reverted).

### Fixed
- **Apps that refuse administrator rights (e.g. Spotify) install again:** Windows' Task Scheduler could not find WinGet without its full path (`0x80070002`).
- **No more console window during setup:** those apps now install hidden in the background too.
- **Dialogs can no longer get stuck:** clicking beside a dialog moved the dark background in front of it.
- **Files on the target stick are no longer lost:** If a custom installer or the ISO is stored on the USB drive that is about to be erased, creation now stops with a clear message before formatting. Previously the installer was erased and the build failed afterwards.
- **No sleep during long steps:** The PC and its display stay awake while a stick is created and while the agent sets up Windows.
- **WinGet error codes:** Apps that refuse administrator rights now switch to a non-elevated install automatically (`0x8A150056`), and Bootstick waits for another running installation to finish (`0x8A150102`) instead of failing after 4 seconds.
- **Honest bloatware report:** Apps that could not be removed are now listed as failed with the reason, and retried, instead of "removed".
- **Microsoft Teams:** The bloatware entry now also removes the current Teams package (`MSTeams`), not only the older `MicrosoftTeams`.
- **USB detection fallback:** If Windows' storage commands fail, drives are now read via WMI; if that fails too, the error is shown instead of "No USB drive detected".
- **Verification covers the boot files:** *Verify written files* now also checks `boot.wim`, `bootx64.efi`, `boot.sdi` and the boot configuration.
- The report and guide only mention the undo script when there is something to undo.
- **Keyboard layout detection:** read from Windows' language list (`Control Panel\International\User Profile`) instead of `Keyboard Layout\Preload\1`, which could report the German (Germany) keyboard on a Swiss German PC.
- **Plaintext password on the installed PC:** `Panther\unattend-original.xml` (left by Windows Setup) and other cached unattend copies are now always cleaned and deleted after setup.
- **NVIDIA App** installs from the Microsoft Store (`XP8CLZL93F5Z4P`); the old WinGet ID `Nvidia.NVIDIAApp` no longer exists.
- Donate card: the text no longer runs under the button.
- Failed WinGet installs show WinGet's actual error message in the report instead of leftover progress-spinner characters.
- **Battle.net** installs again: its WinGet package requires an install folder (`InstallLocationRequired`), so Bootstick now passes `--location "%PROGRAMFILES(X86)%\Battle.net"` (new optional catalog field `install_location`).
- **Offline Windows Setup no longer gets stuck:** For local accounts the OOBE network page is now skipped by default (`HideWirelessSetupInOOBE`), because Windows 11 cannot continue past it without internet; *Retry Failed* catches up on online steps after sign-in. Microsoft account mode is unchanged.
- **Undo script verifies every revert:** Each value is read back after reverting; values Windows protects or rewrites are listed and the script exits with code 1 instead of always printing "Done". Explorer is no longer opened as an extra window.
- **Telemetry tweak:** Dropped the second `AllowTelemetry` write under `CurrentVersion\Policies\DataCollection`, which Windows Setup overwrites anyway; the Group Policy value remains.
- **Agent window at 1024×768:** On small screens (typical before GPU drivers) the window is moved/shrunk into the work area so *Retry Failed* and *Close* are never hidden behind the taskbar.
- **Windows Update driver step:** Per-update `0x80240016` (Windows installing its own updates in parallel) is retried, and drivers Windows installed meanwhile are reported as installed instead of failed.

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

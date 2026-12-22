# Security Policy

## Supported Versions

Security fixes are applied to the latest `1.x` release on `master`:

| Version | Supported |
| --- | --- |
| `1.1.x` | Yes |
| `< 1.1.0` | No |

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for security vulnerabilities (especially anything involving USB target validation, privilege escalation, command injection, or credential handling).

Instead, report vulnerabilities privately via GitHub Security Advisories:
- Go to **Security → Advisories → Report a vulnerability** on [Troggi1/win11-bootstick-maker](https://github.com/Troggi1/win11-bootstick-maker/security/advisories/new).

Include:
- A clear description of the issue and potential impact
- Steps to reproduce (or a minimal proof-of-concept / config JSON)
- The Windows version and Bootstick Maker version affected

## Security Design & Guarantees

Because Bootstick Maker runs with Administrator privileges, formats removable USB media, and generates `autounattend.xml` for Windows Setup, the codebase enforces the following boundaries:

- **USB Target Guardrails:** Formatting is restricted to non-system, non-boot `USB` bus disks ≥ 8 GB (`MIN_USB_SIZE_BYTES`), re-verified inside PowerShell by `UniqueId` (or 16 MB-bounded disk size when WMI fallback is used) right before `diskpart clean` and volume dismount. Drives > 128 GB or reported as fixed/external require typing `YES` in addition to the erase checkbox. Internal PC disks are never wiped automatically.
- **Input & Command-Injection Boundaries:** All PowerShell scripts receive dynamic values exclusively through `BOOTSTICK_*` environment variables (never string interpolation). `build_id` is strictly restricted to ASCII `[A-Za-z0-9_-]` before entering `autounattend.xml`. Win32 arguments use proper `CommandLineToArgvW` quoting.
- **Credential Hygiene:** Saved profiles and `bootstick-config.json` always redact local account passwords. Choosing *"Set password at next Windows sign-in"* stores no password on the USB drive at all. On first logon, `bootstick-agent.exe` clears `Winlogon\DefaultPassword` / `AutoAdminLogon`, scrubs cached `C:\Windows\Panther\*unattend*.xml` copies (UTF-8 and UTF-16LE), and optionally strips `<Password>` elements from the USB drive's `autounattend.xml`.
- **Download & Package Integrity:** Custom direct-URL installers require `https://` and support optional SHA-256 verification. Protected core Windows packages (Store, App Installer/WinGet, Windows Security, Notepad, Calculator, Photos, Terminal, etc.) are blocked by both Rust-side pattern validation and PowerShell-side filtering during bloatware cleanup.
- **Reproducible Builds & Zero Telemetry:** Release artifacts are built with `--locked` against the committed `Cargo.lock` and ship with `SHA256SUMS.txt`. Neither binary sends telemetry; online calls during post-install go solely to Microsoft Windows Update (signed drivers) and WinGet / user-specified HTTPS URLs.

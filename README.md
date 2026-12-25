# Win11 Bootstick Maker

[![CI](https://github.com/Troggi1/win11-bootstick-maker/actions/workflows/ci.yml/badge.svg)](https://github.com/Troggi1/win11-bootstick-maker/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Troggi1/win11-bootstick-maker)](https://github.com/Troggi1/win11-bootstick-maker/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

**Reinstall Windows 11 without the hassle.** Win11 Bootstick Maker creates a USB stick that installs Windows 11 and then sets up your PC for you: with your drivers, your favorite apps and without the usual junk.

Free, open source and without tracking.

### [Download the latest version](https://github.com/Troggi1/win11-bootstick-maker/releases/latest)

![Win11 Bootstick Maker — start page](docs/screenshots/01-start-and-media.png)

## What it does for you

- **Brings your drivers along.** Wi-Fi, graphics and other drivers are copied from your PC. If one is missing later, it is fetched from Windows Update.
- **Installs your apps.** Pick from more than 80 popular apps, or add your own. It can also find the ones you already use.
- **Removes the junk.** Choose which preinstalled apps should go. Ads in Start and Settings go too.
- **Gives you more privacy.** Less tracking, no personalized ads and no Recall. You decide what changes.
- **Sets Windows up your way.** Search without web results, dark mode, file extensions, classic right-click menu and more.
- **Goes online by itself.** If you like, your Wi-Fi network is saved on the stick, so your apps install without a click.
- **Leaves nothing behind.** When the setup is done, Bootstick removes itself from your PC. Want to change something later? Open *Bootstick Setup* on the stick to add apps, change settings or clean up again after a big Windows update.
- **Writes a personal guide.** It shows you step by step how to reinstall your PC. Take a photo of it with your phone.

You can make a stick for the PC you are using or for another one.

## Screenshots

| Your PC and drivers | Your apps |
| :---: | :---: |
| ![PC & Drivers](docs/screenshots/02-pc-and-drives.png) | ![Apps](docs/screenshots/03-apps.png) |

| Your privacy | Your personal guide |
| :---: | :---: |
| ![Your privacy](docs/screenshots/04-privacy.png) | ![Your personal guide](docs/screenshots/05-your-guide.png) |

**After Windows is installed, your apps and settings follow by themselves:**

![Bootstick Setup installs your apps](docs/screenshots/06-setting-up-windows.png)

## How to use it

**You need:** a PC with Windows 11, a USB stick (16 GB or more) and the free [Windows 11 file (ISO) from Microsoft](https://www.microsoft.com/software-download/windows11#SoftwareDownload_Edition).

1. **Back up your files.** Creating the stick erases the stick, and installing Windows erases the drive you choose.
2. [Download the ZIP](https://github.com/Troggi1/win11-bootstick-maker/releases/latest) and extract it.
3. Start `BootstickMaker.exe` and follow the steps.
4. Click **Create Bootstick**.
5. Open your personal guide and follow it to install Windows.

> **"Windows protected your PC"?** The app is not signed, so Windows may warn you the first time. Click *More info → Run anyway*.

## Is it safe?

- **Your drives stay yours.** The stick never erases a drive in your PC by itself. You choose the drive during the Windows installation.
- **Original Windows.** It uses the official file from Microsoft and does not modify it.
- **No tracking.** The app sends no data to me or anyone else. It only goes online for things like your apps and drivers.
- **You can go back.** Before settings are changed, a restore point is created, along with a script on the stick that undoes the changes.
- **Your password is your choice.** You can set it when Windows starts for the first time, so it is never saved on the stick.
- **Your Wi-Fi password is your choice too.** It is only saved on the stick if you leave *Connect to my Wi-Fi by itself* on.
- **Everything is open.** Anyone can read the source code.

Found a security problem? Please see [SECURITY.md](SECURITY.md).

## Support

Win11 Bootstick Maker is free. If it saved you some time, you can leave a small donation on [Ko-fi](https://ko-fi.com/troggi1). Thank you!

## For developers

<details>
<summary>Technical details and how to build it</summary>

Written in Rust with `egui`. You need Windows 11 (x64) and Rust 1.89 or newer.

```powershell
# Run the tests, build both programs and create the ZIP in dist\
powershell -ExecutionPolicy Bypass -File .\build.ps1 -Test -Package
```

Or with Cargo:

```powershell
cargo test --locked --workspace
cargo build --locked --workspace --release
```

- **`BootstickMaker.exe`** creates the stick: one FAT32 partition (GPT, UEFI), `install.wim` split with DISM, and a generated `autounattend.xml`.
- **`files\setup-helper.exe`** (`bootstick-agent` in the source code) is started by Windows Setup on the new PC. It installs drivers (Windows Update) and apps (WinGet), and applies the settings. When everything is done, it saves its report and settings under `bootstick\pcs` on the stick and deletes `C:\ProgramData\Bootstick` (its own running file goes with the next restart). `Bootstick Setup.exe` on the stick is the same program.
- **See everything first:** *Create & Guide → More options* shows the setup file and offers a test run without a stick.
- **Check your download:** compare the result of `Get-FileHash <file>.zip` with `SHA256SUMS.txt`.

All changes are listed in the [CHANGELOG](CHANGELOG.md).

</details>

## License

[MIT](LICENSE)

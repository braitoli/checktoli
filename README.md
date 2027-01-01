<p align="center"><img src="docs/icon.png" width="128" alt="Checktoli icon"></p>

# Checktoli

**Check a used Mac before you pay, accept a new one with confidence, and set it up with one click.**

[![CI](https://github.com/braitoli/checktoli/actions/workflows/ci.yml/badge.svg)](https://github.com/braitoli/checktoli/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/braitoli/checktoli)](https://github.com/braitoli/checktoli/releases/latest)
![macOS 12+](https://img.shields.io/badge/macOS-12%2B-000000?logo=apple)
![Universal](https://img.shields.io/badge/universal-Apple%20Silicon%20%2B%20Intel-blue)
![10 languages](https://img.shields.io/badge/languages-10-brightgreen)
[![MIT License](https://img.shields.io/badge/license-MIT-green)](LICENSE)

English · [Tiếng Việt](README.vi.md)

**[⬇ Download the latest release](https://github.com/braitoli/checktoli/releases/latest)**

Checktoli is a native macOS app (SwiftUI on a Rust core). It identifies the Mac it runs on, checks it, and gives a plain verdict
with a report you can keep. The inspection is read-only, needs no network and sends nothing anywhere.

| Overview (simulated data) | 日本語 | Tool packs |
|---|---|---|
| <img src="docs/screenshots/overview.png" alt="Overview screen in English"> | <img src="docs/screenshots/overview-ja.png" alt="Overview screen in Japanese"> | <img src="docs/screenshots/tools.png" alt="Tool pack screen"> |

## Buying a used Mac

Run it from a USB stick at the seller's place. The verdict is **OK TO BUY**, **NEGOTIATE**, **DO NOT BUY** or **NOT ENOUGH DATA TO DECIDE**.

- **Locks and ownership:** iCloud Activation Lock, MDM and company enrollment (ADE), tricks that hide them, System Integrity Protection, boot security.
- **Preliminary MDM / bypass result:** enrollment status, configuration profiles, blocked Apple servers, disabled enrollment services, boot arguments and
  management agents, without a password. If it passes, Checktoli advises the final proof: erase and reactivate over your own network before paying.
- **Battery, storage and errors:** health and cycle count, SSD wear and data written, kernel panics, crash reports.
- **Reset or swapped parts:** cross-checks power-on hours, cycles, data written and the model's release date. See [what can and cannot be detected](docs/RESET-COUNTERS.md).
- **Stress test:** CPU, GPU, memory, drive speed, temperature and fan.
- **Hands-on tests:** ports, keyboard, trackpad and Force Click, display, speakers, microphone, camera, Touch ID.
- **Honest results:** anything not checked is reported as not checked, never as passed.

## Accepting a new Mac

Choose **Newly bought Mac** on the start screen. Checktoli warns when a "new" Mac has already been used (power-on hours, data
written, charge cycles), decodes the sales market from the model number and links to Apple's coverage page.
The verdict is **ACCEPT THE MAC**, **CHECK WITH THE STORE** or **DO NOT ACCEPT**.

## Tool packs: set up your own Mac

**Install tool packs** is the only part that uses the network and writes to the Mac. Use it on **your own** Mac, never on a seller's.

The **Marketing + AI Agent** pack has 23 tools:

| Role | Tools |
|---|---|
| AI agents | Orca, AGY CLI, Claude Code CLI, ego-browser lite, cua-driver, Muse |
| Video and images | CapCut, Shottr, FFmpeg + ffprobe, HyperFrames CLI |
| Developer runtimes | Homebrew, Node.js + npm, uv (Python), Docker + Colima |
| Office and everyday | Lark, LibreOffice, PDFgear, The Unarchiver |
| Mac utilities | Maccy, AltTab, Shear, Scroll Reverser, GoTiengViet |

- Each tool is checked first: apps must carry the expected publisher signature and be intact, commands must run. Healthy tools are skipped.
- Apps are downloaded from their publishers and verified (signature and Gatekeeper) before they are copied to `/Applications`.
- Homebrew uses the official installer and needs the administrator password. Checktoli asks once, before the run,
  checks it with `sudo`, keeps it only in memory and forgets it when the run ends. After three wrong tries you can
  install everything else without it.
  Homebrew no longer supports new installs on Intel Macs, so the tools that need it cannot be installed there unless it is already present.
- PDFgear exists only in the App Store: sign in there, then use the **Open App Store** button.
- Shear needs macOS 14 and the Accessibility and Input Monitoring permissions. Run `colima start` before using `docker`.
- Log: `~/Library/Logs/Checktoli/install.log`.
- A tool with a command counts as installed only when a new Terminal window can run it; Checktoli adds the folder to
  your shell profile (`~/.zprofile`) when it cannot.
- **Set up** beside each tool lists what is still missing (permissions, sign-in, settings) with numbered steps and a
  button that opens the right place. macOS does not let any app grant privacy permissions or see those of other apps,
  so these are marked *You need to confirm*.
- **Default settings** (only when you press Apply): tap to click on a MacBook; removes Apple's Safari, Messages, Mail,
  Maps, FaceTime, Phone, Contacts, Calendar, TV, Music and Games icons from the Dock and adds Orca, ego lite, Lark,
  LibreOffice and CapCut if installed. The Dock is first saved to `~/Library/Application Support/Checktoli/Backups`.
  Restore it with `defaults import com.apple.dock <file> && killall Dock`.

To add your own pack, create `packs/<name>.json` like [packs/marketing-ai.json](packs/marketing-ai.json); `cargo test` validates it.

## 10 languages

English (default), Tiếng Việt, 简体中文, 日本語, 한국어, Español, Français, Deutsch, Português (Brasil) and ไทย.

Switch at any time with the language picker on the start screen or in the sidebar, or with the **Language** menu.
The choice is remembered and applies to the app, the tool packs and the exported reports.
The camera, microphone and Touch ID permission prompts are shown by macOS and follow the system language.

## Quick start

1. Download `Checktoli-v<version>-macos-universal.dmg` (or `.zip`) and its `.sha256` file from [Releases](https://github.com/braitoli/checktoli/releases/latest).
2. Verify it: `shasum -a 256 -c Checktoli-v*-macos-universal.dmg.sha256` must print `OK`.
3. Copy `Checktoli.app` into a folder of its own (for example on a USB stick). Reports are saved next to it, in `Reports`.
4. Open the app, confirm the detected Mac, and click **Start checking**.

### First launch (Gatekeeper)

Checktoli is **not notarized by Apple** (it is ad-hoc signed), so macOS blocks a downloaded copy at first. Either:

- remove the download flag before opening it: `xattr -cr /path/to/Checktoli` (on your own Mac, before taking the USB stick along), or
- open the app once, then go to **System Settings > Privacy & Security** and click **Open Anyway**.

On macOS 14 and earlier you can also right-click the app and choose **Open**.

The step-by-step procedure (stress test, Apple Diagnostics, erasing, reading the result) is in [GUIDE.md](GUIDE.md).
**Run the check before the seller erases the Mac**: erasing removes the error logs.
Sample report (simulated data): [PDF](samples/sample-report.pdf) · [HTML](samples/sample-report.html) · [Markdown](samples/sample-report.md).

## Command line (headless / SSH mode)

`Checktoli.app` bundles a universal UI-less CLI binary at `Checktoli.app/Contents/MacOS/checktoli-cli` that shares **100% of the Rust core** with the SwiftUI app — no GUI session is required.

```sh
# Invoke directly from the app bundle (or symlink into ~/.local/bin)
CLI="/Applications/Checktoli.app/Contents/MacOS/checktoli-cli"
ln -sf "$CLI" ~/.local/bin/checktoli-cli

checktoli-cli scan --json
checktoli-cli status --pack marketing-ai --json
checktoli-cli install --pack marketing-ai --tool uv --non-interactive
checktoli-cli check --all --fix
checktoli-cli configure --dock --path
checktoli-cli rollback --all
checktoli-cli uninstall --tool uv --yes
```

Steps that strictly require a macOS GUI session or human TCC approval (Mac App Store installs, Privacy & Security toggles, interactive OAuth/desktop sign-ins, physical hardware checks) are reported explicitly as `LIMITATION (GUI required)` with exact manual instructions and skipped cleanly without failing the SSH run.

See [docs/cli-usage.md](docs/cli-usage.md) for full subcommands, `--json` output schema, secure SSH sudo password options (`--sudo-stdin`, `--sudo-pass-fd`, `CHECKTOLI_ADMIN_PASS_FILE`), exit codes, and GUI limitations.

You can also run directly from source:

```sh
cargo run --release -- --help
cargo run --release -- scan --fixture intel --lang de --out /tmp/report
```

## Status and limits

- Run on real hardware: MacBook Pro 14" M4 Pro (earlier versions) and Mac mini M4 on macOS 26. Other models, Intel Macs and macOS 12–25
  are covered only by simulated data in the tests.
- Software cannot detect everything: parts that Apple has calibrated, liquid damage that has not failed yet, or counters rewritten with special tools.
- The reset warnings have not been tested against a real erase or DFU restore.
- Translations other than English and Vietnamese have not been reviewed by native speakers. Corrections are welcome.

## Development

```sh
cargo test                # includes checks that all 10 languages are complete
./scripts/build.sh        # -> dist/Checktoli-v<version>-macos-universal.zip, .dmg and .sha256 (Xcode and both Rust targets)
```

`src/` is the Rust core (the rules), `app/` the SwiftUI interface, joined through the C function `kt_call`.
Text in the code is the English string; each other language has a catalog in `locales/`.
Test-only environment variables: `KT_FIXTURE=air|mini|studio|imac|t2|intel|hdd|unknown`, `CHECKTOLI_LANG`, `KT_APPEARANCE=light|dark`,
`KT_AUTOSTART=1`, `KT_SET_LANG=vi,ja`, `KT_SCREEN=tools`, `KT_SECTION`, `KT_REDACT=1` (hides serial numbers).

Changes go through pull requests; CI on a macOS runner runs the tests, clippy and the build.

## License

[MIT License](LICENSE) © 2026 Braitoli JSC

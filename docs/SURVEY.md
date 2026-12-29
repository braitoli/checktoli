# Survey of existing tools, and what has been tested

## Existing tools (surveyed 28 December 2026)

| Tool | License | Last update | Does | Conclusion |
|---|---|---|---|---|
| [hwl513782273/MacInspect](https://github.com/hwl513782273/MacInspect) | README says MIT, no LICENSE file | 15 Dec 2026 | Identification, MDM, battery, SMART, HTML report (Chinese) | Not used: unclear license, no stress test / data written / speed, interactive tests in `disabled_sources`, logs to `~/Library` |
| [chanmizq/mac-inspection](https://github.com/chanmizq/mac-inspection) | MIT | 22 Jul 2026 | Shell script, HTML report | Not used: installs smartmontools with Homebrew on the Mac under test; treats "cannot read Activation Lock" as "off" |
| [User0856/mac-check](https://github.com/User0856/mac-check) | None | 18 Jul 2026 | Locks, battery, SSD, temperature | Not used: no license; downloads scripts and installs Homebrew on the seller's Mac |
| [Vibe-Marketer/mac-checkup](https://github.com/Vibe-Marketer/mac-checkup) | MIT | 19 Feb 2026 | Cleanup, general health | Different purpose |
| [smartmontools](https://github.com/smartmontools/smartmontools) | GPL-2.0 | 26 Dec 2026 | NVMe SMART | Not bundled; used only to cross-check the app's readings |
| [vladkens/macmon](https://github.com/vladkens/macmon), [metaspartan/mactop](https://github.com/metaspartan/mactop) | MIT | Dec 2026 | Temperature, power | Monitoring only; the app reads the SMC itself |
| [exelban/stats](https://github.com/exelban/stats) | MIT | 27 Dec 2026 | Menu bar sensors | Needs installing |
| [stress-ng](https://github.com/ColinIanKing/stress-ng), [memtester](https://github.com/jnavila/memtester) | GPL-2.0 | 2026 / 2025 | CPU load, RAM test | Command line, no verdict; the app has its own |
| [bloznelis/kbt](https://github.com/bloznelis/kbt), [KeyboardTester](https://github.com/Mostafa-Abbasi/KeyboardTester) | MIT | 2025 / 2024 | Keyboard test (terminal / web) | Misses system keys or needs a browser |
| Built into macOS: `system_profiler`, `ioreg`, `diskutil`, `profiles`, Parts & Service, Apple Diagnostics | — | with macOS | Raw data, diagnostics | **Reused**; the last two are guided manual steps |

## Tested and not tested

Run on real hardware:

- MacBook Pro 14" M4 Pro (Mac16,8), macOS 27.3.1 (v0.2.x): identification, scan, PDF/HTML report, drive speed, 2 GB RAM, 30 s CPU/GPU, fan; the x86_64 build ran under Rosetta.
- Mac mini M4 (Mac16,10), macOS 26.6.2 (v0.3.0): scan, 10 minute stress test, tool pack installation.

Covered only by simulated data: MacBook Air M3, Mac Studio M1 Max, iMac M1, MacBook Pro T2 Touch Bar, MacBook Air 2015, iMac with a hard disk, unrecognized models.

Not tested:

- Intel Macs, macOS 12–25, and every model not listed above.
- Real devices in the ports; the hands-on display, speaker, microphone, camera, trackpad and Touch ID tests.
- The advanced check with an administrator password; firmware passwords on Intel; erase / DFU restore.
- Unblocking with Open Anyway.

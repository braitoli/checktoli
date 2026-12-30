# Used Mac inspection report

MacBook Air (13-inch, M3, 2024) · Apple M3 · 16 GB RAM · Mac15,12 · macOS 15.0  
Serial: **SAMPLE-AIR** · Checked at 2026-12-30 11:07

## NOT ENOUGH DATA TO DECIDE

- [NOT CHECKED, REQUIRED] Signed out of iCloud
- [NOT CHECKED, REQUIRED] Erase + re-activate without any lock or MDM prompt
- [NOT CHECKED, REQUIRED] Exterior, screws, pry marks, liquid damage
- [NOT CHECKED, REQUIRED] CPU under load
- [NOT CHECKED, REQUIRED] Memory test
- [NOT CHECKED, REQUIRED] Keyboard (every key)
- [NOT CHECKED, REQUIRED] Display (dead pixels, light bleed, uniformity)

> ⚠️ Preliminary MDM check passed, but to be 100% sure against offline Setup-Assistant bypass on a used Mac, erase & reactivate over your own Wi-Fi/4G before paying.

Passed 24 · Warnings 0 · Failed 0 · Not checked 25

## 1. Identification

| Status | Item | Result |
|---|---|---|
| FOR INFO | Model line | MacBook Air (Mac15,12) — Compare with the listing and the receipt. |
| FOR INFO | Chip | Apple M3 — Compare with the listing and the receipt. |
| FOR INFO | RAM | 16 GB — Compare with the listing and the receipt. |
| FOR INFO | Internal drive size | 256 GB — Compare with the listing and the receipt. |
| FOR INFO | Serial number | SAMPLE-AIR — Enter the serial from the box or the bottom of the Mac to compare. |
| NOT CHECKED | Warranty / AppleCare | Open checkcoverage.apple.com and enter the serial: confirm the model and when coverage ends. |

## 2. Locks

| Status | Item | Result |
|---|---|---|
| PASS | Preliminary MDM / bypass check | Passed: no MDM or bypass signs found |
| PASS | Activation Lock \* | Off |
| PASS | Remote management MDM/DEP (on this Mac) \* | DEP: No, MDM: No — This only reflects what is installed now. Only erasing and re-activating proves the serial belongs to no organization. |
| PASS | /etc/hosts blocking Apple servers \* | Not blocked |
| PASS | macOS MDM enrollment services disabled | No |
| PASS | Configuration profiles | none |
| FOR INFO | Added background services | none |
| NOT CHECKED | Signed out of iCloud \* | System Settings (System Preferences): it must show the Apple Account / Apple ID sign-in button. Do not look at account names. |
| NOT CHECKED | Erase + re-activate without any lock or MDM prompt \* | DO THIS LAST (erasing removes the logs). System Settings > General > Transfer or Reset > Erase All Content and Settings; activate over Wi-Fi: no Remote Management screen and no previous owner's account requested. |
| NOT CHECKED | Ask Apple's server whether an organization owns this serial (admin password and network needed) | Choose "Advanced check". |

## 3. Security, parts, condition

| Status | Item | Result |
|---|---|---|
| PASS | Secure Boot | Full Security |
| PASS | System Integrity Protection | Enabled |
| PASS | Signed System Volume | Enabled |
| PASS | All kernel extensions allowed | No |
| PASS | Boot-level MDM permission | No |
| PASS | Gatekeeper | On |
| PASS | Boot arguments (NVRAM boot-args) | not set |
| NOT CHECKED | Parts and service history (Parts & Service) | macOS 26 or later: System Settings > General > About > Parts & Service. The section ONLY appears when the Mac detects a repair. No section = pass; "Used"/"Unverified" = warning; "Unknown" = fail. Older macOS: leave it NOT CHECKED. |
| NOT CHECKED | Exterior, screws, pry marks, liquid damage \* | Dents, bends, stripped screws, corrosion in ports; the serial on the case matches the one in the system. |
| NOT CHECKED | Recovery lock / firmware password | Shut down, hold the power button until Options appears, choose Options. It must not ask for a Recovery password or an unknown account (asking for the seller's own password is normal). |

## 4. Battery and charger

| Status | Item | Result |
|---|---|---|
| PASS | Charge cycles \* | 212 — Designed for 1000 cycles. Above 300: ask for a lower price. |
| PASS | Battery maximum capacity \* | 91% — Below 80% the battery needs replacing. |
| PASS | Battery condition | Good |
| NOT CHECKED | Connected charger | no charger connected — Plug in the included charger, then scan again. |

## 5. SSD

| Status | Item | Result |
|---|---|---|
| PASS | SMART (macOS) \* | Verified |
| PASS | SSD wear (percentage used) \* | 3% of rated life used — 20% or more on a Mac only a few years old means very heavy use. |
| PASS | SSD warning flags | flags 0x00, spare 100% (threshold 10%) |
| PASS | SSD data errors | 0 — Media and data integrity errors. |
| PASS | Total data written | 20.5 TB written, 0.0 TB read — Warns above 100 TB written for a drive of this size. |
| FOR INFO | Usage time | 900 hours on, 0 power cycles — Few hours compared with the Mac's age is normal: the SSD does not count sleep. |
| NOT CHECKED | Internal drive speed | Run the stress test. |

## 6. Error history

| Status | Item | Result |
|---|---|---|
| FOR INFO | Unsafe shutdowns (counted by the SSD) | 0 times — Includes power loss, holding the power button and freezes, which cannot be told apart. Above 50: ask the seller. |
| PASS | Kernel panic / GPU restart | No panic files found — macOS was set up on 01/03/2026 (300 days ago). macOS only keeps recent logs. |
| FOR INFO | System crash reports | 1 files — System crash reports are only counted for reference. Logs cannot prove hardware faults that do not cause a panic: rely on Apple Diagnostics and the stress test. |
| NOT CHECKED | Apple Diagnostics | Shut down. Hold the power button until Options appears, release it, then hold Command-D. ADP000 = no issues. Other codes: see support.apple.com/102334. |

## 6b. Were counters reset or parts swapped?

| Status | Item | Result |
|---|---|---|
| FOR INFO | Operating hours vs. model release date | no contradiction found — Plausible maximum: 29808 hours. A much lower number is normal. |
| FOR INFO | Data written vs. SSD power-on hours | no contradiction found — 20.5 TB / 900 hours. Only catches implausibly edited numbers. |
| FOR INFO | Is the SSD suspiciously new for this Mac | no contradiction found — SSD 20.48 TB written, 900 hours. Erasing does not reset SSD counters, so a suspiciously new SSD suggests a replaced SSD or logic board. |
| FOR INFO | Is the battery newer than the SSD (replaced battery / reset counter) | no contradiction found — Battery 2500–5000 hours, SSD 900 hours. A used battery fitted to this Mac would not be detected. |
| FOR INFO | Are the charge cycles plausible | no contradiction found — 212 cycles. Few cycles are normal for a Mac that stays plugged in. |
| FOR INFO | Check against the manufacture month | CANNOT BE DETERMINED — Not entered. On macOS 27: System Settings > General > About > Regulatory Certification, Date of Manufacture. |
| FOR INFO | Last macOS erase / install | 01/03/2026 (300 days ago) — Error logs and install history before this date are gone. Battery and SSD counters do not reset with it. |
| FOR INFO | Faults / panics before the last erase or DFU restore | CANNOT BE DETERMINED — Erasing also removes the logs. Nothing is left to read. |
| FOR INFO | Battery, SSD or logic board swapped for a matching part | CANNOT BE DETERMINED — Counters travel with the part: a new logic board changes both the serial and the SSD numbers. Only Parts & Service and the coverage page can hint at it. |
| FOR INFO | Counters rewritten with specialist tools | CANNOT BE DETERMINED — Numbers edited to look plausible cannot be told apart from real ones. |
| FOR INFO | Manufacture date derived from the serial | CANNOT BE DETERMINED — Apple has used random serials since 2021, so the date cannot be decoded. |

## 7. Connectivity

| Status | Item | Result |
|---|---|---|
| PASS | Wi-Fi | sees 1 networks |
| PASS | Bluetooth | Enabled — Try pairing a headset or a mouse. |
| NOT CHECKED | USB-C / Thunderbolt port 1 | Choose "Test", then plug a device into this port. |
| NOT CHECKED | USB-C / Thunderbolt port 2 | Choose "Test", then plug a device into this port. |
| NOT CHECKED | MagSafe charging port | Choose "Test", then plug a device into this port. |
| NOT CHECKED | 3.5 mm headphone jack | Choose "Test", then plug a device into this port. |

## 8. Stress test

| Status | Item | Result |
|---|---|---|
| NOT CHECKED | CPU under load \* | Run the stress test. |
| NOT CHECKED | GPU under load | Run the stress test. |
| NOT APPLICABLE | Fan | this model has no fan |
| NOT CHECKED | Memory test \* | Run the stress test. |

## 9. Hands-on checks

| Status | Item | Result |
|---|---|---|
| NOT CHECKED | Speakers | Listen left, right and a frequency sweep: no buzzing. |
| NOT CHECKED | Keyboard (every key) \* | Press every key until all of them light up. |
| NOT CHECKED | Trackpad | Cover the whole grid, click and right-click. |
| NOT CHECKED | Force click | Press firmly on the test area. Models without Force Touch: choose "Not on this Mac". |
| NOT CHECKED | Display (dead pixels, light bleed, uniformity) \* | View each color full screen in a dark room. |
| NOT CHECKED | Microphone | Record 3 seconds, then play it back. |
| NOT CHECKED | Camera | View the live picture. |
| NOT CHECKED | Touch ID | Use an enrolled finger (the seller's, or enroll after erasing). A model with Touch ID that does not read it is faulty. |

* Required item: while one is not checked, the result cannot be "OK TO BUY". "Not checked" does not mean passed. Software cannot detect: replaced parts that Apple has calibrated, liquid damage that has not failed yet, fraudulently obtained Macs that are not locked, and faults that only appear after many hours.

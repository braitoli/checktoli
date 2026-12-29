# Can the counters be reset, and what can the app know?

Reviewed 28 December 2026. **A real erase or DFU restore has not been tested**: the "survives" column is inferred from where the value is stored.

| Value | Stored in | Survives erase / DFU restore? | Basis |
|---|---|---|---|
| Charge cycles, battery capacity, battery running hours | The controller inside the battery | Expected to. Lost when the battery is replaced | macOS reads them from the battery's chip. Apple's erase and restore pages say nothing about them. TI documentation for a related chip (BQ4050) shows lifetime data **can be reset** with special commands when the chip is unsealed |
| Data written, SSD power-on hours | The SSD controller (NVMe SMART) | Expected to | [NVMe definition](https://learn.microsoft.com/en-us/windows/win32/api/nvme/ns-nvme-nvme_health_info_log): the log covers the controller's lifetime. Apple publishes nothing specific |
| Panic and crash logs, install history, macOS setup date | The drive | **No** | [Erase All Content](https://support.apple.com/en-us/102664) and [DFU restore](https://support.apple.com/en-us/108900) remove data |
| Parts & Service | Collected by Apple with the device information | Apple says a new owner can see the repair history | [Apple 123123](https://support.apple.com/en-us/123123). It does not mention erase or restore |

## When the app warns

- SSD or battery hours exceed the time since the model went on sale (plus 150 days).
- Data written is implausible for the hours (more than 5 TB per hour).
- The SSD is almost new (under 1 TB and 50 hours) while the battery is well used or the Mac is old.
- The SSD has many more hours than the battery: replaced battery or reset battery counter (laptops).
- Charge cycles are implausibly high for the hours, or 500 or more while capacity is still 100% (laptops).
- With a manufacture month entered: the hours do not fit that month.

These are reasons to ask questions, not proof. "No contradiction" does not prove nothing was reset.

Apple does not document the unit of battery running hours, so the app only warns when the contradiction holds under both plausible units and may miss some cases.

## What cannot be detected

- Faults and panics before the last erase or DFU restore.
- Battery, SSD or logic board replaced with parts that have plausible values. Desktops have no battery as a second clock for the SSD.
- Counters rewritten to plausible values with special tools.
- Manufacture date from the serial number: Apple has used [random serial numbers since 2021](https://www.macrumors.com/2021/03/09/apple-randomized-serial-numbers-early-2021/).
- "Date of Manufacture" (macOS 27) may follow the logic board rather than the whole Mac: [one user report](https://www.macrumors.com/how-to/check-your-mac-manufacture-date-macos/), not confirmed by Apple.

# Checktoli guide

For Apple Silicon and Intel Macs running macOS 12 or later.

## 1. Before you go

1. From the **DMG**, drag `Checktoli.app` and the guide into a folder named **Checktoli** on a USB stick. From the **zip**, unpack it and copy the whole **Checktoli** folder.
2. On your own Mac run `xattr -cr /Volumes/USB-NAME/Checktoli` so the seller's Mac does not block the app (it is not notarized). On exFAT sticks a few "Operation not permitted" lines for `._*` files can be ignored.
3. To run straight from the DMG instead, copy the `.dmg` to the stick and run `xattr -c /Volumes/USB-NAME/*.dmg`. A DMG is read-only, so reports go to a `Reports` folder next to the `.dmg`.
4. Bring: this stick, a second small stick to test the ports, 3.5 mm headphones, an HDMI cable and display, a network cable (desktops), a charger (laptops).
5. Ask to see the box and receipt and note the serial number.

## 2. At the seller's place

If macOS refuses to open the app, go to **System Settings > Privacy & Security** and click **Open Anyway**; this needs the Mac's password
([Apple's instructions](https://support.apple.com/en-us/102445)). It leaves a security exception on the seller's Mac until the Mac is erased.

1. The start screen shows the detected Mac (model, chip, memory, drive, serial, macOS). Compare it with the listing right away. Optionally enter the serial from the box and the listed specs, then click **Start checking** (under a minute).
2. Run the **Stress test** (10 minutes): drive, memory, CPU, GPU, fan. Plug in the charger on laptops and listen to the fan.
3. Meanwhile look over the exterior, check the coverage page and open Parts & Service. Then use **Test** and **Rate** for every port, the keyboard, trackpad, display, speakers, microphone, camera and Touch ID. Choose **Not on this Mac** for anything the model does not have. Allow camera and microphone access when asked.
   The **Locks** section starts with the **Preliminary MDM / bypass check**. A pass is not final proof: erase and reactivate over your own Wi-Fi or 4G before paying (step 3).
4. **Advanced check** (the seller types the **administrator password**; needs a network) asks Apple's server whether an organization owns the serial number.
5. **Save reports** (PDF, HTML, Markdown, JSON; they go to `Reports` next to the app), then quit with ⌘Q so the app cleans up after itself.

## 3. Last, only if everything else is fine

These steps are for Apple Silicon. On Intel Macs the app shows the matching keys (Option, Command-R, D) next to each item.

- **Recovery lock:** shut down, hold the power button until **Options** appears and open it. It must not ask for an unknown password or account. Rate the item when you reopen the app.
- **Apple Diagnostics:** shut down, hold the power button until **Options** appears, release, then hold **Command-D**. **ADP000** means no problems; look up other codes [here](https://support.apple.com/en-us/102334).
- **Erase All Content and Settings** (System Settings > General > Transfer or Reset); the seller types the password. Activate over Wi-Fi. If you see *Remote Management* or a request for the previous owner's Apple Account, **do not buy**.
- Open the app from the stick again: your ratings and listing details are still there. Rate the erase-and-reactivate item and save the reports.

**Run the check before erasing** — erasing removes the error logs.

## Reading the result

| Verdict | Meaning |
|---|---|
| **DO NOT BUY** | Something failed. For Activation Lock, the seller can sign out of iCloud and turn off Find My, then you scan again. |
| **NEGOTIATE** | No failures but warnings: ask for a discount or walk away. |
| **NOT ENOUGH DATA TO DECIDE** | A required item (*) is still unchecked, even if there are warnings. |
| **OK TO BUY** | Required items passed with no failure or warning. Still look at what is listed as not checked. On a used Mac, erasing and reactivating is not required for this result but is strongly advised before paying. |

## Reset counters and swapped parts

The **Resets & swaps** section compares hours, charge cycles and data written with each other and with the model's release date;
contradictions raise a warning. Entering the **manufacture month** (on macOS 27: System Settings > General > About > Regulatory
Certification > Date of Manufacture) adds another check, especially on desktops.

Erasing and DFU restores remove the error logs. It is impossible to know about faults before an erase, about replacement parts with
plausible numbers, or about counters rewritten with special tools. "No contradiction" does not prove nothing was reset.

## Newly bought Macs

Choose **Newly bought Mac** on the start screen. More than 50 hours, 1 TB written or 10 charge cycles raises a warning.

## Tool packs (your own Mac only)

1. Connect to a network and click **Install tool packs**. The list shows what is installed, missing or broken.
2. **Install the whole pack**, or select items. Healthy tools are skipped. Only PDFgear needs an Apple Account (App Store).
3. For items that need a manual step, follow the line shown, then click **Check again**.
4. Errors are logged in `~/Library/Logs/Checktoli/install.log`.
5. Press **Set up** beside a tool and follow the numbered steps until it says **Ready to use**.
6. **Default settings** turns on tap to click (MacBook) and tidies the Dock; the old Dock is saved first.

## What the app cannot do

- The check reads no personal files and sends nothing. It writes only the reports and a temporary 1 GB file that it deletes. macOS may still log that the app ran and keep a few empty folders until the Mac is erased.
- It cannot detect replaced parts that macOS does not report, liquid damage that has not failed yet, fraudulently obtained Macs that are not locked, faults that only show after hours, or bad memory cells in memory the system is using.
- If macOS runs a temporary copy of the app and the stick cannot be found, reports go to `Desktop/Checktoli`: copy them and delete the folder. The path is shown when you save.

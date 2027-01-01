import SwiftUI

// MARK: Group 3 View — External Drive / SSD Enclosure Check

struct AccessoryDriveView: View {
    @State private var drives: [ExternalDriveItem] = []
    @State private var selectedDriveId = ""
    @State private var selectedMount = ""
    @State private var loading = false
    @State private var benchMib = 512
    @State private var probeMib = 1024
    @State private var progress = DriveJobProgressItem(
        busy: false, kind: "", mountPoint: "", phase: "", percent: 0, detail: "", result: nil, error: nil
    )
    @State private var pollTimer: Timer?

    private var currentDrive: ExternalDriveItem? {
        drives.first { $0.bsdName == selectedDriveId } ?? drives.first
    }

    private var currentVolume: DriveVolumeItem? {
        guard let d = currentDrive else { return nil }
        return d.volumes.first { $0.mountPoint == selectedMount } ?? d.volumes.first
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                // External Physical Drive Picker
                Card {
                    HStack {
                        Label(L("External physical drives"), systemImage: "externaldrive.connected.to.line.below").font(.headline)
                        Spacer()
                        Button { refreshDrives() } label: { Label(L("Refresh"), systemImage: "arrow.clockwise") }
                            .disabled(loading || progress.busy)
                    }
                    if loading && drives.isEmpty {
                        HStack { ProgressView().controlSize(.small); Text(L("Scanning external drives…")) }
                    } else if drives.isEmpty {
                        Text(L("No external physical drives detected. Plug in a USB or Thunderbolt drive, then click Refresh."))
                            .font(.callout).foregroundColor(.secondary)
                    } else {
                        Picker(L("Select drive"), selection: $selectedDriveId) {
                            ForEach(drives) { d in
                                Text("\(d.mediaName.isEmpty ? d.bsdName : d.mediaName) (\(d.bsdName) · \(formatBytes(d.totalBytes)))")
                                    .tag(d.bsdName)
                            }
                        }
                        .onChange(of: selectedDriveId) { _ in syncSelectedVolume() }
                        .disabled(progress.busy)
                    }
                }

                if let drive = currentDrive {
                    // Connection & Negotiated Link Speed Card
                    Card {
                        Label(L("Connection, link speed & controller"), systemImage: "bolt.horizontal.circle").font(.headline)
                        infoRow(L("Device"), "\(drive.mediaName.isEmpty ? drive.bsdName : drive.mediaName) (\(drive.bsdName))")
                        infoRow(L("Reported capacity"), formatBytes(drive.totalBytes))
                        infoRow(L("Media & partition"), "\(drive.solidState ? "SSD" : "HDD / Flash") · \(drive.partitionScheme.isEmpty ? "—" : drive.partitionScheme)")
                        infoRow(L("Negotiated link speed"), drive.linkSpeedLabel)
                        if !drive.controllerVidPid.isEmpty || !drive.controllerName.isEmpty {
                            let ctrl = [drive.controllerName, drive.controllerVidPid].filter { !$0.isEmpty }.joined(separator: " · ")
                            infoRow(L("Enclosure controller"), ctrl)
                        }
                        if let warn = drive.linkWarning {
                            HStack(alignment: .top, spacing: 8) {
                                Image(systemName: "exclamationmark.triangle.fill").foregroundColor(.orange)
                                Text(warn).fixedSize(horizontal: false, vertical: true)
                            }
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.orange.opacity(0.12))
                            .cornerRadius(8)
                        }
                    }

                    // Opportunistic Native NVMe SMART Card (TB/USB4 PCIe only — zero kexts)
                    Card {
                        Label(L("SMART health"), systemImage: "heart.text.square").font(.headline)
                        if drive.smart.status == "supported" {
                            Text(drive.smart.note).font(.caption).foregroundColor(.secondary)
                            HStack(spacing: 12) {
                                smartTile(L("Wear used"), drive.smart.percentUsed.map { "\($0)%" } ?? "—", (drive.smart.percentUsed ?? 0) >= 80 ? .orange : .green)
                                smartTile(L("Spare"), drive.smart.spare.map { "\($0)%" } ?? "—", (drive.smart.spare ?? 100) < (drive.smart.spareThreshold ?? 10) ? .red : .green)
                                smartTile(L("TB written"), drive.smart.tbWritten.map { String(format: "%.2f TB", $0) } ?? "—", .primary)
                                smartTile(L("Power-on hours"), drive.smart.powerOnHours.map { "\($0) h" } ?? "—", .primary)
                                smartTile(L("Temp"), drive.smart.tempC.map { "\($0) °C" } ?? "—", (drive.smart.tempC ?? 0) >= 70 ? .orange : .primary)
                                smartTile(L("Media errors"), drive.smart.mediaErrors.map { "\($0)" } ?? "—", (drive.smart.mediaErrors ?? 0) > 0 ? .red : .green)
                            }
                        } else {
                            HStack(alignment: .top, spacing: 8) {
                                Image(systemName: "info.circle.fill").foregroundColor(.blue)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(drive.smart.note).fontWeight(.medium)
                                    if drive.smart.status == "usb_unsupported" {
                                        Text(L("macOS blocks USB-SAT/UAS SMART passthrough natively without kernel extensions. Native NVMe SMART works only over Thunderbolt or USB4 PCIe tunnels."))
                                            .font(.caption).foregroundColor(.secondary).fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                            }
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.blue.opacity(0.08))
                            .cornerRadius(8)
                        }
                    }

                    // Opt-In Speed Benchmark & Fake-Capacity Probe Card
                    Card {
                        Label(L("Speed benchmark & fake-capacity probe (opt-in)"), systemImage: "speedometer").font(.headline)
                        HStack(alignment: .top, spacing: 8) {
                            Image(systemName: "lock.shield").foregroundColor(.secondary)
                            Text(L("Write tests never run automatically on mount. Temporary files are deleted immediately when finished or cancelled."))
                                .font(.caption).foregroundColor(.secondary).fixedSize(horizontal: false, vertical: true)
                        }

                        if drive.volumes.isEmpty {
                            Text(L("No mounted volume on this drive. Mount a partition in Disk Utility to run speed or capacity tests."))
                                .font(.callout).foregroundColor(.secondary)
                        } else {
                            Picker(L("Mounted volume"), selection: $selectedMount) {
                                ForEach(drive.volumes) { v in
                                    let mode = v.writable ? L("Writable") : L("Read-only")
                                    let freeStr = L("{0} free", formatBytes(v.freeBytes))
                                    Text("\(v.name) (\(v.filesystem) · \(mode) · \(freeStr))")
                                        .tag(v.mountPoint)
                                }
                            }
                            .disabled(progress.busy)

                            if let vol = currentVolume {
                                if !vol.writable {
                                    HStack(alignment: .top, spacing: 8) {
                                        Image(systemName: "exclamationmark.triangle.fill").foregroundColor(.orange)
                                        Text(L("This volume is mounted read-only (e.g. NTFS on macOS). Write speed and fake-capacity tests are disabled; only read speed and bus link speed can be tested."))
                                            .font(.callout).fixedSize(horizontal: false, vertical: true)
                                    }
                                    .padding(10)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .background(Color.orange.opacity(0.1))
                                    .cornerRadius(8)

                                    HStack {
                                        Button {
                                            startBench(mount: vol.mountPoint, mib: 512, readOnly: true)
                                        } label: {
                                            Label(L("Run read-only speed test"), systemImage: "play.fill")
                                        }
                                        .disabled(progress.busy)
                                        if progress.busy {
                                            Button { cancelJob() } label: { Label(L("Stop"), systemImage: "stop.fill") }
                                        }
                                    }
                                } else {
                                    Divider()
                                    // Opt-in Sequential Read/Write + Sustained Write-Drop Benchmark
                                    HStack {
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(L("Sequential read/write & sustained drop")).fontWeight(.medium)
                                            Text(L("Bypasses macOS page cache (F_NOCACHE), checks byte integrity, and flags SLC-cache write drops."))
                                                .font(.caption).foregroundColor(.secondary)
                                        }
                                        Spacer()
                                        Picker(L("Test size"), selection: $benchMib) {
                                            Text(L("{0} MB", 256)).tag(256)
                                            Text(L("{0} MB", 512)).tag(512)
                                            Text(L("{0} GB", 1)).tag(1024)
                                            Text(L("{0} GB", 2)).tag(2048)
                                        }
                                        .labelsHidden().frame(width: 100).disabled(progress.busy)
                                        Button {
                                            startBench(mount: vol.mountPoint, mib: benchMib, readOnly: false)
                                        } label: {
                                            Label(L("Run speed test"), systemImage: "play.fill")
                                        }
                                        .disabled(progress.busy)
                                    }

                                    Divider()
                                    // Opt-in Fast Strided Fake-Capacity Probe
                                    HStack {
                                        VStack(alignment: .leading, spacing: 2) {
                                            Text(L("Fast strided fake-capacity probe")).fontWeight(.medium)
                                            Text(L("Writes uniquely tagged probe files with F_NOCACHE, closes them, reads back and verifies checksums to detect wrap-around or black-hole flash."))
                                                .font(.caption).foregroundColor(.secondary)
                                        }
                                        Spacer()
                                        Picker(L("Probe size"), selection: $probeMib) {
                                            Text(L("{0} MB", 512)).tag(512)
                                            Text(L("{0} GB", 1)).tag(1024)
                                            Text(L("{0} GB", 2)).tag(2048)
                                            Text(L("{0} GB", 4)).tag(4096)
                                        }
                                        .labelsHidden().frame(width: 100).disabled(progress.busy)
                                        Button {
                                            startProbe(mount: vol.mountPoint, mib: probeMib)
                                        } label: {
                                            Label(L("Run capacity probe"), systemImage: "checkmark.shield")
                                        }
                                        .disabled(progress.busy)
                                    }
                                }

                                // Live Progress / Cancel / Result Banner
                                if progress.busy {
                                    VStack(alignment: .leading, spacing: 6) {
                                        HStack {
                                            Text(R(progress.phase)).fontWeight(.medium)
                                            Spacer()
                                            Text(progress.detail).font(.callout.monospacedDigit()).foregroundColor(.secondary)
                                            Button { cancelJob() } label: { Label(L("Stop"), systemImage: "stop.fill") }
                                        }
                                        ProgressView(value: progress.percent, total: 100)
                                    }
                                    .padding(10)
                                    .background(Color.primary.opacity(0.04))
                                    .cornerRadius(8)
                                }

                                if let err = progress.error, !progress.busy {
                                    HStack(spacing: 8) {
                                        Image(systemName: "xmark.octagon.fill").foregroundColor(.red)
                                        Text(R(err)).fixedSize(horizontal: false, vertical: true)
                                    }
                                    .padding(10)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .background(Color.red.opacity(0.1))
                                    .cornerRadius(8)
                                }

                                if let res = progress.result, !progress.busy {
                                    resultView(res)
                                }
                            }
                        }
                    }
                }
            }
            .padding(.bottom, 12)
        }
        .onAppear { refreshDrives() }
        .onDisappear {
            pollTimer?.invalidate()
            pollTimer = nil
        }
    }

    @ViewBuilder
    private func resultView(_ res: DriveJobResultItem) -> some View {
        let look = Look.of(res.status)
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Image(systemName: look.symbol).foregroundColor(look.color)
                Text(R(res.summary)).fontWeight(.medium).fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 14) {
                if let w = res.writeMbS {
                    Text(L("Write: {0} MB/s", Int(w.rounded()))).font(.callout.monospacedDigit())
                }
                if let r = res.readMbS {
                    Text(L("Read: {0} MB/s", Int(r.rounded()))).font(.callout.monospacedDigit())
                }
                if let initW = res.initialWriteMbS, let tailW = res.tailWriteMbS {
                    Text(L("Sustained: {0} → {1} MB/s", Int(initW.rounded()), Int(tailW.rounded())))
                        .font(.callout.monospacedDigit())
                        .foregroundColor(res.sustainedDrop ? .orange : .secondary)
                }
                if res.kind == "probe" {
                    Text(L("Wrapped: {0} · Corrupted: {1}", Int(res.wrappedBlocks), Int(res.corruptedBlocks)))
                        .font(.callout.monospacedDigit())
                        .foregroundColor((res.wrappedBlocks + res.corruptedBlocks) > 0 ? .red : .green)
                }
            }
            Text(res.cleanedUp ? L("Temporary test files deleted cleanly.") : L("Warning: could not confirm deletion of temporary test file."))
                .font(.caption).foregroundColor(res.cleanedUp ? .secondary : .orange)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(look.color.opacity(0.1))
        .cornerRadius(8)
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(look.color.opacity(0.4)))
    }

    private func infoRow(_ label: String, _ value: String) -> some View {
        HStack {
            Text(label).foregroundColor(.secondary).frame(width: 170, alignment: .leading)
            Text(value).textSelection(.enabled)
            Spacer()
        }
        .font(.callout)
    }

    private func smartTile(_ title: String, _ value: String, _ color: Color) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.caption).foregroundColor(.secondary)
            Text(value).font(.callout.bold().monospacedDigit()).foregroundColor(color)
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.04))
        .cornerRadius(6)
    }

    private func formatBytes(_ bytes: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(min(bytes, UInt64(Int64.max))), countStyle: .file)
    }

    private func refreshDrives() {
        loading = true
        Core.call(ExternalDriveList.self, "accessories_drives") { list in
            drives = list.drives
            loading = false
            if !drives.contains(where: { $0.bsdName == selectedDriveId }) {
                selectedDriveId = drives.first?.bsdName ?? ""
            }
            syncSelectedVolume()
        }
    }

    private func syncSelectedVolume() {
        if let d = currentDrive {
            if !d.volumes.contains(where: { $0.mountPoint == selectedMount }) {
                selectedMount = d.volumes.first?.mountPoint ?? ""
            }
        } else {
            selectedMount = ""
        }
    }

    private func startBench(mount: String, mib: Int, readOnly: Bool) {
        Core.call(DriveJobProgressItem.self, "accessories_drive_bench", ["mountPoint": mount, "mib": mib, "readOnly": readOnly]) { p in
            progress = p
            if p.busy { startPolling() }
        }
    }

    private func startProbe(mount: String, mib: Int) {
        Core.call(DriveJobProgressItem.self, "accessories_drive_probe", ["mountPoint": mount, "mib": mib]) { p in
            progress = p
            if p.busy { startPolling() }
        }
    }

    private func cancelJob() {
        Core.call(DriveJobProgressItem.self, "accessories_drive_cancel") { p in
            progress = p
        }
    }

    private func startPolling() {
        pollTimer?.invalidate()
        pollTimer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: true) { _ in
            Core.call(DriveJobProgressItem.self, "accessories_drive_progress") { p in
                progress = p
                if !p.busy {
                    pollTimer?.invalidate()
                    pollTimer = nil
                }
            }
        }
    }
}

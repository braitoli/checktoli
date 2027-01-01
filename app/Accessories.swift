import CoreBluetooth
import IOBluetooth
import SwiftUI

// MARK: Shared Models (matching src/accessories.rs)

struct BtAccessoryList: Decodable {
    let devices: [BtAccessoryItem]
}

struct BtAccessoryItem: Decodable, Identifiable {
    let name, address, kind, minorType, transport: String
    let connected: Bool
    let vendorId, productId, services: String
    let batteryPercent, batteryLeft, batteryRight, batteryCase: Int?
    let rssi: Int?
    var id: String { address.isEmpty ? "\(name)-\(vendorId)-\(productId)" : address }
}

struct ExternalDriveList: Decodable {
    let drives: [ExternalDriveItem]
}

struct DriveVolumeItem: Decodable, Identifiable, Hashable {
    let deviceId, name, mountPoint, filesystem: String
    let writable: Bool
    let totalBytes, freeBytes: UInt64
    var id: String { mountPoint }
}

struct DriveSmartItem: Decodable {
    let status, note: String
    let criticalWarning, spare, spareThreshold, percentUsed: Int?
    let tbRead, tbWritten: Double?
    let powerCycles, powerOnHours, unsafeShutdowns, mediaErrors: UInt64?
    let tempC: Int?
}

struct ExternalDriveItem: Decodable, Identifiable {
    let bsdName, mediaName: String
    let totalBytes: UInt64
    let solidState: Bool
    let partitionScheme, busProtocol, linkSpeedLabel: String
    let linkSpeedMbps: UInt32?
    let linkWarning: String?
    let controllerVidPid, controllerName: String
    let smart: DriveSmartItem
    let volumes: [DriveVolumeItem]
    var id: String { bsdName }
}

struct DriveJobResultItem: Decodable {
    let kind, mountPoint: String
    let readOnly: Bool
    let bytesTested: UInt64
    let writeMbS, readMbS, initialWriteMbS, tailWriteMbS: Double?
    let sustainedDrop, verified: Bool
    let corruptedBlocks, wrappedBlocks, blocksChecked: UInt64
    let cleanedUp: Bool
    let summary, status: String
}

struct DriveJobProgressItem: Decodable {
    let busy: Bool
    let kind, mountPoint, phase: String
    let percent: Double
    let detail: String
    let result: DriveJobResultItem?
    let error: String?
}

// MARK: Bluetooth Live RSSI (IOBluetooth) + BLE GATT 0x180F Battery Fallback

final class AccessoryBluetoothMonitor: NSObject, ObservableObject, CBCentralManagerDelegate, CBPeripheralDelegate {
    @Published var devices: [BtAccessoryItem] = []
    @Published var liveRSSI: [String: Int] = [:]
    @Published var liveConnected: [String: Bool] = [:]
    @Published var dropCounts: [String: Int] = [:]
    @Published var gattBattery: [String: Int] = [:]
    @Published var loading = false

    private var timer: Timer?
    private var central: CBCentralManager?
    private var activePeripherals: [CBPeripheral] = []
    private var previousConnected: [String: Bool] = [:]
    private let batteryServiceUUID = CBUUID(string: "180F")
    private let batteryLevelCharUUID = CBUUID(string: "2A19")

    func start() {
        refresh()
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 2.0, repeats: true) { [weak self] _ in
            self?.pollLiveRSSI()
        }
        pollLiveRSSI()
    }

    func stop() {
        timer?.invalidate()
        timer = nil
        if let central = central {
            for p in activePeripherals { central.cancelPeripheralConnection(p) }
        }
        activePeripherals.removeAll()
    }

    func refresh() {
        loading = true
        Core.call(BtAccessoryList.self, "accessories_bt") { [weak self] list in
            guard let self = self else { return }
            self.devices = list.devices
            self.loading = false
            self.pollLiveRSSI()
            let needsGattFallback = list.devices.contains {
                $0.connected
                    && ($0.kind == "mouse" || $0.kind == "headphones")
                    && $0.batteryPercent == nil
                    && $0.batteryLeft == nil
                    && $0.batteryRight == nil
            }
            if needsGattFallback {
                if self.central == nil {
                    self.central = CBCentralManager(delegate: self, queue: nil, options: [CBCentralManagerOptionShowPowerAlertKey: false])
                } else if self.central?.state == .poweredOn {
                    self.queryGattBattery()
                }
            }
        }
    }

    func pollLiveRSSI() {
        guard let paired = IOBluetoothDevice.pairedDevices() as? [IOBluetoothDevice] else { return }
        var rssiMap = liveRSSI
        var connMap = liveConnected
        var drops = dropCounts

        for dev in paired {
            let addr = Self.normalizeAddress(dev.addressString ?? "")
            let name = dev.name ?? ""
            let connected = dev.isConnected()
            let key = addr.isEmpty ? name.lowercased() : addr

            if let wasConnected = previousConnected[key], wasConnected && !connected {
                drops[key, default: 0] += 1
            }
            previousConnected[key] = connected
            connMap[key] = connected

            if connected {
                let raw = Int(dev.rawRSSI())
                // IOBluetooth returns 127 when RSSI is unavailable.
                if raw != 127 && raw >= -127 && raw <= 20 {
                    rssiMap[key] = raw
                }
            }
        }
        DispatchQueue.main.async {
            self.liveRSSI = rssiMap
            self.liveConnected = connMap
            self.dropCounts = drops
        }
    }

    func rssiFor(_ dev: BtAccessoryItem) -> Int? {
        let key = Self.normalizeAddress(dev.address)
        if !key.isEmpty, let v = liveRSSI[key] { return v }
        if let v = liveRSSI[dev.name.lowercased()] { return v }
        return dev.rssi
    }

    func dropsFor(_ dev: BtAccessoryItem) -> Int {
        let key = Self.normalizeAddress(dev.address)
        return dropCounts[key] ?? dropCounts[dev.name.lowercased()] ?? 0
    }

    func batteryFor(_ dev: BtAccessoryItem) -> Int? {
        if let b = dev.batteryPercent { return b }
        return gattBattery[dev.name.lowercased()]
    }

    static func normalizeAddress(_ addr: String) -> String {
        addr.replacingOccurrences(of: "-", with: ":").lowercased()
    }

    // MARK: CoreBluetooth GATT Battery (0x180F / 0x2A19) Fallback

    private func queryGattBattery() {
        guard let central = central, central.state == .poweredOn else { return }
        let connected = central.retrieveConnectedPeripherals(withServices: [batteryServiceUUID])
        for p in connected {
            if !activePeripherals.contains(where: { $0.identifier == p.identifier }) {
                activePeripherals.append(p)
            }
            p.delegate = self
            if p.state == .connected {
                p.discoverServices([batteryServiceUUID])
            } else {
                central.connect(p, options: nil)
            }
        }
    }

    func centralManagerDidUpdateState(_ central: CBCentralManager) {
        if central.state == .poweredOn {
            queryGattBattery()
        }
    }

    func centralManager(_ central: CBCentralManager, didConnect peripheral: CBPeripheral) {
        peripheral.delegate = self
        peripheral.discoverServices([batteryServiceUUID])
    }

    func peripheral(_ peripheral: CBPeripheral, didDiscoverServices error: Error?) {
        guard error == nil, let services = peripheral.services else { return }
        for svc in services where svc.uuid == batteryServiceUUID {
            peripheral.discoverCharacteristics([batteryLevelCharUUID], for: svc)
        }
    }

    func peripheral(_ peripheral: CBPeripheral, didDiscoverCharacteristicsFor service: CBService, error: Error?) {
        guard error == nil, let chars = service.characteristics else { return }
        for ch in chars where ch.uuid == batteryLevelCharUUID {
            peripheral.readValue(for: ch)
        }
    }

    func peripheral(_ peripheral: CBPeripheral, didUpdateValueFor characteristic: CBCharacteristic, error: Error?) {
        guard error == nil, characteristic.uuid == batteryLevelCharUUID, let data = characteristic.value, let first = data.first else { return }
        let pct = Int(first)
        guard pct <= 100 else { return }
        let name = (peripheral.name ?? "").lowercased()
        guard !name.isEmpty else { return }
        DispatchQueue.main.async {
            self.gattBattery[name] = pct
        }
    }
}

// MARK: Accessories Shell View

enum AccessoryTab: String, CaseIterable, Identifiable {
    case mouse, headphones, drive
    var id: String { rawValue }
    var symbol: String {
        switch self {
        case .mouse: return "computermouse"
        case .headphones: return "headphones"
        case .drive: return "externaldrive"
        }
    }
    var title: String {
        switch self {
        case .mouse: return L("Mouse")
        case .headphones: return L("Headphones & Mic")
        case .drive: return L("External Drive / SSD")
        }
    }
}

struct AccessoriesView: View {
    @EnvironmentObject var model: Model
    @StateObject private var bt = AccessoryBluetoothMonitor()
    @State private var tab: AccessoryTab = .mouse

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                Button { model.screen = model.report.started ? .main : .start } label: {
                    Label(L("Back"), systemImage: "chevron.left")
                }
                Text(L("Check accessories")).font(.title2.bold())
                Spacer()
                LanguagePicker().frame(width: 170)
            }

            Picker(L("Accessory category"), selection: $tab) {
                ForEach(AccessoryTab.allCases) { item in
                    Label(item.title, systemImage: item.symbol).tag(item)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()

            Group {
                switch tab {
                case .mouse: AccessoryMouseView(bt: bt)
                case .headphones: AccessoryHeadphonesView(bt: bt)
                case .drive: AccessoryDriveView()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .padding(20)
        .onAppear { bt.start() }
        .onDisappear { bt.stop() }
    }
}

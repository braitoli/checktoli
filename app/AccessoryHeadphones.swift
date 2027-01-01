import AppKit
import AudioToolbox
import AVFoundation
import CoreAudio
import MediaPlayer
import SwiftUI

// MARK: CoreAudio Device Enumeration (All Output & Input Devices — Built-in & External/BT)

struct CoreAudioDeviceInfo: Identifiable, Hashable {
    let id: AudioDeviceID
    let name: String
    let transport: String
    let isBuiltIn: Bool
    let outputChannels: Int
    let inputChannels: Int
    let sampleRate: Double

    var label: String {
        let rateStr = sampleRate > 0 ? "\(Int((sampleRate / 1000.0).rounded())) kHz" : ""
        return [name, transport, rateStr].filter { !$0.isEmpty }.joined(separator: " · ")
    }
}

enum CoreAudioCatalog {
    static func devices() -> [CoreAudioDeviceInfo] {
        var addr = AudioObjectPropertyAddress(
            mSelector: kAudioHardwarePropertyDevices,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain
        )
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size) == noErr,
              size > 0 else { return [] }
        let count = Int(size) / MemoryLayout<AudioDeviceID>.size
        var ids = [AudioDeviceID](repeating: 0, count: count)
        guard AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &addr, 0, nil, &size, &ids) == noErr else { return [] }

        return ids.compactMap { id in
            let name = readString(id, kAudioObjectPropertyName) ?? ""
            guard !name.isEmpty else { return nil }
            let transportCode = readUInt32(id, kAudioDevicePropertyTransportType) ?? 0
            let outCh = channelCount(id, scope: kAudioDevicePropertyScopeOutput)
            let inCh = channelCount(id, scope: kAudioDevicePropertyScopeInput)
            guard outCh > 0 || inCh > 0 else { return nil }
            let rate = readFloat64(id, kAudioDevicePropertyNominalSampleRate) ?? 0
            return CoreAudioDeviceInfo(
                id: id,
                name: name,
                transport: transportName(transportCode),
                isBuiltIn: transportCode == kAudioDeviceTransportTypeBuiltIn,
                outputChannels: outCh,
                inputChannels: inCh,
                sampleRate: rate
            )
        }
    }

    private static func readString(_ id: AudioObjectID, _ sel: AudioObjectPropertySelector) -> String? {
        var addr = AudioObjectPropertyAddress(mSelector: sel, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        var str: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        guard AudioObjectGetPropertyData(id, &addr, 0, nil, &size, &str) == noErr else { return nil }
        return str?.takeRetainedValue() as String?
    }

    private static func readUInt32(_ id: AudioObjectID, _ sel: AudioObjectPropertySelector) -> UInt32? {
        var addr = AudioObjectPropertyAddress(mSelector: sel, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        var val: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        guard AudioObjectGetPropertyData(id, &addr, 0, nil, &size, &val) == noErr else { return nil }
        return val
    }

    private static func readFloat64(_ id: AudioObjectID, _ sel: AudioObjectPropertySelector) -> Double? {
        var addr = AudioObjectPropertyAddress(mSelector: sel, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        var val: Float64 = 0
        var size = UInt32(MemoryLayout<Float64>.size)
        guard AudioObjectGetPropertyData(id, &addr, 0, nil, &size, &val) == noErr else { return nil }
        return val
    }

    private static func channelCount(_ id: AudioObjectID, scope: AudioObjectPropertyScope) -> Int {
        var addr = AudioObjectPropertyAddress(mSelector: kAudioDevicePropertyStreamConfiguration, mScope: scope, mElement: kAudioObjectPropertyElementMain)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(id, &addr, 0, nil, &size) == noErr, size > 0 else { return 0 }
        let raw = UnsafeMutableRawPointer.allocate(byteCount: Int(size), alignment: MemoryLayout<AudioBufferList>.alignment)
        defer { raw.deallocate() }
        guard AudioObjectGetPropertyData(id, &addr, 0, nil, &size, raw) == noErr else { return 0 }
        let list = UnsafeMutableAudioBufferListPointer(raw.assumingMemoryBound(to: AudioBufferList.self))
        return list.reduce(0) { $0 + Int($1.mNumberChannels) }
    }

    private static func transportName(_ code: UInt32) -> String {
        switch code {
        case kAudioDeviceTransportTypeBluetooth: return "Bluetooth"
        case kAudioDeviceTransportTypeBluetoothLE: return "Bluetooth LE"
        case kAudioDeviceTransportTypeUSB: return "USB"
        case kAudioDeviceTransportTypeBuiltIn: return "Built-in / 3.5 mm"
        case kAudioDeviceTransportTypeHDMI: return "HDMI"
        case kAudioDeviceTransportTypeDisplayPort: return "DisplayPort"
        case kAudioDeviceTransportTypeAirPlay: return "AirPlay"
        case kAudioDeviceTransportTypeThunderbolt: return "Thunderbolt"
        default: return "External"
        }
    }
}

// MARK: AVRCP & Media Key Monitor (MPRemoteCommandCenter + NX_SYSDEFINED)

final class MediaButtonMonitor: ObservableObject {
    @Published var playPauseCount = 0
    @Published var nextCount = 0
    @Published var prevCount = 0
    @Published var volUpCount = 0
    @Published var volDownCount = 0
    @Published var muteCount = 0
    @Published var lastEvent = ""
    @Published var active = false

    private var eventMonitor: Any?
    private var tokens: [(MPRemoteCommand, Any)] = []

    func start() {
        guard !active else { return }
        active = true

        // Register Now Playing info so macOS routes headset AVRCP commands to Checktoli.
        MPNowPlayingInfoCenter.default().nowPlayingInfo = [
            MPMediaItemPropertyTitle: "Checktoli Accessory Test",
            MPNowPlayingInfoPropertyPlaybackRate: 1.0,
        ]
        MPNowPlayingInfoCenter.default().playbackState = .playing

        let center = MPRemoteCommandCenter.shared()
        func bind(_ cmd: MPRemoteCommand, _ action: @escaping () -> Void) {
            cmd.isEnabled = true
            let tok = cmd.addTarget { _ in
                DispatchQueue.main.async { action() }
                return .success
            }
            tokens.append((cmd, tok))
        }
        bind(center.togglePlayPauseCommand) { self.playPauseCount += 1; self.lastEvent = "Play/Pause (AVRCP)" }
        bind(center.playCommand) { self.playPauseCount += 1; self.lastEvent = "Play (AVRCP)" }
        bind(center.pauseCommand) { self.playPauseCount += 1; self.lastEvent = "Pause (AVRCP)" }
        bind(center.nextTrackCommand) { self.nextCount += 1; self.lastEvent = "Next (AVRCP)" }
        bind(center.previousTrackCommand) { self.prevCount += 1; self.lastEvent = "Previous (AVRCP)" }

        // Also capture media/volume keys via NX_SYSDEFINED (subtype 8) while Checktoli is active.
        eventMonitor = NSEvent.addLocalMonitorForEvents(matching: .systemDefined) { [weak self] event in
            guard event.subtype.rawValue == 8 else { return event }
            let data1 = event.data1
            let keyCode = (data1 & 0xFFFF0000) >> 16
            let keyFlags = data1 & 0x0000FFFF
            let isKeyDown = ((keyFlags & 0xFF00) >> 8) == 0xA
            guard isKeyDown else { return event }
            DispatchQueue.main.async {
                switch keyCode {
                case 16: self?.playPauseCount += 1; self?.lastEvent = "Play/Pause"
                case 17, 19: self?.nextCount += 1; self?.lastEvent = "Next"
                case 18, 20: self?.prevCount += 1; self?.lastEvent = "Previous"
                case 0: self?.volUpCount += 1; self?.lastEvent = "Volume +"
                case 1: self?.volDownCount += 1; self?.lastEvent = "Volume -"
                case 7: self?.muteCount += 1; self?.lastEvent = "Mute"
                default: break
                }
            }
            return event
        }
    }

    func stop() {
        guard active else { return }
        active = false
        for (cmd, tok) in tokens {
            cmd.removeTarget(tok)
            cmd.isEnabled = false
        }
        tokens.removeAll()
        MPNowPlayingInfoCenter.default().nowPlayingInfo = nil
        MPNowPlayingInfoCenter.default().playbackState = .stopped
        if let mon = eventMonitor {
            NSEvent.removeMonitor(mon)
            eventMonitor = nil
        }
    }

    func reset() {
        playPauseCount = 0
        nextCount = 0
        prevCount = 0
        volUpCount = 0
        volDownCount = 0
        muteCount = 0
        lastEvent = ""
    }
}

// MARK: Group 2 View — BT/Wired Headphones & Mic Check

struct AccessoryHeadphonesView: View {
    @ObservedObject var bt: AccessoryBluetoothMonitor
    @StateObject private var mic = Recorder()
    @StateObject private var media = MediaButtonMonitor()
    @State private var tone = Tone()
    @State private var outputs: [CoreAudioDeviceInfo] = []
    @State private var inputs: [CoreAudioDeviceInfo] = []
    @State private var selectedOutput: AudioDeviceID = 0
    @State private var selectedInput: AudioDeviceID = 0
    @State private var micActive = false
    @State private var micNote = ""

    private var audioBTDevices: [BtAccessoryItem] {
        bt.devices.filter { $0.kind == "headphones" }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                // Bluetooth Audio Telemetry (Battery % & RSSI)
                Card {
                    HStack {
                        Label(L("Bluetooth headphones & earbuds (battery & signal)"), systemImage: "airpodsmax").font(.headline)
                        Spacer()
                        Button {
                            bt.refresh()
                            reloadAudioDevices()
                        } label: { Label(L("Refresh"), systemImage: "arrow.clockwise") }.disabled(bt.loading)
                    }
                    if audioBTDevices.isEmpty {
                        Text(L("No Bluetooth headphones detected. Wired USB or 3.5 mm headsets can still be selected below."))
                            .font(.callout).foregroundColor(.secondary)
                    } else {
                        ForEach(audioBTDevices) { dev in
                            HStack(spacing: 12) {
                                Image(systemName: dev.connected ? "checkmark.circle.fill" : "circle.dashed")
                                    .foregroundColor(dev.connected ? .green : .secondary)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(dev.name).fontWeight(.medium)
                                    Text(dev.minorType.isEmpty ? dev.transport : "\(dev.minorType) · \(dev.transport)")
                                        .font(.caption).foregroundColor(.secondary)
                                }
                                Spacer()
                                batteryBadges(dev)
                                if let rssi = bt.rssiFor(dev) {
                                    Label(L("{0} dBm", rssi), systemImage: "antenna.radiowaves.left.and.right")
                                        .foregroundColor(rssi < -80 ? .orange : .secondary)
                                        .font(.callout.monospacedDigit())
                                }
                                let drops = bt.dropsFor(dev)
                                if drops > 0 {
                                    Text(L("Drops: {0}", drops)).font(.caption.bold()).foregroundColor(.red)
                                }
                            }
                            .padding(.vertical, 4)
                        }
                    }
                }

                // Output Device Picker + Stereo L/R & 80 Hz -> 12 kHz Sweep
                Card {
                    Label(L("Stereo speakers & frequency sweep"), systemImage: "speaker.wave.3.fill").font(.headline)
                    if outputs.isEmpty {
                        Text(L("No audio output devices found.")).foregroundColor(.secondary)
                    } else {
                        Picker(L("Output device"), selection: $selectedOutput) {
                            ForEach(outputs) { d in
                                Text(d.label).tag(d.id)
                            }
                        }
                        .onChange(of: selectedOutput) { id in
                            tone.setOutputDevice(id == 0 ? nil : id)
                        }
                        Text(L("Play each channel at moderate volume to check L/R balance, driver rattle, or dropouts."))
                            .font(.callout).foregroundColor(.secondary)
                        HStack(spacing: 10) {
                            Button(L("Left speaker")) { playTone(pan: -1, from: 440, to: 440, seconds: 1.4) }
                            Button(L("Right speaker")) { playTone(pan: 1, from: 440, to: 440, seconds: 1.4) }
                            Button(L("Both")) { playTone(pan: 0, from: 440, to: 440, seconds: 1.4) }
                            Button(L("Sweep {0}", "80 Hz → 12 kHz")) { playTone(pan: 0, from: 80, to: 12000, seconds: 8) }
                            Button(L("Stop")) { tone.stop() }
                        }
                    }
                }

                // Input Device Picker + 3s Mic Loopback + A2DP -> HFP Notice
                Card {
                    Label(L("Headset microphone loopback"), systemImage: "mic.fill").font(.headline)
                    HStack(alignment: .top, spacing: 8) {
                        Image(systemName: "info.circle.fill").foregroundColor(.blue)
                        Text(L("Note: Opening a Bluetooth microphone switches macOS from A2DP (stereo) to HFP/SCO (mono 8/16 kHz). Lower playback quality during mic testing is normal macOS Bluetooth behavior, not a faulty driver."))
                            .font(.callout).foregroundColor(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(10)
                    .background(Color.blue.opacity(0.08))
                    .cornerRadius(8)

                    if inputs.isEmpty {
                        Text(L("No audio input devices found.")).foregroundColor(.secondary)
                    } else {
                        Picker(L("Input device"), selection: $selectedInput) {
                            ForEach(inputs) { d in
                                Text(d.label).tag(d.id)
                            }
                        }
                        .onChange(of: selectedInput) { _ in
                            if micActive { restartMic() }
                        }

                        HStack(spacing: 12) {
                            if micActive {
                                Button(L("Stop microphone")) {
                                    mic.stop()
                                    micActive = false
                                }
                                Button(L("Record 3 seconds, then listen")) {
                                    mic.record { micNote = K("Recorded and played back") }
                                }
                            } else {
                                Button(L("Start microphone test")) {
                                    micActive = true
                                    restartMic()
                                }
                            }
                            if micActive {
                                ProgressView(value: Double(min(mic.level * 2, 1))).frame(width: 220)
                            }
                        }
                        if micActive {
                            Text(R(mic.state) + (micNote.isEmpty ? "" : " · " + R(micNote)))
                                .font(.callout).foregroundColor(.secondary)
                        }
                    }
                }

                // AVRCP Media & Volume Button Check
                Card {
                    HStack {
                        Label(L("Media & volume buttons (AVRCP)"), systemImage: "playpause.fill").font(.headline)
                        Spacer()
                        Button(L("Reset counters")) { media.reset() }
                    }
                    Text(L("Press Play/Pause, Next, Previous, or Volume buttons on your headphones while this window is active."))
                        .font(.callout).foregroundColor(.secondary)
                    HStack(spacing: 10) {
                        mediaTile(L("Play / Pause"), "playpause", media.playPauseCount)
                        mediaTile(L("Previous"), "backward.end", media.prevCount)
                        mediaTile(L("Next"), "forward.end", media.nextCount)
                        mediaTile(L("Volume +"), "speaker.plus", media.volUpCount)
                        mediaTile(L("Volume -"), "speaker.minus", media.volDownCount)
                        mediaTile(L("Mute"), "speaker.slash", media.muteCount)
                    }
                    if !media.lastEvent.isEmpty {
                        Text(L("Last event: {0}", media.lastEvent)).font(.caption).foregroundColor(.secondary)
                    }
                }
            }
            .padding(.bottom, 12)
        }
        .onAppear {
            reloadAudioDevices()
            media.start()
        }
        .onDisappear {
            tone.stop()
            mic.stop()
            micActive = false
            media.stop()
        }
    }

    private func reloadAudioDevices() {
        let all = CoreAudioCatalog.devices()
        outputs = all.filter { $0.outputChannels > 0 }
        inputs = all.filter { $0.inputChannels > 0 }
        if !outputs.contains(where: { $0.id == selectedOutput }) {
            // Prefer external / Bluetooth output device by default in Accessory mode.
            selectedOutput = outputs.first(where: { !$0.isBuiltIn })?.id ?? outputs.first?.id ?? 0
        }
        if !inputs.contains(where: { $0.id == selectedInput }) {
            selectedInput = inputs.first(where: { !$0.isBuiltIn })?.id ?? inputs.first?.id ?? 0
        }
        tone.setOutputDevice(selectedOutput == 0 ? nil : selectedOutput)
    }

    private func playTone(pan: Float, from: Double, to: Double, seconds: Double) {
        tone.setOutputDevice(selectedOutput == 0 ? nil : selectedOutput)
        tone.play(pan: pan, from: from, to: to, seconds: seconds)
    }

    private func restartMic() {
        micNote = ""
        mic.start(
            inputDevice: selectedInput == 0 ? nil : selectedInput,
            outputDevice: selectedOutput == 0 ? nil : selectedOutput
        )
    }

    @ViewBuilder
    private func batteryBadges(_ dev: BtAccessoryItem) -> some View {
        let parts: [String] = [
            dev.batteryLeft.map { "L \($0)%" },
            dev.batteryRight.map { "R \($0)%" },
            dev.batteryCase.map { "Case \($0)%" },
        ].compactMap { $0 }
        if !parts.isEmpty {
            Label(parts.joined(separator: " · "), systemImage: "battery.100")
                .font(.callout.monospacedDigit()).foregroundColor(.green)
        } else if let pct = bt.batteryFor(dev) {
            Label("\(pct)%", systemImage: pct <= 20 ? "battery.25" : "battery.100")
                .font(.callout.monospacedDigit())
                .foregroundColor(pct <= 20 ? .orange : .green)
        } else {
            Text(L("Battery: N/A")).font(.caption).foregroundColor(.secondary)
        }
    }

    private func mediaTile(_ title: String, _ symbol: String, _ count: Int) -> some View {
        VStack(spacing: 4) {
            Image(systemName: symbol).font(.title3)
                .foregroundColor(count > 0 ? .green : .secondary)
            Text(title).font(.caption).lineLimit(1)
            Text("\(count)").font(.callout.bold().monospacedDigit())
                .foregroundColor(count > 0 ? .primary : .secondary)
        }
        .padding(8)
        .frame(maxWidth: .infinity)
        .background(count > 0 ? Color.green.opacity(0.12) : Color.primary.opacity(0.04))
        .cornerRadius(8)
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(count > 0 ? Color.green.opacity(0.4) : Color.primary.opacity(0.08)))
    }
}

import AVFoundation
import AudioToolbox
import CoreAudio
import AppKit
import LocalAuthentication
import SwiftUI

/// Cửa sổ thử bằng tay. Đạt / Cảnh báo / Lỗi ghi thẳng vào báo cáo.
struct TestSheet: View {
    static let tests = ["keyboard", "trackpad", "forceclick", "screen", "speakers", "mic", "camera", "touchid"]

    @EnvironmentObject var model: Model
    let item: Item
    @State private var result = ""
    /// Bàn phím: chỉ cho chấm Đạt khi mọi phím đã sáng.
    @State private var canPass = true

    var body: some View {
        VStack(spacing: 14) {
            Text(item.title).font(.title2.bold())
            Text(item.hint).foregroundColor(.secondary)
                .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
            content.frame(maxWidth: .infinity, maxHeight: .infinity)
            Text(R(result)).font(.callout.monospacedDigit()).frame(minHeight: 18)
            HStack {
                Button(L("Close")) { model.test = nil }.keyboardShortcut(.cancelAction)
                Spacer()
                if !item.critical && item.id != "erase" { Button(L("Not on this Mac")) { done("na") } }
                Button { done("fail") } label: { Label(L("Fail"), systemImage: "xmark.octagon.fill") }
                Button { done("warn") } label: { Label(L("Warning"), systemImage: "exclamationmark.triangle.fill") }
                Button { done("pass") } label: { Label(L("Pass"), systemImage: "checkmark.circle.fill") }.disabled(!canPass)
            }
        }
        .padding(20)
        .frame(width: 860, height: 540)
    }

    private func done(_ status: String) {
        model.mark(item.id, status, result.isEmpty ? nil : result)
        model.test = nil
    }

    @ViewBuilder private var content: some View {
        switch item.id {
        case "keyboard": KeyboardTest(result: $result, canPass: $canPass, caps: model.report.caps)
        case "trackpad": PadTest(result: $result, force: false)
        case "forceclick": PadTest(result: $result, force: true)
        case "screen": ScreenTest(result: $result)
        case "speakers": SpeakerTest(canPass: $canPass)
        case "mic": MicTest(result: $result, canPass: $canPass)
        case "camera": CameraTest()
        case "touchid": TouchTest(result: $result)
        default: PortTest(id: item.id, result: $result) { model.mark(item.id, "pass", $0); model.test = nil }
        }
    }
}

// MARK: Bàn phím

private struct Key: Identifiable {
    let label: String
    let code: UInt16
    var width: CGFloat = 1
    var id: UInt16 { code }
}

struct KeyboardTest: View {
    @Binding var result: String
    @Binding var canPass: Bool
    let caps: Caps?
    @State private var seen: Set<UInt16> = []
    @State private var absent: Set<UInt16> = []
    @State private var monitor: Any?

    private var rows: [[Key]] {
        func k(_ l: String, _ c: UInt16, _ w: CGFloat = 1) -> Key { Key(label: l, code: c, width: w) }
        var top = [k("esc", 53, 1.6), k("F1", 122), k("F2", 120), k("F3", 99), k("F4", 118), k("F5", 96), k("F6", 97),
                   k("F7", 98), k("F8", 100), k("F9", 101), k("F10", 109), k("F11", 103), k("F12", 111)]
        if caps?.touchbar == true {
            // Touch Bar thay hàng F; đời 2016-2018 không có cả phím esc thật.
            let noEsc = ["MacBookPro13,", "MacBookPro14,", "MacBookPro15,"].contains { caps?.model_id.hasPrefix($0) == true }
            top = noEsc ? [] : [top[0]]
        }
        return [top,
            [k("`", 50), k("1", 18), k("2", 19), k("3", 20), k("4", 21), k("5", 23), k("6", 22), k("7", 26), k("8", 28), k("9", 25), k("0", 29), k("-", 27), k("=", 24), k("delete", 51, 1.6)],
            [k("tab", 48, 1.6), k("Q", 12), k("W", 13), k("E", 14), k("R", 15), k("T", 17), k("Y", 16), k("U", 32), k("I", 34), k("O", 31), k("P", 35), k("[", 33), k("]", 30), k("\\", 42)],
            [k("caps", 57, 1.9), k("A", 0), k("S", 1), k("D", 2), k("F", 3), k("G", 5), k("H", 4), k("J", 38), k("K", 40), k("L", 37), k(";", 41), k("'", 39), k("return", 36, 1.9)],
            [k("shift", 56, 2.4), k("Z", 6), k("X", 7), k("C", 8), k("V", 9), k("B", 11), k("N", 45), k("M", 46), k(",", 43), k(".", 47), k("/", 44), k("shift ", 60, 2.4)],
            [k("fn", 63), k("control", 59), k("option", 58), k("command", 55, 1.3), k("space", 49, 5.5), k("command", 54, 1.3), k("option", 61), k("←", 123), k("↑", 126), k("↓", 125), k("→", 124)]]
    }

    var body: some View {
        VStack(spacing: 5) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                HStack(spacing: 5) {
                    ForEach(row) { key in
                        Text(key.label)
                            .font(.system(size: 11))
                            .frame(width: 48 * key.width, height: 36)
                            .background(seen.contains(key.code) ? Color.green.opacity(0.75) : Color.primary.opacity(absent.contains(key.code) ? 0.02 : 0.1))
                            .opacity(absent.contains(key.code) ? 0.35 : 1)
                            .cornerRadius(6)
                            .onTapGesture {
                                if absent.remove(key.code) == nil { absent.insert(key.code) }
                                update()
                            }
                    }
                }
            }
            Text(L("F row: hold fn while pressing. Keys this Mac lacks (ISO/JIS layouts differ): click the key to skip it."))
                .font(.caption).foregroundColor(.secondary).padding(.top, 6)
        }
        .onAppear {
            canPass = false
            update()
            monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { e in
                seen.insert(e.keyCode)
                update()
                // Nuốt phím để ⌘Q, ⌘W không đóng app khi đang thử.
                return e.type == .keyDown ? nil : e
            }
        }
        .onDisappear { monitor.map(NSEvent.removeMonitor) }
    }

    private func update() {
        let keys = rows.flatMap { $0 }.filter { !absent.contains($0.code) }
        let missing = keys.filter { !seen.contains($0.code) }
        canPass = missing.isEmpty
        result = K("{0}/{1} keys", keys.count - missing.count, keys.count)
            + (absent.isEmpty ? "" : K(", skipped {0}", absent.count))
            + (missing.isEmpty ? "" : K(", not pressed: {0}", missing.prefix(8).map(\.label).joined(separator: " ")))
    }
}

// MARK: Bàn di chuột và Force Click

private final class PadView: NSView {
    static let cols = 16, rows = 7
    var force = false
    var report: (String) -> Void = { _ in }
    private var cells: Set<Int> = []
    private var clicks = 0, rights = 0, scrolls = 0, zooms = 0, forces = 0
    private var pressed = false

    override func updateTrackingAreas() {
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: bounds, options: [.mouseMoved, .activeInKeyWindow], owner: self))
    }

    override func draw(_ dirty: NSRect) {
        let w = bounds.width / CGFloat(Self.cols), h = bounds.height / CGFloat(Self.rows)
        for n in 0..<(Self.cols * Self.rows) {
            let r = NSRect(x: CGFloat(n % Self.cols) * w, y: CGFloat(n / Self.cols) * h, width: w, height: h).insetBy(dx: 2, dy: 2)
            (force || !cells.contains(n) ? NSColor.quaternaryLabelColor : NSColor.systemGreen).setFill()
            NSBezierPath(roundedRect: r, xRadius: 5, yRadius: 5).fill()
        }
    }

    private func touch(_ e: NSEvent) {
        let p = convert(e.locationInWindow, from: nil)
        guard bounds.contains(p) else { return }
        cells.insert(Int(p.y / bounds.height * CGFloat(Self.rows)) * Self.cols + Int(p.x / bounds.width * CGFloat(Self.cols)))
        needsDisplay = true
        send()
    }

    private func send() {
        if force {
            report(forces == 0 ? K("No force click detected yet") : K("Force click detected ({0})", forces))
        } else {
            report(K("{0}/{1} cells · clicks {2} · right-clicks {3} · scroll: {4} · zoom: {5}", cells.count, Self.cols * Self.rows, clicks, rights, scrolls > 0 ? K("yes") : K("not yet"), zooms > 0 ? K("yes") : K("not yet")))
        }
    }

    override func mouseMoved(with e: NSEvent) { touch(e) }
    override func mouseDragged(with e: NSEvent) { touch(e) }
    override func mouseDown(with e: NSEvent) { clicks += 1; touch(e) }
    override func rightMouseDown(with e: NSEvent) { rights += 1; send() }
    override func scrollWheel(with e: NSEvent) { scrolls += 1; send() }
    override func magnify(with e: NSEvent) { zooms += 1; send() }
    override func pressureChange(with e: NSEvent) {
        if e.stage >= 2 && !pressed { forces += 1; send() }
        pressed = e.stage >= 2
    }
}

struct PadTest: NSViewRepresentable {
    @Binding var result: String
    let force: Bool
    func makeNSView(context: Context) -> NSView {
        let v = PadView()
        v.force = force
        v.report = { result = $0 }
        return v
    }
    func updateNSView(_ view: NSView, context: Context) {}
}

// MARK: Màn hình

private final class ColorWindow: NSWindow {
    static let colors: [NSColor] = [.black, .white, .red, .green, .blue, .gray]
    private var at = 0
    var finished: (Bool) -> Void = { _ in }
    override var canBecomeKey: Bool { true }

    func begin() {
        at = 0
        backgroundColor = Self.colors[0]
        level = .screenSaver
        makeKeyAndOrderFront(nil)
    }
    override func mouseDown(with event: NSEvent) {
        at += 1
        if at < Self.colors.count { backgroundColor = Self.colors[at] } else { orderOut(nil); finished(true) }
    }
    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 || event.keyCode == 12 { orderOut(nil); finished(false) }
    }
}

struct ScreenTest: View {
    @Binding var result: String
    @State private var window: ColorWindow?
    var body: some View {
        VStack(spacing: 14) {
            Text(L("Clean the screen, set full brightness, turn off the lights. Click to change color: black (light bleed), white (dead pixels, yellowing), red, green, blue, gray (streaks). Press Esc to exit."))
                .multilineTextAlignment(.center)
            Button(L("View full screen")) {
                guard let screen = NSApp.keyWindow?.screen ?? NSScreen.main else { return }
                let w = ColorWindow(contentRect: screen.frame, styleMask: .borderless, backing: .buffered, defer: false)
                w.isReleasedWhenClosed = false
                w.finished = { result = $0 ? K("Viewed all 6 colors") : K("Exited early") }
                w.setFrame(screen.frame, display: true)
                window = w
                w.begin()
            }
            .buttonStyle(BigButton())
        }
        .onDisappear { window?.orderOut(nil) }
    }
}

// MARK: Loa và micro

final class Tone {
    private let engine = AVAudioEngine()
    private let player = AVAudioPlayerNode()

    func setOutputDevice(_ deviceID: AudioDeviceID?) {
        engine.stop()
        guard let deviceID = deviceID, let unit = engine.outputNode.audioUnit else { return }
        var id = deviceID
        AudioUnitSetProperty(unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &id, UInt32(MemoryLayout<AudioDeviceID>.size))
    }

    func play(pan: Float, from: Double, to: Double, seconds: Double) {
        let rate = 44100.0
        guard let format = AVAudioFormat(standardFormatWithSampleRate: rate, channels: 2),
              let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(rate * seconds)),
              let data = buffer.floatChannelData else { return }
        buffer.frameLength = buffer.frameCapacity
        var phase = 0.0
        for n in 0..<Int(buffer.frameLength) {
            let f = from * pow(to / from, Double(n) / Double(buffer.frameLength))
            phase += 2 * .pi * f / rate
            let s = Float(sin(phase) * 0.45)
            data[0][n] = pan > 0 ? 0 : s
            data[1][n] = pan < 0 ? 0 : s
        }
        if player.engine == nil {
            engine.attach(player)
            engine.connect(player, to: engine.mainMixerNode, format: format)
        }
        guard (try? engine.start()) != nil else { return }
        player.stop()
        player.scheduleBuffer(buffer)
        player.play()
    }
    func stop() { player.stop(); engine.stop() }
}

/// Thiết bị âm thanh đang dùng: thử trên tai nghe hay loa ngoài thì không nói gì về máy.
private func audioDevice(input: Bool) -> (name: String, builtIn: Bool) {
    func read<T>(_ object: AudioObjectID, _ selector: AudioObjectPropertySelector, _ value: inout T) -> Bool {
        var address = AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal, mElement: 0)
        var size = UInt32(MemoryLayout<T>.size)
        return withUnsafeMutablePointer(to: &value) { AudioObjectGetPropertyData(object, &address, 0, nil, &size, $0) == noErr }
    }
    var device = AudioObjectID(0)
    let which = input ? kAudioHardwarePropertyDefaultInputDevice : kAudioHardwarePropertyDefaultOutputDevice
    guard read(AudioObjectID(kAudioObjectSystemObject), which, &device), device != 0 else { return (L("no device"), false) }
    var name: Unmanaged<CFString>?
    var transport = UInt32(0)
    _ = read(device, kAudioObjectPropertyName, &name)
    _ = read(device, kAudioDevicePropertyTransportType, &transport)
    let text = name?.takeRetainedValue() as String? ?? L("unknown name")
    // Tai nghe cắm giắc vẫn là thiết bị trong máy: nhận ra qua nguồn dữ liệu, không qua tên (tên được dịch).
    var source = UInt32(0)
    var address = AudioObjectPropertyAddress(mSelector: kAudioDevicePropertyDataSource,
        mScope: input ? kAudioDevicePropertyScopeInput : kAudioDevicePropertyScopeOutput, mElement: 0)
    var size = UInt32(MemoryLayout<UInt32>.size)
    _ = AudioObjectGetPropertyData(device, &address, 0, nil, &size, &source)
    let external: [UInt32] = [0x6864_706e, 0x656d_6963] // "hdpn", "emic"
    return (text, transport == kAudioDeviceTransportTypeBuiltIn && !external.contains(source))
}

private struct DeviceLine: View {
    let device: (name: String, builtIn: Bool)
    var body: some View {
        Label(L("In use: {0}", device.name) + (device.builtIn ? "" : " " + L("This is not the built-in device: unplug headphones, pick the built-in one in Settings > Sound, then reopen.")),
              systemImage: device.builtIn ? "checkmark.circle" : "exclamationmark.triangle.fill")
            .foregroundColor(device.builtIn ? .secondary : .orange)
            .multilineTextAlignment(.center)
    }
}

struct SpeakerTest: View {
    @Binding var canPass: Bool
    @State private var tone = Tone()
    @State private var device = audioDevice(input: false)
    var body: some View {
        VStack(spacing: 14) {
            DeviceLine(device: device)
            Text(L("Set volume to about 70%. Listen to each side: no buzzing, no dropouts."))
            HStack {
                Button(L("Left speaker")) { tone.play(pan: -1, from: 440, to: 440, seconds: 1.2) }
                Button(L("Right speaker")) { tone.play(pan: 1, from: 440, to: 440, seconds: 1.2) }
                Button(L("Both")) { tone.play(pan: 0, from: 440, to: 440, seconds: 1.2) }
                Button(L("Sweep {0}", "80 Hz → 12 kHz")) { tone.play(pan: 0, from: 80, to: 12000, seconds: 8) }
            }
            .controlSize(.large)
        }
        .onAppear { device = audioDevice(input: false); canPass = device.builtIn }
        .onDisappear { tone.stop() }
    }
}

/// In-memory microphone loopback recorder; nothing is written to disk.
final class Recorder: ObservableObject {
    @Published var level: Float = 0
    @Published var state = K("Opening the microphone…")
    private var engine = AVAudioEngine()
    private var player = AVAudioPlayerNode()
    private var buffers: [AVAudioPCMBuffer] = []
    private var recording = false
    private var inputDeviceID: AudioDeviceID?
    private var outputDeviceID: AudioDeviceID?

    func start(inputDevice: AudioDeviceID? = nil, outputDevice: AudioDeviceID? = nil) {
        stop()
        inputDeviceID = inputDevice
        outputDeviceID = outputDevice
        state = K("Opening the microphone…")
        AVCaptureDevice.requestAccess(for: .audio) { ok in
            DispatchQueue.main.async { ok ? self.open() : (self.state = K("Microphone access not granted.")) }
        }
    }
    private func open() {
        engine = AVAudioEngine()
        player = AVAudioPlayerNode()
        if let outID = outputDeviceID, let outUnit = engine.outputNode.audioUnit {
            var id = outID
            AudioUnitSetProperty(outUnit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &id, UInt32(MemoryLayout<AudioDeviceID>.size))
        }
        let input = engine.inputNode
        if let inID = inputDeviceID, let inUnit = input.audioUnit {
            var id = inID
            AudioUnitSetProperty(inUnit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &id, UInt32(MemoryLayout<AudioDeviceID>.size))
        }
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0 else { state = K("Could not open the microphone."); return }
        engine.attach(player)
        engine.connect(player, to: engine.mainMixerNode, format: format)
        input.installTap(onBus: 0, bufferSize: 2048, format: format) { [weak self] b, _ in
            guard let data = b.floatChannelData else { return }
            let peak = (0..<Int(b.frameLength)).reduce(Float(0)) { max($0, abs(data[0][$1])) }
            DispatchQueue.main.async {
                self?.level = peak
                if self?.recording == true { self?.buffers.append(b) }
            }
        }
        state = (try? engine.start()) == nil ? K("Could not open the microphone.") : K("Speak: the bar should move.")
    }
    func record(done: @escaping () -> Void) {
        guard engine.isRunning else { return }
        buffers = []
        recording = true
        state = K("Recording 3 seconds…")
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) {
            self.recording = false
            self.player.stop()
            self.buffers.forEach { self.player.scheduleBuffer($0) }
            self.player.play()
            self.state = K("Playing back.")
            done()
        }
    }
    func stop() {
        recording = false
        level = 0
        guard engine.isRunning else { return }
        engine.inputNode.removeTap(onBus: 0)
        player.stop()
        engine.stop()
    }
}

struct MicTest: View {
    @Binding var result: String
    @Binding var canPass: Bool
    @StateObject private var mic = Recorder()
    @State private var device = audioDevice(input: true)
    var body: some View {
        VStack(spacing: 14) {
            DeviceLine(device: device)
            Text(R(mic.state))
            ProgressView(value: Double(min(mic.level * 2, 1))).frame(width: 360)
            Button(L("Record 3 seconds, then listen")) { mic.record { result = K("Recorded and played back") } }.controlSize(.large)
        }
        .onAppear { device = audioDevice(input: true); canPass = device.builtIn; mic.start() }
        .onDisappear { mic.stop() }
    }
}

// MARK: Camera

private final class CameraView: NSView {
    private let session = AVCaptureSession()
    private let label = NSTextField(labelWithString: L("Opening the camera…"))
    private var preview: CALayer?

    /// Khung nhìn có thể chưa có kích thước lúc camera mở xong.
    override func layout() {
        super.layout()
        preview?.frame = previewFrame
    }

    /// Chừa dòng chữ ở đáy, để hình không che tên camera và hướng dẫn.
    private var previewFrame: NSRect { NSRect(x: 0, y: 28, width: bounds.width, height: max(bounds.height - 28, 0)) }

    override func viewDidMoveToWindow() {
        guard window != nil else { session.stopRunning(); return }
        wantsLayer = true
        label.frame = NSRect(x: 0, y: 0, width: 600, height: 20)
        addSubview(label)
        AVCaptureDevice.requestAccess(for: .video) { ok in
            DispatchQueue.main.async { self.open(ok) }
        }
    }
    private func open(_ ok: Bool) {
        // Chỉ lấy camera trong máy, không lấy webcam ngoài hay iPhone.
        let builtIn = AVCaptureDevice.DiscoverySession(deviceTypes: [.builtInWideAngleCamera], mediaType: .video, position: .unspecified).devices.first {
            if #available(macOS 13.0, *) { return !$0.isContinuityCamera }
            return true
        }
        guard ok, let device = builtIn, let input = try? AVCaptureDeviceInput(device: device), session.canAddInput(input) else {
            label.stringValue = ok ? L("No built-in camera found.") : L("Camera access not granted.")
            return
        }
        session.addInput(input)
        let preview = AVCaptureVideoPreviewLayer(session: session)
        preview.frame = previewFrame
        self.preview = preview
        preview.videoGravity = .resizeAspect
        layer?.addSublayer(preview)
        needsLayout = true
        label.stringValue = L("{0}: the picture must be clear, with no stripes or spots; the green light beside the camera is on.", device.localizedName)
        DispatchQueue.global().async { self.session.startRunning() }
    }
}

struct CameraTest: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { CameraView() }
    func updateNSView(_ view: NSView, context: Context) {}
}

// MARK: Touch ID

struct TouchTest: View {
    @Binding var result: String
    var body: some View {
        VStack(spacing: 14) {
            Image(systemName: "touchid").font(.system(size: 52)).foregroundColor(.pink)
            Button(L("Test Touch ID")) {
                let context = LAContext()
                var error: NSError?
                guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error) else {
                    result = K("Cannot test: {0}", error?.localizedDescription ?? K("unknown"))
                    return
                }
                context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: L("check the Touch ID sensor")) { ok, _ in
                    DispatchQueue.main.async { result = ok ? K("Touch ID read the fingerprint") : K("Not recognized, or cancelled") }
                }
            }
            .controlSize(.large)
        }
    }
}

// MARK: Cổng: chụp trước, chờ thiết bị mới xuất hiện

struct PortTest: View {
    static var used: [String: String] = [:]
    let id: String
    @Binding var result: String
    let passed: (String) -> Void
    @State private var status = K("Unplug anything from this port. Recording the current state…")
    @State private var alive = true

    private var hint: String {
        switch id {
        case "port_eth": return L("an Ethernet cable to a router")
        case "port_hdmi": return L("an HDMI cable to a display")
        case "port_jack": return L("3.5 mm headphones")
        case "port_magsafe": return L("the MagSafe charger (unplug other chargers first)")
        case "port_sd": return L("an SD card")
        default: return L("a USB device, drive or display into this port")
        }
    }
    private var wanted: [String] {
        switch id {
        case "port_eth": return ["network"]
        case "port_hdmi": return ["display"]
        case "port_jack": return ["audio"]
        case "port_magsafe": return ["power"]
        case "port_sd": return ["usb", "card"]
        default: return ["usb", "thunderbolt", "display"]
        }
    }

    private func name(_ d: PortDevice) -> String {
        let a = d.args + ["", ""]
        switch d.kind {
        case "usb": return K("USB (port {0}): {1}", a[0], a[1].isEmpty ? K("USB device") : a[1])
        case "thunderbolt": return K("Thunderbolt port {0}", a[0])
        case "display": return K("External display: {0}", a[0])
        case "audio": return K("Built-in audio: {0}", a[0])
        case "audio_external": return K("External audio: {0}", a[0])
        case "network": return K("Network connected: {0}", a[0])
        default: return K("Power connected")
        }
    }

    var body: some View {
        VStack(spacing: 14) {
            Image(systemName: "cable.connector").font(.system(size: 40)).foregroundColor(.accentColor)
            Text(R(status)).multilineTextAlignment(.center)
        }
        .onAppear {
            Core.call([PortDevice].self, "ports") { base in
                status = K("Now plug in {0}. Waiting…", hint)
                tick(base.map(name))
            }
        }
        .onDisappear { alive = false }
    }

    private func tick(_ base: [String]) {
        guard alive else { return }
        Core.call([PortDevice].self, "ports") { now in
            guard alive else { return }
            // Only count devices of the kind this port takes.
            let added = now.filter { wanted.contains($0.kind) && !base.contains(name($0)) }
            if added.isEmpty {
                DispatchQueue.main.asyncAfter(deadline: .now() + 1) { tick(base) }
                return
            }
            let key = added.first { $0.kind == "usb" || $0.kind == "thunderbolt" }.map(name)
            result = K("Detected: {0}", added.map(name).joined(separator: "; "))
            if let key = key, PortTest.used.contains(where: { $0.value == key && $0.key != id }) {
                status = result + "\n" + K("Same port as another test: check where you plugged in.")
                return
            }
            if let key = key { PortTest.used[id] = key }
            passed(result)
        }
    }
}

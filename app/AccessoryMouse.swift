import AppKit
import IOKit.hid
import SwiftUI

// MARK: High-Resolution Monotonic Clock Helper

private enum MonotonicClock {
    private static let info: mach_timebase_info_data_t = {
        var t = mach_timebase_info_data_t()
        mach_timebase_info(&t)
        return t
    }()

    static func nowMs() -> Double {
        let ticks = mach_absolute_time()
        let nanos = Double(ticks) * Double(info.numer) / Double(max(info.denom, 1))
        return nanos / 1_000_000.0
    }
}

// MARK: Mouse Diagnostics State + IOHIDManager Polling Rate Monitor

struct MouseButtonStats: Identifiable {
    let id: Int
    var name: String
    var pressed = false
    var pressCount = 0
    var chatterCount = 0
    var lastReleaseMs: Double?
    var lastIntervalMs: Double?
    var shortestIntervalMs: Double?
}

final class MouseDiagnosticsModel: ObservableObject {
    @Published var buttons: [MouseButtonStats] = [
        MouseButtonStats(id: 0, name: "Left"),
        MouseButtonStats(id: 1, name: "Right"),
        MouseButtonStats(id: 2, name: "Middle"),
        MouseButtonStats(id: 3, name: "Back"),
        MouseButtonStats(id: 4, name: "Forward"),
    ]
    @Published var chatterThresholdMs: Double = 65.0
    @Published var liveHz: Int = 0
    @Published var peakHz: Int = 0
    @Published var pollingSource: String = "events"
    @Published var coverageCells: Int = 0
    @Published var totalCells: Int = 16 * 7
    @Published var deltaSamples: Int = 0
    @Published var stutterCount: Int = 0
    @Published var scrollUpTicks: Int = 0
    @Published var scrollDownTicks: Int = 0
    @Published var scrollReverseCount: Int = 0
    @Published var scrollStream: [String] = []

    private var hidManager: IOHIDManager?
    private var hidTimestampsMs: [Double] = []
    private var eventTimestampsMs: [Double] = []
    private var lastMotionMs: Double?
    private var activeScrollDir: Int = 0
    private var scrollStreak: Int = 0
    private var lastScrollMs: Double = 0
    private var decayTimer: Timer?

    func startHID() {
        stopHID()
        let manager = IOHIDManagerCreate(kCFAllocatorDefault, IOOptionBits(kIOHIDOptionsTypeNone))
        let match: [String: Any] = [
            kIOHIDDeviceUsagePageKey as String: kHIDPage_GenericDesktop,
            kIOHIDDeviceUsageKey as String: kHIDUsage_GD_Mouse,
        ]
        IOHIDManagerSetDeviceMatching(manager, match as CFDictionary)
        let ctx = Unmanaged.passUnretained(self).toOpaque()
        IOHIDManagerRegisterInputValueCallback(manager, { ctx, _, _, value in
            guard let ctx = ctx else { return }
            let elem = IOHIDValueGetElement(value)
            let page = IOHIDElementGetUsagePage(elem)
            let usage = IOHIDElementGetUsage(elem)
            // Only count X/Y axis motion reports (usage 0x30 / 0x31 on Generic Desktop) for polling rate.
            guard page == UInt32(kHIDPage_GenericDesktop), usage == UInt32(kHIDUsage_GD_X) || usage == UInt32(kHIDUsage_GD_Y) else { return }
            let val = IOHIDValueGetIntegerValue(value)
            guard val != 0 else { return }
            let now = MonotonicClock.nowMs()
            let me = Unmanaged<MouseDiagnosticsModel>.fromOpaque(ctx).takeUnretainedValue()
            me.recordHIDMotion(at: now)
        }, ctx)
        IOHIDManagerScheduleWithRunLoop(manager, CFRunLoopGetMain(), CFRunLoopMode.defaultMode.rawValue)
        let ret = IOHIDManagerOpen(manager, IOOptionBits(kIOHIDOptionsTypeNone))
        if ret == kIOReturnSuccess {
            hidManager = manager
        }
        decayTimer = Timer.scheduledTimer(withTimeInterval: 0.35, repeats: true) { [weak self] _ in
            self?.refreshPollingRate()
        }
    }

    func stopHID() {
        decayTimer?.invalidate()
        decayTimer = nil
        if let manager = hidManager {
            IOHIDManagerUnscheduleFromRunLoop(manager, CFRunLoopGetMain(), CFRunLoopMode.defaultMode.rawValue)
            IOHIDManagerClose(manager, IOOptionBits(kIOHIDOptionsTypeNone))
            hidManager = nil
        }
    }

    private func recordHIDMotion(at now: Double) {
        // Deduplicate paired X and Y reports arriving in the same USB/BT frame (<0.3ms apart).
        if let last = hidTimestampsMs.last, (now - last) < 0.3 {
            return
        }
        hidTimestampsMs.append(now)
        if pollingSource != "hid" {
            DispatchQueue.main.async { self.pollingSource = "hid" }
        }
        refreshPollingRate(now: now)
    }

    func recordPadMotion(deltaX: CGFloat, deltaY: CGFloat, covered: Int) {
        let now = MonotonicClock.nowMs()
        if deltaX != 0 || deltaY != 0 {
            deltaSamples += 1
            if let prev = lastMotionMs {
                let gap = now - prev
                // Continuous motion gap between 45ms and 180ms indicates stutter/dropout (longer pauses are deliberate stops).
                if gap > 45.0 && gap < 180.0 {
                    stutterCount += 1
                }
            }
            lastMotionMs = now
            eventTimestampsMs.append(now)
            if pollingSource != "hid" {
                refreshPollingRate(now: now)
            }
        }
        coverageCells = covered
    }

    private func refreshPollingRate(now: Double = MonotonicClock.nowMs()) {
        let windowMs = 500.0
        let cutoff = now - windowMs
        hidTimestampsMs.removeAll { $0 < cutoff }
        eventTimestampsMs.removeAll { $0 < cutoff }

        let active = pollingSource == "hid" ? hidTimestampsMs : eventTimestampsMs
        let hz: Int
        if active.count >= 2, let first = active.first, let last = active.last, last > first {
            let spanSec = max((last - first) / 1000.0, 0.05)
            // If no movement happened in the last 350ms, drop live Hz back to 0.
            hz = (now - last) > 350.0 ? 0 : Int(round(Double(active.count - 1) / spanSec))
        } else {
            hz = 0
        }
        DispatchQueue.main.async {
            self.liveHz = hz
            if hz > self.peakHz { self.peakHz = hz }
        }
    }

    func recordButtonDown(_ index: Int) {
        guard index >= 0 && index < buttons.count else { return }
        let now = MonotonicClock.nowMs()
        buttons[index].pressed = true
        buttons[index].pressCount += 1
        if let rel = buttons[index].lastReleaseMs {
            let interval = now - rel
            buttons[index].lastIntervalMs = interval
            if buttons[index].shortestIntervalMs == nil || interval < buttons[index].shortestIntervalMs! {
                buttons[index].shortestIntervalMs = interval
            }
            if interval >= 0 && interval < chatterThresholdMs {
                buttons[index].chatterCount += 1
            }
        }
    }

    func recordButtonUp(_ index: Int) {
        guard index >= 0 && index < buttons.count else { return }
        buttons[index].pressed = false
        buttons[index].lastReleaseMs = MonotonicClock.nowMs()
    }

    func recordScroll(deltaY: CGFloat) {
        guard deltaY != 0 else { return }
        let now = MonotonicClock.nowMs()
        let dir = deltaY > 0 ? 1 : -1
        if dir > 0 { scrollUpTicks += 1 } else { scrollDownTicks += 1 }

        scrollStream.append(dir > 0 ? "↑" : "↓")
        if scrollStream.count > 28 { scrollStream.removeFirst() }

        let gap = now - lastScrollMs
        lastScrollMs = now

        if gap > 350.0 {
            // New scroll gesture after a pause.
            activeScrollDir = dir
            scrollStreak = 1
            return
        }

        if dir == activeScrollDir {
            scrollStreak += 1
        } else if scrollStreak >= 3 && gap <= 250.0 {
            // Sudden opposite-sign tick during continuous unidirectional scrolling: classic worn encoder reverse-tick.
            scrollReverseCount += 1
            // Keep activeScrollDir unchanged so a single reverse tick inside a long scroll is flagged cleanly.
        } else {
            activeScrollDir = dir
            scrollStreak = 1
        }
    }

    func reset() {
        for i in buttons.indices {
            buttons[i].pressed = false
            buttons[i].pressCount = 0
            buttons[i].chatterCount = 0
            buttons[i].lastReleaseMs = nil
            buttons[i].lastIntervalMs = nil
            buttons[i].shortestIntervalMs = nil
        }
        hidTimestampsMs.removeAll()
        eventTimestampsMs.removeAll()
        liveHz = 0
        peakHz = 0
        coverageCells = 0
        deltaSamples = 0
        stutterCount = 0
        lastMotionMs = nil
        scrollUpTicks = 0
        scrollDownTicks = 0
        scrollReverseCount = 0
        scrollStream.removeAll()
        activeScrollDir = 0
        scrollStreak = 0
        lastScrollMs = 0
    }
}

// MARK: Interactive Mouse Diagnostic Pad (NSView)

private final class MouseDiagnosticPadNSView: NSView {
    static let cols = 16, rows = 7
    weak var model: MouseDiagnosticsModel?
    private var cells: Set<Int> = []
    private var trail: [NSPoint] = []
    var resetToken = 0 {
        didSet {
            if resetToken != oldValue {
                cells.removeAll()
                trail.removeAll()
                needsDisplay = true
            }
        }
    }

    override var acceptsFirstResponder: Bool { true }

    override func updateTrackingAreas() {
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: bounds, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect], owner: self))
    }

    override func draw(_ dirtyRect: NSRect) {
        let w = bounds.width / CGFloat(Self.cols)
        let h = bounds.height / CGFloat(Self.rows)
        for n in 0..<(Self.cols * Self.rows) {
            let r = NSRect(x: CGFloat(n % Self.cols) * w, y: CGFloat(n / Self.cols) * h, width: w, height: h).insetBy(dx: 1.5, dy: 1.5)
            (cells.contains(n) ? NSColor.systemGreen.withAlphaComponent(0.35) : NSColor.quaternaryLabelColor).setFill()
            NSBezierPath(roundedRect: r, xRadius: 4, yRadius: 4).fill()
        }
        if trail.count >= 2 {
            let path = NSBezierPath()
            path.lineWidth = 2.0
            path.move(to: trail[0])
            for pt in trail.dropFirst() { path.line(to: pt) }
            NSColor.controlAccentColor.setStroke()
            path.stroke()
        }
    }

    private func handleMotion(_ e: NSEvent) {
        let p = convert(e.locationInWindow, from: nil)
        guard bounds.contains(p) else { return }
        let col = max(0, min(Self.cols - 1, Int(p.x / bounds.width * CGFloat(Self.cols))))
        let row = max(0, min(Self.rows - 1, Int(p.y / bounds.height * CGFloat(Self.rows))))
        cells.insert(row * Self.cols + col)
        trail.append(p)
        if trail.count > 48 { trail.removeFirst() }
        needsDisplay = true
        model?.recordPadMotion(deltaX: e.deltaX, deltaY: e.deltaY, covered: cells.count)
    }

    override func mouseMoved(with e: NSEvent) { handleMotion(e) }
    override func mouseDragged(with e: NSEvent) { handleMotion(e) }
    override func rightMouseDragged(with e: NSEvent) { handleMotion(e) }
    override func otherMouseDragged(with e: NSEvent) { handleMotion(e) }

    override func mouseDown(with e: NSEvent) {
        window?.makeFirstResponder(self)
        model?.recordButtonDown(0)
        handleMotion(e)
    }
    override func mouseUp(with e: NSEvent) { model?.recordButtonUp(0) }
    override func rightMouseDown(with e: NSEvent) { model?.recordButtonDown(1) }
    override func rightMouseUp(with e: NSEvent) { model?.recordButtonUp(1) }
    override func otherMouseDown(with e: NSEvent) { model?.recordButtonDown(e.buttonNumber) }
    override func otherMouseUp(with e: NSEvent) { model?.recordButtonUp(e.buttonNumber) }
    override func scrollWheel(with e: NSEvent) {
        let dy = e.hasPreciseScrollingDeltas ? e.scrollingDeltaY : e.deltaY
        model?.recordScroll(deltaY: dy)
    }
}

private struct MouseDiagnosticPad: NSViewRepresentable {
    let model: MouseDiagnosticsModel
    let resetToken: Int

    func makeNSView(context: Context) -> MouseDiagnosticPadNSView {
        let v = MouseDiagnosticPadNSView()
        v.model = model
        return v
    }

    func updateNSView(_ view: MouseDiagnosticPadNSView, context: Context) {
        view.model = model
        view.resetToken = resetToken
    }
}

// MARK: Group 1 View — BT/USB Mouse Check

struct AccessoryMouseView: View {
    @ObservedObject var bt: AccessoryBluetoothMonitor
    @StateObject private var mouse = MouseDiagnosticsModel()
    @State private var resetToken = 0

    private var mouseDevices: [BtAccessoryItem] {
        bt.devices.filter { $0.kind == "mouse" }
    }

    private func buttonTitle(_ id: Int) -> String {
        switch id {
        case 0: return L("Left")
        case 1: return L("Right")
        case 2: return L("Middle")
        case 3: return L("Side Back")
        default: return L("Side Forward")
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                // Telemetry card (Battery % & live RSSI)
                Card {
                    HStack {
                        Label(L("Connected mice (battery & signal)"), systemImage: "dot.radiowaves.left.and.right").font(.headline)
                        Spacer()
                        Button { bt.refresh() } label: { Label(L("Refresh"), systemImage: "arrow.clockwise") }.disabled(bt.loading)
                    }
                    if mouseDevices.isEmpty {
                        Text(L("No Bluetooth or HID battery-reporting mouse detected yet. Wired and 2.4 GHz USB mice can still be tested below."))
                            .font(.callout).foregroundColor(.secondary)
                    } else {
                        ForEach(mouseDevices) { dev in
                            HStack(spacing: 12) {
                                Image(systemName: dev.connected ? "checkmark.circle.fill" : "circle.dashed")
                                    .foregroundColor(dev.connected ? .green : .secondary)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(dev.name).fontWeight(.medium)
                                    Text([dev.transport, dev.vendorId.isEmpty ? "" : "\(dev.vendorId):\(dev.productId)"].filter { !$0.isEmpty }.joined(separator: " · "))
                                        .font(.caption).foregroundColor(.secondary)
                                }
                                Spacer()
                                if let pct = bt.batteryFor(dev) {
                                    Label("\(pct)%", systemImage: pct <= 20 ? "battery.25" : "battery.100")
                                        .foregroundColor(pct <= 20 ? .orange : .green)
                                } else {
                                    Text(L("Battery: N/A")).font(.caption).foregroundColor(.secondary)
                                }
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

                // Tracking & Polling Rate Card
                Card {
                    HStack {
                        Label(L("Pointer tracking & polling rate"), systemImage: "cursorarrow.motionlines").font(.headline)
                        Spacer()
                        Button(L("Reset counters")) {
                            mouse.reset()
                            resetToken += 1
                        }
                    }
                    Text(L("Move the mouse across the pad, click every button rapidly, and scroll steadily in one direction."))
                        .font(.callout).foregroundColor(.secondary)

                    MouseDiagnosticPad(model: mouse, resetToken: resetToken)
                        .frame(height: 170)
                        .cornerRadius(8)
                        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Color.primary.opacity(0.12)))

                    HStack(spacing: 16) {
                        metricTile(L("Live polling"), "\(mouse.liveHz) Hz", .accentColor)
                        metricTile(L("Peak polling"), "\(mouse.peakHz) Hz", .green)
                        metricTile(L("Coverage"), "\(mouse.coverageCells)/\(mouse.totalCells)", .blue)
                        metricTile(L("Stutters"), "\(mouse.stutterCount)", mouse.stutterCount > 5 ? .orange : .secondary)
                    }
                    Text(mouse.pollingSource == "hid"
                         ? L("Polling source: IOHIDManager raw mouse reports (typical Bluetooth: 90–133 Hz; 2.4 GHz/wired: 500–1000+ Hz).")
                         : L("Polling source: active window pointer events (move cursor inside the pad; typical Bluetooth: 90–133 Hz)."))
                        .font(.caption).foregroundColor(.secondary)
                }

                // All Buttons + Double-Click Bounce / Chatter Detector
                Card {
                    HStack {
                        Label(L("Buttons & double-click chatter detector"), systemImage: "computermouse.fill").font(.headline)
                        Spacer()
                        Text(L("Bounce window: {0} ms", Int(mouse.chatterThresholdMs))).font(.caption.monospacedDigit()).foregroundColor(.secondary)
                        Slider(value: $mouse.chatterThresholdMs, in: 50...80, step: 5).frame(width: 120)
                    }
                    Text(L("Click each button firmly 10–15 times inside the pad above. A release-to-press gap under {0} ms flags switch bounce/chatter.", Int(mouse.chatterThresholdMs)))
                        .font(.callout).foregroundColor(.secondary)

                    HStack(spacing: 10) {
                        ForEach(mouse.buttons) { b in
                            let bad = b.chatterCount > 0
                            VStack(alignment: .leading, spacing: 4) {
                                HStack {
                                    Text(buttonTitle(b.id)).fontWeight(.semibold)
                                    Spacer()
                                    if bad {
                                        Image(systemName: "exclamationmark.triangle.fill").foregroundColor(.red)
                                    } else if b.pressCount > 0 {
                                        Image(systemName: "checkmark.circle.fill").foregroundColor(.green)
                                    }
                                }
                                Text(L("Clicks: {0}", b.pressCount)).font(.caption.monospacedDigit())
                                if let minMs = b.shortestIntervalMs {
                                    Text(L("Min gap: {0} ms", Int(minMs.rounded()))).font(.caption.monospacedDigit())
                                        .foregroundColor(minMs < mouse.chatterThresholdMs ? .red : .secondary)
                                } else {
                                    Text(L("Min gap: —")).font(.caption).foregroundColor(.secondary)
                                }
                                if bad {
                                    Text(L("Bounce: {0}", b.chatterCount)).font(.caption.bold()).foregroundColor(.red)
                                }
                            }
                            .padding(10)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(b.pressed ? Color.accentColor.opacity(0.22) : bad ? Color.red.opacity(0.12) : Color.primary.opacity(0.05))
                            .cornerRadius(8)
                            .overlay(RoundedRectangle(cornerRadius: 8).stroke(bad ? Color.red.opacity(0.6) : Color.primary.opacity(0.08)))
                        }
                    }
                }

                // Scroll Wheel Encoder Reverse-Tick Detector
                Card {
                    HStack {
                        Label(L("Scroll wheel encoder reverse-tick detector"), systemImage: "arrow.up.arrow.down").font(.headline)
                        Spacer()
                        if mouse.scrollReverseCount > 0 {
                            Label(L("Reverse ticks: {0}", mouse.scrollReverseCount), systemImage: "exclamationmark.triangle.fill")
                                .foregroundColor(.red).font(.callout.bold())
                        } else if mouse.scrollUpTicks + mouse.scrollDownTicks > 0 {
                            Label(L("No reverse ticks detected"), systemImage: "checkmark.circle.fill")
                                .foregroundColor(.green).font(.callout)
                        }
                    }
                    Text(L("Scroll continuously in one direction inside the pad. Opposite-direction jumps during steady scrolling indicate a worn encoder."))
                        .font(.callout).foregroundColor(.secondary)
                    HStack(spacing: 16) {
                        Text(L("Up ticks: {0}", mouse.scrollUpTicks)).font(.callout.monospacedDigit())
                        Text(L("Down ticks: {0}", mouse.scrollDownTicks)).font(.callout.monospacedDigit())
                        Text(L("Reverse ticks: {0}", mouse.scrollReverseCount))
                            .font(.callout.monospacedDigit().bold())
                            .foregroundColor(mouse.scrollReverseCount > 0 ? .red : .secondary)
                    }
                    if !mouse.scrollStream.isEmpty {
                        Text(mouse.scrollStream.joined(separator: " "))
                            .font(.system(.callout, design: .monospaced))
                            .padding(8)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color.primary.opacity(0.04))
                            .cornerRadius(6)
                    }
                }
            }
            .padding(.bottom, 12)
        }
        .onAppear { mouse.startHID() }
        .onDisappear { mouse.stopHID() }
    }

    private func metricTile(_ title: String, _ value: String, _ color: Color) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.caption).foregroundColor(.secondary)
            Text(value).font(.title3.bold().monospacedDigit()).foregroundColor(color)
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color.primary.opacity(0.04))
        .cornerRadius(8)
    }
}

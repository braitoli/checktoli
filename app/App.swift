import AppKit
import SwiftUI

final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    let model = Model()
    var window: NSWindow!

    func applicationDidFinishLaunching(_ note: Notification) {
        let env = ProcessInfo.processInfo.environment
        if let a = env["KT_APPEARANCE"] { NSApp.appearance = NSAppearance(named: a == "dark" ? .darkAqua : .aqua) }
        menu()
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1080, height: 740),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                          backing: .buffered, defer: false)
        window.title = "Kiểm tra Mac"
        window.contentView = NSHostingView(rootView: RootView().environmentObject(model))
        window.contentMinSize = NSSize(width: 900, height: 620)
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()
        if env["KT_BACKGROUND"] == "1" {
            // Chụp màn hình tự động: không giành bàn phím của người đang dùng máy.
            window.orderFrontRegardless()
        } else {
            window.makeKeyAndOrderFront(nil)
            NSApp.activate(ignoringOtherApps: true)
        }
        model.autostart = env["KT_AUTOSTART"] == "1"
        model.detect()
        // Kiểm thử tự động: mở thẳng màn gói công cụ, có thể bấm hộ "Cài toàn bộ gói".
        if env["KT_SCREEN"] == "tools" { model.screen = .tools }
    }

    /// Không có menu Sửa thì ⌘V không dán được vào ô nhập.
    private func menu() {
        let main = NSMenu()
        func add(_ title: String, _ items: [(String, Selector, String)]) {
            let top = NSMenuItem()
            let sub = NSMenu(title: title)
            for (t, a, k) in items { sub.addItem(withTitle: t, action: a, keyEquivalent: k) }
            top.submenu = sub
            main.addItem(top)
        }
        add("Kiểm tra Mac", [("Thoát Kiểm tra Mac", #selector(NSApplication.terminate(_:)), "q")])
        add("Sửa", [("Cắt", #selector(NSText.cut(_:)), "x"), ("Sao chép", #selector(NSText.copy(_:)), "c"),
                    ("Dán", #selector(NSText.paste(_:)), "v"), ("Chọn tất cả", #selector(NSText.selectAll(_:)), "a")])
        add("Cửa sổ", [("Thu nhỏ", #selector(NSWindow.miniaturize(_:)), "m"), ("Đóng", #selector(NSWindow.performClose(_:)), "w")])
        NSApp.mainMenu = main
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ app: NSApplication) -> Bool { true }

    /// Lưu trạng thái và xóa dữ liệu app đã tạo trên máy người bán.
    func applicationWillTerminate(_ note: Notification) {
        _ = Core.raw("quit")
    }
}

@main
enum Main {
    static func main() {
        let app = NSApplication.shared
        let delegate = AppDelegate()
        app.delegate = delegate
        app.setActivationPolicy(.regular)
        app.run()
    }
}

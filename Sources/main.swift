// WeType 拆字辅助码外挂：候选窗可见时按 Tab，输入部件的辅助码过滤单字。
// 每个部件可输首字母或全拼写（小鹤双拼下另接受双拼编码），可混用：娴 = 女闲 = nx / nvxian；浚 = 氵夋 = sq / shuiqun / uvqy。
import AppKit
import ApplicationServices

let weTypeID = "com.tencent.inputmethod.wetype"
let dictPath =
    CommandLine.arguments.dropFirst().first
    ?? Bundle.main.path(forResource: "radical_pinyin.dict", ofType: "yaml")
    ?? "Resources/radical_pinyin.dict.yaml"
let syntheticMark: Int64 = 0x5754_5244

enum Key {
    static let tab: CGKeyCode = 48, esc: CGKeyCode = 53, delete: CGKeyCode = 51, space: CGKeyCode = 49
    static let equal: CGKeyCode = 24, minus: CGKeyCode = 27
    static let digits: [CGKeyCode] = [18, 19, 20, 21, 23, 22, 26, 28, 25]
}

/// 读 WeType 的 MMKV 设置（单字节 varint 整数值）。文件头 4 字节为有效数据长度，同名 key 以最后一次写入为准。
func weTypeSetting(_ key: String) -> Int? {
    let path = NSString("~/Library/Application Support/WeType/mmkv/wetype.settings").expandingTildeInPath
    guard let file = FileManager.default.contents(atPath: path), file.count > 4 else { return nil }
    let size = Int(file.prefix(4).withUnsafeBytes { $0.loadUnaligned(as: UInt32.self) })
    let data = file.subdata(in: 4..<min(file.count, 4 + size))
    guard let range = data.range(of: Data([UInt8(key.utf8.count)] + key.utf8), options: .backwards),
        range.upperBound + 1 < data.count, data[range.upperBound] == 1
    else { return nil }
    return Int(data[range.upperBound + 1])
}

let xiaoheFinals: [Substring: String] = [
    "iu": "q", "ei": "w", "uan": "r", "ue": "t", "ve": "t", "un": "y", "uo": "o", "ie": "p", "ong": "s", "iong": "s",
    "ai": "d", "en": "f", "eng": "g", "ang": "h", "an": "j", "uai": "k", "ing": "k", "uang": "l", "iang": "l",
    "ou": "z", "ua": "x", "ia": "x", "ao": "c", "ui": "v", "in": "b", "iao": "n", "ian": "m",
]

/// 全拼音节 -> 小鹤双拼，如 shui -> uv、ang -> ah、nve -> nt
func xiaohe(_ syllable: Substring) -> String {
    let final = { (rest: Substring) in rest.count == 1 ? String(rest) : xiaoheFinals[rest] ?? String(rest) }
    if let (spelling, key) = [("zh", "v"), ("ch", "i"), ("sh", "u")].first(where: { syllable.hasPrefix($0.0) }) {
        return key + final(syllable.dropFirst(spelling.count))
    }
    if let initial = syllable.first, "bpmfdtnlgkhjqxrzcsyw".contains(initial) {
        return String(initial) + final(syllable.dropFirst())
    }
    switch syllable.count {  // 零声母
    case 1: return String(syllable) + String(syllable)
    case 2: return String(syllable)
    default: return String(syllable.prefix(1)) + final(syllable)
    }
}

/// WeType 设置：InputScheme 1 = 双拼，ShuangpinScheme 3 = 小鹤（按二进制中枚举声明顺序推断）
let useXiaohe = weTypeSetting("InputScheme") == 1 && weTypeSetting("ShuangpinScheme") == 3

/// 一个部件的可用输入：首字母与全拼写；小鹤下另加双拼首键（sh -> u）和双拼编码（shui -> uv）
typealias Part = (initials: Set<Character>, fulls: Set<String>)

/// 字 -> 拆法列表，每种拆法是一串部件
func loadCodes(_ path: String) -> [Character: [[Part]]] {
    guard let text = try? String(contentsOfFile: path, encoding: .utf8) else { fatalError("cannot read \(path)") }
    return (text.components(separatedBy: "\n...\n").last ?? "").split(separator: "\n").reduce(into: [:]) { map, line in
        let fields = line.split(separator: "\t")
        guard fields.count >= 2, fields[0].count == 1, let char = fields[0].first else { return }
        map[char, default: []].append(
            fields[1].split(separator: "'").map { syllable in
                let fulls: Set = useXiaohe ? [String(syllable), xiaohe(syllable)] : [String(syllable)]
                return (Set(fulls.map { $0.first! }), fulls)
            })
    }
}

/// aux 是否为某种“每部件取首字母或全拼写”拼接结果的前缀
func auxMatches(_ aux: Substring, _ parts: ArraySlice<Part>) -> Bool {
    guard !aux.isEmpty else { return true }
    guard let part = parts.first, let head = aux.first else { return false }
    let rest = parts.dropFirst()
    return part.fulls.contains { $0.hasPrefix(aux) || (aux.hasPrefix($0) && auxMatches(aux.dropFirst($0.count), rest)) }
        || (part.initials.contains(head) && auxMatches(aux.dropFirst(), rest))
}

func ax<T>(_ element: AXUIElement, _ name: String) -> T? {
    var value: AnyObject?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value as? T : nil
}

func axFrame(_ element: AXUIElement) -> CGRect {
    var origin = CGPoint.zero, size = CGSize.zero
    if let value: AXValue = ax(element, kAXPositionAttribute) { AXValueGetValue(value, .cgPoint, &origin) }
    if let value: AXValue = ax(element, kAXSizeAttribute) { AXValueGetValue(value, .cgSize, &size) }
    return CGRect(origin: origin, size: size)
}

func children(_ element: AXUIElement) -> [AXUIElement] { ax(element, kAXChildrenAttribute) ?? [] }
func role(_ element: AXUIElement) -> String? { ax(element, kAXRoleAttribute) }

func weTypeWindow() -> AXUIElement? {
    NSRunningApplication.runningApplications(withBundleIdentifier: weTypeID).first
        .flatMap { (ax(AXUIElementCreateApplication($0.processIdentifier), kAXWindowsAttribute) as [AXUIElement]?)?.first }
}

/// WeType 展开后的候选网格：每行若干候选，只有高亮行带 1-6 序号。
struct Grid {
    let rows: [[String]]
    let highlighted: Int
    let frame: CGRect  // AX 坐标系（左上角原点）
}

func readGrid() -> Grid? {
    guard let window = weTypeWindow(),
        let table = children(window).flatMap(children).first(where: { role($0) == kAXTableRole })
    else { return nil }
    // 每行：AXRow > AXCell > [序号, 候选, 序号, 候选, ...]
    let cells = children(table).filter { role($0) == kAXRowRole }
        .map { (children($0).first.map(children) ?? []).map { (ax($0, kAXValueAttribute) as String?) ?? "" } }
    let rows = cells.map { texts in stride(from: 1, to: texts.count, by: 2).map { texts[$0] } }
    return Grid(
        rows: rows,
        highlighted: cells.firstIndex { $0.first?.isEmpty == false } ?? 0,
        frame: axFrame(window))
}

func post(_ key: CGKeyCode) {
    for down in [true, false] {
        let event = CGEvent(keyboardEventSource: nil, virtualKey: key, keyDown: down)!
        event.flags = []
        event.setIntegerValueField(.eventSourceUserData, value: syntheticMark)
        event.post(tap: .cgSessionEventTap)
    }
}

/// 仿 WeType 候选条：圆角深/浅底、细边框，首选项为绿色胶囊。颜色取自 WeType Assets.car（bg03 等）。
final class Panel {
    let window = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)

    init() {
        window.level = .popUpMenu
        window.hidesOnDeactivate = false
        window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        window.backgroundColor = .clear
        window.isOpaque = false
        window.hasShadow = true
    }

    func show(aux: String, items: [String], above frame: CGRect) {
        let dark = NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        let text = dark ? NSColor(white: 1, alpha: 0.92) : NSColor(white: 0, alpha: 0.88)
        let secondary = dark ? NSColor(white: 1, alpha: 0.45) : NSColor(white: 0, alpha: 0.4)
        let green = dark ? NSColor(red: 0, green: 0.659, blue: 0.435, alpha: 1) : NSColor(red: 0, green: 0.694, blue: 0.463, alpha: 1)

        func pill(_ content: NSAttributedString, background: NSColor? = nil) -> NSView {
            let view = NSStackView(views: [NSTextField(labelWithAttributedString: content)])
            view.edgeInsets = NSEdgeInsets(top: 3, left: 7, bottom: 3, right: 7)
            view.wantsLayer = true
            view.layer?.cornerRadius = 7
            view.layer?.backgroundColor = background?.cgColor
            return view
        }
        func styled(_ string: String, _ color: NSColor, _ size: CGFloat) -> NSAttributedString {
            NSAttributedString(string: string, attributes: [.foregroundColor: color, .font: NSFont.systemFont(ofSize: size)])
        }

        let candidates = items.enumerated().map { index, item in
            let selected = index == 0
            let content = NSMutableAttributedString(
                attributedString: styled("\(index + 1) ", selected ? NSColor(white: 1, alpha: 0.85) : secondary, 13))
            content.append(styled(item, selected ? .white : text, 16))
            return pill(content, background: selected ? green : nil)
        }
        let bar = NSStackView(
            views: [pill(styled("⇥ \(aux)", green, 13))]
                + (candidates.isEmpty ? [pill(styled("无匹配", secondary, 13))] : candidates))
        bar.spacing = 1
        bar.edgeInsets = NSEdgeInsets(top: 4, left: 4, bottom: 4, right: 4)
        bar.wantsLayer = true
        bar.layer?.cornerRadius = 10
        bar.layer?.borderWidth = 1
        bar.layer?.borderColor = (dark ? NSColor(white: 1, alpha: 0.12) : NSColor(white: 0, alpha: 0.08)).cgColor
        bar.layer?.backgroundColor = (dark ? NSColor(white: 0.118, alpha: 1) : .white).cgColor

        window.contentView = bar
        let size = bar.fittingSize
        let top = (NSScreen.screens.first?.frame.height ?? 0) - frame.minY
        window.setFrame(CGRect(x: frame.minX, y: top + 4, width: size.width, height: size.height), display: true)
        window.invalidateShadow()
        window.orderFrontRegardless()
    }

    func hide() { window.orderOut(nil) }
}

final class Engine {
    let codes: [Character: [[Part]]]
    let panel = Panel()
    var tap: CFMachPort?
    var aux: String?  // nil 表示不在辅助码模式
    var grid: Grid?

    init(codes: [Character: [[Part]]]) { self.codes = codes }

    var matches: [(row: Int, col: Int, text: String)] {
        guard let grid, let aux else { return [] }
        return grid.rows.enumerated().flatMap { row, texts in
            texts.enumerated().compactMap { col, text in
                text.count == 1 && codes[text.first!]?.contains { auxMatches(aux[...], $0[...]) } == true ? (row, col, text) : nil
            }
        }
    }

    /// 返回 true 表示吞掉该按键
    func handle(_ event: CGEvent) -> Bool {
        let code = CGKeyCode(event.getIntegerValueField(.keyboardEventKeycode))
        // 组合键（如截图快捷键）直接放行且不退出；候选窗若因此关闭会由 watch() 收起浮窗
        guard event.flags.isDisjoint(with: [.maskCommand, .maskControl, .maskAlternate]) else { return false }
        guard let aux else {
            guard code == Key.tab, weTypeWindow() != nil else { return false }
            enter()
            return true
        }
        switch code {
        case Key.tab, Key.esc: exit()
        case Key.delete: aux.isEmpty ? exit() : update(String(aux.dropLast()))
        case Key.space: select(0)
        case _ where Key.digits.contains(code): select(Key.digits.firstIndex(of: code)!)
        default:
            guard let chars = NSEvent(cgEvent: event)?.charactersIgnoringModifiers?.lowercased(),
                chars.count == 1, chars.first!.isASCII, chars.first!.isLetter
            else {
                exit()
                return false
            }
            update(aux + chars)
        }
        return true
    }

    func enter() {
        aux = ""
        if readGrid() == nil { post(Key.equal) }  // 展开候选网格
        waitForGrid(attempts: 30, previous: nil)
    }

    /// 展开有动画，等窗口 frame 连续两次一致再读取
    func waitForGrid(attempts: Int, previous: CGRect?) {
        guard aux != nil else { return }
        let current = readGrid()
        if let grid = current, grid.frame == previous {
            self.grid = grid
            print(
                "grid: \(grid.rows.count) rows, \(grid.rows.joined().count) candidates, highlighted row \(grid.highlighted), frame \(grid.frame), attempts left \(attempts)"
            )
            refresh()
            watch()
        } else if attempts > 0 {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.03) { self.waitForGrid(attempts: attempts - 1, previous: current?.frame) }
        } else {
            print("grid not found, leaving aux mode")
            exit()
        }
    }

    /// 候选窗被外部关闭（点击别处、切应用等）时退出辅助码模式
    func watch() {
        guard aux != nil else { return }
        guard weTypeWindow() != nil else { return exit() }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.2) { self.watch() }
    }

    func update(_ aux: String) {
        self.aux = aux
        refresh()
    }

    func refresh() {
        guard let grid, let aux else { return }
        panel.show(aux: aux, items: matches.prefix(9).map(\.text), above: grid.frame)
    }

    func select(_ index: Int) {
        let candidates = matches
        guard let grid, index < candidates.count else { return }
        let target = candidates[index]
        let delta = target.row - grid.highlighted
        print("select \(target.text) at row \(target.row) col \(target.col), move \(delta)")
        Array(repeating: delta > 0 ? Key.equal : Key.minus, count: abs(delta)).forEach(post)
        post(Key.digits[target.col])
        exit()
    }

    func exit() {
        aux = nil
        grid = nil
        panel.hide()
    }
}

setvbuf(stdout, nil, _IOLBF, 0)

guard AXIsProcessTrustedWithOptions([kAXTrustedCheckOptionPrompt.takeUnretainedValue(): true] as CFDictionary) else {
    print("需要辅助功能权限，授权后重新运行")
    exit(1)
}

let engine = Engine(codes: loadCodes(dictPath))
print(
    "loaded \(engine.codes.count) chars from \(dictPath), InputScheme=\(weTypeSetting("InputScheme").map(String.init) ?? "nil") ShuangpinScheme=\(weTypeSetting("ShuangpinScheme").map(String.init) ?? "nil") -> \(useXiaohe ? "xiaohe" : "pinyin initials")"
)

guard
    let tap = CGEvent.tapCreate(
        tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap,
        eventsOfInterest: CGEventMask(1 << CGEventType.keyDown.rawValue),
        callback: { _, type, event, refcon in
            let engine = Unmanaged<Engine>.fromOpaque(refcon!).takeUnretainedValue()
            if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
                engine.tap.map { CGEvent.tapEnable(tap: $0, enable: true) }
            } else if type == .keyDown, event.getIntegerValueField(.eventSourceUserData) != syntheticMark, engine.handle(event) {
                return nil
            }
            return Unmanaged.passUnretained(event)
        },
        userInfo: Unmanaged.passUnretained(engine).toOpaque())
else {
    print("创建 event tap 失败（需要辅助功能 / 输入监控权限）")
    exit(1)
}
engine.tap = tap
CFRunLoopAddSource(CFRunLoopGetMain(), CFMachPortCreateRunLoopSource(nil, tap, 0), .commonModes)

NSApplication.shared.setActivationPolicy(.accessory)
NSApplication.shared.run()

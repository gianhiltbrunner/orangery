// Compares Orangery with VS Code on this Mac, timing both the same way from
// outside (see scripts/compare/README.md):
//   startup: launch → window on screen → window content settles
//   open:    click a file in the app's file tree → window content settles
//   memory:  physical footprint of the app and every helper process it owns
// Both apps start with a fresh profile (VS Code: no extensions) and open the
// same generated project. Needs Screen Recording and Accessibility for the
// terminal it runs in. Results go to /Users/Shared/orangery-bench/results.

import AppKit
import CoreImage
import ImageIO
import ApplicationServices
import CoreMedia
import Darwin
import Foundation
import ScreenCaptureKit

// MARK: - Settings

/// Where everything goes: /Users/Shared/orangery-bench, or a folder of this
/// account's own if that one belongs to another account.
let base: URL = {
  if let b = ProcessInfo.processInfo.environment["BENCH_BASE"] { return URL(fileURLWithPath: b) }
  let shared = "/Users/Shared/orangery-bench"
  let fm = FileManager.default
  if !fm.fileExists(atPath: shared) || fm.isWritableFile(atPath: shared) { return URL(fileURLWithPath: shared) }
  return URL(fileURLWithPath: "\(shared)-\(NSUserName())")
}()
let project = base.appendingPathComponent("project")
let resultsDir = base.appendingPathComponent("results")
let startupRuns = Int(ProcessInfo.processInfo.environment["BENCH_STARTUP_RUNS"] ?? "") ?? 5
let openRounds = Int(ProcessInfo.processInfo.environment["BENCH_OPEN_ROUNDS"] ?? "") ?? 3
/// A frame counts as a real change when this share of sampled pixels differs.
let bigChange = 0.01
/// Content has settled once no real change came for this long.
let quietSeconds = 1.0

struct TestFile { let name: String; let bytes: Int; let label: String }
let files = [
  TestFile(name: "small.ts", bytes: 3_000, label: "3 KB"),
  TestFile(name: "medium.ts", bytes: 40_000, label: "40 KB"),
  TestFile(name: "big.ts", bytes: 300_000, label: "300 KB"),
  TestFile(name: "huge.ts", bytes: 2_000_000, label: "2 MB"),
  TestFile(name: "giant.log", bytes: 20_000_000, label: "20 MB"),
]

struct AppUnderTest {
  let name: String
  let bundleId: String
  let executable: String
  let ownerName: String
  /// Fresh profile folder (created once, reused across runs).
  let profile: URL
  let arguments: [String]
  let environment: [String: String]
}

let orangeryProfile = base.appendingPathComponent("profiles/orangery")
let vscodeProfile = base.appendingPathComponent("profiles/vscode")
let apps = [
  AppUnderTest(
    name: "Orangery", bundleId: "ch.hiltbrunner.orangery",
    executable: ProcessInfo.processInfo.environment["BENCH_ORANGERY"] ?? "/Applications/Orangery.app/Contents/MacOS/Orangery",
    ownerName: "Orangery",
    profile: orangeryProfile, arguments: [], environment: ["ORANGERY_CONFIG_DIR": orangeryProfile.path]),
  AppUnderTest(
    name: "VS Code", bundleId: "com.microsoft.VSCode",
    executable: "/Applications/Visual Studio Code.app/Contents/MacOS/Code", ownerName: "Code",
    profile: vscodeProfile,
    arguments: [
      "--user-data-dir", vscodeProfile.appendingPathComponent("data").path,
      "--extensions-dir", vscodeProfile.appendingPathComponent("extensions").path,
      "--disable-extensions", "--skip-welcome", "--skip-release-notes", "--disable-workspace-trust",
      "--new-window", project.path,
    ],
    environment: [:]),
]

// MARK: - Small helpers

func log(_ s: String) { FileHandle.standardError.write((s + "\n").data(using: .utf8)!) }
func now() -> Double { CMClockGetTime(CMClockGetHostTimeClock()).seconds }
func pause(_ s: Double) { Thread.sleep(forTimeInterval: s) }
func ms(_ s: Double?) -> String { s.map { String(format: "%.0f ms", $0 * 1000) } ?? "–" }
func mb(_ b: UInt64?) -> String { b.map { String(format: "%.0f MB", Double($0) / 1_048_576) } ?? "–" }
func median(_ xs: [Double]) -> Double? {
  let s = xs.sorted()
  if s.isEmpty { return nil }
  return s.count % 2 == 1 ? s[s.count / 2] : (s[s.count / 2 - 1] + s[s.count / 2]) / 2
}

// MARK: - Fixture

func makeProject() throws {
  let fm = FileManager.default
  try? fm.removeItem(at: project)
  try fm.createDirectory(at: project.appendingPathComponent("src"), withIntermediateDirectories: true)
  let unit = """
    export function compute(alpha: number, beta: string): string {
      const value = alpha * 2; // a comment
      return `${beta}-${value}`;
    }


    """
  for f in files {
    var body = f.name.hasSuffix(".log") ? "" : "// \(f.name)\nimport { readFile } from \"node:fs/promises\";\n\n"
    let line = f.name.hasSuffix(".log") ? "2026-12-15T12:00:00Z INFO request handled in 12 ms path=/api/items status=200\n" : unit
    body.reserveCapacity(f.bytes + line.count)
    while body.utf8.count < f.bytes { body += line }
    try body.write(to: project.appendingPathComponent(f.name), atomically: true, encoding: .utf8)
  }
  for i in 0..<200 {
    try "export const value\(i) = \(i);\n".write(
      to: project.appendingPathComponent("src/module\(i).ts"), atomically: true, encoding: .utf8)
  }
  try "# Benchmark project\n".write(to: project.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
}

func freshProfiles() throws {
  let fm = FileManager.default
  try? fm.removeItem(at: base.appendingPathComponent("profiles"))
  // Orangery: reopen the project, no tabs.
  try fm.createDirectory(at: orangeryProfile, withIntermediateDirectories: true)
  let sessions: [String: Any] = [
    "version": 1, "root": project.path, "recents": [project.path], "sessions": [], "active": [:],
  ]
  try JSONSerialization.data(withJSONObject: sessions).write(to: orangeryProfile.appendingPathComponent("sessions.json"))
  // VS Code: no welcome page, trust prompt, AI panel, updates or telemetry; a solid cursor.
  let user = vscodeProfile.appendingPathComponent("data/User")
  try fm.createDirectory(at: user, withIntermediateDirectories: true)
  try fm.createDirectory(at: vscodeProfile.appendingPathComponent("extensions"), withIntermediateDirectories: true)
  let settings: [String: Any] = [
    "workbench.startupEditor": "none", "security.workspace.trust.enabled": false,
    "editor.cursorBlinking": "solid", "workbench.tips.enabled": false, "window.restoreWindows": "none",
    "telemetry.telemetryLevel": "off", "update.mode": "none", "extensions.autoCheckUpdates": false,
    "workbench.enableExperiments": false, "chat.disableAIFeatures": true,
    "workbench.secondarySideBar.defaultVisibility": "hidden", "git.openRepositoryInParentFolders": "never",
  ]
  try JSONSerialization.data(withJSONObject: settings, options: .prettyPrinted)
    .write(to: user.appendingPathComponent("settings.json"))
}

// MARK: - Processes and memory

typealias ResponsibleFn = @convention(c) (pid_t) -> pid_t
let responsibleFor: ResponsibleFn? = {
  guard let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "responsibility_get_pid_responsible_for_pid") else {
    return nil
  }
  return unsafeBitCast(sym, to: ResponsibleFn.self)
}()

func allPids() -> [pid_t] {
  let n = proc_listallpids(nil, 0)
  var buf = [pid_t](repeating: 0, count: Int(n) * 2)
  let got = proc_listallpids(&buf, Int32(buf.count * MemoryLayout<pid_t>.size))
  return Array(buf.prefix(Int(max(got, 0))))
}

func parent(_ pid: pid_t) -> pid_t {
  var info = proc_bsdinfo()
  let size = Int32(MemoryLayout<proc_bsdinfo>.size)
  return proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size ? pid_t(info.pbi_ppid) : 0
}

/// The app and every process it owns: its children, and the WebKit/Electron
/// helpers macOS starts on its behalf (whose "responsible" process it is).
func family(_ root: pid_t) -> [pid_t] {
  allPids().filter { pid in
    if pid == root { return true }
    if let r = responsibleFor, r(pid) == root { return true }
    var p = pid
    for _ in 0..<8 {
      p = parent(p)
      if p <= 1 { return false }
      if p == root { return true }
    }
    return false
  }
}

func footprint(_ pid: pid_t) -> UInt64 {
  var info = rusage_info_v4()
  let r = withUnsafeMutablePointer(to: &info) {
    $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) }
  }
  return r == 0 ? info.ri_phys_footprint : 0
}

func processName(_ pid: pid_t) -> String {
  var buf = [CChar](repeating: 0, count: 256)
  return proc_name(pid, &buf, UInt32(buf.count)) > 0 ? String(cString: buf) : ""
}

/// The app's processes (see `family`), plus WebKit helpers that started
/// since its launch: macOS runs a WebView's content, GPU and network work in
/// such helpers, which aren't always attributed to the app. Counted the same
/// way for both apps.
func memory(_ root: pid_t, newSince before: Set<pid_t>) -> (bytes: UInt64, processes: Int) {
  var pids = Set(family(root))
  for pid in allPids() where !before.contains(pid) && processName(pid).contains("WebKit") { pids.insert(pid) }
  return (pids.reduce(0) { $0 + footprint($1) }, pids.count)
}

// MARK: - Windows and frames

func mainWindow(of pid: pid_t) -> (id: CGWindowID, frame: CGRect)? {
  guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
    as? [[String: Any]]
  else { return nil }
  for w in list {
    guard (w[kCGWindowOwnerPID as String] as? pid_t) == pid, (w[kCGWindowLayer as String] as? Int) == 0,
      let b = w[kCGWindowBounds as String] as? [String: CGFloat], let id = w[kCGWindowNumber as String] as? CGWindowID
    else { continue }
    let frame = CGRect(x: b["X"] ?? 0, y: b["Y"] ?? 0, width: b["Width"] ?? 0, height: b["Height"] ?? 0)
    if frame.width >= 400 && frame.height >= 300 { return (id, frame) }
  }
  return nil
}

/// Watches one window's frames and records when its content really changes.
final class FrameWatcher: NSObject, SCStreamOutput, SCStreamDelegate {
  private var stream: SCStream?
  private var last: [UInt8]?
  private let lock = NSLock()
  private var changes: [(time: Double, share: Double, count: Int)] = []
  private let queue = DispatchQueue(label: "frames")
  /// The part of the window compared, as fractions of its size.
  private let crop: CGRect
  /// While set: frames that changed are saved here as PNGs (timed from `saveSince`).
  var saveDir: URL?
  var saveSince = 0.0
  private var saved = 0
  /// While armed: the frame from before an action, and the first later frame
  /// that differs from it in at least `armedCount` sampled pixels.
  private var baseline: [UInt8]?
  private var armedCount = 0
  private var armedSince = 0.0
  private var hit: Double?

  init(crop: CGRect = CGRect(x: 0, y: 0, width: 1, height: 1)) {
    self.crop = crop
  }

  func start(window id: CGWindowID) async throws {
    let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
    guard let window = content.windows.first(where: { $0.windowID == id }) else {
      throw NSError(domain: "bench", code: 1, userInfo: [NSLocalizedDescriptionKey: "window not shareable"])
    }
    let config = SCStreamConfiguration()
    config.width = Int(window.frame.width)
    config.height = Int(window.frame.height)
    config.minimumFrameInterval = CMTime(value: 1, timescale: 120)
    config.pixelFormat = kCVPixelFormatType_32BGRA
    config.showsCursor = false
    config.queueDepth = 6
    let stream = SCStream(filter: SCContentFilter(desktopIndependentWindow: window), configuration: config, delegate: self)
    try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
    try await stream.startCapture()
    self.stream = stream
  }

  func stop() async {
    try? await stream?.stopCapture()
    stream = nil
  }

  func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
    guard type == .screen,
      let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
        as? [[SCStreamFrameInfo: Any]],
      let raw = attachments.first?[.status] as? Int, SCFrameStatus(rawValue: raw) == .complete,
      let buffer = CMSampleBufferGetImageBuffer(sample)
    else { return }
    let time = CMSampleBufferGetPresentationTimeStamp(sample).seconds
    CVPixelBufferLockBaseAddress(buffer, .readOnly)
    defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
    guard let ptr = CVPixelBufferGetBaseAddress(buffer)?.assumingMemoryBound(to: UInt8.self) else { return }
    let (w, h, row) = (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer), CVPixelBufferGetBytesPerRow(buffer))
    // Every 3rd pixel of every 3rd row in the crop, one byte per channel sum.
    let (x0, x1) = (Int(crop.minX * Double(w)), Int(crop.maxX * Double(w)))
    let (y0, y1) = (Int(crop.minY * Double(h)), Int(crop.maxY * Double(h)))
    var sampled = [UInt8]()
    sampled.reserveCapacity(((x1 - x0) / 3 + 1) * ((y1 - y0) / 3 + 1))
    for y in stride(from: y0, to: y1, by: 3) {
      let line = ptr + y * row
      for x in stride(from: x0, to: x1, by: 3) {
        let p = line + x * 4
        sampled.append(UInt8((Int(p[0]) + Int(p[1]) + Int(p[2])) / 3))
      }
    }
    var share = 1.0
    var differ = sampled.count
    if let prev = last, prev.count == sampled.count {
      differ = 0
      for i in 0..<sampled.count where abs(Int(prev[i]) - Int(sampled[i])) > 8 { differ += 1 }
      share = Double(differ) / Double(max(sampled.count, 1))
    }
    last = sampled
    if let dir = saveDir, share > 0.0005, saved < 12 {
      saved += 1
      let ci = CIImage(cvPixelBuffer: buffer)
      if let cg = CIContext().createCGImage(ci, from: ci.extent) {
        let url = dir.appendingPathComponent(String(format: "frame-%03.0fms.png", (time - saveSince) * 1000))
        if let dest = CGImageDestinationCreateWithURL(url as CFURL, "public.png" as CFString, 1, nil) {
          CGImageDestinationAddImage(dest, cg, nil)
          CGImageDestinationFinalize(dest)
        }
      }
    }
    lock.lock()
    if let base = baseline, hit == nil, time >= armedSince, base.count == sampled.count {
      var vsBase = 0
      for i in 0..<sampled.count where abs(Int(base[i]) - Int(sampled[i])) > 8 { vsBase += 1 }
      if vsBase >= armedCount { hit = time }
    }
    changes.append((time, share, differ))
    if changes.count > 20_000 { changes.removeFirst(10_000) }
    lock.unlock()
  }

  /// Every frame change after `since` for `seconds` (time from `since`, share of the crop changed).
  func timeline(since: Double, seconds: Double) -> [(Double, Double)] {
    pause(seconds)
    lock.lock()
    defer { lock.unlock() }
    return changes.filter { $0.time >= since && $0.time <= since + seconds && $0.share > 0.0005 }
      .map { ($0.time - since, $0.share) }
  }

  /// When the first frame after `since` changed a real share of the crop.
  func firstBigChange(since: Double, timeout: Double = 5) -> Double? {
    let deadline = now() + timeout
    while now() < deadline {
      pause(0.005)
      lock.lock()
      let hit = changes.first { $0.time >= since && $0.share >= bigChange }
      lock.unlock()
      if let hit { return hit.time - since }
    }
    return nil
  }

  /// Remembers the current frame; call right before an action (typing).
  func arm(minCount: Int, since: Double) {
    lock.lock()
    baseline = last
    armedCount = minCount
    armedSince = since
    hit = nil
    lock.unlock()
  }

  /// How long after `since` a frame first differed from the armed one by at
  /// least `minCount` sampled pixels: typed text shows up whole, however many
  /// frames it takes, while a blinking cursor never adds up.
  func firstChange(since: Double, minCount: Int, timeout: Double = 10) -> Double? {
    let deadline = now() + timeout
    while now() < deadline {
      pause(0.004)
      lock.lock()
      let got = hit
      lock.unlock()
      if let got {
        disarm()
        return got - since
      }
    }
    disarm()
    return nil
  }

  private func disarm() {
    lock.lock()
    baseline = nil
    hit = nil
    lock.unlock()
  }

  /// Waits until the content settled after `since`: the first and last real
  /// change after it, or nil on timeout.
  func settle(since: Double, timeout: Double = 20) -> (first: Double, last: Double)? {
    let deadline = now() + timeout
    while now() < deadline {
      pause(0.05)
      lock.lock()
      let big = changes.filter { $0.time >= since && $0.share >= bigChange }
      lock.unlock()
      guard let first = big.first, let lastChange = big.last else { continue }
      if now() - lastChange.time >= quietSeconds { return (first.time - since, lastChange.time - since) }
    }
    return nil
  }
}

// MARK: - Accessibility: find and click a file in the tree

func axValue(_ el: AXUIElement, _ attr: String) -> AnyObject? {
  var v: AnyObject?
  return AXUIElementCopyAttributeValue(el, attr as CFString, &v) == .success ? v : nil
}

func axFrame(_ el: AXUIElement) -> CGRect? {
  guard let p = axValue(el, kAXPositionAttribute), let s = axValue(el, kAXSizeAttribute) else { return nil }
  var point = CGPoint.zero, size = CGSize.zero
  AXValueGetValue(p as! AXValue, .cgPoint, &point)
  AXValueGetValue(s as! AXValue, .cgSize, &size)
  return CGRect(origin: point, size: size)
}

/// The on-screen frame of the file tree's row named `name`: of the elements
/// with that name in the window's left half, the leftmost (an editor tab with
/// the same name sits further right).
func treeRow(pid: pid_t, name: String, window: CGRect) -> CGRect? {
  let app = AXUIElementCreateApplication(pid)
  var queue: [AXUIElement] = [app]
  var seen = 0
  var best: CGRect?
  while !queue.isEmpty && seen < 40_000 {
    let el = queue.removeFirst()
    seen += 1
    for attr in [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute] {
      guard let s = axValue(el, attr) as? String, s == name || s.hasPrefix(name + " ") || s.hasPrefix(name + ","),
        let f = axFrame(el), f.width > 10, f.height > 5, f.height < 60,
        f.midX < window.minX + window.width * 0.5, window.contains(CGPoint(x: f.midX, y: f.midY))
      else { continue }
      if best.map({ f.minX < $0.minX }) ?? true { best = f }
    }
    if let kids = axValue(el, kAXChildrenAttribute) as? [AXUIElement] { queue.append(contentsOf: kids) }
  }
  return best
}

func click(_ point: CGPoint) {
  for type in [CGEventType.leftMouseDown, .leftMouseUp] {
    CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left)?.post(tap: .cghidEventTap)
    usleep(15_000)
  }
}

// MARK: - Runs

struct StartupRun: Codable { let window: Double?; let ready: Double?; let memory: UInt64; let processes: Int }
struct OpenRun: Codable { let file: String; let first: Double?; let rendered: Double? }
struct AppResult: Codable {
  let app: String
  var version = ""
  var startup: [StartupRun] = []
  var open: [OpenRun] = []
  var memoryAfterOpen: UInt64?
}

func launch(_ app: AppUnderTest) throws -> Process {
  let p = Process()
  p.executableURL = URL(fileURLWithPath: app.executable)
  p.arguments = app.arguments
  var env = ProcessInfo.processInfo.environment
  for (k, v) in app.environment { env[k] = v }
  p.environment = env
  p.standardOutput = FileHandle.nullDevice
  p.standardError = FileHandle.nullDevice
  try p.run()
  return p
}

/// Quits like ⌘Q (an Apple Event), so neither app reports a crash; a
/// signal only if it doesn't go within 10 s.
func quit(_ p: Process) {
  guard p.isRunning else { return }
  NSRunningApplication(processIdentifier: p.processIdentifier)?.terminate()
  var deadline = now() + 10
  while p.isRunning && now() < deadline { pause(0.1) }
  if p.isRunning {
    log("  didn't quit within 10 s: sending SIGTERM")
    p.terminate()
    deadline = now() + 5
    while p.isRunning && now() < deadline { pause(0.1) }
  }
  if p.isRunning { kill(p.processIdentifier, SIGKILL) }
  // Let its helpers go too before the next launch.
  pause(2)
}

func bench(_ app: AppUnderTest) async throws -> AppResult {
  var result = AppResult(app: app.name)
  let plist = URL(fileURLWithPath: app.executable).deletingLastPathComponent().deletingLastPathComponent()
    .appendingPathComponent("Info.plist")
  result.version = (NSDictionary(contentsOf: plist)?["CFBundleShortVersionString"] as? String) ?? "?"
  var running: (process: Process, before: Set<pid_t>)?
  for run in 1...startupRuns {
    log("\(app.name): startup \(run)/\(startupRuns)")
    let before = Set(allPids())
    let t0 = now()
    let p = try launch(app)
    var window: (id: CGWindowID, frame: CGRect)?
    while window == nil && now() - t0 < 30 {
      window = mainWindow(of: p.processIdentifier)
      if window == nil { usleep(2_000) }
    }
    let windowAt = window.map { _ in now() - t0 }
    var ready: Double?
    if let w = window {
      let watcher = FrameWatcher()
      try await watcher.start(window: w.id)
      ready = watcher.settle(since: t0).map { $0.last }
      await watcher.stop()
    }
    pause(3)
    let mem = memory(p.processIdentifier, newSince: before)
    result.startup.append(StartupRun(window: windowAt, ready: ready, memory: mem.bytes, processes: mem.processes))
    log("  window \(ms(windowAt)), ready \(ms(ready)), memory \(mb(mem.bytes)) in \(mem.processes) processes")
    if run == startupRuns { running = (p, before) } else { quit(p) }
  }
  guard let (p, before) = running, let w = mainWindow(of: p.processIdentifier) else { return result }
  // Opening files: click each in the tree, in turn.
  NSRunningApplication(processIdentifier: p.processIdentifier)?.activate()
  AXUIElementSetAttributeValue(
    AXUIElementCreateApplication(p.processIdentifier), "AXManualAccessibility" as CFString, kCFBooleanTrue)
  pause(2)
  let watcher = FrameWatcher()
  try await watcher.start(window: w.id)
  for round in 1...openRounds {
    for f in files {
      guard let row = treeRow(pid: p.processIdentifier, name: f.name, window: w.frame) else {
        log("  \(f.name): not found in the tree")
        result.open.append(OpenRun(file: f.name, first: nil, rendered: nil))
        continue
      }
      NSRunningApplication(processIdentifier: p.processIdentifier)?.activate()
      pause(0.3)
      let t0 = now()
      click(CGPoint(x: row.midX, y: row.midY))
      let s = watcher.settle(since: t0)
      result.open.append(OpenRun(file: f.name, first: s?.first, rendered: s?.last))
      log("  open \(f.name) (round \(round)): first change \(ms(s?.first)), rendered \(ms(s?.last))")
      pause(0.5)
    }
  }
  await watcher.stop()
  result.memoryAfterOpen = memory(p.processIdentifier, newSince: before).bytes
  quit(p)
  return result
}


// MARK: - Load benchmark (Orangery only): `run.sh load`
//
// How Orangery holds up while agents work: keystroke echo in the active
// terminal, opening files and following a file an agent rewrites, plus CPU,
// first idle, then with 5 tabs flooding output, then also with a flood of
// file changes (like an npm install) in the open folder.

let loadProject = base.appendingPathComponent("load-project")
let loadProfile = base.appendingPathComponent("profiles/orangery-load")
let echoSamples = Int(ProcessInfo.processInfo.environment["BENCH_ECHO_SAMPLES"] ?? "") ?? 30
let busyTabs = 5
/// The terminal area with no file open: right of the tree, below the tab bar.
let terminalCrop = CGRect(x: 0.22, y: 0.12, width: 0.76, height: 0.88)
/// Everything right of the tree (which a file flood keeps changing).
let contentCrop = CGRect(x: 0.22, y: 0.04, width: 0.76, height: 0.94)

func makeLoadProject() throws {
  let fm = FileManager.default
  try? fm.removeItem(at: loadProject)
  try fm.createDirectory(at: loadProject.appendingPathComponent("src"), withIntermediateDirectories: true)
  for f in files.prefix(3) {
    try fm.copyItem(at: project.appendingPathComponent(f.name), to: loadProject.appendingPathComponent(f.name))
  }
  try liveText(0).write(to: loadProject.appendingPathComponent("live.txt"), atomically: true, encoding: .utf8)
  try "node_modules/\n".write(to: loadProject.appendingPathComponent(".gitignore"), atomically: true, encoding: .utf8)
  // A git repository, so the tree's change markers (git status) work too.
  let git = "/usr/bin/git"
  if fm.isExecutableFile(atPath: git) && ProcessInfo.processInfo.environment["BENCH_NO_GIT"] != "1" {
    for args in [["init", "-q"], ["add", "-A"], ["-c", "user.name=bench", "-c", "user.email=bench@example.invalid",
      "commit", "-qm", "fixture"]] {
      let p = Process()
      p.executableURL = URL(fileURLWithPath: git)
      p.arguments = ["-C", loadProject.path] + args
      p.standardOutput = FileHandle.nullDevice
      p.standardError = FileHandle.nullDevice
      try p.run()
      p.waitUntilExit()
    }
  }
}

/// Two very different versions of the "agent's" file, so each rewrite changes the preview a lot.
func liveText(_ i: Int) -> String {
  (0..<60).map { n in i % 2 == 0 ? "alpha line \(n) the quick brown fox" : "OMEGA ROW \(n) ==== #### ==== ####" }
    .joined(separator: "\n") + "\n"
}

/// Saved tabs for a launch: an echo tab (`cat`), and `busy` tabs that print a
/// 300 KB file in a loop. Restored tabs start when first shown.
func writeLoadSessions(busy: Int) throws {
  try? FileManager.default.removeItem(at: loadProfile)
  try FileManager.default.createDirectory(at: loadProfile, withIntermediateDirectories: true)
  func tab(_ name: String, _ command: String) -> [String: Any] {
    ["profile": ["name": name, "command": command, "resume": ""], "folder": loadProject.path, "name": name,
     "tabId": UUID().uuidString.lowercased()]
  }
  let flood = "while true; do cat '\(loadProject.appendingPathComponent("big.ts").path)'; done"
  let tabs = [tab("echo", "cat")] + (0..<busy).map { tab("busy \($0 + 1)", flood) }
  let state: [String: Any] = [
    "version": 1, "root": loadProject.path, "recents": [loadProject.path], "sessions": tabs,
    "active": [loadProject.path: 0],
  ]
  try JSONSerialization.data(withJSONObject: state).write(to: loadProfile.appendingPathComponent("sessions.json"))
}

func key(_ code: CGKeyCode, command: Bool = false) {
  for down in [true, false] {
    let e = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)
    // Always set the flags: an event without them inherits a Command a
    // previous shortcut left, and typed letters become ⌘-shortcuts.
    e?.flags = command ? .maskCommand : []
    e?.post(tap: .cghidEventTap)
    usleep(8_000)
  }
}

/// Types `text`, one key event per character (WebKit takes only the first
/// character of a multi-character event), as fast as a quick typist.
func type(_ text: String) {
  for ch in text.utf16 {
    for down in [true, false] {
      let e = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)
      e?.keyboardSetUnicodeString(stringLength: 1, unicodeString: [ch])
      e?.flags = []
      e?.post(tap: .cghidEventTap)
    }
    usleep(2_000)
  }
}

/// The window being measured, for screenshots of misses (see `snapshot`).
nonisolated(unsafe) var debugWindow: CGWindowID?
nonisolated(unsafe) var debugShots = 0

/// Saves a screenshot of the measured window when something wasn't seen,
/// so a miss can be told apart from a slow app (at most 12 per run).
func snapshot(_ why: String) {
  guard let id = debugWindow, debugShots < 12 else { return }
  debugShots += 1
  let p = Process()
  p.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
  let file = resultsDir.appendingPathComponent("miss-\(debugShots)-\(why).png")
  p.arguments = ["-x", "-o", "-l", String(id), file.path]
  try? p.run()
  p.waitUntilExit()
  log("  missed (\(why)): \(file.lastPathComponent)")
}

/// Keystroke → echo on screen, for `echoSamples` bursts of 32 wide letters
/// (enough pixels to tell from a blinking cursor), each line ended with Return.
func echoLatency(_ watcher: FrameWatcher, samples: Int = echoSamples) -> [Double] {
  var out: [Double] = []
  for _ in 0..<samples {
    let text = String((0..<32).map { _ in ["M", "W", "H", "B"].randomElement()! })
    let t0 = now()
    watcher.arm(minCount: 40, since: t0)
    type(text)
    if let d = watcher.firstChange(since: t0, minCount: 40, timeout: 10) { out.append(d) } else { snapshot("echo") }
    pause(0.15)
    key(36)  // Return
    pause(0.35)
  }
  return out
}

let timebase: Double = {
  var tb = mach_timebase_info()
  mach_timebase_info(&tb)
  return Double(tb.numer) / Double(tb.denom)
}()

func cpuSeconds(_ pids: Set<pid_t>) -> Double {
  pids.reduce(0) { sum, pid in
    var info = rusage_info_v4()
    let r = withUnsafeMutablePointer(to: &info) {
      $0.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) { proc_pid_rusage(pid, RUSAGE_INFO_V4, $0) }
    }
    return r == 0 ? sum + Double(info.ri_user_time + info.ri_system_time) * timebase / 1e9 : sum
  }
}

/// CPU of the app and its helpers over `seconds`, in % of one core.
func cpuPercent(_ root: pid_t, newSince before: Set<pid_t>, seconds: Double = 5) -> Double {
  var pids = Set(family(root))
  for pid in allPids() where !before.contains(pid) && processName(pid).contains("WebKit") { pids.insert(pid) }
  let (c0, t0) = (cpuSeconds(pids), now())
  pause(seconds)
  return (cpuSeconds(pids) - c0) / (now() - t0) * 100
}

/// Writes and deletes files in the open folder as fast as it can, like a
/// dependency install: most in a gitignored node_modules, some in src.
final class FileFlood: @unchecked Sendable {
  private let lock = NSLock()
  private var stopped = false
  private var ops = 0

  init(root: URL) {
    Thread { [self] in run(root) }.start()
  }

  private func run(_ root: URL) {
    let fm = FileManager.default
    let data = Data(repeating: 65, count: 2_000)
    var round = 0
    while !isStopped {
      let deps = root.appendingPathComponent("node_modules/pkg\(round % 20)")
      let gen = root.appendingPathComponent("src/gen")
      try? fm.createDirectory(at: deps, withIntermediateDirectories: true)
      try? fm.createDirectory(at: gen, withIntermediateDirectories: true)
      for i in 0..<500 { fm.createFile(atPath: deps.appendingPathComponent("f\(i).js").path, contents: data) }
      for i in 0..<50 { fm.createFile(atPath: gen.appendingPathComponent("g\(i).ts").path, contents: data) }
      try? fm.removeItem(at: deps)
      try? fm.removeItem(at: gen)
      round += 1
      lock.lock()
      ops += 1_100
      lock.unlock()
    }
  }

  private var isStopped: Bool {
    lock.lock()
    defer { lock.unlock() }
    return stopped
  }

  func stop() {
    lock.lock()
    stopped = true
    lock.unlock()
  }

  var count: Int {
    lock.lock()
    defer { lock.unlock() }
    return ops
  }
}

/// Rewrites live.txt `count` times (as an agent would) and times each change in the preview.
func liveUpdates(_ watcher: FrameWatcher, count: Int = 12) -> [Double] {
  let file = loadProject.appendingPathComponent("live.txt")
  var out: [Double] = []
  for i in 1...count {
    let t0 = now()
    try? liveText(i).write(to: file, atomically: true, encoding: .utf8)
    if let d = watcher.firstBigChange(since: t0, timeout: 15) { out.append(d) } else { snapshot("live") }
    pause(0.7)
  }
  return out
}

/// Finds `name` in the tree, brings the app to the front and clicks it.
/// Returns the moment of the click (time it from there, not from before the
/// search and the wait), or nil if the row wasn't found.
func clickRow(_ pid: pid_t, _ name: String, _ window: CGRect) -> Double? {
  // WebKit builds its accessibility tree once a client asks: retry a while.
  var found: CGRect?
  for _ in 0..<15 {
    // The window's current frame: it may have moved since it first appeared.
    let frame = mainWindow(of: pid)?.frame ?? window
    found = treeRow(pid: pid, name: name, window: frame)
    if found != nil { break }
    pause(0.2)
  }
  guard let row = found else {
    snapshot("row-\(name)")
    return nil
  }
  NSRunningApplication(processIdentifier: pid)?.activate()
  pause(0.2)
  let at = now()
  click(CGPoint(x: row.midX, y: row.midY))
  return at
}

/// Clicks small/medium/big in turn, three rounds; time to rendered (and,
/// in `firsts`, to the first visible change).
func openTimes(_ pid: pid_t, _ window: CGRect, _ watcher: FrameWatcher, firsts: inout [Double]) -> [Double] {
  var out: [Double] = []
  for _ in 0..<3 {
    for f in files.prefix(3) {
      guard let t0 = clickRow(pid, f.name, window) else { continue }
      if let s = watcher.settle(since: t0, timeout: 15) {
        out.append(s.last)
        firsts.append(s.first)
      } else {
        snapshot("open-\(f.name)")
      }
      pause(0.3)
    }
  }
  return out
}

struct Phase: Codable {
  var name: String
  var echo: [Double] = []
  var cpu: Double?
  var open: [Double] = []
  var openFirst: [Double] = []
  var live: [Double] = []
  var memory: UInt64?
  var fileOps: Int?
}

func pct(_ xs: [Double], _ q: Double) -> Double? {
  let s = xs.sorted()
  return s.isEmpty ? nil : s[min(s.count - 1, Int(Double(s.count) * q))]
}

func launchLoad(busy: Int) async throws -> (Process, Set<pid_t>, (id: CGWindowID, frame: CGRect)) {
  try writeLoadSessions(busy: busy)
  let app = AppUnderTest(
    name: "Orangery", bundleId: "ch.hiltbrunner.orangery", executable: apps[0].executable, ownerName: "Orangery",
    profile: loadProfile, arguments: [], environment: ["ORANGERY_CONFIG_DIR": loadProfile.path])
  let before = Set(allPids())
  let p = try launch(app)
  var window: (id: CGWindowID, frame: CGRect)?
  let t0 = now()
  while window == nil && now() - t0 < 30 {
    window = mainWindow(of: p.processIdentifier)
    pause(0.05)
  }
  guard let w = window else { throw NSError(domain: "bench", code: 2, userInfo: [NSLocalizedDescriptionKey: "no window"]) }
  NSRunningApplication(processIdentifier: p.processIdentifier)?.activate()
  debugWindow = w.id
  // Turn on the app's accessibility tree (WebKit builds it on demand) so
  // files can be found in the tree.
  let axApp = AXUIElementCreateApplication(p.processIdentifier)
  AXUIElementSetAttributeValue(axApp, "AXManualAccessibility" as CFString, kCFBooleanTrue)
  AXUIElementSetAttributeValue(axApp, "AXEnhancedUserInterface" as CFString, kCFBooleanTrue)
  _ = treeRow(pid: p.processIdentifier, name: "-", window: w.frame)
  // The login shell starts and runs `cat`.
  pause(5)
  return (p, before, w)
}

func runLoad() async throws -> String {
  try makeProject()
  try makeLoadProject()
  var phases: [Phase] = []

  // Launch 1: idle.
  do {
    log("Load: idle")
    let (p, before, w) = try await launchLoad(busy: 0)
    var phase = Phase(name: "Idle")
    let term = FrameWatcher(crop: terminalCrop)
    try await term.start(window: w.id)
    phase.echo = echoLatency(term)
    await term.stop()
    phase.cpu = cpuPercent(p.processIdentifier, newSince: before)
    let content = FrameWatcher(crop: contentCrop)
    try await content.start(window: w.id)
    phase.open = openTimes(p.processIdentifier, w.frame, content, firsts: &phase.openFirst)
    if clickRow(p.processIdentifier, "live.txt", w.frame) != nil {
      pause(1.5)
      phase.live = liveUpdates(content)
    }
    await content.stop()
    phase.memory = memory(p.processIdentifier, newSince: before).bytes
    phases.append(phase)
    quit(p)
  }

  // Launch 2: busy terminals, then a file flood on top.
  do {
    log("Load: \(busyTabs) busy terminals")
    let (p, before, w) = try await launchLoad(busy: busyTabs)
    // Show each busy tab once so it starts, then back to the echo tab.
    let digits: [CGKeyCode] = [18, 19, 20, 21, 23, 22]
    for i in 1...busyTabs {
      key(digits[i], command: true)
      pause(1.0)
    }
    key(digits[0], command: true)
    pause(3)
    var busy = Phase(name: "\(busyTabs) terminals flooding output")
    let term = FrameWatcher(crop: terminalCrop)
    try await term.start(window: w.id)
    busy.echo = echoLatency(term)
    busy.cpu = cpuPercent(p.processIdentifier, newSince: before)
    busy.memory = memory(p.processIdentifier, newSince: before).bytes
    phases.append(busy)

    log("Load: + file flood")
    let flood = FileFlood(root: loadProject)
    pause(2)
    var both = Phase(name: "+ file flood (npm install-like)")
    both.echo = echoLatency(term)
    await term.stop()
    both.cpu = cpuPercent(p.processIdentifier, newSince: before)
    let content = FrameWatcher(crop: contentCrop)
    try await content.start(window: w.id)
    both.open = openTimes(p.processIdentifier, w.frame, content, firsts: &both.openFirst)
    if clickRow(p.processIdentifier, "live.txt", w.frame) != nil {
      pause(1.5)
      both.live = liveUpdates(content)
    }
    await content.stop()
    both.memory = memory(p.processIdentifier, newSince: before).bytes
    flood.stop()
    both.fileOps = flood.count
    phases.append(both)
    quit(p)
  }

  let stamp = ISO8601DateFormatter().string(from: Date()).replacingOccurrences(of: ":", with: "-")
  let enc = JSONEncoder()
  enc.outputFormatting = [.prettyPrinted, .sortedKeys]
  try enc.encode(phases).write(to: resultsDir.appendingPathComponent("load-\(stamp).json"))
  var md = "# Orangery under load\n\n"
  md += "Measured \(ISO8601DateFormatter().string(from: Date())) (\(powerState())), Orangery "
  md += "\((NSDictionary(contentsOfFile: "/Applications/Orangery.app/Contents/Info.plist")?["CFBundleShortVersionString"] as? String) ?? "?"). "
  md += "Echo: 32 typed letters → drawn in the active terminal (`cat`). Busy tabs print a 300 KB file in a loop. "
  md += "The file flood creates and deletes files in node_modules (gitignored) and src as fast as it can.\n\n"
  md += "| | " + phases.map(\.name).joined(separator: " | ") + " |\n|---|" + phases.map { _ in "---|" }.joined() + "\n"
  func row(_ label: String, _ value: (Phase) -> String) {
    md += "| \(label) | " + phases.map(value).joined(separator: " | ") + " |\n"
  }
  row("Keystroke echo, median") { ms(median($0.echo)) }
  row("Keystroke echo, 95th percentile") { ms(pct($0.echo, 0.95)) }
  row("Keystroke echo, worst") { ms($0.echo.max()) }
  row("Echo samples seen") { "\($0.echo.count)/\(echoSamples)" }
  row("CPU (app + WebKit), % of one core") { $0.cpu.map { String(format: "%.0f %%", $0) } ?? "–" }
  row("Open a file (3–300 KB), first change, median") { $0.openFirst.isEmpty ? "–" : ms(median($0.openFirst)) }
  row("Open a file (3–300 KB), settled, median") { $0.open.isEmpty ? "–" : ms(median($0.open)) }
  row("Agent rewrites the open file → preview, median") { $0.live.isEmpty ? "–" : ms(median($0.live)) }
  row("Agent rewrites the open file → preview, worst") { $0.live.isEmpty ? "–" : ms($0.live.max()) }
  row("Memory") { mb($0.memory) }
  row("File operations during the phase") { $0.fileOps.map { "\($0)" } ?? "–" }
  try md.write(to: resultsDir.appendingPathComponent("load-\(stamp).md"), atomically: true, encoding: .utf8)
  return md
}


// MARK: - Freeze probe: `run.sh freeze`
//
// Reproduces the 5-tab flood and records where the time goes: CPU per
// process (the app, WebKit's page process, GPU, network), `sample` call
// stacks of each, and keystroke echo with long timeouts.

func powerState() -> String {
  let p = Process()
  let pipe = Pipe()
  p.executableURL = URL(fileURLWithPath: "/usr/bin/pmset")
  p.arguments = ["-g", "batt"]
  p.standardOutput = pipe
  try? p.run()
  p.waitUntilExit()
  let batt = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
  let source = batt.contains("AC Power") ? "on power" : "on battery"
  return ProcessInfo.processInfo.isLowPowerModeEnabled ? "\(source), Low Power Mode on" : source
}

/// CPU seconds of each thread of `pid`, by thread id, with its name (the
/// main thread has none; it is listed first).
func threadTimes(_ pid: pid_t) -> [UInt64: (name: String, seconds: Double)] {
  var ids = [UInt64](repeating: 0, count: 1024)
  let bytes = proc_pidinfo(pid, PROC_PIDLISTTHREADS, 0, &ids, Int32(ids.count * MemoryLayout<UInt64>.size))
  guard bytes > 0 else { return [:] }
  var out: [UInt64: (String, Double)] = [:]
  for (i, id) in ids.prefix(Int(bytes) / MemoryLayout<UInt64>.size).enumerated() {
    var info = proc_threadinfo()
    let size = Int32(MemoryLayout<proc_threadinfo>.size)
    guard proc_pidinfo(pid, PROC_PIDTHREADINFO, id, &info, size) == size else { continue }
    var name = withUnsafeBytes(of: info.pth_name) { raw in
      String(decoding: raw.prefix { $0 != 0 }, as: UTF8.self)
    }
    if name.isEmpty { name = i == 0 ? "(main thread)" : "(unnamed)" }
    out[id] = (name, Double(info.pth_user_time + info.pth_system_time) / 1e9)
  }
  return out
}

/// The busiest threads of each process over `seconds`, in % of one core.
func busiestThreads(_ pids: [pid_t], seconds: Double) -> [(process: String, thread: String, percent: Double)] {
  let before = pids.map { threadTimes($0) }
  let t0 = now()
  pause(seconds)
  let wall = now() - t0
  var out: [(String, String, Double)] = []
  for (i, pid) in pids.enumerated() {
    for (id, t) in threadTimes(pid) {
      let was = before[i][id]?.seconds ?? 0
      let pct = (t.seconds - was) / wall * 100
      if pct >= 3 { out.append(("\(processName(pid)) (\(pid))", t.name, pct)) }
    }
  }
  return out.sorted { $0.2 > $1.2 }
}

func cpuPerProcess(_ pids: [pid_t], seconds: Double) -> [(pid: pid_t, name: String, percent: Double)] {
  let before = pids.map { cpuSeconds([$0]) }
  let t0 = now()
  pause(seconds)
  let wall = now() - t0
  return pids.enumerated().map { i, pid in (pid, processName(pid), (cpuSeconds([pid]) - before[i]) / wall * 100) }
}

func runFreeze() async throws -> String {
  try makeProject()
  try makeLoadProject()
  let dir = resultsDir.appendingPathComponent(
    "freeze-" + ISO8601DateFormatter().string(from: Date()).replacingOccurrences(of: ":", with: "-"))
  try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
  var md = "# Freeze probe: \(busyTabs) tabs flooding output\n\nPower: \(powerState()).\n\n"

  let (p, before, w) = try await launchLoad(busy: busyTabs)
  let term = FrameWatcher(crop: terminalCrop)
  try await term.start(window: w.id)
  let idle = echoLatency(term, samples: 8)
  md += "Echo before the floods start: \(idle.map { ms($0) }.joined(separator: ", "))\n\n"

  let digits: [CGKeyCode] = [18, 19, 20, 21, 23, 22]
  for i in 1...busyTabs {
    key(digits[i], command: true)
    pause(1.0)
  }
  key(digits[0], command: true)
  pause(5)

  var pids = family(p.processIdentifier)
  for pid in allPids() where !before.contains(pid) && processName(pid).contains("WebKit") { pids.append(pid) }
  pids = Array(Set(pids)).sorted()
  let cpu = cpuPerProcess(pids, seconds: 5)
  md += "| Process | CPU, % of one core |\n|---|---|\n"
  for c in cpu.sorted(by: { $0.percent > $1.percent }) {
    md += "| \(c.name) (\(c.pid)) | \(String(format: "%.0f %%", c.percent)) |\n"
  }

  md += "\n| Process | Thread | CPU, % of one core |\n|---|---|---|\n"
  for t in busiestThreads(pids, seconds: 5).prefix(15) {
    md += "| \(t.process) | \(t.thread) | \(String(format: "%.0f %%", t.percent)) |\n"
  }

  // Call stacks of the busy processes, sampled together for 4 s.
  var samplers: [Process] = []
  for c in cpu where c.percent > 5 {
    let s = Process()
    // Hardened processes (WebKit's helpers, a signed app) can only be sampled
    // as root: `run.sh freeze` asks for the password once (sudo -v).
    s.executableURL = URL(fileURLWithPath: "/usr/bin/sudo")
    let file = dir.appendingPathComponent("sample-\(c.name)-\(c.pid).txt")
    s.arguments = ["-n", "/usr/bin/sample", String(c.pid), "4", "-mayDie", "-file", file.path]
    s.standardOutput = FileHandle.nullDevice
    s.standardError = FileHandle.nullDevice
    try? s.run()
    samplers.append(s)
  }
  let loaded = echoLatency(term, samples: 8)
  for s in samplers { s.waitUntilExit() }
  await term.stop()
  md += "\nEcho with the floods running (10 s timeout): "
  md += loaded.isEmpty ? "none within 10 s" : loaded.map { ms($0) }.joined(separator: ", ")
  md += " (\(loaded.count)/8 seen)\n\nCall stacks: `sample-*.txt` in this folder.\n"
  quit(p)
  try md.write(to: dir.appendingPathComponent("report.md"), atomically: true, encoding: .utf8)
  return md + "\nSaved to \(dir.path)\n"
}


// MARK: - Open probe: `run.sh openprobe`
//
// What happens on screen after clicking a file, with no terminal tab and with
// one idle terminal: every frame change for 800 ms.

func writeTabs(_ n: Int) throws {
  try writeLoadSessions(busy: 0)
  if n == 0 {
    let file = loadProfile.appendingPathComponent("sessions.json")
    var state = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as! [String: Any]
    state["sessions"] = []
    state["active"] = [:] as [String: Any]
    try JSONSerialization.data(withJSONObject: state).write(to: file)
  }
}

func runOpenProbe() async throws -> String {
  try makeProject()
  try makeLoadProject()
  var md = "# Open probe\n\nPower: \(powerState()).\n"
  for tabs in [0, 1] {
    try writeTabs(tabs)
    let app = AppUnderTest(
      name: "Orangery", bundleId: "ch.hiltbrunner.orangery", executable: apps[0].executable, ownerName: "Orangery",
      profile: loadProfile, arguments: [], environment: ["ORANGERY_CONFIG_DIR": loadProfile.path])
    let p = try launch(app)
    var w: (id: CGWindowID, frame: CGRect)?
    for _ in 0..<300 where w == nil {
      w = mainWindow(of: p.processIdentifier)
      pause(0.05)
    }
    guard let win = w else { throw NSError(domain: "bench", code: 3) }
    debugWindow = win.id
    let axApp = AXUIElementCreateApplication(p.processIdentifier)
    AXUIElementSetAttributeValue(axApp, "AXManualAccessibility" as CFString, kCFBooleanTrue)
    AXUIElementSetAttributeValue(axApp, "AXEnhancedUserInterface" as CFString, kCFBooleanTrue)
    pause(5)
    let watcher = FrameWatcher(crop: contentCrop)
    try await watcher.start(window: win.id)
    md += "\n## \(tabs == 0 ? "No terminal tab" : "One idle terminal tab (`cat`)")\n\n"
    for (i, name) in ["small.ts", "medium.ts", "small.ts", "big.ts", "medium.ts", "small.ts"].enumerated() {
      // Click 5 (medium.ts again): save its frames.
      if i == 4, let dir = ProcessInfo.processInfo.environment["BENCH_FRAMES"] {
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        watcher.saveDir = URL(fileURLWithPath: dir)
      }
      watcher.saveSince = now() + 0.2
      guard let t0 = clickRow(p.processIdentifier, name, win.frame) else { continue }
      watcher.saveSince = t0
      let tl = watcher.timeline(since: t0, seconds: 0.8)
      md += "- click \(i + 1) `\(name)`: " + tl.map { String(format: "%.0f ms (%.1f%%)", $0.0 * 1000, $0.1 * 100) }
        .joined(separator: ", ") + "\n"
      watcher.saveDir = nil
      pause(0.6)
    }
    await watcher.stop()
    quit(p)
    if ProcessInfo.processInfo.environment["BENCH_FRAMES"] != nil { break }
  }
  let file = resultsDir.appendingPathComponent(
    "openprobe-" + ISO8601DateFormatter().string(from: Date()).replacingOccurrences(of: ":", with: "-") + ".md")
  try md.write(to: file, atomically: true, encoding: .utf8)
  return md
}

// MARK: - Report

func report(_ results: [AppResult]) -> String {
  var md = "# Orangery vs VS Code\n\n"
  md += "Measured \(ISO8601DateFormatter().string(from: Date())) on \(Host.current().localizedName ?? "this Mac"), "
  md += "macOS \(ProcessInfo.processInfo.operatingSystemVersionString). "
  md += results.map { "\($0.app) \($0.version)" }.joined(separator: ", ") + ".\n\n"
  md += "Medians. Startup: first launch, then the median of the later ones. Timed from outside: "
  md += "window = on screen, ready = window content stopped changing, rendered = last real change after the click.\n\n"
  md += "| | " + results.map(\.app).joined(separator: " | ") + " |\n|---|" + results.map { _ in "---|" }.joined() + "\n"
  func row(_ label: String, _ value: (AppResult) -> String) {
    md += "| \(label) | " + results.map(value).joined(separator: " | ") + " |\n"
  }
  row("Startup to window, first launch") { ms($0.startup.first?.window) }
  row("Startup to window, later launches") { ms(median($0.startup.dropFirst().compactMap(\.window))) }
  row("Startup to ready, first launch") { ms($0.startup.first?.ready) }
  row("Startup to ready, later launches") { ms(median($0.startup.dropFirst().compactMap(\.ready))) }
  for f in files {
    row("Open \(f.label) file, rendered") { r in ms(median(r.open.filter { $0.file == f.name }.compactMap(\.rendered))) }
  }
  row("Memory, folder open and idle") { mb(median($0.startup.map { Double($0.memory) }).map { UInt64($0) }) }
  row("Memory after opening the files") { mb($0.memoryAfterOpen) }
  row("Processes") { "\($0.startup.last?.processes ?? 0)" }
  md += "\nOrangery's preview shows at most the first 2 MB of a file (the 20 MB file is truncated); VS Code opens it whole.\n"
  return md
}

// MARK: - Main

@MainActor
func main() async {
  NSApplication.shared.setActivationPolicy(.accessory)
  // BENCH_DRY=1: only the project, the profiles and a memory reading of this process.
  if ProcessInfo.processInfo.environment["BENCH_DRY"] == "1" {
    let before = Set(allPids())
    do {
      try makeProject()
      try freshProfiles()
    } catch {
      log("Failed: \(error)")
      exit(1)
    }
    let m = memory(getpid(), newSince: before)
    do {
      try makeLoadProject()
      try writeLoadSessions(busy: busyTabs)
    } catch {
      log("Failed: \(error)")
      exit(1)
    }
    let flood = FileFlood(root: loadProject)
    let busiest = busiestThreads([getpid()], seconds: 1)
    let cpu = cpuPercent(getpid(), newSince: before, seconds: 1)
    flood.stop()
    for t in busiest { log("dry run thread: \(t.process) \(t.thread) \(Int(t.percent)) %") }
    log("dry run: file flood did \(flood.count) operations in 2 s; this process used \(Int(cpu)) % CPU")
    log("dry run: project and profiles in \(base.path); responsible-pid lookup \(responsibleFor == nil ? "missing" : "found"); this process \(mb(m.bytes)) in \(m.processes) process(es)")
    exit(0)
  }
  for app in apps where !NSRunningApplication.runningApplications(withBundleIdentifier: app.bundleId).isEmpty {
    log("Quit \(app.name) first (it's running), then run this again.")
    exit(1)
  }
  for app in apps where !FileManager.default.isExecutableFile(atPath: app.executable) {
    log("\(app.name) isn't installed at \(app.executable).")
    exit(1)
  }
  if !CGPreflightScreenCaptureAccess() {
    CGRequestScreenCaptureAccess()
    log("Allow Screen Recording for this terminal (System Settings › Privacy & Security), quit and reopen it, run again.")
    exit(1)
  }
  let prompt = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
  if !AXIsProcessTrustedWithOptions(prompt) {
    log("Allow Accessibility for this terminal (System Settings › Privacy & Security), then run again.")
    exit(1)
  }
  if CommandLine.arguments.dropFirst().first == "openprobe" {
    do {
      try FileManager.default.createDirectory(at: resultsDir, withIntermediateDirectories: true)
      print(try await runOpenProbe())
    } catch {
      log("Failed: \(error)")
      exit(1)
    }
    return
  }
  if CommandLine.arguments.dropFirst().first == "freeze" {
    do {
      try FileManager.default.createDirectory(at: resultsDir, withIntermediateDirectories: true)
      print(try await runFreeze())
    } catch {
      log("Failed: \(error)")
      exit(1)
    }
    return
  }
  if CommandLine.arguments.dropFirst().first == "load" {
    do {
      try FileManager.default.createDirectory(at: resultsDir, withIntermediateDirectories: true)
      print(try await runLoad())
      log("Saved to \(resultsDir.path)")
    } catch {
      log("Failed: \(error)")
      exit(1)
    }
    return
  }
  do {
    try makeProject()
    try freshProfiles()
    try FileManager.default.createDirectory(at: resultsDir, withIntermediateDirectories: true)
    var results: [AppResult] = []
    for app in apps { results.append(try await bench(app)) }
    let stamp = ISO8601DateFormatter().string(from: Date()).replacingOccurrences(of: ":", with: "-")
    let enc = JSONEncoder()
    enc.outputFormatting = [.prettyPrinted, .sortedKeys]
    try enc.encode(results).write(to: resultsDir.appendingPathComponent("results-\(stamp).json"))
    let md = report(results)
    try md.write(to: resultsDir.appendingPathComponent("results-\(stamp).md"), atomically: true, encoding: .utf8)
    print(md)
    log("Saved to \(resultsDir.path)")
  } catch {
    log("Failed: \(error)")
    exit(1)
  }
}

await main()

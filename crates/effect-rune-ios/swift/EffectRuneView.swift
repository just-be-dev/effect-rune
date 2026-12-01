// The UIKit view that hosts an effect-rune app (crates/effect-rune-ios). Add this file and
// `include/effect_rune.h` (through the bridging header) to the app target, and link the app's
// Rust static library, which exports `effect_rune_app_new`.
//
// The view's layer is a `CAMetalLayer`; Rune draws into it on the main thread. A `CADisplayLink`
// steps frames while something moves and pauses otherwise; the Rust side wakes it (from any
// thread) when the script commits or a timer is due. Touches, size, safe area and light/dark
// appearance go to Rune; the keyed elements come back as accessibility elements (VoiceOver and
// XCUITest find a Kit button by its key as the accessibility identifier).

import QuartzCore
import UIKit

public final class EffectRuneView: UIView {
  override public static var layerClass: AnyClass { CAMetalLayer.self }

  // Read in `deinit` too, which Swift 6 treats as nonisolated; a UIView is freed on the main
  // thread, so these stay main-thread-only.
  nonisolated(unsafe) private var app: OpaquePointer?
  nonisolated(unsafe) private var link: CADisplayLink?
  nonisolated(unsafe) private var timer: Timer?
  private var drawnFrames = 0
  private var elementsAt = -1
  private var cachedElements: [UIAccessibilityElement] = []
  private var reportedStartup = false

  /// Called once with (first commit, first frame) in milliseconds since the app was attached.
  public var onStartup: ((Double, Double) -> Void)?

  override public init(frame: CGRect) {
    super.init(frame: frame)
    isMultipleTouchEnabled = true
    isOpaque = true
    backgroundColor = .systemBackground
    effect_rune_prewarm()
    registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: EffectRuneView, _: UITraitCollection) in
      guard let app = view.app else { return }
      effect_rune_app_dark(app, view.traitCollection.userInterfaceStyle == .dark)
      view.wake()
    }
    let center = NotificationCenter.default
    center.addObserver(
      self, selector: #selector(background), name: UIApplication.didEnterBackgroundNotification,
      object: nil)
    center.addObserver(
      self, selector: #selector(foreground), name: UIApplication.willEnterForegroundNotification,
      object: nil)
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

  deinit {
    link?.invalidate()
    timer?.invalidate()
    if let app { effect_rune_app_free(app) }
  }

  private var scale: CGFloat { window?.screen.scale ?? traitCollection.displayScale }

  override public func layoutSubviews() {
    super.layoutSubviews()
    let size = bounds.size
    guard size.width > 0, size.height > 0, window != nil else { return }
    let scale = self.scale
    contentScaleFactor = scale
    if let app {
      effect_rune_app_resize(app, Float(size.width), Float(size.height), Float(scale))
    } else {
      attach(size: size, scale: scale)
    }
    pushSafeArea()
    wake()
  }

  private func attach(size: CGSize, scale: CGFloat) {
    let ctx = Unmanaged.passRetained(WeakView(self)).toOpaque()
    let wakeFn: EffectRuneWakeFn = { ctx in
      let weak = Unmanaged<WeakView>.fromOpaque(ctx!).takeUnretainedValue()
      DispatchQueue.main.async { weak.view?.wake() }
    }
    let releaseFn: EffectRuneReleaseFn = { ctx in
      Unmanaged<WeakView>.fromOpaque(ctx!).release()
    }
    let layerPtr = Unmanaged.passUnretained(layer).toOpaque()
    app = effect_rune_app_new(
      layerPtr, Float(size.width), Float(size.height), Float(scale),
      traitCollection.userInterfaceStyle == .dark, wakeFn, releaseFn, ctx)
    if app == nil { NSLog("effect-rune: could not attach to the Metal layer") }
    let link = CADisplayLink(target: self, selector: #selector(tick))
    link.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
    link.add(to: .main, forMode: .common)
    self.link = link
  }

  override public func safeAreaInsetsDidChange() {
    super.safeAreaInsetsDidChange()
    pushSafeArea()
    wake()
  }

  private func pushSafeArea() {
    guard let app else { return }
    let insets = safeAreaInsets
    effect_rune_app_safe_area(
      app, Float(insets.top), Float(insets.right), Float(insets.bottom), Float(insets.left))
  }

  /// Wants a frame: unpauses the display link.
  public func wake() {
    link?.isPaused = false
  }

  @objc private func tick() {
    guard let app else { return }
    let step = effect_rune_app_frame(app)
    if step.drew {
      drawnFrames += 1
      reportStartup(app)
    }
    timer?.invalidate()
    timer = nil
    if !step.animating {
      link?.isPaused = true
      if step.wake_after >= 0 {
        timer = Timer.scheduledTimer(withTimeInterval: step.wake_after, repeats: false) { [weak self] _ in
          // Scheduled on the main run loop.
          MainActor.assumeIsolated { self?.wake() }
        }
      }
    }
  }

  private func reportStartup(_ app: OpaquePointer) {
    guard !reportedStartup else { return }
    var commit = -1.0
    var frame = -1.0
    effect_rune_app_startup(app, &commit, &frame)
    guard frame >= 0 else { return }
    reportedStartup = true
    onStartup?(commit, frame)
  }

  @objc private func background() {
    guard let app else { return }
    link?.isPaused = true
    effect_rune_app_detach(app)
  }

  @objc private func foreground() {
    setNeedsLayout()
    wake()
  }

  // MARK: Touches

  private func send(_ touches: Set<UITouch>, _ phase: UInt32) {
    guard let app else { return }
    for touch in touches {
      let point = touch.location(in: self)
      let id = UInt64(UInt(bitPattern: ObjectIdentifier(touch).hashValue))
      effect_rune_app_touch(app, id, phase, Float(point.x), Float(point.y), touch.timestamp)
    }
    wake()
  }

  override public func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
    send(touches, 0)
  }
  override public func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
    send(touches, 1)
  }
  override public func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
    send(touches, 2)
  }
  override public func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
    send(touches, 3)
  }

  // MARK: Accessibility

  private struct Element: Decodable {
    let key: String
    let role: String
    let label: String?
    let text: String
    let rect: [Double]
  }

  override public var isAccessibilityElement: Bool {
    get { false }
    set {}
  }

  override public var accessibilityElements: [Any]? {
    get {
      guard let app else { return [] }
      if elementsAt == drawnFrames { return cachedElements }
      guard let raw = effect_rune_app_elements(app) else { return [] }
      defer { effect_rune_string_free(raw) }
      let decoded =
        (try? JSONDecoder().decode([Element].self, from: Data(String(cString: raw).utf8))) ?? []
      cachedElements = decoded.map { element in
        let item = UIAccessibilityElement(accessibilityContainer: self)
        item.accessibilityIdentifier = element.key
        item.accessibilityLabel = element.label ?? element.text
        item.accessibilityValue = element.text
        item.accessibilityFrameInContainerSpace = CGRect(
          x: element.rect[0], y: element.rect[1], width: element.rect[2], height: element.rect[3])
        switch element.role {
        case "button": item.accessibilityTraits = .button
        case "text", "label", "statictext": item.accessibilityTraits = .staticText
        case "slider": item.accessibilityTraits = .adjustable
        default: break
        }
        return item
      }
      elementsAt = drawnFrames
      return cachedElements
    }
    set {}
  }
}

/// The wake callback's context: holds the view weakly, so a late wake after the view is gone does
/// nothing.
private final class WeakView {
  weak var view: EffectRuneView?
  init(_ view: EffectRuneView) { self.view = view }
}

import AppKit
import QuartzCore
import ScreenSaver

/// Glyphpaper's screen saver: each display shows its own live wallpaper, rendered by the
/// same Rust renderer as the app (src/saver.rs) into this view's CAMetalLayer.
///
/// Frames are drawn on demand. A display link tied to this view's screen wakes us, but we
/// only draw when the renderer says a frame is due, and pause the link entirely when
/// nothing will change (a photo after its opening transition).
@objc(GlyphpaperView)
final class GlyphpaperView: ScreenSaverView {
    /// A sublayer, not the view's own layer, and its delegate claims no window: wgpu skips
    /// drawing while the hosting window looks occluded, and the saver host's window (shown
    /// by macOS from another process) always does, which left the saver black.
    private let metalLayer = CAMetalLayer()
    private let layerDelegate = NoWindow()
    private var saver: OpaquePointer?
    private var link: CADisplayLink?
    /// Checks once a second whether the app changed this display's wallpaper.
    private var follow: Timer?
    private var due: CFTimeInterval = 0
    private var stopped = false
    /// Nothing changes until something wakes us (a still after its transition).
    private var idle = false
    private var lastTick: CFTimeInterval = 0

    override init?(frame: NSRect, isPreview: Bool) {
        super.init(frame: frame, isPreview: isPreview)
        setup()
    }

    required init?(coder: NSCoder) {
        super.init(coder: coder)
        setup()
    }

    override var wantsUpdateLayer: Bool { true }
    override func updateLayer() {}
    override func draw(_ rect: NSRect) {}
    override var hasConfigureSheet: Bool { false }

    private func setup() {
        wantsLayer = true
        layerContentsRedrawPolicy = .never
        animationTimeInterval = 1.0 / 60   // fallback only; the display link does the real work
        layer?.backgroundColor = CGColor(gray: 0, alpha: 1)
        let ml = metalLayer
        ml.delegate = layerDelegate
        ml.isOpaque = true
        ml.backgroundColor = CGColor(gray: 0, alpha: 1)
        ml.frame = bounds
        ml.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
        layer?.addSublayer(ml)
        DistributedNotificationCenter.default().addObserver(
            self, selector: #selector(willStop(_:)),
            name: Notification.Name("com.apple.screensaver.willstop"), object: nil)
    }

    deinit {
        DistributedNotificationCenter.default().removeObserver(self)
        link?.invalidate()
        follow?.invalidate()
        glyphpaper_saver_free(saver)
    }

    // MARK: size

    private var pixelSize: (UInt32, UInt32, CGFloat) {
        let backing = window?.backingScaleFactor ?? window?.screen?.backingScaleFactor ?? 1
        let w = UInt32(max(1, (bounds.width * backing).rounded()))
        let h = UInt32(max(1, (bounds.height * backing).rounded()))
        return (w, h, backing)
    }

    /// Pixels per point for glyph size. The System Settings preview is a small view of a
    /// whole screen, so it scales glyphs down to keep the same characters per screen.
    private var glyphScale: Float {
        let (_, _, backing) = pixelSize
        guard isPreview, let screen = window?.screen, screen.frame.width > 0 else { return Float(backing) }
        return Float(backing * bounds.width / screen.frame.width)
    }

    private var displayID: UInt32 {
        let key = NSDeviceDescriptionKey("NSScreenNumber")
        return (window?.screen?.deviceDescription[key] as? NSNumber)?.uint32Value ?? CGMainDisplayID()
    }

    /// Glyphpaper's own folder. The saver host is sandboxed with `$HOME` set to its
    /// container, so ask the user database for the real home.
    private static let dataDir: String = {
        if let dir = ProcessInfo.processInfo.environment["GLYPHPAPER_DATA_DIR"] { return dir }   // tests
        let home = getpwuid(getuid()).flatMap { String(cString: $0.pointee.pw_dir) } ?? NSHomeDirectory()
        return home + "/Library/Application Support/Glyphpaper"
    }()

    private func resized() {
        metalLayer.frame = bounds
        metalLayer.contentsScale = window?.backingScaleFactor ?? 1
        guard let saver else { return }
        let (w, h, _) = pixelSize
        glyphpaper_saver_resize(saver, w, h, glyphScale)
        wake()
    }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        resized()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        resized()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil, isAnimating, !stopped { begin() }
    }

    // MARK: lifecycle

    override func startAnimation() {
        super.startAnimation()
        stopped = false
        begin()
    }

    override func stopAnimation() {
        super.stopAnimation()
        end()
    }

    /// Load this display's wallpaper (fresh each time, so it's always the current one).
    private func begin() {
        guard window != nil, saver == nil else { wake(); return }
        metalLayer.contentsScale = window?.backingScaleFactor ?? 1
        let (w, h, _) = pixelSize
        let ptr = Unmanaged.passUnretained(metalLayer).toOpaque()
        saver = GlyphpaperView.dataDir.withCString {
            glyphpaper_saver_new(ptr, w, h, glyphScale, displayID, $0)
        }
        NSLog("Glyphpaper saver: start %dx%d scale %.2f display %u preview %d -> %@", w, h, glyphScale, displayID,
              isPreview ? 1 : 0, saver == nil ? "failed: " + String(cString: glyphpaper_saver_error()) : "ok")
        guard saver != nil else { return }
        let l = displayLink(target: self, selector: #selector(tick(_:)))   // follows this view's screen
        l.add(to: .main, forMode: .common)
        link = l
        // The app keeps changing wallpapers on its timer while the saver is up: follow it.
        let t = Timer(timeInterval: 1, repeats: true) { [weak self] _ in
            guard let self, let saver = self.saver, !self.stopped else { return }
            if glyphpaper_saver_check(saver) { self.wake() }
        }
        t.tolerance = 0.25
        RunLoop.main.add(t, forMode: .common)
        follow = t
        wake()
    }

    private func end() {
        link?.invalidate()
        link = nil
        follow?.invalidate()
        follow = nil
        glyphpaper_saver_free(saver)   // also stops a video's decoder
        saver = nil
    }

    private func wake() {
        due = 0
        idle = false
        animationTimeInterval = 1.0 / 60
        link?.isPaused = false
    }

    /// Draw if a frame is due; returns false once there's nothing more to do.
    private func drawIfDue(now: CFTimeInterval, slack: CFTimeInterval) {
        guard let saver, !stopped, !idle, now + slack >= due else { return }
        let wait = glyphpaper_saver_draw(saver)
        if wait.isNaN {
            NSLog("Glyphpaper saver: stopped: %@", String(cString: glyphpaper_saver_error()))
            end()                      // the renderer failed; don't keep calling it
        } else if wait.isInfinite {
            idle = true
            link?.isPaused = true      // nothing will change: no more wakeups
            animationTimeInterval = 1  // and the fallback timer barely ticks
        } else {
            due = now + wait
        }
    }

    @objc private func willStop(_ note: Notification) {
        // macOS 14+ keeps the legacyScreenSaver host alive after the saver is dismissed;
        // without this a video would keep decoding and drawing invisibly.
        stopped = true
        end()
        if !isPreview && ProcessInfo.processInfo.processName.hasPrefix("legacyScreenSaver") {
            DispatchQueue.main.asyncAfter(deadline: .now() + 2) { exit(0) }
        }
    }

    @objc private func tick(_ l: CADisplayLink) {
        lastTick = CACurrentMediaTime()
        // Draw up to half a refresh early so a due frame isn't pushed to the next vsync.
        drawIfDue(now: lastTick, slack: (l.targetTimestamp - l.timestamp) / 2)
    }

    override func animateOneFrame() {
        // The saver host doesn't always deliver display-link callbacks; the system's own
        // animation timer keeps it going then.
        let now = CACurrentMediaTime()
        if now - lastTick > 0.25 { drawIfDue(now: now, slack: 0.004) }
    }
}

/// The Metal layer's delegate: no window to report (see `metalLayer`), and no implicit
/// animations when the layer resizes.
final class NoWindow: NSObject, CALayerDelegate {
    @objc var window: NSWindow? { nil }
    func action(for layer: CALayer, forKey event: String) -> CAAction? { NSNull() }
}

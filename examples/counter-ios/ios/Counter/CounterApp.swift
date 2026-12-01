// The counter app: one EffectRuneView filling the window. The Rust static library
// (examples/counter-ios, built by build-rust.sh) holds the JS bundle and the app's Rune view.

import Darwin
import SwiftUI

@main
struct CounterApp: App {
  var body: some Scene {
    WindowGroup {
      EffectRuneSurface().ignoresSafeArea()
    }
  }
}

struct EffectRuneSurface: UIViewRepresentable {
  func makeUIView(context: Context) -> EffectRuneView {
    let view = EffectRuneView(frame: .zero)
    view.onStartup = { commit, frame in
      // Process start to now: what a user waits for, including dyld and UIKit launch.
      let launch = processAgeMs()
      print(
        String(
          format: "effect-rune startup: first commit %.1f ms, first frame %.1f ms, "
            + "process launch to first frame %.1f ms", commit, frame, launch))
      fflush(stdout)
    }
    return view
  }

  func updateUIView(_ uiView: EffectRuneView, context: Context) {}
}

/// Milliseconds since this process started (kinfo_proc's start time).
private func processAgeMs() -> Double {
  var info = kinfo_proc()
  var size = MemoryLayout<kinfo_proc>.stride
  var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
  guard sysctl(&mib, 4, &info, &size, nil, 0) == 0 else { return -1 }
  let start = info.kp_proc.p_un.__p_starttime
  var now = timeval()
  gettimeofday(&now, nil)
  let seconds = Double(now.tv_sec - start.tv_sec)
  let micros = Double(Int64(now.tv_usec) - Int64(start.tv_usec))
  return seconds * 1000 + micros / 1000
}

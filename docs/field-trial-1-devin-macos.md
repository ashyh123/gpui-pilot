# Field trial #1: Devin on macOS (2026-12-19)

Unaided agent run of the README quickstart on a Devin cloud macOS VM (macOS 26.6.2, Apple M4 Pro virtual, GUI session), against `4d5ab5e`. Verbatim report below; not a human stranger trial.

```text
Environment: macOS 26.6.2 (25G83), arm64, Apple M4 Pro (Virtual); GUI session available (WindowServer present, Chrome/desktop usable). Initially rustc and cargo were command not found; rustup was already installed. python3 was macOS Python 3.9.6; xcode-select -p was /Applications/Xcode.app/Contents/Developer. Git 2.50.1 and curl 8.7.1 were present. I ran the README-suggested rustup toolchain install 1.100.0 --profile minimal; it installed Rust/Cargo 1.100.0, but their binaries still were not on PATH. I used the installed toolchain binary directory for Rust/Cargo and the already-installed Homebrew Python 3.12.15.
What I tried: Fresh clone, then exactly:
./scripts/demo-race.sh --act2-only — initially failed on missing rustc, then failed on Python 3.9 lacking tomllib; after fixing both environment issues, passed and printed Timeline: .../race.oRLRkx/timeline.html.
./scripts/demo.sh — passed all 8 checks and exported a timeline.
./scripts/demo-race.sh — passed on the first try. Act 1 really hit delete-all-btn and verified Tasks: 0; Act 2 rejected the stale reference and verified Archived: 3. No Accessibility error appeared, so I did not need to grant permission. I cannot tell from this machine whether a completely clean consumer macOS account would behave the same.
Opened the step-3a timeline.html in Chrome. The REJECTED (stale_ref) row was immediately visible without scrolling, highlighted red as row #5. Expanding it showed raw JSON with "reason": "stale_ref". The sequence was understandable without external explanation, although the diff symbols required some guessing.
Did it work end to end? after fixing
Timings:
clone: 0.80 s
rustup toolchain install 1.100.0 --profile minimal: 3.81 s
first failed act2 attempt: 0.05 s
act2 attempt after Rust PATH fix: 0.21 s, failed on Python
first successful act2 run, including one-time archive/dependency download, builds, and test execution: 80.0 s total
cargo-reported first builds inside that run: CLI 6.28 s, demo app 24.61 s
./scripts/demo.sh after building: 4.45 s
full ./scripts/demo-race.sh after building: 5.56 s
Blockers and confusing points:
Missing rustc/cargo on PATH even after the README’s rustup command. Command: ./scripts/demo-race.sh --act2-only Output:
./scripts/demo-race.sh: line 40: rustc: command not found
Traceback (most recent call last):
  File "<string>", line 1, in <module>
IndexError: list index out of range
Use Rust 1.100.0 or newer for GPUI. Try rustup toolchain install 1.100.0 --profile minimal
Suggested fix: README should say to verify rustc --version and cargo --version after installation and explain the required PATH setup for Homebrew-installed rustup. The script could also avoid the confusing Python IndexError and use rustup run or the resolved toolchain binaries directly.
README says only “Python 3”, but the scripts require Python 3.11+ because they import tomllib. Command: ./scripts/demo-race.sh --act2-only Output:
Traceback (most recent call last):
  File "/Users/devin/repos/gpui-pilot-fieldtest/scripts/prepare-gpui.py", line 13, in <module>
    import tomllib
ModuleNotFoundError: No module named 'tomllib'
Suggested fix: state “Python 3.11 or newer” in the Quickstart and print a friendly version error before importing tomllib.
report.md contradicts the successful demo outcome. The act2 command printed ✓ Act 2 ... verified Archived: 3 and [race] PASS, but the generated report begins:
Result: FAILED (stale_ref: Window, focus or control changed. Observe again.)
 
Dispatched 1 actions, assertions passed 1/1, failed requests 1.
Suggested fix: distinguish an expected/recovered rejection from final failure, e.g. PASS (with expected stale_ref rejection) or summarize both the rejected probe and the verified retry.
Timeline notation was mostly clear, but +, ~, −, and after # were not explicitly defined in the page beyond a short note about input references. Suggested fix: add a small legend to timeline.html/timeline.md.
The README strongly warned that Act 1 needs Accessibility permission, but the full run succeeded here without any permission prompt or manual grant. Suggested fix: keep the warning, but phrase it as conditional and perhaps provide a preflight permission check with the exact terminal/application name to authorize.
What worked well: After the two environment fixes, every script passed without repository changes. The race demo is compelling: the platform timeline clearly showed the real pointer events hitting delete-all-btn in Act 1, then Pilot’s guarded click being rejected in Act 2 and the verified retry succeeding. The printed artifact paths were easy to find, the timeline loaded offline, rejection filtering/highlighting was obvious, and cached reruns were fast.
Would I use it again on my next UI change? yes, if the change were in a macOS GPUI application. The stale-reference protection and causal timeline solve a real UI-automation failure mode; the setup friction is mostly one-time. For non-GPUI or non-macOS UI work, the current compatibility limits make it inapplicable.
What would make it worth adopting: correct the Python/Rust setup documentation, add a doctor/preflight command that checks all prerequisites and Accessibility state before building, make reports distinguish expected rejections from failures, document the timeline legend, and reduce or cache the first-build/download cost. A small copy-pasteable environment-setup block for Homebrew rustup/macOS Python would have saved most of the friction I hit.
```

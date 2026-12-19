# Field trial #2: Devin (SWE-2.1) on macOS, retest after F1–F5 (2026-12-19)

Unaided agent retest on a Devin cloud macOS VM against `dc4888a`, after PRs #16–#22. Verbatim report below; not a human stranger trial.

```text
Environment:
sw_vers: ProductName: macOS, ProductVersion: 26.6.2, BuildVersion: 25G83
uname -m: arm64; CPU: Apple M4 Pro (Virtual)
GUI session: yes; WindowServer was running and the demo windows/Chrome were visible. DISPLAY=:0.
Initial toolchain:
$ rustc --version
bash: line 8: rustc: command not found
$ cargo --version
bash: line 9: cargo: command not found
$ python3 --version
Python 3.9.6
$ which -a python3
/usr/bin/python3
$ xcode-select -p
/Applications/Xcode.app/Contents/Developer
Caveat: this was not a completely pristine machine. Homebrew rustup and python@3.12 3.12.15 were already installed, although rustc/cargo were not on PATH; Python timing below is therefore an upgrade, not a first install.
What I tried:
Cloned the current latest main, commit dc4888a64544c450857f94a6d76b791c445020e9, into a fresh directory; remote main matched that commit.
Followed the README prerequisite instructions: brew install python@3.12, export PATH="$(brew --prefix rustup)/bin:$PATH", and rustup toolchain install 1.100.0 --profile minimal.
Ran, in order:
./scripts/demo-race.sh --act2-only — exit 0, [race] PASS
./scripts/demo.sh — exit 0, [smoke] PASS
./scripts/demo-race.sh — exit 0, [race] PASS
Full Act 1 did not hit a permission error. It printed:
Act 1: naive clicker hit delete-all-btn -> Tasks: 0 (DATA LOST)
Therefore I did not need to grant Accessibility permission and could not retest that recovery path.
Did it work end to end without manual environment fixes? only by following printed hints — specifically the README’s documented brew install python@3.12, Homebrew-rustup PATH export, and rustup toolchain install 1.100.0 --profile minimal. After that, all three demo commands passed without any undocumented workaround.
Timings:
Step
	
Real time

clone	3.97 s
brew install python@3.12	107.05 s
rustup toolchain install 1.100.0 --profile minimal	5.37 s
first CLI build inside first demo run	11.14 s
first demo-app build inside first demo run	37.74 s
./scripts/demo-race.sh --act2-only total, including first builds	53.82 s
./scripts/demo.sh	6.14 s
./scripts/demo-race.sh full run	5.70 s
report.md check: verbatim lines from step 3a:
Result: PASSED (1 stale action(s) refused and recovered)
 
Dispatched 1 actions, refused 1 stale action(s), assertions passed 1/1, failed requests 0.
Agrees with the terminal’s [race] PASS: yes.
Timeline legend present? yes. Both HTML and Markdown contain:
+ added · − removed · ~ changed · after #N = happened after input event N (ordering only, not causation)
I found the rejected row; verbatim from timeline.md:
| 5 | 2589.9 | pilot | input | click · archive-btn · REJECTED (stale_ref) |  |
Screenshots of the opened timeline.html and timeline.md are attached.
Blockers and confusing points: no step-3 command failed. These were the remaining friction points:
Rust was absent, and the README does not fully document installing rustup itself.
$ rustc --version
bash: line 8: rustc: command not found
$ cargo --version
bash: line 9: cargo: command not found
The README says to run rustup toolchain install 1.100.0 --profile minimal, but a truly new machine may not have rustup at all. Here Homebrew rustup was already installed but not on PATH; the README’s export hint fixed that. Suggested fix: explicitly say to install rustup first, for example brew install rustup, then show the PATH export and toolchain install.
Installing python@3.12 does not make python3 new. Before installation:
$ python3 --version
Python 3.9.6
$ which -a python3
/usr/bin/python3
After following the README exactly, python3 still printed Python 3.9.6, while python3.12 printed Python 3.12.16. The scripts worked because their preflight finds python3.12, but the README does not explain that. Suggested fix: state that the scripts auto-detect python3.12, or tell users to use PYTHON=/opt/homebrew/bin/python3.12 / the Homebrew libexec/bin PATH.
README registry wording is too broad. It says the first run “leaves your Cargo registry … untouched.” After the first build:
drwxr-xr-x@ 6 devin staff 192 Dec 19 02:08 /Users/devin/.cargo/registry
511M    /Users/devin/.cargo/registry
I understand the intended meaning is probably that the GPUI patch does not mutate the registry copy, but Cargo clearly created/populated the normal registry cache. Suggested fix: reword to “the patch is confined to target/; Cargo still uses its normal registry cache.”
README implies captured PNGs are reviewable from timeline.html, but the generated HTML had no PNG/screenshot reference.
$ grep -nE "png|screenshot|img" target/pilot-runs/race.367z9I/timeline.html
status:1
$ ls target/pilot-runs/race.367z9I
002.png
report.md
steps.json
timeline.html
timeline.jsonl
timeline.md
Suggested fix: either link/embed the PNG artifacts in timeline.html, or reword the README to say PNGs are sibling files / linked from report.md.
report.md is generated but never printed. The terminal output ends with:
[race] PASS
Timeline: /Users/devin/repos/gpui-pilot-fieldtest/target/pilot-runs/race.367z9I/timeline.html
I had to list the output directory to discover report.md. Suggested fix: print Report: .../report.md beside the timeline path.
What worked well: the preflight correctly selected Python 3.12 and the Homebrew rustup toolchain once installed; first builds were under a minute on this machine; repeat runs were about six seconds; Act 1 convincingly demonstrated the destructive stale-coordinate click; Act 2 clearly showed stale_ref rejection, re-observation, and verification of Archived: 3; the terminal, report.md, JSONL/HTML/Markdown timeline, and final pass state were consistent; the legend explicitly explains the diff symbols and ordering caveat.
Would I use it again on my next UI change? yes, if the target is a native macOS GPUI application. The stale-reference protection is the compelling feature: it prevented exactly the destructive wrong-click class it claims to prevent, while producing artifacts I could audit afterward. I would not use it for non-GPUI/web UI because the README is explicit that the native host is macOS/GPUI-specific.
What would make it worth adopting: a one-command bootstrap for Python/Rust or explicit Brewfile/mise setup; clearer Python and rustup installation instructions; README wording corrected around the Cargo registry and PNG artifacts; printed paths for every generated artifact; and ideally a documented accessibility-permission troubleshooting matrix naming exactly which executable/terminal macOS should trust.
```

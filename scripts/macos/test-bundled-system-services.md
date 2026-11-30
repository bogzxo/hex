# Test terminal activity and Quick Look in Hex.app

Run these checks in the logged-in Mac test session with its existing Accessibility, System Events automation, and Screen Recording permissions. Use the two `native/p6-system` revisions and put temporary worktrees under `/private/tmp`. Build the app as in [the selection service test](test-selection-service.md). Use its `test_root`, `app`, and `work` shell variables and run the fixture setup below before launching the isolated MCP-enabled Dawn.

## Shell integration and activity

Check the packaged resources and add these tasks before starting Dawn:

```bash
shell_assets="$app/Contents/Resources/Assets/terminal/shell"
test -f "$shell_assets/zsh/.zshenv"
test -f "$shell_assets/zsh/.zshrc"
test -f "$shell_assets/dusk.zsh"
export SHELL=/bin/zsh
cat >"$work/tasks.hor" <<'HIDL'
let tasks = {
    p6_success: { command: "sleep 12; echo P6_SUCCESS", terminal: "panel" },
    p6_failure: { command: "sleep 12; echo P6_FAILURE; /bin/sh -c 'exit 7'", terminal: "panel" }
};
HIDL

active_for() {
    pmset -g assertions | grep -F "pid $1(" | grep -F 'Hex is running agents, tasks or terminal jobs'
}

type_in_test_window() {
    osascript - "$1" "$2" <<'APPLESCRIPT'
on run argv
    set testPID to (item 1 of argv) as integer
    set commandText to item 2 of argv
    with timeout of 10 seconds
        tell application "System Events"
            tell (first application process whose unix id is testPID)
                set frontmost to true
                keystroke commandText
                key code 36
            end tell
        end tell
    end timeout
end run
APPLESCRIPT
}
```

1. In Dawn's zsh terminal send `type dawn; sleep 12` with `hex_terminal_send {"text":"type dawn; sleep 12","wait":0}`. Check `hex_terminal_read` for `dawn is a shell function`. The integration restores or unsets `ZDOTDIR` after startup, so use the function as the probe. Poll `active_for "$hex_pid"` during the sleep and confirm one matching assertion. Poll again after the prompt returns. It must clear within five seconds with the terminal tab still open.
2. Call `hex_run_task {"name":"p6_success"}` and repeat the assertion check. Poll `hex_task_output {"name":"p6_success"}` for exit 0 and `P6_SUCCESS`. Leave the tab open and check the assertion clears. The log must have no `Using the process exit code` line for this run.
3. Send `sleep 30; touch "$PWD/dawn-ended"` to Dawn's terminal and use `hex_key {"keys":"Ctrl+Alt+Shift+D"}` to switch to hosted Dusk. Confirm the same PID still has an assertion. Run `type_in_test_window "$hex_pid" "type dawn; sleep 35; touch '$work/hosted-dusk-ended'"`. During overlap the PID has one assertion. Once `dawn-ended` appears, the assertion remains until `hosted-dusk-ended` appears, then clears within five seconds. MCP actions can switch the hosted window back to Dawn, so use `pmset` while Dusk is visible.
4. Launch standalone Dusk from the same bundle and check its own PID:

   ```bash
   "$app/Contents/MacOS/Hex" --dusk --window --profile zsh --cwd "$work" \
       --run "type dawn > '$work/standalone-integration'; sleep 12; touch '$work/standalone-ended'" \
       >"$test_root/dusk.log" 2>&1 &
   dusk_pid=$!
   ```

   Confirm the probe file says `dawn is a shell function` and `active_for "$dusk_pid"` succeeds during the sleep. Within five seconds after `standalone-ended` appears, the request must clear with Dusk alive. End that test PID after recording the result.
5. Restart just the isolated Dawn with both `HEX_HOME` and `DUSK_HOME` pointing to a new test home containing `settings.hor` with `let settings = { shell_integration: false };`. Run both tasks in turn. Each holds an assertion while sleeping. The log records the disabled integration reason once per task. `hex_task_output` reports exit 0 and 7 respectively with the expected output in the open tabs, and each assertion clears within five seconds while its tab is still open.

## PDF preview and Escape

Create a small PDF with a unique title in the workspace:

```bash
python3 - "$work/p6-quick-look.pdf" <<'PYTHON'
import pathlib, sys

stream = b"BT /F1 24 Tf 36 96 Td (P6 QUICK LOOK FIXTURE) Tj ET"
objects = [
    b"<< /Type /Catalog /Pages 2 0 R >>",
    b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 420 180] "
    b"/Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
    b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    b"<< /Length %d >>\nstream\n%s\nendstream" % (len(stream), stream),
]
pdf = bytearray(b"%PDF-1.4\n")
offsets = [0]
for index, obj in enumerate(objects, 1):
    offsets.append(len(pdf))
    pdf.extend(b"%d 0 obj\n%s\nendobj\n" % (index, obj))
xref = len(pdf)
pdf.extend(b"xref\n0 %d\n0000000000 65535 f \n" % len(offsets))
for offset in offsets[1:]:
    pdf.extend(b"%010d 00000 n \n" % offset)
pdf.extend(b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(offsets), xref))
pathlib.Path(sys.argv[1]).write_bytes(pdf)
PYTHON
```

1. Use `hex_ui_tree {"find":"p6-quick-look.pdf"}` and `hex_click` on that Explorer row. Send `hex_key {"keys":"Space"}`.
2. Use `window_titles "$hex_pid"` below to wait up to five seconds for a second window titled with `p6-quick-look`. Run the screenshot check below to verify the PDF content. A panel saying “No items selected” fails.
3. Send an actual Cocoa Escape key through `osascript` and poll the window titles again. The PDF window should disappear within three seconds and the editor should stay open in that PID. Repeat Space and Escape once to check that closing cleared the previous item.

```bash
window_titles() {
    osascript - "$1" <<'APPLESCRIPT'
on run argv
    set testPID to (item 1 of argv) as integer
    with timeout of 10 seconds
        tell application "System Events" to get name of every window of (first application process whose unix id is testPID)
    end timeout
end run
APPLESCRIPT
}

# Run while the PDF panel is still visible.
screencapture -x -m "$test_root/quick-look.png"
cat >"$test_root/check-pdf.swift" <<'SWIFT'
import Foundation
import Vision

let request = VNRecognizeTextRequest()
try VNImageRequestHandler(url: URL(fileURLWithPath: CommandLine.arguments[1])).perform([request])
let text = (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }.joined(separator: " ")
guard text.contains("P6 QUICK LOOK FIXTURE") else { exit(1) }
SWIFT
/usr/bin/swift "$test_root/check-pdf.swift" "$test_root/quick-look.png"

# Send Escape while Quick Look has focus.
osascript - "$hex_pid" <<'APPLESCRIPT'
on run argv
    set testPID to (item 1 of argv) as integer
    with timeout of 10 seconds
        tell application "System Events"
            set testProcess to first application process whose unix id is testPID
            tell testProcess
                set frontmost to true
                key code 53
            end tell
        end tell
    end timeout
end run
APPLESCRIPT
```

## Resident reopen fixture

Enable Stay Running (`persistent_process`) in the isolated profile before using the red close button to test resident reopen. With Stay Running disabled, closing the last window exits Hex. AppKit reopen should show a window in the same resident PID.

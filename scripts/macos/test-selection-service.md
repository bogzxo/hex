# Test a macOS selection service

Use the logged-in Mac test session with Accessibility and System Events automation already enabled for its runner. Do not request new permissions. A permission error or a missing replacing service blocks this smoke test.

Build `Hex.app` from the two `native/p6-system` worktrees. Run from the Hex worktree and set `engine` to the absolute path of the Horizon worktree.

```bash
export MSBUILDDISABLENODEREUSE=1
test_root="$(mktemp -d /private/tmp/hex-p6-selection.XXXXXX)"
HORIZON_ROOT="$engine" scripts/macos/make-app.sh --arch arm64 --out "$test_root/out" -- -nr:false
app="$test_root/out/Hex.app"
work="$test_root/work"
mkdir -p "$work"
printf 'before mixed case after\n' > "$work/selection.txt"

export HEX_HOME="$test_root/home" DUSK_HOME="$test_root/home"
export HEX_REMOTE_PIPE="hex-p6-selection-${test_root##*.}"
"$app/Contents/MacOS/Hex" --window --mcp --fresh --folder "$work" >"$test_root/hex.log" 2>&1 &
hex_pid=$!
trap 'kill "$hex_pid" 2>/dev/null || true' EXIT
```

Attach a test MCP client with `"$app/Contents/MacOS/Hex" --mcp-connect --folder "$work"`. Confirm the attached PID is `$hex_pid`, then call:

| Tool | Arguments | Expected result |
| --- | --- | --- |
| `hex_open` | `{"path":"selection.txt"}` | The test document is current. |
| `hex_set_selection` | `{"line":1,"column":8,"end_line":1,"end_column":18}` | The editor selects only `mixed case`. |

Invoke the service from Hex's own Services menu. This routes the selection through the native responder, including both pasteboard callbacks. Set `service` to the label of an enabled plain-text uppercase service in the test account.

```bash
service='Make Upper Case'
osascript - "$hex_pid" "$service" <<'APPLESCRIPT'
on run argv
    set testPID to (item 1 of argv) as integer
    set serviceName to item 2 of argv
    with timeout of 15 seconds
        tell application "System Events"
            set appProcess to first application process whose unix id is testPID
            tell appProcess
                set frontmost to true
                set appMenu to menu bar item "Hex" of menu bar 1
                click appMenu
                set servicesItem to menu item "Services" of menu 1 of appMenu
                click servicesItem
                delay 0.2
                if not (exists menu item serviceName of menu 1 of servicesItem) then
                    key code 53
                    key code 53
                    error "The replacing service is unavailable: " & serviceName
                end if
                click menu item serviceName of menu 1 of servicesItem
            end tell
        end tell
    end timeout
end run
APPLESCRIPT
```

Poll `hex_editor {"start_line":1,"end_line":1}` for up to five seconds. Pass when the editor reports exactly `before MIXED CASE after` on line 1, and the same fixture on disk still says `before mixed case after`. Close the attach-only MCP client and terminate the isolated Hex process. Report an unavailable service or a permissions error separately from a replacement failure.

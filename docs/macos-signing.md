# Local signing and macOS acceptance

Use a self-signed code-signing identity in your login keychain for testing on your Mac. Keep the same certificate and bundle identifier across rebuilds so the signed app has the same designated requirement. The local build has no timestamp, hardened runtime, or notarization. Distribution builds use the existing Developer ID signing route.

Create the identity once from the Hex checkout using your Mac login session.

```bash
scripts/macos/make-signing-identity.sh "Hex Local"
scripts/macos/make-app.sh --identity-local "Hex Local"
codesign --verify --deep --strict --verbose=2 artifacts/macos/Hex.app
codesign -d -r- artifacts/macos/Hex.app
```

The identity script creates a non-exportable private key entry in the login keychain and grants the certificate user trust for code signing. macOS may ask you to authorize that change. Enter any credential only in the system prompt. If a certificate with the same name is already present and the script cannot find a valid signing identity, check the certificate's expiration, code-signing trust and matching private key in Keychain Access. The script preserves existing certificates.

Xcode 26 or newer builds the layered app icon into `Assets.car`. The bundle also keeps `Hex.icns` for older macOS versions. With older Xcode, the bundle uses `Hex.icns` alone. If Xcode setup is incomplete, run `xcodebuild -runFirstLaunch` as the Mac login user and retry. The packaging script checks setup before publishing.

## MacBook Pro acceptance

Run as `bogz` from the Mac login session, with Xcode 26 or later selected. These commands use new worktrees, an isolated test workspace and separate Hex profiles. Keep the same test directory and bundle identifier for both builds.

```bash
cd /Users/bogz/work/apple-isms
p4="$(mktemp -d /Users/bogz/work/hex-p4.XXXXXX)"
p4_pipe="hex-p4-${p4##*.}"
export HEX_REMOTE_PIPE="$p4_pipe-a"
for repo in horizon hex; do
    git -C "$repo" fetch origin refs/heads/native/p4-bundle-notify
    git -C "$repo" worktree add --detach "$p4/$repo" FETCH_HEAD
    git -C "$p4/$repo" submodule update --init
done

cd "$p4/hex"
export MSBUILDDISABLENODEREUSE=1
dotnet build Hex/Hex.csproj -r osx-arm64 "-p:HorizonRoot=$p4/horizon/" -nr:false
dotnet test "$p4/horizon/Horizon.Tests/Horizon.Tests.csproj" -nr:false
dotnet test Hex.Tests/Hex.Tests.csproj "-p:HorizonRoot=$p4/horizon/" -nr:false
bash -n scripts/macos/make-app.sh
bash -n scripts/macos/make-signing-identity.sh
if command -v shellcheck >/dev/null; then
    shellcheck scripts/macos/make-app.sh scripts/macos/make-signing-identity.sh
fi

scripts/macos/make-signing-identity.sh "Hex Local"
scripts/macos/make-signing-identity.sh --fingerprint "Hex Local"
xcodebuild -checkFirstLaunchStatus || xcodebuild -runFirstLaunch
export HORIZON_ROOT="$p4/horizon"
out="$p4/package"
bundle_id="com.bogzxo.hex.p4"
scripts/macos/make-app.sh --identity-local "Hex Local" --bundle-id "$bundle_id" --out "$out"
app="$out/Hex.app"
code="$app/Contents/MacOS/Hex"
codesign --verify --deep --strict --verbose=2 "$app"
codesign -d -r- "$app" 2>&1 | sed -n '/^designated => /p' > "$p4/requirement-1.txt"
test -s "$p4/requirement-1.txt"
test -s "$app/Contents/Resources/Assets.car"
test -s "$app/Contents/Resources/Hex.icns"
plutil -extract CFBundleIconName raw "$app/Contents/Info.plist"
```

If macOS opens a keychain authorization dialog, a **person** approves it locally. The icon name should be `Hex`. If this checkout also contains `scripts/macos/bundle/LaunchAgents/`, confirm each source plist appears under `Contents/Library/LaunchAgents/` and repeat signature verification.

Set up two folders and the task used for notification checks.

```bash
mkdir -p "$p4/work-a" "$p4/work-b" "$p4/home-a" "$p4/home-b"
printf 'Dock file A\n' > "$p4/work-a/dock-a.txt"
printf 'Dock file B\n' > "$p4/work-b/dock-b.txt"
printf 'Opened by macOS\n' > "$p4/work-a/finder-open.txt"
cat > "$p4/work-a/tasks.hor" <<'EOF'
let tasks = {
    notify_check: {
        command: "sleep 5 && exit 0",
        group: "build",
        terminal: "panel"
    }
}
EOF
open -n -W -a "$app" --env "HEX_HOME=$p4/home-a" --env "HEX_REMOTE_PIPE=$p4_pipe-a" \
    --stdout "$p4/hex-a.log" --stderr "$p4/hex-a.err" --args --window --fresh --mcp --folder "$p4/work-a" &
hex_a=$!
```

Connect the tester's MCP client over stdio to the same test profile using `HEX_HOME="$p4/home-a" "$code" --mcp-connect "$p4/work-a"`. The MCP calls below use the argument object shown after each tool.

### Notifications and rebuild

1. On first launch, a **person** clicks **Allow** in the macOS notification prompt. Run `hex_run_command` with `{"name":"Developer: List Delivered Notifications"}`. Wait for `[Notifications] Notification permission: Granted.` in `hex-a.log`. If an earlier run used the same test identifier, macOS may already remember its choice. Use a fresh test identifier for a first-prompt run and keep it fixed for the rebuild.
2. Check `notify_task_finished` and `notify_agent_finished` with `hex_settings_get`. Enable either setting if needed. Open and activate TextEdit using `open -a TextEdit` followed by `osascript -e 'tell application "TextEdit" to activate'`. While TextEdit is in front, run `hex_run_task` with `{"name":"notify_check"}` against Hex. Wait for `hex_task_output` to report exit code 0. Run the notification debug command again. Record one new `Hex Task Finished` row with `workspace:` followed by the test folder. Leave the banner in Notification Center until the query completes.
3. Bring Hex forward and repeat the same task. The delivered list should contain no new `Hex Task Finished` row. For an extra settings check, disable `notify_task_finished` and repeat with TextEdit in front. Restore the setting afterward.
4. Before requesting an approval, use `hex_agent_list` to confirm that `claude_code` is available. Put TextEdit in front and call `hex_agent_spawn` with `{"agent":"claude_code","options":{"permission_mode":"default"},"approvals":"person","prompt":"Use Bash to run this command in the test workspace: printf P4-approved > p4-approved.txt. Then confirm that you wrote the file."}`. Keep Hex in the background until the approval banner arrives. A **person** opens the banner's options if needed and clicks **Approve**. Check that the agent finishes and `work-a/p4-approved.txt` contains `P4-approved`. An approval banner is delivered at Active urgency. macOS notification settings must allow banners for this test.
5. Quit the test instance with Cmd+Q, wait for its process, rebuild and compare the designated requirement.

```bash
wait "$hex_a"
scripts/macos/make-app.sh --identity-local "Hex Local" --bundle-id "$bundle_id" --out "$out"
codesign --verify --deep --strict --verbose=2 "$app"
codesign -d -r- "$app" 2>&1 | sed -n '/^designated => /p' > "$p4/requirement-2.txt"
test -s "$p4/requirement-2.txt"
diff -u "$p4/requirement-1.txt" "$p4/requirement-2.txt"
open -n -W -a "$app" --env "HEX_HOME=$p4/home-a" --env "HEX_REMOTE_PIPE=$p4_pipe-a" \
    --stdout "$p4/hex-a-rebuilt.log" --stderr "$p4/hex-a-rebuilt.err" --args --window --fresh --mcp --folder "$p4/work-a" &
hex_a=$!
```

Reconnect MCP. Run the notification debug command. Verify **Granted** without a second prompt.

### Touch ID and Link

1. Start another test window from the same signed build with a separate profile and folder.

```bash
open -n -W -a "$app" --env "HEX_HOME=$p4/home-b" --env "HEX_REMOTE_PIPE=$p4_pipe-b" \
    --stdout "$p4/hex-b.log" --stderr "$p4/hex-b.err" --args --window --fresh --mcp --folder "$p4/work-b" &
hex_b=$!
```

2. Connect a second MCP client using `HEX_HOME="$p4/home-b" "$code" --mcp-connect "$p4/work-b"`. In each profile, set a different `link_name` and `link_port` with `hex_settings_set`, then set `link` and `link_pair_biometrics` to true. For example, use `P4 A` on port `47871` and `P4 B` on port `47872`.
3. In B, run `hex_run_command` with `{"name":"Link: Devices"}`. Open **Join**, choose the address option, enter `127.0.0.1:47871` and continue. Check that both dialogs show the same comparison code.
4. On A, open **Change** in the pairing dialog and select View plus Steer. Click **Pair**. Check that both Hex buttons are disabled while the system authentication sheet is up. A **person** clicks **Cancel** on the system sheet. A's Hex dialog stays open with the same comparison code, its buttons become usable again and B is still waiting. Check A's log for `[Biometrics] macOS authentication result: Cancelled.`.
5. Click **Pair** again. A **person** uses Touch ID. Wait for `[Biometrics] macOS authentication result: Succeeded.` and the waiting message in A's Hex dialog. In B's existing dialog, grant View only and click **Pair**. Both dialogs close and the devices connect. Confirm with `hex_link_devices`. While A and B are independently pairing, only a side that grants rights beyond View prompts for authentication.
6. Repeat the authenticated path with fresh pairings. After A shows that it is waiting, have B click **Cancel**, then in another attempt quit B's test instance with Cmd+Q, then in another leave B unanswered. A's waiting dialog closes and reports the peer decline, broken connection, or timeout respectively. The pairing attempt has an overall decision window of 120 seconds.
7. Remove the pairing on both test profiles and repeat with View only on both sides. The pairing should complete without an authentication sheet. If testing the system password fallback, repeat the expanded-rights case and have a **person** choose and complete the fallback in the system sheet.

### Dock menu, icon and application callbacks

1. Quit B with Cmd+Q and run `wait "$hex_b"`. On the rebuilt A, look for `[Dock] Reattached the application delegate with applicationDockMenu:.` or the existing delegate handler message in the launch log. There should be one installation message per process.
2. In A, open `work-a/dock-a.txt` and then Open Folder for `work-b`. Open `work-b/dock-b.txt`. Reveal the Dock if it is set to hide. Secondary-click the running Hex icon. Check that both files and both folders appear. Select the older folder and file and check that Hex opens them.
3. Run `screencapture -x "$p4/dock.png"` with the Dock visible. The layered Hex icon should fill its normal macOS icon silhouette with no grey tile. The tester can inspect the capture, or a **person** can inspect the Dock.
4. Use Finder's **Open With**, then **Other** to open `work-a/finder-open.txt` with this test Hex. Verify one tab opens in the running test instance. Alternatively, send the same open-file event with `open -a "$app" "$p4/work-a/finder-open.txt"`.
5. For the no-window reopen path, quit A, run `wait "$hex_a"`, then launch the signed bundle with a window and persistent mode enabled.

```bash
open -n -W -a "$app" --env HEX_PERSISTENT=1 --env "HEX_HOME=$p4/home-a" \
    --env "HEX_REMOTE_PIPE=$p4_pipe-a" --stdout "$p4/hex-resident.log" --stderr "$p4/hex-resident.err" \
    --args --window --mcp --folder "$p4/work-a" &
hex_resident=$!
```

Close the last window with the red window button. Verify the process remains alive with no window, then click its Dock icon and check that one window reopens. With the test window frontmost, send Cmd+Q. Check for one Dock delegate registration and one window manager disposal in the log. If a dirty document prompts for confirmation, verify that one prompt appears per quit attempt.
6. Quit any remaining test Hex instances, run `wait "$hex_resident"`, close the tester's MCP connections and run `dotnet build-server shutdown`. Retain the requirement files, logs and Dock screenshot with the acceptance results.

using System.Globalization;
using System.Numerics;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Text;

using Hex.Shell;
using Horizon.Logging;

namespace Hex.Dawn;

/// <summary>Structured payload exchanged via macOS <c>NSUserActivity</c> Handoff.</summary>
internal readonly record struct HandoffActivityPayload(
    string ActivityType,
    string Title,
    string? Workspace,
    string? FilePath,
    int Line,
    int Column,
    string? Url);

// Continuity and Handoff chip on the title bar mode switch (HexModeSwitch.SetHandoff) plus macOS NSUserActivity Handoff.
// Surfaces one-click jumps to an active Hex.Link peer working in another file, a recent terminal
// build failure location, or an explicit demo/tool offer without allocating while idle.
internal sealed partial class DawnScene
{
    internal const string HANDOFF_EDITING_ACTIVITY_TYPE = "com.bogzxo.hex.editing";
    internal const string HANDOFF_AGENT_ACTIVITY_TYPE = "com.bogzxo.hex.agent";

    private const float HANDOFF_POLL_SECONDS = 0.25f;
    private const string HANDOFF_OBJC = "/usr/lib/libobjc.A.dylib";

    private nint macUserActivity;
    private string? macHandoffWorkspaceCache, macHandoffFileCache;
    private int macHandoffLineCache = -1, macHandoffColumnCache = -1;

    private sealed class HandoffOffer(string label, string icon, Vector4? color, Action jump)
    {
        public string Label { get; } = label;
        public string Icon { get; } = icon;
        public Vector4? Color { get; } = color;
        public Action Jump { get; } = jump;
    }

    private HandoffOffer? handoffOffer;
    private float handoffOfferRemaining;
    private float handoffPollWait;
    private bool handoffDirty;
    private string? handoffShownKey;
    private string? handoffDismissedKey;

    // Cached formatted labels so steady polling ticks allocate zero strings.
    private string? handoffPeerIdCache, handoffPeerFileCache, handoffPeerLabelCache;
    private string? handoffProblemPathCache, handoffProblemLabelCache;
    private int handoffProblemLineCache = -1;

    /// <summary>
    /// Offers an explicit Handoff chip on the title bar mode switch for <paramref name="ttlSeconds"/> seconds.
    /// </summary>
    internal void OfferHandoff(string label, string icon, Vector4? color, Action jump, float ttlSeconds = 30.0f)
    {
        handoffOffer = new HandoffOffer(label, icon, color, jump);
        handoffOfferRemaining = MathF.Max(0.1f, ttlSeconds);
        handoffDirty = false;
        handoffShownKey = "offer:" + label;
        HexModeSwitch.SetHandoff(modeToggle, label, icon, color, () =>
        {
            Action? action = handoffOffer?.Jump;
            ClearHandoff();
            action?.Invoke();
        });
    }

    /// <summary>Clears any explicit Handoff offer and hides the chip when no automatic signal is active.</summary>
    internal void ClearHandoff()
    {
        handoffOffer = null;
        handoffOfferRemaining = 0.0f;
        handoffDirty = false;
        if (handoffShownKey is not null)
        {
            handoffShownKey = null;
            HexModeSwitch.SetHandoff(modeToggle, null, null, null, null);
        }
    }

    /// <summary>
    /// Refreshes the Continuity Handoff chip every 0.25s. Exits immediately with zero allocations when idle.
    /// </summary>
    private void UpdateHandoff(float dt)
    {
        if (handoffOffer is not null)
        {
            if (dt > 0.0f)
                handoffOfferRemaining -= dt;
            if (handoffOfferRemaining > 0.0f)
                return;

            handoffOffer = null;
            handoffOfferRemaining = 0.0f;
            handoffDirty = true;
        }

        if (!handoffDirty)
        {
            handoffPollWait -= dt;
            if (handoffPollWait > 0.0f)
                return;
        }

        handoffPollWait = HANDOFF_POLL_SECONDS;
        handoffDirty = false;

        IReadOnlyList<HexLinkPeer> peers = LinkPeers;
        if (peers.Count == 0 && terminalProblems.Count == 0)
        {
            if (handoffShownKey is not null)
            {
                handoffShownKey = null;
                HexModeSwitch.SetHandoff(modeToggle, null, null, null, null);
            }
            return;
        }

        // 1. Linked peer actively viewing another file (or distant line in the same file).
        if (peers.Count > 0 && TryFindPeerHandoff(peers, out string peerId, out string peerName, out string wireFile))
        {
            if (!string.Equals(handoffPeerIdCache, peerId, StringComparison.Ordinal)
                || !string.Equals(handoffPeerFileCache, wireFile, StringComparison.Ordinal)
                || handoffPeerLabelCache is null)
            {
                handoffPeerIdCache = peerId;
                handoffPeerFileCache = wireFile;
                string fileName = Path.GetFileName(wireFile);
                handoffPeerLabelCache = $"{peerName} · {fileName}";
            }

            if (!string.Equals(handoffShownKey, handoffPeerLabelCache, StringComparison.Ordinal))
            {
                handoffShownKey = handoffPeerLabelCache;
                string targetPeer = peerId;
                HexModeSwitch.SetHandoff(modeToggle, handoffPeerLabelCache, "radio-tower", LinkDeviceColour(targetPeer), () => LinkFollow(targetPeer));
            }
            return;
        }

        // 2. Most recent terminal build error outside the current caret location.
        if (TryFindTerminalProblemHandoff(out HexProblem problem))
        {
            if (!string.Equals(handoffProblemPathCache, problem.Path, PlatformPaths.Comparison)
                || handoffProblemLineCache != problem.Line
                || handoffProblemLabelCache is null)
            {
                handoffProblemPathCache = problem.Path;
                handoffProblemLineCache = problem.Line;
                handoffProblemLabelCache = $"{Path.GetFileName(problem.Path)}:{problem.Line + 1}";
            }

            if (!string.Equals(handoffDismissedKey, handoffProblemLabelCache, StringComparison.Ordinal))
            {
                if (!string.Equals(handoffShownKey, handoffProblemLabelCache, StringComparison.Ordinal))
                {
                    handoffShownKey = handoffProblemLabelCache;
                    HexProblem target = problem;
                    string dismissed = handoffProblemLabelCache;
                    HexModeSwitch.SetHandoff(modeToggle, handoffProblemLabelCache, "terminal", ErrorColor, () =>
                    {
                        handoffDismissedKey = dismissed;
                        handoffShownKey = null;
                        HexModeSwitch.SetHandoff(modeToggle, null, null, null, null);
                        OpenAt(target.Path, target.Line, target.Column);
                    });
                }
                return;
            }
        }

        if (handoffShownKey is not null)
        {
            handoffShownKey = null;
            HexModeSwitch.SetHandoff(modeToggle, null, null, null, null);
        }
    }

    private bool TryFindPeerHandoff(IReadOnlyList<HexLinkPeer> peers, out string peerId, out string peerName, out string wireFile)
    {
        string? hereWire = document.Path is { } herePath ? LinkWireOf(herePath) : null;
        int hereLine = code.Document.Caret.Line;

        for (int i = 0; i < peers.Count; i++)
        {
            HexLinkPeer peer = peers[i];
            if (peer.IsClosed)
                continue;

            if (!LinkPresence.TryGetValue(peer.Device.Id, out LinkPresenceSeen? seen) || seen.Presence is not { File.Length: > 0 } presence)
                continue;

            bool sameFile = hereWire is not null && PlatformPaths.Comparer.Equals(hereWire, presence.File);
            if (sameFile && Math.Abs(presence.Line - hereLine) < 5)
                continue;

            peerId = peer.Device.Id;
            peerName = peer.Device.Name;
            wireFile = presence.File;
            return true;
        }

        peerId = string.Empty;
        peerName = string.Empty;
        wireFile = string.Empty;
        return false;
    }

    private bool TryFindTerminalProblemHandoff(out HexProblem found)
    {
        for (int i = terminalProblems.Count - 1; i >= 0; i--)
        {
            HexProblem problem = terminalProblems[i];
            if (problem.Warning || !File.Exists(problem.Path))
                continue;

            bool sameLocation = document.Path is { } open
                && PlatformPaths.Same(open, problem.Path)
                && Math.Abs(code.Document.Caret.Line - problem.Line) <= 2;
            if (sameLocation)
                continue;

            found = problem;
            return true;
        }

        found = default;
        return false;
    }

    /// <summary>
    /// Extracts a file path and 1-based line and column from a compiler or runtime diagnostic line.
    /// Supports MSBuild/MSVC <c>path(line,col)</c>, <c>path(line,col,endLine,endCol)</c>, <c>path(line)</c>,
    /// and GCC/Clang/Node/Python <c>path:line:col</c> and <c>path:line</c> formats while rejecting URLs and timestamps.
    /// </summary>
    internal static (string Path, int Line, int Column)? ParseDiagnosticLocation(string line)
    {
        if (string.IsNullOrWhiteSpace(line))
            return null;

        ReadOnlySpan<char> span = line.AsSpan().Trim();
        if (span.Length < 4)
            return null;

        // 1. MSBuild / C# / MSVC format: path(line[,col[,endLine,endCol]])
        for (int open = 0; open < span.Length; open++)
        {
            if (span[open] != '(')
                continue;

            int close = span.Slice(open + 1).IndexOf(')');
            if (close <= 0)
                continue;

            ReadOnlySpan<char> inside = span.Slice(open + 1, close);
            if (!TryParseLineColumn(inside, ',', out int parsedLine, out int parsedColumn))
                continue;

            ReadOnlySpan<char> rawPath = TrimDiagnosticPath(span.Slice(0, open));
            if (IsPlausibleFilePath(rawPath))
                return (rawPath.ToString(), parsedLine, parsedColumn);
        }

        // 2. Colon-delimited format: path:line[:col]
        for (int colon = 1; colon < span.Length - 1; colon++)
        {
            if (span[colon] != ':')
                continue;

            // Skip Windows drive separator such as C:\ or C:/
            if (colon == 1 && char.IsLetter(span[0]) && span.Length > 2 && (span[2] == '\\' || span[2] == '/'))
                continue;

            // Skip URL schemes such as http:// or https://
            if (colon + 2 < span.Length && span[colon + 1] == '/' && span[colon + 2] == '/')
                return null;

            if (!char.IsAsciiDigit(span[colon + 1]))
                continue;

            int lineStart = colon + 1;
            int lineEnd = lineStart;
            while (lineEnd < span.Length && char.IsAsciiDigit(span[lineEnd]))
                lineEnd++;

            if (!int.TryParse(span.Slice(lineStart, lineEnd - lineStart), out int parsedLine) || parsedLine <= 0)
                continue;

            int parsedColumn = 1;
            if (lineEnd + 1 < span.Length && span[lineEnd] == ':' && char.IsAsciiDigit(span[lineEnd + 1]))
            {
                int colStart = lineEnd + 1;
                int colEnd = colStart;
                while (colEnd < span.Length && char.IsAsciiDigit(span[colEnd]))
                    colEnd++;

                if (int.TryParse(span.Slice(colStart, colEnd - colStart), out int col) && col > 0)
                    parsedColumn = col;
                else
                    continue;
            }
            else if (lineEnd < span.Length && char.IsLetterOrDigit(span[lineEnd]))
            {
                continue;
            }

            ReadOnlySpan<char> rawPath = TrimDiagnosticPath(span.Slice(0, colon));
            if (IsPlausibleFilePath(rawPath))
                return (rawPath.ToString(), parsedLine, parsedColumn);
        }

        return null;
    }

    private static bool TryParseLineColumn(ReadOnlySpan<char> inside, char separator, out int line, out int column)
    {
        line = 0;
        column = 1;
        int sep = inside.IndexOf(separator);
        ReadOnlySpan<char> linePart = sep < 0 ? inside : inside.Slice(0, sep);
        if (linePart.IsEmpty || !int.TryParse(linePart, out line) || line <= 0)
            return false;

        if (sep < 0)
            return true;

        ReadOnlySpan<char> rest = inside.Slice(sep + 1);
        int secondSep = rest.IndexOf(separator);
        ReadOnlySpan<char> colPart = secondSep < 0 ? rest : rest.Slice(0, secondSep);
        if (colPart.IsEmpty || !int.TryParse(colPart, out column) || column <= 0)
            return false;

        return true;
    }

    private static ReadOnlySpan<char> TrimDiagnosticPath(ReadOnlySpan<char> candidate)
    {
        candidate = candidate.Trim();
        if (candidate.Length >= 2 && ((candidate[0] == '"' && candidate[^1] == '"') || (candidate[0] == '\'' && candidate[^1] == '\'')))
            candidate = candidate.Slice(1, candidate.Length - 2);

        // Strip common leading prefixes like "in ", "at ", "File " when a path follows whitespace.
        int quote = candidate.LastIndexOf('"');
        if (quote >= 0 && quote + 1 < candidate.Length)
            candidate = candidate.Slice(quote + 1);

        // If preceded by diagnostic prefix tokens such as "at " or "error in ", keep the trailing path token
        // unless it looks like a rooted Windows path with spaces.
        bool rootedWindows = candidate.Length >= 3 && char.IsLetter(candidate[0]) && candidate[1] == ':' && (candidate[2] == '\\' || candidate[2] == '/');
        if (!rootedWindows)
        {
            int space = candidate.LastIndexOf(' ');
            if (space >= 0 && space + 1 < candidate.Length)
            {
                ReadOnlySpan<char> tail = candidate.Slice(space + 1);
                if (IsPlausibleFilePath(tail))
                    candidate = tail;
            }
        }

        return candidate.Trim().TrimStart("`[(").TrimEnd("`],");
    }

    private static bool IsPlausibleFilePath(ReadOnlySpan<char> path)
    {
        if (path.Length < 3)
            return false;

        if (path.Contains("://", StringComparison.Ordinal))
            return false;

        // Reject bare timestamps or pure numbers like 12:30.
        bool hasLetter = false;
        for (int i = 0; i < path.Length; i++)
        {
            if (char.IsLetter(path[i]))
            {
                hasLetter = true;
                break;
            }
        }
        if (!hasLetter)
            return false;

        // Must have a file extension (e.g. .cs, .cpp, .hor) or a path separator.
        int lastSlash = path.LastIndexOfAny('\\', '/');
        int lastDot = path.LastIndexOf('.');
        return (lastDot > lastSlash + 1 && lastDot < path.Length - 1) || lastSlash >= 0;
    }

    /* macOS NSUserActivity Handoff */

    /// <summary>Builds a structured <see cref="HandoffActivityPayload"/> for macOS <c>NSUserActivity</c>.</summary>
    internal static HandoffActivityPayload BuildHandoffPayload(
        string? workspace,
        string? filePath,
        int line = 0,
        int column = 0,
        string? title = null,
        string activityType = HANDOFF_EDITING_ACTIVITY_TYPE)
    {
        string? cleanWorkspace = string.IsNullOrWhiteSpace(workspace) ? null : workspace.Trim();
        string? cleanFile = string.IsNullOrWhiteSpace(filePath) ? null : filePath.Trim();
        int safeLine = cleanFile is not null && line > 0 ? line : 0;
        int safeColumn = cleanFile is not null && column > 0 ? column : 0;

        string resolvedTitle = !string.IsNullOrWhiteSpace(title)
            ? title.Trim()
            : cleanFile is not null
                ? Path.GetFileName(cleanFile)
                : cleanWorkspace is not null
                    ? Path.GetFileName(Path.TrimEndingDirectorySeparator(cleanWorkspace))
                    : "Hex";

        if (string.IsNullOrWhiteSpace(resolvedTitle))
            resolvedTitle = "Hex";

        string? url = cleanFile is not null
            ? HexUrlRouter.BuildOpenFileUrl(cleanFile, safeLine, safeColumn)
            : cleanWorkspace is not null
                ? HexUrlRouter.BuildWorkspaceUrl(cleanWorkspace)
                : null;

        return new HandoffActivityPayload(
            string.IsNullOrWhiteSpace(activityType) ? HANDOFF_EDITING_ACTIVITY_TYPE : activityType.Trim(),
            resolvedTitle,
            cleanWorkspace,
            cleanFile,
            safeLine,
            safeColumn,
            url);
    }

    /// <summary>Serializes a <see cref="HandoffActivityPayload"/> into an <c>NSUserActivity.userInfo</c>-compatible string dictionary.</summary>
    internal static Dictionary<string, string> ToHandoffUserInfo(HandoffActivityPayload payload)
    {
        var info = new Dictionary<string, string>(6, StringComparer.Ordinal)
        {
            ["title"] = payload.Title
        };

        if (!string.IsNullOrEmpty(payload.Workspace))
            info["workspace"] = payload.Workspace;
        if (!string.IsNullOrEmpty(payload.FilePath))
            info["path"] = payload.FilePath;
        if (payload.Line > 0)
            info["line"] = payload.Line.ToString(CultureInfo.InvariantCulture);
        if (payload.Column > 0)
            info["column"] = payload.Column.ToString(CultureInfo.InvariantCulture);
        if (!string.IsNullOrEmpty(payload.Url))
            info["url"] = payload.Url;

        return info;
    }

    /// <summary>Parses a macOS <c>NSUserActivity</c> type and <c>userInfo</c> dictionary back into a <see cref="HandoffActivityPayload"/>.</summary>
    internal static bool TryParseHandoffPayload(
        string? activityType,
        IReadOnlyDictionary<string, string>? userInfo,
        out HandoffActivityPayload payload)
    {
        payload = default;
        if (string.IsNullOrWhiteSpace(activityType) || userInfo is null || userInfo.Count == 0)
            return false;

        string type = activityType.Trim();
        if (!string.Equals(type, HANDOFF_EDITING_ACTIVITY_TYPE, StringComparison.Ordinal)
            && !string.Equals(type, HANDOFF_AGENT_ACTIVITY_TYPE, StringComparison.Ordinal))
        {
            return false;
        }

        userInfo.TryGetValue("workspace", out string? workspace);
        userInfo.TryGetValue("path", out string? filePath);
        userInfo.TryGetValue("title", out string? title);
        userInfo.TryGetValue("url", out string? url);

        int line = userInfo.TryGetValue("line", out string? lineStr)
            && int.TryParse(lineStr, NumberStyles.Integer, CultureInfo.InvariantCulture, out int parsedLine)
            && parsedLine > 0
            ? parsedLine : 0;

        int column = userInfo.TryGetValue("column", out string? colStr)
            && int.TryParse(colStr, NumberStyles.Integer, CultureInfo.InvariantCulture, out int parsedColumn)
            && parsedColumn > 0
            ? parsedColumn : 0;

        if (string.IsNullOrWhiteSpace(filePath) && !string.IsNullOrWhiteSpace(url)
            && HexUrlRouter.TryParse(url, out HexUrlTarget parsedUrl))
        {
            if (parsedUrl.Action == HexUrlAction.OpenFile)
            {
                filePath = parsedUrl.Path;
                if (line == 0) line = parsedUrl.Line;
                if (column == 0) column = parsedUrl.Column;
            }
            else if (parsedUrl.Action == HexUrlAction.OpenWorkspace && string.IsNullOrWhiteSpace(workspace))
            {
                workspace = parsedUrl.Path;
            }
        }

        if (string.IsNullOrWhiteSpace(filePath) && string.IsNullOrWhiteSpace(workspace) && string.IsNullOrWhiteSpace(url))
            return false;

        payload = BuildHandoffPayload(workspace, filePath, line, column, title, type);
        return true;
    }

    /// <summary>
    /// Updates macOS live <c>NSUserActivity</c> when active workspace, file path, or caret position changes.
    /// Zero allocations when unchanged or off macOS.
    /// </summary>
    internal void SyncMacUserActivity()
    {
        if (!OperatingSystem.IsMacOS() || options.SelfTest)
            return;

        string? workspace = explorer.workspace.FilePath ?? (explorer.workspace.Folders.Count > 0 ? explorer.workspace.Folders[0] : null);
        string? filePath = document?.Path;
        int line = document is { IsText: true } ? document.Editor.Document.Caret.Line + 1 : 0;
        int column = document is { IsText: true } ? document.Editor.Document.Caret.Column + 1 : 0;

        if (string.Equals(macHandoffWorkspaceCache, workspace, StringComparison.Ordinal)
            && string.Equals(macHandoffFileCache, filePath, StringComparison.Ordinal)
            && macHandoffLineCache == line
            && macHandoffColumnCache == column)
        {
            return;
        }

        macHandoffWorkspaceCache = workspace;
        macHandoffFileCache = filePath;
        macHandoffLineCache = line;
        macHandoffColumnCache = column;

        if (string.IsNullOrEmpty(workspace) && string.IsNullOrEmpty(filePath))
        {
            DisposeMacUserActivity();
            return;
        }

        HandoffActivityPayload payload = BuildHandoffPayload(workspace, filePath, line, column);
        PublishMacUserActivity(payload);
    }

    [SupportedOSPlatform("macos")]
    private unsafe void PublishMacUserActivity(HandoffActivityPayload payload)
    {
        Dictionary<string, string> userInfo = ToHandoffUserInfo(payload);
        if (!TryParseHandoffPayload(payload.ActivityType, userInfo, out _))
        {
            Log.Warning("[Hex] Handoff skipped an invalid activity payload.");
            return;
        }

        try
        {
            nint pool = HandoffAutoreleasePoolPush();
            try
            {
                nint activityClass = HandoffGetClass("NSUserActivity");
                if (activityClass == 0)
                    return;

                nint activity = HandoffSendObj(
                    HandoffSend(activityClass, HandoffSel("alloc")),
                    HandoffSel("initWithActivityType:"),
                    HandoffNSString(payload.ActivityType));
                if (activity == 0)
                    return;

                HandoffSendVoidObj(activity, HandoffSel("setTitle:"), HandoffNSString(payload.Title));
                HandoffSendVoidBool(activity, HandoffSel("setEligibleForHandoff:"), 1);
                HandoffSendVoidBool(activity, HandoffSel("setEligibleForSearch:"), 1);

                nint dict = HandoffSendUInt(HandoffGetClass("NSMutableDictionary"), HandoffSel("dictionaryWithCapacity:"), (nuint)userInfo.Count);
                if (dict != 0)
                {
                    nint setObjForKey = HandoffSel("setObject:forKey:");
                    foreach (var (k, v) in userInfo)
                        HandoffSendVoidObj2(dict, setObjForKey, HandoffNSString(v), HandoffNSString(k));
                    HandoffSendVoidObj(activity, HandoffSel("setUserInfo:"), dict);
                }

                nint nativeType = HandoffSend(activity, HandoffSel("activityType"));
                string? type = Marshal.PtrToStringUTF8(HandoffSend(nativeType, HandoffSel("UTF8String")));
                nint nativeInfo = HandoffSend(activity, HandoffSel("userInfo"));
                nint keyCount = HandoffSend(nativeInfo, HandoffSel("count"));
                if (type != payload.ActivityType || keyCount != userInfo.Count)
                {
                    Log.Warning("[Hex] Handoff could not set the activity type or user info.");
                    HandoffSendVoid(activity, HandoffSel("release"));
                    return;
                }

                HandoffSendVoid(activity, HandoffSel("becomeCurrent"));
                Log.Info($"[Hex] Handoff becomeCurrent: {type}, {keyCount} user-info keys.");

                nint previous = macUserActivity;
                macUserActivity = activity;
                if (previous != 0)
                {
                    HandoffSendVoid(previous, HandoffSel("invalidate"));
                    HandoffSendVoid(previous, HandoffSel("release"));
                }
            }
            finally
            {
                HandoffAutoreleasePoolPop(pool);
            }
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            Log.Warning($"[Hex] Handoff activity is unavailable: {e.Message}");
        }
    }

    /// <summary>Invalidates and releases any live macOS <c>NSUserActivity</c>.</summary>
    internal void DisposeMacUserActivity()
    {
        nint existing = Interlocked.Exchange(ref macUserActivity, 0);
        if (existing == 0 || !OperatingSystem.IsMacOS())
            return;

        ReleaseMacUserActivity(existing);
    }

    [SupportedOSPlatform("macos")]
    private static void ReleaseMacUserActivity(nint activity)
    {
        try
        {
            nint pool = HandoffAutoreleasePoolPush();
            try
            {
                HandoffSendVoid(activity, HandoffSel("invalidate"));
                HandoffSendVoid(activity, HandoffSel("release"));
            }
            finally
            {
                HandoffAutoreleasePoolPop(pool);
            }
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
        }
    }

    [SupportedOSPlatform("macos")]
    private static unsafe nint HandoffNSString(string text)
    {
        int byteCount = Encoding.UTF8.GetByteCount(text);
        Span<byte> buffer = byteCount < 512 ? stackalloc byte[byteCount + 1] : new byte[byteCount + 1];
        Encoding.UTF8.GetBytes(text, buffer);
        buffer[byteCount] = 0;
        fixed (byte* ptr = buffer)
            return HandoffSendBytes(HandoffGetClass("NSString"), HandoffSel("stringWithUTF8String:"), ptr);
    }

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_getClass")]
    private static extern nint HandoffGetClass([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(HANDOFF_OBJC, EntryPoint = "sel_registerName")]
    private static extern nint HandoffSel([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_autoreleasePoolPush")]
    private static extern nint HandoffAutoreleasePoolPush();

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_autoreleasePoolPop")]
    private static extern void HandoffAutoreleasePoolPop(nint pool);

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint HandoffSend(nint receiver, nint selector);

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint HandoffSendObj(nint receiver, nint selector, nint a);

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint HandoffSendUInt(nint receiver, nint selector, nuint a);

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_msgSend")]
    private static extern unsafe nint HandoffSendBytes(nint receiver, nint selector, byte* a);

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_msgSend")]
    private static extern void HandoffSendVoid(nint receiver, nint selector);

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_msgSend")]
    private static extern void HandoffSendVoidBool(nint receiver, nint selector, byte a);

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_msgSend")]
    private static extern void HandoffSendVoidObj(nint receiver, nint selector, nint a);

    [DllImport(HANDOFF_OBJC, EntryPoint = "objc_msgSend")]
    private static extern void HandoffSendVoidObj2(nint receiver, nint selector, nint a, nint b);
}

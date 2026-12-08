using Horizon.UI.Components;
using Horizon.UI.Scripting;

namespace Hex.Dawn;

internal sealed partial class HexDebugging
{
    private bool CanShowCurrentFrame() => DebugStopped && stoppedFrame >= 0 && stoppedFrame < stoppedFrames.Count
        && (stoppedFrames[stoppedFrame].Source is {} source && debugging?.OwnsSource(source) == true
            || stoppedFrames[stoppedFrame].File is {} file && File.Exists(file));

    private void ShowCurrentFrame()
    {
        if (CanShowCurrentFrame()) { showingDisassembly = showingMemory = false; ShowFrame(stoppedFrame); }
    }

    /// <summary>A frame of the stack looked at, its file open at its line, lit.</summary>
    private void ShowFrame(int index)
    {
        if (index < 0 || index >= stoppedFrames.Count)
            return;

        disassemblyRequest++;
        memoryRequest++;
        debuggerSourceRequest++;
        memoryAsking = false;
        RetireFrameTips();
        variables.Reset();
        stoppedFrame = index;
        DebugFrame frame = stoppedFrames[index];
        ClearExecutionLine();
        if (showingMemory && IsCurrentMemoryView() && memoryInput is not null && CanShowMemory())
            ReadMemoryView(memoryInput, memoryOffset, stops == memoryReferenceStop ? memoryReference : null);
        else if (CanShowDisassembly() && showingDisassembly && IsDisassemblyPath(context.Documents.Current.Path))
            ShowDisassembly();
        else if (frame.Source is {} source && debugging?.OwnsSource(source) == true)
            ShowDebuggerSource(frame, source);
        else if (CanShowDisassembly() && (frame.File is null || !File.Exists(frame.File)))
            ShowDisassembly();
        else if (frame.File is { } file && File.Exists(file))
        {
            showingDisassembly = false;
            context.Documents.OpenAt(file, frame.Line, frame.Column);
            if (context.Documents.Current is { Path: { } open } shown && PlatformPaths.Same(open, file))
                shown.Editor.ExecutionLine = frame.Line;
        }
        RefreshPinnedTip();
        context.Panels.RefreshSide(HexSide.Debug);
    }

    private void ClearExecutionLine()
    {
        foreach (HexDocument open in context.Documents.All)
            open.Editor.ExecutionLine = -1;
    }

    /* The Debug side, the stack, the variables and the breakpoints */

    // The variables of the frame looked at, asked for once a stop and kept, null while they're coming
    private readonly HexDebugVariables variables;

    private List<UITreeItem> DebugSide()
    {
        var items = new List<UITreeItem>();

        if (building)
            items.Add(NoteItem(attachingProcess ? context.Strings.Said("debugging.attaching", ("process", debuggedProject))
                : context.Strings.Said("debugging.building_side", ("project", Path.GetFileName(debuggedProject)))));
        else if (debugging is null)
            items.Add(NoteItem(context.Strings.Said("debugging.nothing_running")));
        else if (!DebugStopped)
            items.Add(NoteItem(context.Strings.Said("debugging.running", ("project", Path.GetFileNameWithoutExtension(debuggedProject)))));

        if (DebugStopped && stoppedOn is { } thrown)
            items.Add(ExceptionSection(thrown));

        if (DebugStopped && threads.Count > 0) items.Add(ThreadSection());

        if (DebugStopped && stoppedFrames.Count > 0)
        {
            var stack = new UITreeItem(context.Strings.Said("debugging.call_stack"), "debug-stackframe") { Expandable = true, Expanded = true, Children = [] };
            for (int i = 0; i < stoppedFrames.Count;)
            {
                // A run of frames with no code of the program's (the runtime's, the system's) folded into one row, the
                // way VS Code folds external code. Six rows of druntime and kernel32 buried the two that mattered
                int run = i;
                while (run < stoppedFrames.Count && !OwnCode(stoppedFrames[run]))
                    run++;

                if (run - i >= 2)
                {
                    var external = new UITreeItem(context.Strings.Said("debugging.external_code", ("frames", HexText.Count("frame", run - i))), "debug-stackframe-dot")
                    {
                        Color = context.Panels.Dim,
                        Expandable = true,
                        Children = []
                    };
                    for (int j = i; j < run; j++)
                        external.Children.Add(FrameItem(j));
                    stack.Children.Add(external);
                    i = run;
                    continue;
                }

                stack.Children.Add(FrameItem(i));
                i++;
            }

            items.Add(stack);

            DebugSession frameSession = debugging!;
            bool formatHex = hexadecimalLocals;
            var locals = new UITreeItem(context.Strings.Said("debugging.variables"), "symbol-variable")
            {
                Expandable = true, Expanded = true,
                Children = variables.Rows(debugging!, stoppedFrames[stoppedFrame].Id, frameSession.Scopes, reference => frameSession.Variables(reference, formatHex), frameSession.CanSetVariable ? EditVariable : null, formatHex)
            };
            items.Add(locals);
        }

        if (watches.Count > 0 || DebugStopped)
            items.Add(WatchSection());
        if (ImmediateSection() is { } evaluated)
            items.Add(evaluated);

        items.Add(BreakpointsSection());
        items.Add(ExceptionBreakpointsSection());
        if (modulesShown && debugging is { State: not DebugState.Ended }) items.Add(ModulesSection());
        return items;
    }

    // A row that only says something
    private UITreeItem NoteItem(string text) => HexNotes.Note(text, context.Panels.Dim);

    /// <summary>
    /// Whether a frame is in a file of the program's own that's there to show, in the workspace or open. druntime's
    /// entrypoint.d is on the disk too, with the compiler, and it isn't anybody's code to step through.
    /// </summary>
    private bool OwnCode(DebugFrame frame) =>
        frame.Source is {} source && debugging?.OwnsSource(source) == true && source.PresentationHint != "deemphasize"
        || frame.File is { } file && File.Exists(file)
        && (context.Workspace.Roots.Any(root => Path.GetFullPath(file).StartsWith(Path.GetFullPath(root).TrimEnd('\\', '/') + Path.DirectorySeparatorChar, PlatformPaths.Comparison))
            || context.Documents.All.Any(open => open.Path is { } path && PlatformPaths.Same(path, file)));

    // A frame of the stack a row, pressed it's the one looked at
    private UITreeItem FrameItem(int index)
    {
        DebugFrame frame = stoppedFrames[index];
        var session = debugging;
        int stop = stops;
        return new UITreeItem(FrameName(frame), index == stoppedFrame ? "debug-stackframe-focused" : "debug-stackframe-dot")
        {
            Detail = OwnCode(frame) && frame.Source is {} source ? $"{DebuggerSourceName(source)}:{frame.Line + 1}"
                : frame.File is { } file && OwnCode(frame) ? $"{Path.GetFileName(file)}:{frame.Line + 1}" : string.Empty,
            Color = OwnCode(frame) ? null : context.Panels.Dim,
            Tag = new SideTag(Pressed: () =>
            {
                if (DebugStopped && ReferenceEquals(debugging, session) && stops == stop) ShowFrame(index);
            })
        };
    }

    // The names of the frames of this stop worked out from their code, by the frame's id
    private readonly Dictionary<int, string> frameNames = [];

    /// <summary>
    /// What a frame is called, the debugger's name, or for one it named by its address (lldb with dmd's PDBs, which name
    /// main and nothing else) the function of its own file it's in, out of the outline.
    /// </summary>
    private string FrameName(DebugFrame frame)
    {
        if (!frame.Name.StartsWith("0x", StringComparison.Ordinal) || !OwnCode(frame) || frame.Source is not null)
            return frame.Name;
        if (frameNames.TryGetValue(frame.Id, out string? named))
            return named;

        if (OutlineOfFrameFile(frame.File!) is not { } outline)
            return frame.Name;

        // The last function that starts at or above its line, the one the line is in
        string? function = null;
        foreach (OutlineEntry entry in outline)
        {
            if (entry.Line > frame.Line)
                break;
            if (entry.Icon == "symbol-method")
                function = entry.Name;
        }

        return frameNames[frame.Id] = function ?? frame.Name;
    }

    // The outlines of the files frames were named out of, by the file, as of when it was written or the open copy's
    // version: every stop read and outlined each file again for every frame of a deep stack
    private readonly Dictionary<string, (long Stamp, List<OutlineEntry> Outline)> frameOutlines = new(PlatformPaths.Comparer);

    private List<OutlineEntry>? OutlineOfFrameFile(string file)
    {
        HexDocument? open = context.Documents.All.FirstOrDefault(each => each.Path is { } path && PlatformPaths.Same(path, file));
        long stamp;
        try
        {
            // An open file goes by its text's version (negated, never a write time), one on the disk by its write time
            stamp = open is not null ? -1 - open.Editor.Document.Version : File.GetLastWriteTimeUtc(file).Ticks;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return null;
        }

        if (frameOutlines.TryGetValue(file, out var kept) && kept.Stamp == stamp)
            return kept.Outline;

        string text;
        try
        {
            text = open?.Editor.Text ?? File.ReadAllText(file);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return null;
        }

        if (frameOutlines.Count >= FRAME_OUTLINES_KEPT)
            frameOutlines.Clear();
        List<OutlineEntry> outline = [.. HexOutline.Outline(text, file)];
        frameOutlines[file] = (stamp, outline);
        return outline;
    }

    private const int FRAME_OUTLINES_KEPT = 64;
}

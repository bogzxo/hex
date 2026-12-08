using System.Collections.Concurrent;
using System.Numerics;

using Hex.Core;
using Hex.Shell;

using Horizon.Graphics;
using Horizon.HIDL.Runtime;
using Horizon.UI.Components;

namespace Hex.Dusk;

// Dawn's picture behind the code behind the terminals as well, the same picture and faintness (the editor's section of
// the settings), switched on for the terminals on their own (backdrop_terminal, off as it comes) and with a size and a
// place of their own (terminal_backdrop_scale, _across and _up), the terminals aren't the shape of the code. One picture behind the panes of a tab however it's split (TerminalPanel.Backdrop), left off while a
// program has a screen of its own up. The picture's Choose and The usual one buttons work here as they do in Dawn, and so
// does laying it out by hand (DuskScene.BackdropArrange).
internal sealed partial class DuskScene
{
    // The picture that comes with Hex, the one Dawn shows unless told otherwise
    private const string USUAL_BACKDROP = Hex.Shell.HexFrame.USUAL_BACKDROP;

    // The picture loaded, and the file it was loaded from, so a change of anything else doesn't read it again
    private Texture? backdropPicture;
    private string? backdropLoaded;

    // Pending GPU texture load deferred to the render thread's exclusive phase (simulation paused)
    private readonly Lock backdropSync = new();
    private string? pendingBackdropPath;
    private bool pendingBackdropArrange;
    private Action<float>? backdropExclusive;
    private int backdropGeneration;

    // What a dialog that ran on a thread of its own hands back to be done on this one, next tick
    private readonly ConcurrentQueue<Action> later = new();

    /// <summary>The picture as the settings file has it now, put behind the terminals. Once there is a device to load it with.</summary>
    private void ReadBackdrop() => ReadBackdrop(null);

    private void ReadBackdrop(HexSettings? saved)
    {
        // Not while it's being laid out by hand, what's in the file would pull it back from under the pointer
        if (!started || backdropArrange is not null)
            return;

        // Read as Dawn reads them, the backdrop is the editor's section's for both modes
        HexSettings settings = saved ?? ReadDuskLookSettings();
        if (!settings.BackdropTerminal)
        {
            CancelPendingBackdrop();
            panel.Backdrop = null;
            return;
        }

        panel.Backdrop = RequestBackdrop(settings, arrangeAfter: false);
        if (panel.Backdrop is null)
            return;

        panel.BackdropOpacity = settings.BackdropOpacity;
        panel.BackdropScale = settings.TerminalBackdropScale;
        // Shares of the window, as Dawn keeps them (and clamps them, a file from before that had pixels pulled back in)
        panel.BackdropOffset = new Vector2(settings.TerminalBackdropAcross, settings.TerminalBackdropUp);
        panel.BackdropStretch = settings.TerminalBackdropStretch;
        Engine.WindowManager.RequestFrames();
    }

    /// <summary>The picture the settings say, loaded once a file, null for one that isn't there.</summary>
    private Texture? BackdropPicture(HexSettings settings) => RequestBackdrop(settings, arrangeAfter: true);

    private Texture? RequestBackdrop(HexSettings settings, bool arrangeAfter)
    {
        string path = settings.BackdropImage.Length > 0 ? settings.BackdropImage : Path.Combine(Hex.Core.HexHost.ProgramFolder, USUAL_BACKDROP);
        if (!File.Exists(path))
            return null;

        if (backdropLoaded == path && backdropPicture is { IsValid: true })
            return backdropPicture;

        if (Horizon.Core.EntityLifecycle.IsRenderThread)
        {
            CancelPendingBackdrop();
            backdropPicture = Texture.Load(path, smooth: true);
            backdropLoaded = path;
            return backdropPicture;
        }

        lock (backdropSync)
        {
            pendingBackdropPath = path;
            pendingBackdropArrange |= arrangeAfter;
            backdropGeneration++;
            if (backdropExclusive is null)
            {
                backdropExclusive = _ => LoadPendingBackdrop();
                Engine.WindowManager.Exclusive += backdropExclusive;
            }
        }
        Engine.WindowManager.RequestExclusive();
        return null;
    }

    private void CancelPendingBackdrop()
    {
        Action<float>? handler;
        lock (backdropSync)
        {
            backdropGeneration++;
            pendingBackdropPath = null;
            pendingBackdropArrange = false;
            handler = backdropExclusive;
            backdropExclusive = null;
        }

        if (handler is not null && Engine?.WindowManager is { } window)
            window.Exclusive -= handler;
    }

    // Runs on the render thread during WindowManager.Exclusive (simulation paused) so Vulkan Texture.Load never runs on Simulation
    private void LoadPendingBackdrop()
    {
        string? path;
        bool arrange;
        int gen;
        Action<float>? handler;
        lock (backdropSync)
        {
            path = pendingBackdropPath;
            arrange = pendingBackdropArrange;
            gen = backdropGeneration;
            pendingBackdropPath = null;
            pendingBackdropArrange = false;
            handler = backdropExclusive;
            backdropExclusive = null;
        }

        if (handler is not null && Engine?.WindowManager is { } window)
            window.Exclusive -= handler;

        if (IsDisposed || path is null || !File.Exists(path))
            return;

        Texture loaded = Texture.Load(path, smooth: true);
        lock (backdropSync)
        {
            if (IsDisposed || backdropGeneration != gen || pendingBackdropPath is not null)
                return;

            backdropPicture = loaded;
            backdropLoaded = path;
            later.Enqueue(arrange ? ArrangeBackdrop : ReadBackdrop);
        }
        WakeWindow();
    }

    /// <summary>A button of the settings pressed, the picture chosen with Hex's own dialog or the usual one back.</summary>
    private void SettingPressed(FileSectionSource editor, string key, int which)
    {
        if (key == EditorSettingsCatalog.ARRANGE_BACKDROP)
        {
            ArrangeBackdrop();
            return;
        }

        if (key != "backdrop_image")
            return;

        if (which == EditorSettingsCatalog.USUAL_PICTURE)
        {
            editor.Set(key, new StringValue(string.Empty));
            SettingsPage?.Refresh(key);
            return;
        }

        int gen;
        lock (backdropSync)
            gen = backdropGeneration;

        var dialogs = new UIDialogHost(window =>
        {
            window.Color = compositor.Skin is { } skin ? skin.PanelColor with { W = 1.0f } : null;
            chrome.Root.Add(window);
        }, []);
        HexDialogs.OpenFile("A picture to put behind the terminals", System.Environment.GetFolderPath(System.Environment.SpecialFolder.MyPictures),
            [("Pictures (*.png, *.jpg)", "*.png;*.jpg;*.jpeg")], dialogs).ContinueWith(picked =>
            {
                // A dialog that failed or was closed is no picture, and reading .Result of it would throw in here unseen
                if (!picked.IsCompletedSuccessfully || picked.Result is not { Length: > 0 } path)
                    return;

                lock (backdropSync)
                {
                    if (IsDisposed || backdropGeneration != gen)
                        return;

                    later.Enqueue(() =>
                    {
                        if (IsDisposed || backdropGeneration != gen)
                            return;

                        editor.Set(key, new StringValue(Path.GetFullPath(path)));
                        SettingsPage?.Refresh(key);
                    });
                }
                WakeWindow();
            }, TaskScheduler.Default);
    }

    private void WakeWindow()
    {
        try
        {
            Engine?.WindowManager?.Wake();
        }
        catch (ObjectDisposedException)
        {
        }
    }

    /// <summary>Every tick, what a dialog handed back to be done here.</summary>
    private void UpdateLater()
    {
        if (IsDisposed)
            return;

        while (later.TryDequeue(out Action? action))
            action();
    }
}

using System.Numerics;

using Hex.Core;
using Hex.Shell;

using Horizon.HIDL.Runtime;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Dusk;

// Dusk uses the same resolved material, motion and decorative effects as Dawn.
internal sealed partial class DuskScene
{
    private bool Glassy => frame.Glassy;
    private bool AcrylicLook => frame.AcrylicLook;
    private bool HasWindowsBackdrop => frame.HasWindowsBackdrop;
    private HexAppearanceState Appearance => frame.Appearance;

    // The editor's section of the settings as it was last read, which is both modes': the effects, the glass and the
    // motion all come out of it, the way Dawn has them straight from its own. Seven copies of what's in it were kept
    // here, each to be remembered whenever one more of them was wanted
    private HexSettings shared = new(null);

    // The same glass as Dawn's popups, as thick as the sliders of the effects say
    private UIGlass popupGlass => HexFrame.PopupGlass(shared);

    // Dawn's sides' glass out of the same sliders, Dusk has no side panels but shows it in the glass's preview
    private UIGlass sideGlass => HexFrame.SideGlass(shared);

    // How long a command has to have run for it going well to be worth a burst, in seconds. Every ls throwing sparks
    // is the power mode's problem, not a feature
    private const float BURST_AFTER = 2.0f;

    // The lights and the sparks and the module over everything that they're in, the frame's (HexFrame)
    private UIModule effectsModule => frame.EffectsModule;
    private Sparks sparks => frame.Sparks;

    // How quickly Dusk's own UI moves, the motion's ui_animation, Dawn's too
    private float uiAnimation
    {
        get => shared.UiAnimation;
        set => shared.UiAnimation = value;
    }

    // The pane sparks were thrown off last and where its cursor was, and how many commands had finished in each pane
    private TerminalView? sparkedIn;
    private int sparkedColumn = -1, sparkedRow = -1;
    private TerminalView? finishedIn;
    private int finishedSeen;

    private void BuildEffects()
    {
        // Nothing behind Dusk's UI but the window, the terminals are the UI, so the picture under the glass is kept
        look.BuildEffects();
        ReadEffects();
        look.FollowAppearance();
    }

    /// <summary>The effects as the settings file has them now, put in force.</summary>
    private void ReadEffects()
    {
        // The settings can change before there's anything to put them in force on
        if (frame?.Sparks is null)
            return;

        // The editor's section is shared with Dawn. Reload immediately for in-app writes.
        if (duskLookPending is { } pending)
            shared = pending;
        else if (editorSettingsFollow is null)
            shared = new HexSettings(host.Settings.Path);
        else if (editorSettingsFollow.Reload())
            return;

        ApplyEffects();
    }

    private HexLookInputs LookInputs => new(settings.ThemeChoice, settings.Animations);

    /// <summary>The effects as they are now, put in force.</summary>
    private void ApplyEffects() => look.Apply(shared, LookInputs);

    private void DressAppearance()
    {
        DressChrome();
        HexMotion.Apply(panel, settings, look.AnimationSpeed);
        ApplyInWindowMenu();
    }

    private Vector2? CaretForLights() =>
        panel.FocusedView is { } focused && compositor.Focus == focused
            ? effectsModule.ToLocal(chrome.ToWorld(focused.CursorPoint))
            : null;

    private void ApplyInWindowMenu()
    {
        bool isMac = OperatingSystem.IsMacOS();
        bool fullScreen = isMac && Engine.WindowManager.Host.Window?.IsFullscreen == true;
        menu.Visible = HexMacMenu.ShowInWindowMenu(isMac, shared.MacNativeMenu, fullScreen, options.SelfTest);
    }

    /// <summary>Every tick, sparks off the cursor as it moves along a prompt, and a burst for a long command that went well.</summary>
    private void UpdateEffects()
    {
        WriteAeroIntensity();
        if (OperatingSystem.IsMacOS() && !options.SelfTest)
            ApplyInWindowMenu();

        if (!look.Tick(shared, LookInputs))
        {
            sparkedIn = finishedIn = null;
            return;
        }

        if ((!Appearance.SaveSparks && !Appearance.TypingSparks) || panel.FocusedView is not { } view)
        {
            sparkedIn = finishedIn = null;
            return;
        }

        TerminalScreen screen = view.Screen;
        Vector4 colour = compositor.Skin?.AccentColor ?? Vector4.One;

        // Typing moves the cursor along the line it's on, that's what is typed at a prompt and nothing else is
        if (Appearance.TypingSparks && screen.AtPrompt && compositor.Focus == view)
        {
            if (sparkedIn == view && screen.CursorY == sparkedRow && screen.CursorX != sparkedColumn)
                sparks.Emit(effectsModule.ToLocal(chrome.ToWorld(view.CursorPoint)), 3, colour);

            (sparkedIn, sparkedColumn, sparkedRow) = (view, screen.CursorX, screen.CursorY);
        }
        else
        {
            sparkedIn = null;
        }

        if (finishedIn != view)
        {
            (finishedIn, finishedSeen) = (view, screen.Finished);
        }
        else if (screen.Finished != finishedSeen)
        {
            finishedSeen = screen.Finished;
            if (Appearance.SaveSparks && screen.LastExit == 0 && screen.LastTook >= BURST_AFTER)
                sparks.Burst(effectsModule.ToLocal(chrome.ToWorld(view.CursorPoint)), 36, colour);
        }
    }

    private void DisposeAppearance()
    {
        WriteAeroIntensity(force: true);
        look.Dispose();
    }
}

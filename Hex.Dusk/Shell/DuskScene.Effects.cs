using System.Numerics;

using Hex.Core;
using Hex.Shell;

using Horizon.HIDL.Runtime;
using Horizon.Platform;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Dusk;

// Dusk uses the same resolved material, motion and decorative effects as Dawn.
internal sealed partial class DuskScene
{
    private IPlatformAppearance? systemAppearance;
    private HexAppearance.ContrastColors? windowsContrast;
    private (float R, float G, float B)? systemAccent;
    private string? drawnTheme;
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

    private string effects
    {
        get => shared.Effects;
        set => shared.Effects = value;
    }

    private bool effectSparks
    {
        get => shared.EffectSparks;
        set => shared.EffectSparks = value;
    }

    private bool effectGlass
    {
        get => shared.EffectGlass;
        set => shared.EffectGlass = value;
    }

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
    private bool effectsPaused;

    private bool EffectsOn => Appearance.DecorativeEffects;

    private void BuildEffects()
    {
        // Nothing behind Dusk's UI but the window, the terminals are the UI, so the picture under the glass is kept
        frame.BuildEffects();
        ReadEffects();
        if (!options.SelfTest)
        {
            PlatformAppearance.Changed += WakeAppearance;
            WindowsBackdrop.Changed += WakeAppearance;
        }
    }

    /// <summary>The effects as the settings file has them now, put in force.</summary>
    private void ReadEffects()
    {
        // The settings can change before there's anything to put them in force on
        if (frame?.Sparks is null)
            return;

        // Read as Dawn reads them, the editor's section is both modes'
        shared = new HexSettings(host.Settings.Path);
        ApplyEffects();
    }

    /// <summary>The effects as they are now, put in force.</summary>
    private void ApplyEffects()
    {
        ResolveAppearance();
        DrawAppearanceTheme();
        frame.UpdateBackdrop(options.SelfTest);
        float speed = settings.Animations ? Appearance.AnimationSpeed : 0.0f;
        frame.ApplyEffects(shared, speed, options.SelfTest);
        DressChrome();
        HexMotion.Apply(panel, settings, speed);
        ApplyInWindowMenu();
    }

    private void ApplyInWindowMenu()
    {
        bool isMac = OperatingSystem.IsMacOS();
        bool fullScreen = isMac && Engine.WindowManager.Host.Window?.IsFullscreen == true;
        menu.Visible = HexMacMenu.ShowInWindowMenu(isMac, shared.MacNativeMenu, fullScreen, options.SelfTest);
    }

    /// <summary>Every tick, sparks off the cursor as it moves along a prompt, and a burst for a long command that went well.</summary>
    private void UpdateEffects()
    {
        if (OperatingSystem.IsMacOS() && !options.SelfTest)
            ApplyInWindowMenu();

        bool changed = ResolveAppearance();
        bool backdropChanged = frame.UpdateBackdrop(options.SelfTest);
        if (changed || backdropChanged || !frame.IsCurrent || frame.LowLatencyChanged(shared) || DrawAppearanceTheme())
            ApplyEffects();
        // Pause ambient lights and sparks while the window is unfocused or minimized so the GPU stays asleep on battery.
        // Self-tests keep effects active even if another desktop window currently holds focus.
        bool windowActive = options.SelfTest || (Engine.WindowManager.IsFocused && !Engine.WindowManager.IsMinimized);
        if (!windowActive)
        {
            if (!effectsPaused)
            {
                effectsPaused = true;
                frame.Lights?.Clear();
                frame.Sparks?.Clear();
                sparkedIn = finishedIn = null;
            }
            return;
        }
        effectsPaused = false;

        // The light, the cursor's glow while a terminal has the keyboard and the pointer's, whenever the effects are on
        if (EffectsOn)
        {
            Vector2? cursor = panel.FocusedView is { } focused && compositor.Focus == focused ? effectsModule.ToLocal(chrome.ToWorld(focused.CursorPoint)) : null;
            frame.UpdateLights(cursor);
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

    private bool ResolveAppearance()
    {
        if (!options.SelfTest && systemAppearance is null && Engine.WindowManager.Host.Appearance is { } found)
        {
            systemAppearance = found;
            found.Changed += WakeAppearance;
        }

        IPlatformAppearance? platform = options.SelfTest ? null : systemAppearance ??
            (PlatformAppearance.IsSupported ? PlatformAppearance.Current : null);
        return frame.ResolveAppearance(shared, Engine.WindowManager, options.SelfTest, platform?.IsDark,
            platform?.ReduceTransparency == true, platform?.IncreaseContrast == true, platform?.ReduceMotion == true,
            settings.ThemeChoice);
    }

    private void WakeAppearance() => Engine.WindowManager?.Wake();

    private void DisposeAppearance()
    {
        PlatformAppearance.Changed -= WakeAppearance;
        WindowsBackdrop.Changed -= WakeAppearance;
        if (systemAppearance is not null)
            systemAppearance.Changed -= WakeAppearance;
        compositor.DisposePaletteSkins();
    }
}

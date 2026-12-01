using System.Numerics;

using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;

namespace Hex.Dawn;

// Decorative effects are shared with Dusk. Material and motion have their own resolved choices.
internal sealed partial class DawnScene
{
    // How long the caret glides for, about two thirds of the way to where it went in this long, the motion's caret_glide
    private float CaretGlide => Appearance.CaretGlide;

    // How the glass looks, as thick as the four sliders of the effects say. The popups keep most of their colour so the
    // text on them reads, the sides a quieter glass out of the same (HexGlass), there's nothing on most of them but the tree
    private UIGlass PopupGlass => HexFrame.PopupGlass(settings);
    private UIGlass SideGlass => HexFrame.SideGlass(settings);

    // What a card that pops up over the editor sits on: the popups' glass on glass, in-app acrylic in the Acrylic look
    // while the window's own backdrop is on, solid otherwise
    private UIGlass? CardGlass(bool glassy) => glassy ? PopupGlass : frame.AcrylicPopup;

    // The lights and the sparks and the module over everything that they're in, the frame's (HexFrame)
    private UIModule effectsModule => frame.EffectsModule;
    private Sparks sparks => frame.Sparks;
    private Lights lights => frame.Lights;

    // the version of the code that was last thrown sparks off, so a tick that typed nothing throws none
    private int sparkedVersion = -1;
    private CodeEditor? sparkedIn;

    private bool EffectsOn => Appearance.DecorativeEffects;
    private bool SaveSparks => Appearance.SaveSparks;
    private bool TypingSparks => Appearance.TypingSparks;
    private bool Glassy => frame.Glassy;

    private void BuildEffects()
    {
        // What is behind the editor is the stage, which only changes when the editor does (the canvas is a hole in it),
        // so the picture of it with its glass is kept the way it is without (the frame says so)
        frame.BuildEffects();
        ApplyEffects();
    }

    /// <summary>The effects as the settings have them now, on every editor that's open.</summary>
    private void ApplyEffects()
    {
        RefreshAppearance();
        foreach (HexDocument open in documents)
        {
            open.Editor.CaretGlide = CaretGlide;
            if (Appearance.ReducedMotion && open.Editor.Opacity < 1)
                open.Editor.TweenOpacity(1, 0).Complete();
        }

        // Everything else of Dawn's that moves, the hovers and the drawers, as quick as the motion says, the popups'
        // glass, which lights are on and nothing left flying that is switched off: what Dusk does the same way, the
        // frame's. Not the stage, a layout being designed moves the way the game it is for will have it
        frame.UpdateBackdrop(!UseLiveAppearance);
        frame.ApplyEffects(settings, Appearance.AnimationSpeed, options.SelfTest);
        ApplyTerminalMotion();

        // The frame on glass over its field of light, or solid, see DawnScene.Materials
        DressChrome();
    }

    /// <summary>Every tick, sparks off the caret if what is typed into changed since the last.</summary>
    private void UpdateEffects()
    {
        // The light, the caret's glow while code is typed into and the pointer's, whenever the effects are on
        if (EffectsOn)
        {
            Vector2? caret = document.IsText || document.View == HexView.Code ? compositor.Focus == code ? code.CaretPoint : null : null;
            frame.UpdateLights(caret);
        }

        if (!TypingSparks || !document.IsText || compositor.Focus != code)
        {
            sparkedIn = null;
            return;
        }

        int version = code.Document.Version;
        if (sparkedIn == code && version != sparkedVersion)
            sparks.Emit(code.CaretPoint, 4, compositor.Skin?.AccentColor ?? Vector4.One);

        sparkedIn = code;
        sparkedVersion = version;
    }

    /// <summary>A burst for a file saved, where the caret is in its code or the middle of the canvas.</summary>
    private void SavedEffects()
    {
        // A save nobody asked for (the auto save) throws nothing, a burst every second of typing is the power mode again
        if (!SaveSparks || savingQuietly)
            return;

        // A file of text is code to the editor whatever its view says, the burst was in the middle of nowhere for one
        Vector2 at = (document.View == HexView.Code || document.IsText) && code.CaretPoint != Vector2.Zero ? code.CaretPoint : canvas.Bounds.Center;
        sparks.Burst(at, 36, compositor.Skin?.AccentColor ?? Vector4.One);
    }
}

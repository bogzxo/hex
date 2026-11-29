using System.Numerics;

using Horizon.Input;
using Horizon.Platform;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Dawn;

internal readonly record struct HexPlace(string Path, int Line, int Column);

// Going back to where you were, Alt+Left and Alt+Right and the mouse's back and forward buttons. F12, a click in the values,
// a problem, find in files, all of them jump somewhere (often another file) and there was no way back. A place is noted
// whenever the caret goes further than a screen in one go or into another file, typing and stepping about don't count.
internal sealed partial class DawnScene
{
    private const int MAX_PLACES = 50;

    // How far the caret has to go in one tick to count as a jump, in lines
    private const int JUMP_LINES = 12;

    private readonly List<HexPlace> placesBack = [], placesForward = [];

    // Where the caret was the last tick, and whether the next move is going back or forward rather than a jump of its own
    private HexPlace? placeWas;
    private bool goingPlaces;
    private bool mouseBackWas, mouseForwardWas;

    /// <summary>Every tick, a jump noted as a place to come back to, and the mouse's back and forward buttons.</summary>
    private void UpdatePlaces()
    {
        var mouse = Engine.Input.Mouse;
        // A file dialog that's up has the buttons to itself, for its own folders
        bool back = mouse.IsDown(MouseButton.Button4), forward = mouse.IsDown(MouseButton.Button5), dialog = UIFileBrowser.AnyOpen;
        if (back && !mouseBackWas && !dialog) GoPlace(back: true);
        if (forward && !mouseForwardWas && !dialog) GoPlace(back: false);
        mouseBackWas = back;
        mouseForwardWas = forward;

        // Three-finger horizontal trackpad swipe navigates Back/Forward places when not captured by editor scroll or an overlay
        if (mouse.Swipe is var swiped and not 0
            && !options.SelfTest
            && !dialog
            && !swipeTracking
            && chrome.Popup is null
            && chrome.Dialog is null
            && !tabOverviewOpen
            && !timeMachineOpen)
        {
            GoPlace(back: swiped < 0);
        }

        HexPlace? now = PlaceNow();
        if (now == placeWas)
            return;

        if (!goingPlaces && placeWas is { } was && now is { } here
            && (!string.Equals(was.Path, here.Path, PlatformPaths.Comparison) || Math.Abs(was.Line - here.Line) >= JUMP_LINES))
        {
            Remember(placesBack, was);
            placesForward.Clear();
        }

        goingPlaces = false;
        placeWas = now;
    }

    // Where the caret is, in a file that has a file. A layout in its designer is a place without a line
    private HexPlace? PlaceNow()
    {
        if (document.Path is not { } path)
            return null;

        if (!document.IsText && document.View == HexView.Design)
            return new HexPlace(path, -1, 0);

        var caret = code.Document.Caret;
        return new HexPlace(path, caret.Line, caret.Column);
    }

    private static void Remember(List<HexPlace> places, HexPlace place)
    {
        if (places.Count > 0 && places[^1] == place)
            return;

        places.Add(place);
        if (places.Count > MAX_PLACES)
            places.RemoveAt(0);
    }

    /// <summary>Back to the place before (or on to the one after, forward), the place left noted the other way.</summary>
    private void GoPlace(bool back)
    {
        List<HexPlace> from = back ? placesBack : placesForward, to = back ? placesForward : placesBack;

        // A place in a file that was closed and is gone from the disk is skipped
        while (from.Count > 0 && !File.Exists(from[^1].Path))
            from.RemoveAt(from.Count - 1);

        if (from.Count == 0)
        {
            Say(back ? Said("places.nowhere_back") : Said("places.nowhere_on"));
            return;
        }

        HexPlace going = from[^1];
        from.RemoveAt(from.Count - 1);
        if (PlaceNow() is { } here)
            Remember(to, here);

        goingPlaces = true;
        if (going.Line < 0)
        {
            Open(going.Path);
            return;
        }

        OpenAt(going.Path, going.Line, going.Column);
    }

    /// <summary>Go's back and forward through the places the caret was.</summary>
    private void AddPlaceCommands()
    {
        commands.Add("Go/places", Said("places.back"), () => GoPlace(back: true), "Alt+Left", "arrow-left", UIKeyUse.BoundWhileTyping);
        commands.Add("Go/places", Said("places.forward"), () => GoPlace(back: false), "Alt+Right", "arrow-right", UIKeyUse.BoundWhileTyping);
    }

    /* Safari-style two-finger horizontal overscroll history peek */

    private const float SWIPE_THRESHOLD = 56.0f;
    private const float SWIPE_HYSTERESIS = 46.0f;
    private const float SWIPE_BAND_EXTENT = 160.0f;
    private const float SWIPE_BAND_FACTOR = 0.55f;

    private bool swipeInputHooked;
    private bool swipeFingersDown;
    private float swipePendingX, swipePendingY;
    private bool swipeTracking;
    private bool swipeDirectionBack;
    private bool swipeArmed;
    private bool swipeAnimating;
    private bool swipePreviewActive;
    private float swipeRawPull;
    private float swipeLastScrollX;
    private int swipeRightEdgeTicks;
    private UISpring swipeSpring = new(0.0f);
    private SwipePeekOverlay? swipePeekOverlay;

    // Cached edge peek label so painting allocates zero strings on steady frames.
    private string? swipeLabelPath;
    private int swipeLabelLine = int.MinValue;
    private string swipeLabelCached = string.Empty;

    /// <summary>AppKit/UIKit rubber-band deflection matching <c>UIOverscroll.Band</c>.</summary>
    internal static float SwipeRubberBand(float pull, float extent)
    {
        extent = MathF.Max(1.0f, extent);
        return MathF.Sign(pull) * (1.0f - 1.0f / (MathF.Abs(pull) * SWIPE_BAND_FACTOR / extent + 1.0f)) * extent;
    }

    private void EnsureSwipeInputHook()
    {
        if (swipeInputHooked)
            return;

        swipeInputHooked = true;
        Engine.Input.EventReceived += OnSwipeInputEvent;
    }

    private void OnSwipeInputEvent(InputEvent input)
    {
        if (input.Kind != InputEventKind.Scroll)
            return;

        switch (input.ScrollPhase)
        {
            case ScrollPhase.Touching:
                swipeFingersDown = true;
                break;
            case ScrollPhase.Released:
            case ScrollPhase.Momentum:
            case ScrollPhase.MomentumEnded:
                swipeFingersDown = false;
                break;
        }

        if (input.ScrollPrecise && input.ScrollPhase != ScrollPhase.Momentum)
        {
            swipePendingX += input.ScrollX;
            swipePendingY += input.ScrollY;
        }
    }

    /// <summary>
    /// Tracks two-finger horizontal trackpad overscroll at the left or right edge of the code editor,
    /// animating a Safari-style glass edge peek card and committing back/forward navigation on release.
    /// Exits immediately with zero allocations when idle.
    /// </summary>
    private void UpdateSwipePlaces(float dt)
    {
        EnsureSwipeInputHook();

        if (!swipePreviewActive && !swipeTracking && !swipeAnimating && swipePendingX == 0.0f && swipePendingY == 0.0f && !swipeFingersDown)
            return;

        float rawX = swipePendingX;
        float rawY = swipePendingY;
        swipePendingX = 0.0f;
        swipePendingY = 0.0f;

        if (swipePreviewActive)
        {
            UpdateSwipeOverlayVisual(swipeDirectionBack, swipeSpring.Value, swipeArmed);
            return;
        }

        bool canSwipe = codeScroll.Visible
            && document.IsText
            && !plainShown
            && chrome.Popup is null
            && chrome.Dialog is null
            && !UIFileBrowser.AnyOpen
            && codeScroll.Bounds.Contains(chrome.ToLocal(compositor.Pointer.Position));

        if (!canSwipe)
        {
            if (swipeTracking)
                ReleaseSwipePlace(commitAllowed: false);
            StepSwipeReturn(dt);
            return;
        }

        float currentScrollX = code.ScrollXPixels;

        if (swipeFingersDown && rawX != 0.0f)
        {
            float unitsPerPoint = compositor.UIScale > 0.0f ? compositor.DisplayScale / compositor.UIScale : 1.0f;
            float deltaUnits = PreciseScroll.ToNotchesAt(rawX, unitsPerPoint) * PreciseScroll.NotchPoints;
            float deltaYUnits = PreciseScroll.ToNotchesAt(rawY, unitsPerPoint) * PreciseScroll.NotchPoints;

            // Ignore primarily vertical gestures unless a horizontal edge pull is already engaged.
            if (swipeTracking || MathF.Abs(deltaUnits) >= MathF.Abs(deltaYUnits))
            {
                if (!swipeTracking)
                {
                    bool atLeftEdge = currentScrollX <= 0.5f;
                    bool atRightEdge = code.WordWrap || (MathF.Abs(currentScrollX - swipeLastScrollX) <= 0.25f && swipeRightEdgeTicks >= 1);

                    if (deltaUnits > 0.0f && atLeftEdge && placesBack.Count > 0)
                    {
                        swipeTracking = true;
                        swipeDirectionBack = true;
                        swipeRawPull = deltaUnits;
                        swipeArmed = false;
                        swipeAnimating = false;
                    }
                    else if (deltaUnits < 0.0f && atRightEdge && placesForward.Count > 0)
                    {
                        swipeTracking = true;
                        swipeDirectionBack = false;
                        swipeRawPull = -deltaUnits;
                        swipeArmed = false;
                        swipeAnimating = false;
                    }
                    else if (deltaUnits < 0.0f)
                    {
                        swipeRightEdgeTicks = MathF.Abs(currentScrollX - swipeLastScrollX) <= 0.25f ? swipeRightEdgeTicks + 1 : 0;
                    }
                    else
                    {
                        swipeRightEdgeTicks = 0;
                    }
                }
                else
                {
                    float signedDelta = swipeDirectionBack ? deltaUnits : -deltaUnits;
                    swipeRawPull = MathF.Max(0.0f, swipeRawPull + signedDelta);
                    if (swipeRawPull <= 0.5f)
                    {
                        swipeTracking = false;
                        swipeArmed = false;
                        swipeRawPull = 0.0f;
                        swipeSpring.SetTarget(0.0f);
                        swipeAnimating = true;
                    }
                }
            }
        }
        else if (!swipeFingersDown)
        {
            swipeRightEdgeTicks = 0;
            if (swipeTracking)
                ReleaseSwipePlace(commitAllowed: true);
        }

        swipeLastScrollX = currentScrollX;

        if (swipeTracking)
        {
            float banded = SwipeRubberBand(swipeRawPull, SWIPE_BAND_EXTENT);
            swipeSpring.Snap(banded);

            if (!swipeArmed && swipeRawPull >= SWIPE_THRESHOLD)
            {
                swipeArmed = true;
                PlatformHaptics.Perform(HapticPattern.Alignment);
            }
            else if (swipeArmed && swipeRawPull < SWIPE_HYSTERESIS)
            {
                swipeArmed = false;
            }

            UpdateSwipeOverlayVisual(swipeDirectionBack, swipeSpring.Value, swipeArmed);
            Engine.WindowManager.RequestSmooth(0.12);
            return;
        }

        StepSwipeReturn(dt);
    }

    private void ReleaseSwipePlace(bool commitAllowed)
    {
        bool commit = commitAllowed && swipeArmed;
        bool back = swipeDirectionBack;
        swipeTracking = false;
        swipeArmed = false;
        swipeRawPull = 0.0f;
        swipeSpring.SetTarget(0.0f);
        swipeAnimating = true;

        if (commit)
            GoPlace(back: back);
    }

    private void StepSwipeReturn(float dt)
    {
        if (!swipeAnimating)
            return;

        bool moving = swipeSpring.Step(dt, response: 0.24f, dampingRatio: 0.86f, speedScale: settings.UiAnimation);
        if (!moving || swipeSpring.Value <= 0.25f)
        {
            swipeSpring.Snap(0.0f);
            swipeAnimating = false;
            swipePeekOverlay?.Hide();
            return;
        }

        UpdateSwipeOverlayVisual(swipeDirectionBack, swipeSpring.Value, armed: false);
        Engine.WindowManager.RequestSmooth(0.12);
    }

    /// <summary>
    /// Deterministically poses or clears the Safari edge peek card for self-tests and visual verification.
    /// Pass <paramref name="pullUnits"/> &lt;= 0 to clear and hide the overlay.
    /// </summary>
    internal void PreviewSwipePlace(bool back, float pullUnits)
    {
        if (pullUnits <= 0.0f)
        {
            swipePreviewActive = false;
            swipeTracking = false;
            swipeAnimating = false;
            swipeArmed = false;
            swipeRawPull = 0.0f;
            swipeSpring.Snap(0.0f);
            swipePeekOverlay?.Hide();
            return;
        }

        swipePreviewActive = true;
        swipeTracking = false;
        swipeAnimating = false;
        swipeDirectionBack = back;
        swipeRawPull = pullUnits;
        swipeArmed = pullUnits >= SWIPE_THRESHOLD;
        swipeSpring.Snap(SwipeRubberBand(pullUnits, SWIPE_BAND_EXTENT));
        UpdateSwipeOverlayVisual(back, swipeSpring.Value, swipeArmed);
    }

    private void UpdateSwipeOverlayVisual(bool back, float bandedPull, bool armed)
    {
        if (bandedPull <= 0.25f || !codeScroll.Visible || codeScroll.Bounds.IsEmpty)
        {
            swipePeekOverlay?.Hide();
            return;
        }

        string label = ResolveSwipeTargetLabel(back);
        float thresholdBand = SwipeRubberBand(SWIPE_THRESHOLD, SWIPE_BAND_EXTENT);
        float progress = Math.Clamp(bandedPull / MathF.Max(1.0f, thresholdBand), 0.0f, 1.35f);

        swipePeekOverlay ??= chrome.AddComponent(new SwipePeekOverlay());
        swipePeekOverlay.Glass = compositor.PopupGlass;
        swipePeekOverlay.Configure(chrome.Root.Bounds, codeScroll.Bounds, back, progress, armed, label);
    }

    private string ResolveSwipeTargetLabel(bool back)
    {
        List<HexPlace> list = back ? placesBack : placesForward;
        if (list.Count > 0)
        {
            HexPlace target = list[^1];
            return FormatSwipeLabel(target.Path, target.Line);
        }

        // Fallback when posed directly via PreviewSwipePlace without prior navigation history.
        HexDocument? fallback = documents.Find(open => open != document && open.Path is not null) ?? document;
        string path = fallback.Path ?? fallback.Name;
        int line = fallback.IsText ? fallback.Editor.Document.Caret.Line : -1;
        return FormatSwipeLabel(path, line);
    }

    private string FormatSwipeLabel(string path, int line)
    {
        if (swipeLabelLine == line && string.Equals(swipeLabelPath, path, PlatformPaths.Comparison))
            return swipeLabelCached;

        swipeLabelPath = path;
        swipeLabelLine = line;
        string name = Path.GetFileName(path);
        if (name.Length == 0)
            name = path;
        swipeLabelCached = line >= 0 ? $"{name} : {line + 1}" : name;
        return swipeLabelCached;
    }

    /// <summary>
    /// Liquid-glass Safari edge peek card sliding in from the left or right edge of <see cref="codeScroll"/>.
    /// Hidden (<c>Visible = false</c>) at rest so idle frames pay zero glass or layout cost.
    /// </summary>
    private sealed class SwipePeekOverlay : UIComponent
    {
        private const float CARD_HEIGHT = 44.0f;
        private const float CARD_PADDING_X = 12.0f;
        private const float BADGE_SIZE = 28.0f;
        private const float CONTENT_GAP = 10.0f;
        private const float EDGE_MARGIN = 14.0f;
        private const float CARD_RADIUS = 14.0f;

        private bool isBack;
        private bool isArmed;
        private float revealProgress;
        private string caption = string.Empty;

        public SwipePeekOverlay()
        {
            Anchor = Origin.BottomLeft;
            Pivot = Origin.BottomLeft;
            Visible = false;
            ZOffset = 45;
            Lift = 20.0f;
        }

        protected override bool HitTestVisible => false;

        protected override float GlassRadius(UISkin skin) => CARD_RADIUS;

        public void Configure(UIRect rootBounds, UIRect hostBounds, bool back, float progress, bool armed, string label)
        {
            isBack = back;
            revealProgress = progress;
            isArmed = armed;
            caption = label;

            float textWidth = 140.0f;
            if (Module?.Compositor.Skin is { } skin)
                textWidth = skin.Font.Measure(label, skin.TextScale, markup: false).X;

            float width = Math.Clamp(CARD_PADDING_X * 2.0f + BADGE_SIZE + CONTENT_GAP + textWidth, 124.0f, MathF.Max(140.0f, hostBounds.Width * 0.45f));
            float clampedReveal = Math.Clamp(progress, 0.0f, 1.0f);
            float overshoot = MathF.Max(0.0f, progress - 1.0f) * 14.0f;

            float minX = back
                ? hostBounds.Min.X - width + (width + EDGE_MARGIN) * clampedReveal + overshoot
                : hostBounds.Max.X - (width + EDGE_MARGIN) * clampedReveal - overshoot;
            float minY = MathF.Round(hostBounds.Center.Y - CARD_HEIGHT * 0.5f);

            Size = new Vector2(MathF.Round(width), CARD_HEIGHT);
            Position = new Vector2(MathF.Round(minX - rootBounds.Min.X), MathF.Round(minY - rootBounds.Min.Y));
            Opacity = Math.Clamp(0.25f + clampedReveal * 0.75f, 0.0f, 1.0f);
            Visible = true;
        }

        public void Hide()
        {
            Visible = false;
            revealProgress = 0.0f;
            isArmed = false;
        }

        protected override Vector2 Measure(UISkin skin) => Size;

        protected override void Paint(UIDrawList list)
        {
            if (!Visible || Bounds.IsEmpty)
                return;

            UISkin skin = list.Skin;
            UIRect card = Bounds;
            float radius = MathF.Min(CARD_RADIUS, card.Height * 0.5f);

            Vector4 baseFill = skin.Palette.Raised;
            Vector4 fill = Glass is { } glass ? glass.Over(baseFill) : baseFill with { W = 0.94f };
            list.RoundRect(card, radius, fill);

            Vector4 glassEdge = skin.Palette.IsDark ? new Vector4(1.0f, 1.0f, 1.0f, 0.22f) : new Vector4(1.0f, 1.0f, 1.0f, 0.68f);
            Vector4 border = isArmed
                ? skin.AccentColor with { W = 0.85f }
                : Glass is not null && !Square(skin)
                    ? glassEdge
                    : skin.BorderColor with { W = MathF.Max(skin.BorderColor.W, 0.45f) };
            list.RoundOutline(card, radius, isArmed ? 1.5f : 1.0f, border);

            float inset = (card.Height - BADGE_SIZE) * 0.5f;
            float badgeRadius = UICorners.Concentric(radius, inset, minRadius: 6.0f);
            float badgeX = isBack ? card.Min.X + CARD_PADDING_X : card.Max.X - CARD_PADDING_X - BADGE_SIZE;
            var badge = new UIRect(
                new Vector2(badgeX, card.Center.Y - BADGE_SIZE * 0.5f),
                new Vector2(badgeX + BADGE_SIZE, card.Center.Y + BADGE_SIZE * 0.5f));

            Vector4 badgeFill = isArmed ? skin.AccentColor : skin.HoverColor;
            list.RoundRect(badge, badgeRadius, badgeFill);

            float iconSide = MathF.Round(BADGE_SIZE * 0.56f);
            var iconRect = new UIRect(badge.Center - new Vector2(iconSide * 0.5f), badge.Center + new Vector2(iconSide * 0.5f));
            Vector4 iconColor = isArmed
                ? (skin.Palette.LightField ? Vector4.One : skin.Palette.Field with { W = 1.0f })
                : skin.TextColor;
            list.Symbol(isBack ? "arrow-left" : "arrow-right", iconRect, iconColor);

            float textLeft = isBack ? badge.Max.X + CONTENT_GAP : card.Min.X + CARD_PADDING_X;
            float textRight = isBack ? card.Max.X - CARD_PADDING_X : badge.Min.X - CONTENT_GAP;
            if (textRight > textLeft)
            {
                var textRect = new UIRect(new Vector2(textLeft, card.Min.Y), new Vector2(textRight, card.Max.Y));
                list.Text(caption, textRect, isBack ? Origin.Left : Origin.Right, skin.TextScale, skin.TextColor, markup: false);
            }
        }
    }
}

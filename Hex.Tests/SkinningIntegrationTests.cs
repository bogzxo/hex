using System.Numerics;
using System.Text.Json.Nodes;

using Hex.Core;
using Hex.Core.Modules;
using Hex.Dawn;
using Hex.Module.Agentic;

using Horizon.Engine;
using Horizon.Rendering;
using Horizon.UI;
using Horizon.UI.Components;
using Horizon.UI.Drawing;
using Horizon.UI.Skinning;

namespace Hex.Tests;

[Collection("HexModules")]
public sealed class SkinningIntegrationTests : IDisposable
{
    public SkinningIntegrationTests() => HexModules.ResetForTests();

    public void Dispose() => HexModules.ResetForTests();

    private static UISkin CreateDarkSkin()
    {
        var font = new UIFont(Path.Combine(AppContext.BaseDirectory, "Assets", "fonts", "cascadia_mono"), "cascadia_mono.ttf");
        var skin = new UISkin(font);
        skin.Palette.Text = new Vector4(0.92f, 0.94f, 0.97f, 1.0f);
        skin.Palette.DimText = new Vector4(0.66f, 0.70f, 0.78f, 1.0f);
        skin.Palette.Panel = new Vector4(0.10f, 0.12f, 0.17f, 0.96f);
        skin.Palette.Accent = new Vector4(0.85f, 0.42f, 0.30f, 1.0f);
        skin.Palette.Warning = new Vector4(1.00f, 0.80f, 0.34f, 1.0f);
        skin.Palette.Error = new Vector4(1.00f, 0.48f, 0.50f, 1.0f);
        skin.Palette.Info = new Vector4(0.38f, 0.74f, 1.00f, 1.0f);
        return skin;
    }

    private static UISkin CreateLightSkin()
    {
        var font = new UIFont(Path.Combine(AppContext.BaseDirectory, "Assets", "fonts", "cascadia_mono"), "cascadia_mono.ttf");
        var skin = new UISkin(font);
        skin.Palette.Text = new Vector4(0.08f, 0.09f, 0.13f, 1.0f);
        skin.Palette.DimText = new Vector4(0.35f, 0.39f, 0.46f, 1.0f);
        skin.Palette.Panel = new Vector4(0.95f, 0.96f, 0.98f, 0.96f);
        skin.Palette.Accent = new Vector4(0.72f, 0.30f, 0.16f, 1.0f);
        skin.Palette.Warning = new Vector4(0.62f, 0.35f, 0.00f, 1.0f);
        skin.Palette.Error = new Vector4(0.70f, 0.14f, 0.21f, 1.0f);
        skin.Palette.Info = new Vector4(0.06f, 0.38f, 0.72f, 1.0f);
        return skin;
    }

    private static string HexRgb(Vector4 c) => UIPalette.ToHex(c);

    private static void AssertContainedInside(UIRect inner, UIRect outer, string name)
    {
        Assert.False(inner.IsEmpty, $"{name} rect should not be empty.");
        Assert.True(inner.Min.X >= outer.Min.X - 0.5f, $"{name}.Min.X ({inner.Min.X}) < outer.Min.X ({outer.Min.X})");
        Assert.True(inner.Max.X <= outer.Max.X + 0.5f, $"{name}.Max.X ({inner.Max.X}) > outer.Max.X ({outer.Max.X})");
        Assert.True(inner.Min.Y >= outer.Min.Y - 0.5f, $"{name}.Min.Y ({inner.Min.Y}) < outer.Min.Y ({outer.Min.Y})");
        Assert.True(inner.Max.Y <= outer.Max.Y + 0.5f, $"{name}.Max.Y ({inner.Max.Y}) > outer.Max.Y ({outer.Max.Y})");
    }

    [Fact]
    public void Console_rows_recolor_live_across_dark_and_light_skin_switches()
    {
        UISkin darkSkin = CreateDarkSkin();
        UISkin lightSkin = CreateLightSkin();

        var compositor = new UICompositor(new Camera2D(new Vector2(800.0f, 600.0f)));
        UIModule ui = compositor.CreateModule();
        ui.Skin = darkSkin;
        using var host = new HorizonSessionHost();
        using var viewport = new HorizonViewportView(
            host,
            key => key,
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            (_, _) => { },
            loadSavedDockLayout: false);

        ui.AddComponent(viewport);
        viewport.ToolsPanel.Visible = true;
        viewport.ToolsPanel.OpenConsoleTab();

        DateTimeOffset ts = new(2026, 12, 7, 12, 0, 0, TimeSpan.Zero);
        viewport.ToolsPanel.AddConsoleEntriesForTests(
        [
            new HorizonLogEntry("separator", "Session started", ts),
            new HorizonLogEntry("info", "All good", ts),
            new HorizonLogEntry("warn", "Low frame budget", ts),
            new HorizonLogEntry("error", "Shader compile failed", ts),
        ]);

        var labels = viewport.ToolsPanel.ConsoleBody.Children.OfType<Label>().ToList();
        Assert.Equal(4, labels.Count);

        string darkWarnHex = HexRgb(darkSkin.Tokens.ResolveInk(UIInkRole.Warning));
        string darkErrHex = HexRgb(darkSkin.Tokens.ResolveInk(UIInkRole.Danger));
        string darkTextHex = HexRgb(darkSkin.Tokens.ResolveInk(UIInkRole.Primary));

        Assert.Equal(UIInkRole.Info, labels[0].InkRole);
        Assert.Equal(UIInkRole.Primary, labels[1].InkRole);
        Assert.Null(labels[1].Color);
        Assert.Contains($"[color:{darkWarnHex}][warn][/color]", labels[2].Text);
        Assert.Contains($"[color:{darkTextHex}]Low frame budget[/color]", labels[2].Text);
        Assert.Contains($"[color:{darkErrHex}][error][/color]", labels[3].Text);

        // Live switch to Light theme: OnSkinChanged fires via UIModule.Skin setter
        ui.Skin = lightSkin;

        string lightWarnHex = HexRgb(lightSkin.Tokens.ResolveInk(UIInkRole.Warning));
        string lightErrHex = HexRgb(lightSkin.Tokens.ResolveInk(UIInkRole.Danger));
        string lightTextHex = HexRgb(lightSkin.Tokens.ResolveInk(UIInkRole.Primary));

        Assert.Contains($"[color:{lightWarnHex}][warn][/color]", labels[2].Text);
        Assert.Contains($"[color:{lightTextHex}]Low frame budget[/color]", labels[2].Text);
        Assert.Contains($"[color:{lightErrHex}][error][/color]", labels[3].Text);
        Assert.NotEqual(darkWarnHex, lightWarnHex);
        Assert.NotEqual(darkErrHex, lightErrHex);

        // Switch back to Dark theme: colors restore cleanly
        ui.Skin = darkSkin;
        Assert.Contains($"[color:{darkWarnHex}][warn][/color]", labels[2].Text);
        Assert.Contains($"[color:{darkErrHex}][error][/color]", labels[3].Text);
        compositor.RemoveModule(ui);
    }

    [Fact]
    public void Inspector_labels_use_reactive_InkRole_without_baked_colors()
    {
        UISkin darkSkin = CreateDarkSkin();
        UISkin lightSkin = CreateLightSkin();

        var compositor = new UICompositor(new Camera2D(new Vector2(800.0f, 600.0f)));
        UIModule ui = compositor.CreateModule();
        ui.Skin = darkSkin;
        using var host = new HorizonSessionHost();
        using var viewport = new HorizonViewportView(
            host,
            key => key,
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            (_, _) => { },
            loadSavedDockLayout: false);

        ui.AddComponent(viewport);
        viewport.InspectorPanel.Visible = true;
        viewport.InspectorPanel.ApplyInspectedObject(new HorizonInspectedObject(
            Found: true,
            Id: 7,
            Name: "PlayerShip",
            ObjectType: "SpriteEntity",
            Namespace: "Game",
            Path: ["Transform"],
            Members:
            [
                new HorizonInspectedMember("Speed", "PlayerShip", "float", "float", JsonValue.Create(2.5f), Writable: true, 0.0f, 10.0f, true, 0, [], null),
                new HorizonInspectedMember("Status", "PlayerShip", "string", "readonly", JsonValue.Create("Alive"), Writable: false, 0.0f, 0.0f, false, 0, [], null),
            ],
            Error: null));

        Assert.Equal("SpriteEntity (Game)  ·  Transform", viewport.InspectorPanel.CurrentSubtitle);
        DockPane inspectorPane = Assert.Single(viewport.DockWorkspace.Panes, p => p.Id == HorizonViewportView.PANE_INSPECTOR);
        Assert.Equal("PlayerShip", inspectorPane.Context);
        Assert.Equal("SpriteEntity (Game)  ·  Transform", inspectorPane.Subtitle);

        var rowLabels = new List<Label>();
        foreach (UIComponent child in viewport.InspectorPanel.BodyPanel.Children)
        {
            foreach (UIComponent inner in child.Children)
            {
                if (inner is Label l)
                    rowLabels.Add(l);
            }
        }

        Assert.True(rowLabels.Count >= 3);
        Assert.All(rowLabels, label =>
        {
            Assert.Null(label.Color);
            Assert.Equal(UIInkRole.Secondary, label.InkRole);
        });

        ui.Skin = lightSkin;
        Assert.Equal("SpriteEntity (Game)  ·  Transform", inspectorPane.Subtitle);
        Vector4 lightSecondary = lightSkin.Tokens.ResolveInk(UIInkRole.Secondary);
        Assert.True(lightSecondary.X < 0.45f, $"Light secondary ink should stay dark, got {lightSecondary}");
        compositor.RemoveModule(ui);
    }

    [Theory]
    [InlineData(800.0f, 600.0f, false, false)]
    [InlineData(240.0f, 360.0f, false, true)]
    [InlineData(266.0f, 100.0f, true, false)]
    [InlineData(266.0f, 38.0f, true, false)]
    public void Crash_card_clamps_inside_short_and_narrow_viewports(float width, float height, bool expectCompactBanner, bool expectVerticalButtons)
    {
        UISkin darkSkin = CreateDarkSkin();
        using var host = new HorizonSessionHost();
        using var viewport = new HorizonViewportView(
            host,
            key => key switch
            {
                "horizon.status_crashed" => "Crashed",
                _ => key
            },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            () => { },
            (_, _) => { },
            loadSavedDockLayout: false);

        HorizonViewportView.HorizonViewportSurface surface = viewport.Surface;
        surface.UpdateOverlayState(HorizonSessionState.Crashed, "Unhandled NullReferenceException in PlayerController.Update after long stack trace!", hasTexture: false);

        var bounds = new UIRect(Vector2.Zero, new Vector2(width, height));
        surface.MeasureTree(darkSkin);
        surface.ArrangeTree(bounds);

        Assert.True(surface.EmptyTitleLabel.Visible);
        Assert.True(surface.CrashActionsRow.Visible);
        Assert.True(surface.RestartOnCrashButton.Visible);
        Assert.True(surface.OpenConsoleOnCrashButton.Visible);
        Assert.Equal(!expectCompactBanner, surface.EmptyBodyLabel.Visible);
        Assert.Equal(expectVerticalButtons ? UIDirection.Vertical : UIDirection.Horizontal, surface.CrashActionsRow.Direction);

        AssertContainedInside(surface.EmptyTitleLabel.Bounds, bounds, "EmptyTitleLabel");
        AssertContainedInside(surface.RestartOnCrashButton.Bounds, bounds, "RestartOnCrashButton");
        AssertContainedInside(surface.OpenConsoleOnCrashButton.Bounds, bounds, "OpenConsoleOnCrashButton");
        AssertContainedInside(surface.CrashCardBounds, bounds, "CrashCardBounds");
    }

    [Fact]
    public void SurfaceRole_Card_and_AccentTint_diverge_between_dark_and_light_skins()
    {
        UISkin darkSkin = CreateDarkSkin();
        UISkin lightSkin = CreateLightSkin();

        UISurfaceRecipe darkCard = darkSkin.Tokens.ResolveSurface(UISurfaceRole.Card);
        UISurfaceRecipe lightCard = lightSkin.Tokens.ResolveSurface(UISurfaceRole.Card);
        Assert.True(darkCard.Fill.X < 0.25f);
        Assert.True(lightCard.Fill.X > 0.85f);

        UISurfaceRecipe darkAccent = darkSkin.Tokens.ResolveSurface(UISurfaceRole.AccentTint);
        UISurfaceRecipe lightAccent = lightSkin.Tokens.ResolveSurface(UISurfaceRole.AccentTint);
        Assert.NotEqual(darkAccent.Fill, lightAccent.Fill);

        // Agent badge luminance adapts to both light and dark cards
        Vector4 darkCodex = new(30.0f / 255.0f, 32.0f / 255.0f, 40.0f / 255.0f, 1.0f);
        Vector4 onDark = AgenticController.EnsureAgentBadgeContrast(darkCodex, lightSurface: false);
        Vector4 brightTint = new(0.95f, 0.92f, 0.72f, 1.0f);
        Vector4 onLight = AgenticController.EnsureAgentBadgeContrast(brightTint, lightSurface: true);
        float lumDark = 0.2126f * onDark.X + 0.7152f * onDark.Y + 0.0722f * onDark.Z;
        float lumLight = 0.2126f * onLight.X + 0.7152f * onLight.Y + 0.0722f * onLight.Z;
        Assert.True(lumDark >= 0.34f);
        Assert.True(lumLight <= 0.55f);
    }
}

using Hex.Dawn;
using Hex.Shell;

using Horizon.UI.Components;

namespace Hex.Tests;

public sealed class HexFaceContextTests
{
    [Fact]
    public void Noon_face_suppresses_all_Dawn_subsurfaces_even_when_designer_or_notebook_is_active_in_Dawn()
    {
        // Regression: having a layout open in Dawn Designer (or Notebook / Picture / Game Preview / Code)
        // must never bleed into Agentic (Noon).
        Assert.Equal(HexSurfaceContext.Noon, DawnScene.ResolveSurfaceContext(
            HexFace.Noon, horizonPreviewShown: false, layoutTools: true, notebookShown: false, hasPicture: false, plainShown: false));
        Assert.Equal(HexSurfaceContext.Noon, DawnScene.ResolveSurfaceContext(
            HexFace.Noon, horizonPreviewShown: true, layoutTools: true, notebookShown: true, hasPicture: true, plainShown: false));
        Assert.Equal(HexSurfaceContext.Noon, DawnScene.ResolveSurfaceContext(
            HexFace.Noon, horizonPreviewShown: false, layoutTools: false, notebookShown: false, hasPicture: false, plainShown: false));
    }

    [Fact]
    public void Dawn_subsurfaces_resolve_exclusively_by_precedence()
    {
        // Horizon Game Preview covers any underlying document (Designer, Notebook, Picture, Code).
        Assert.Equal(HexSurfaceContext.HorizonPreview, DawnScene.ResolveSurfaceContext(
            HexFace.Dawn, horizonPreviewShown: true, layoutTools: true, notebookShown: false, hasPicture: false, plainShown: false));
        Assert.Equal(HexSurfaceContext.HorizonPreview, DawnScene.ResolveSurfaceContext(
            HexFace.Dawn, horizonPreviewShown: true, layoutTools: false, notebookShown: false, hasPicture: false, plainShown: false));

        // Designer active in Dawn
        Assert.Equal(HexSurfaceContext.Designer, DawnScene.ResolveSurfaceContext(
            HexFace.Dawn, horizonPreviewShown: false, layoutTools: true, notebookShown: false, hasPicture: false, plainShown: false));

        // Notebook active in Dawn
        Assert.Equal(HexSurfaceContext.Notebook, DawnScene.ResolveSurfaceContext(
            HexFace.Dawn, horizonPreviewShown: false, layoutTools: false, notebookShown: true, hasPicture: false, plainShown: false));

        // Picture tab active in Dawn
        Assert.Equal(HexSurfaceContext.Picture, DawnScene.ResolveSurfaceContext(
            HexFace.Dawn, horizonPreviewShown: false, layoutTools: false, notebookShown: false, hasPicture: true, plainShown: false));

        // Welcome screen in Dawn
        Assert.Equal(HexSurfaceContext.Welcome, DawnScene.ResolveSurfaceContext(
            HexFace.Dawn, horizonPreviewShown: false, layoutTools: false, notebookShown: false, hasPicture: false, plainShown: true));

        // Code editor in Dawn
        Assert.Equal(HexSurfaceContext.Code, DawnScene.ResolveSurfaceContext(
            HexFace.Dawn, horizonPreviewShown: false, layoutTools: false, notebookShown: false, hasPicture: false, plainShown: false));
    }

    [Fact]
    public void StatusBar_and_UICommands_hide_designer_and_code_items_when_switching_to_Noon()
    {
        HexFace face = HexFace.Dawn;
        bool layoutTools = true;
        HexSurfaceContext Current() => DawnScene.ResolveSurfaceContext(face, false, layoutTools, false, false, false);

        var bar = new StatusBar();
        StatusItem components = bar.Add("47 components", right: true);
        components.IsVisible = () => Current() == HexSurfaceContext.Designer;
        StatusItem caret = bar.Add("Ln 1, Col 1", right: true);
        caret.IsVisible = () => Current() == HexSurfaceContext.Code;
        StatusItem agents = bar.Add("16 agents", right: true);
        agents.IsVisible = () => true;

        var commands = new UICommands();
        commands.Declare("Layout", "group");
        commands.ShowMenuWhen("Layout", () => Current() == HexSurfaceContext.Designer);
        MenuItem group = commands.Add("Layout/group", "Group", () => { }, "Ctrl+G", use: UIKeyUse.Bound);

        // In Dawn Designer: designer status items & Layout menu are active, code items hidden.
        Assert.True(components.Shown);
        Assert.False(caret.Shown);
        Assert.True(agents.Shown);
        Assert.True(commands.CanPick(group));

        // Switch to Agentic (Noon) while layout editor remains active in Dawn:
        // Designer status items & Layout menu disappear immediately; workspace/agentic items remain.
        face = HexFace.Noon;
        Assert.False(components.Shown);
        Assert.False(caret.Shown);
        Assert.True(agents.Shown);
        Assert.False(commands.CanPick(group));

        // Return to Dawn Code: only code items show.
        face = HexFace.Dawn;
        layoutTools = false;
        Assert.False(components.Shown);
        Assert.True(caret.Shown);
        Assert.False(commands.CanPick(group));
    }
}

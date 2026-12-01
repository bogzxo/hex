using Hex.Core.Modules;
using Hex.Dawn;
using Hex.Shell;

using Horizon.UI.Components;

namespace Hex.Tests;

[Collection("HexModules")]
public sealed class DawnModuleContributionTests : IDisposable
{
    public DawnModuleContributionTests() => HexModules.ResetForTests();
    public void Dispose() => HexModules.ResetForTests();

    [Fact]
    public void Photos_keeps_its_palette_and_explorer_slots_and_refuses_a_stale_command_while_off()
    {
        var commands = new UICommands();
        commands.Declare("File", "open");
        commands.Add("File/open", "Open File", () => { });
        var problems = new List<string>();
        var ui = new DawnModuleUi(PhotosModule.Definition, commands, () => "example.png", problems.Add, selfTest: true);
        new PhotosModuleContribution().Register(ui);
        commands.Add("File/open", "Open Recent", () => { });
        var bar = new MenuBar();
        commands.Build(bar);

        string photoTitle = HexText.Get("photos_viewer.open_in");
        Menu file = Assert.Single(bar.Menus);
        Assert.Equal(["Open File", photoTitle, "Open Recent"], file.Everything().Select(entry => entry.Item.Label));
        MenuItem photo = file.Items[1];
        Assert.True(photo.PaletteOnly);
        Assert.True(photo.IsVisible!());

        var explorer = new Menu("file");
        explorer.Add("Open File", () => { });
        ui.AddExplorerItems(explorer, new("example.png", IsFolder: false, IsRoot: false));
        explorer.Add("New File", () => { });
        Assert.Equal(["Open File", photoTitle, "New File"], explorer.Items.Select(item => item.Label));

        HexModules.SetEnabled(PhotosModule.Id, false);
        Assert.False(photo.IsVisible!());
        Assert.False(explorer.Items[1].IsVisible!());
        photo.OnPicked!();
        explorer.Items[1].OnPicked!();
        string title = HexText.Strings.GetValueOrDefault(PhotosModule.Definition.TitleKey, PhotosModule.Id);
        string notice = HexText.Get("modules.off", ("name", title));
        Assert.Equal([notice, notice], problems);

        var reopened = new Menu("file");
        ui.AddExplorerItems(reopened, new("example.png", IsFolder: false, IsRoot: false));
        Assert.Empty(reopened.Items);
    }

    [Fact]
    public void Submenu_and_document_commands_share_the_module_gate()
    {
        var commands = new UICommands();
        commands.Declare("File", "open");
        var problems = new List<string>();
        int ran = 0;
        var ui = new DawnModuleUi(PhotosModule.Definition, commands, () => null, problems.Add, selfTest: true);
        ui.Submenu("File/open", "Tools", menu => menu.Add("Run", () => ran++));
        ui.DocumentItems((menu, path) =>
        {
            if (path is not null)
                menu.Add("Document action", () => ran++);
        });
        var bar = new MenuBar();
        commands.Build(bar);
        MenuItem submenu = Assert.Single(Assert.Single(bar.Menus).Items);
        MenuItem command = Assert.Single(submenu.Submenu!.Items);
        var document = new Menu("tab");
        ui.AddDocumentItems(document, "example.png");
        MenuItem documentCommand = Assert.Single(document.Items);
        Assert.True(submenu.Listed);
        command.OnPicked!();
        documentCommand.OnPicked!();
        Assert.Equal(2, ran);

        HexModules.SetEnabled(PhotosModule.Id, false);
        Assert.False(submenu.Listed);
        Assert.True(ui.OwnsDisabledCommand(command));
        command.OnPicked!();
        documentCommand.OnPicked!();
        Assert.Equal(2, ran);
        Assert.Equal(2, problems.Count);
    }
}

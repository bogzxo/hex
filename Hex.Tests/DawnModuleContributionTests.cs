using Hex.Core.Modules;
using Hex.Dawn;
using Hex.Shell;

using Horizon.UI.Components;

namespace Hex.Tests;

[Collection("HexModules")]
public sealed class DawnModuleContributionTests : IDisposable
{
    public DawnModuleContributionTests()
    {
        HexModules.ResetForTests();
        DawnModuleContributions.ResetForTests();
    }

    public void Dispose()
    {
        DawnModuleContributions.ResetForTests();
        HexModules.ResetForTests();
    }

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

    [Fact]
    public void Snapshot_preserves_registration_order_replaces_duplicates_and_allocates_zero_bytes()
    {
        const string firstId = "test_contrib_first", secondId = "test_contrib_second";
        HexModuleCatalog.Register(new HexModule(firstId));
        HexModuleCatalog.Register(new HexModule(secondId));
        try
        {
            var firstOriginal = new NoopContribution();
            var firstReplacement = new NoopContribution();
            var second = new NoopContribution();

            DawnModuleContributions.Register(firstId, () => firstOriginal);
            DawnModuleContributions.Register(secondId, () => second);
            DawnModuleContributions.Register("TEST_CONTRIB_FIRST", () => firstReplacement);

            var snapshot = DawnModuleContributions.Snapshot();
            Assert.Equal(2, snapshot.Length);
            Assert.Equal(firstId, snapshot[0].Id);
            Assert.Equal(secondId, snapshot[1].Id);
            Assert.Same(firstReplacement, snapshot[0].Create());
            Assert.Same(second, snapshot[1].Create());

            // Warm up before measuring allocations
            int warm = 0;
            foreach (var entry in DawnModuleContributions.Snapshot())
                warm += entry.Id.Length;

            long before = GC.GetAllocatedBytesForCurrentThread();
            int count = 0;
            for (int i = 0; i < 1000; i++)
            {
                foreach (var entry in DawnModuleContributions.Snapshot())
                    count += entry.Id.Length;
            }
            long after = GC.GetAllocatedBytesForCurrentThread();

            Assert.True(warm > 0);
            Assert.Equal(warm * 1000, count);
            Assert.Equal(0L, after - before);
        }
        finally
        {
            HexModuleCatalog.RemoveRuntimeDefinitionForTests(firstId);
            HexModuleCatalog.RemoveRuntimeDefinitionForTests(secondId);
        }
    }

    private sealed class NoopContribution : IDawnModuleContribution
    {
        public void Register(DawnModuleUi ui) { }
    }
}

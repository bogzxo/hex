using Hex.Core.Modules;
using Hex.Shell;

using Horizon.UI.Components;

using Key = Horizon.Input.Key;

namespace Hex.Dawn;

/// <summary>The explorer file or folder a module's context items are for.</summary>
public readonly record struct DawnModuleExplorerTarget(string Path, bool IsFolder, bool IsRoot);

/// <summary>Module contributions use Dawn's existing command table and context menus.</summary>
public sealed class DawnModuleUi
{
    private readonly HexModuleDescriptor module;
    private readonly UICommands commands;
    private readonly Func<string?> documentPath;
    private readonly Action<string> sayProblem;
    private readonly List<IDisposable> hooks = [];
    private readonly HashSet<MenuItem> commandItems = new(ReferenceEqualityComparer.Instance);
    private Action<Menu, DawnModuleExplorerTarget>? explorerItems;
    private Action<Menu, string?>? documentItems;

    internal DawnModuleUi(HexModuleDescriptor module, UICommands commands, Func<string?> documentPath, Action<string> sayProblem,
        bool selfTest = false)
    {
        this.module = module;
        this.commands = commands;
        this.documentPath = documentPath;
        this.sayProblem = sayProblem;
        IsSelfTest = selfTest;
    }

    public string? ActiveDocumentPath => documentPath();
    public bool IsSelfTest { get; }
    public bool Enabled => HexModules.IsEnabled(module.Id);
    public string Text(string key) => HexText.Get(key);
    public void SayProblem(string message) => sayProblem(message);

    public void Command(string group, string title, Action execute, string key = "", string icon = "",
        UIKeyUse use = UIKeyUse.Shown, bool paletteOnly = false, Func<bool>? visible = null, Func<bool>? enabled = null)
    {
        MenuItem item = commands.Add(group, title, Guard(execute), key, icon, use);
        item.PaletteOnly = paletteOnly;
        item.IsVisible = () => Enabled && (visible?.Invoke() ?? true);
        item.IsEnabled = enabled;
        commandItems.Add(item);
    }

    public void Submenu(string group, string title, Action<Menu> fill, string icon = "")
    {
        Menu menu = commands.AddMenu(group, title, icon);
        menu.IsVisible = () => Enabled;
        fill(menu);
        GuardItems(menu, 0, trackCommands: true);
    }

    public void ExplorerItems(Action<Menu, DawnModuleExplorerTarget> add) => explorerItems += add;
    public void DocumentItems(Action<Menu, string?> add) => documentItems += add;

    public void OnEnabled(Action action, bool runForCurrentState = false) =>
        hooks.Add(HexModules.OnEnabled(module.Id, action, runForCurrentState));

    public void OnDisabled(Action action, bool runForCurrentState = false) =>
        hooks.Add(HexModules.OnDisabled(module.Id, action, runForCurrentState));

    internal void ShowMenuWhen(string title, Func<bool> visible) => commands.ShowMenuWhen(title, () => Enabled && visible());

    internal void DeclareSubmenu(string group, string name, string title, string icon, params string[] groups) =>
        commands.DeclareSubmenu(group, name, title, icon, groups);

    internal void Bind(Key key, Action execute) => commands.Bind(key, Guard(execute));

    internal void AddExplorerItems(Menu menu, DawnModuleExplorerTarget target) => AddContextItems(menu, target, explorerItems);
    internal void AddDocumentItems(Menu menu, string? path) => AddContextItems(menu, path, documentItems);

    private void AddContextItems<T>(Menu menu, T target, Action<Menu, T>? add)
    {
        if (add is null || !Enabled)
            return;

        int start = menu.Items.Count;
        add(menu, target);
        GuardItems(menu, start);
    }

    private void GuardItems(Menu menu, int start, bool trackCommands = false)
    {
        for (int index = start; index < menu.Items.Count; index++)
        {
            MenuItem item = menu.Items[index];
            if (item.IsSeparator)
                continue;

            Func<bool>? visible = item.IsVisible;
            item.IsVisible = () => Enabled && (visible?.Invoke() ?? true);
            if (item.OnPicked is { } execute)
            {
                item.OnPicked = Guard(execute);
                if (trackCommands)
                    commandItems.Add(item);
            }
            if (item.Submenu is { } submenu)
                GuardItems(submenu, 0, trackCommands);
        }
    }

    private Action Guard(Action execute) => () =>
    {
        if (Enabled)
            execute();
        else
            RefuseCommand();
    };

    internal bool OwnsDisabledCommand(MenuItem item) => !Enabled && commandItems.Contains(item);

    internal string RefuseCommand()
    {
        string title = HexText.Strings.GetValueOrDefault(module.TitleKey, module.Id);
        string notice = HexText.Get("modules.off", ("name", title));
        sayProblem(notice);
        return notice;
    }

    internal void DisposeHooks()
    {
        foreach (IDisposable hook in hooks)
            hook.Dispose();
        hooks.Clear();
    }
}

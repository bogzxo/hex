namespace Hex.Core.Modules;

public enum ModuleSettingScope
{
    User,
    Workspace
}

/// <summary>Explicit localisation keys when a row differs from the settings catalog conventions.</summary>
public sealed record ModuleSettingText(string? TitleKey = null, string? HelpKey = null);

/// <summary>A settings row declared by a module.</summary>
public abstract record ModuleSetting(string Key, string Section, ModuleSettingScope Scope, bool HideWithModule,
    ModuleSettingText? Text);

/// <summary>A settings row with a persisted value and a typed default.</summary>
public abstract record ModuleSetting<T>(string Key, T Default, string Section, ModuleSettingScope Scope,
    bool HideWithModule, ModuleSettingText? Text) : ModuleSetting(Key, Section, Scope, HideWithModule, Text);

public sealed record ModuleFlag(string Key, bool Default, string Section,
    ModuleSettingScope Scope = ModuleSettingScope.User, bool HideWithModule = true, ModuleSettingText? Text = null)
    : ModuleSetting<bool>(Key, Default, Section, Scope, HideWithModule, Text);

public sealed record ModuleChoice(string Key, string Default, string Section, IReadOnlyList<string> Choices,
    ModuleSettingScope Scope = ModuleSettingScope.User, bool HideWithModule = true, ModuleSettingText? Text = null)
    : ModuleSetting<string>(Key, Default, Section, Scope, HideWithModule, Text);

public sealed record ModuleNumber(string Key, float Default, string Section, float Least, float Most, float Step = 1.0f,
    bool Slider = false, string Unit = "", ModuleSettingScope Scope = ModuleSettingScope.User,
    bool HideWithModule = true, ModuleSettingText? Text = null)
    : ModuleSetting<float>(Key, Default, Section, Scope, HideWithModule, Text);

public sealed record ModuleText(string Key, string Default, string Section,
    ModuleSettingScope Scope = ModuleSettingScope.User, bool HideWithModule = true, ModuleSettingText? Text = null)
    : ModuleSetting<string>(Key, Default, Section, Scope, HideWithModule, Text);

/// <summary>A button that reveals another row. It has no value in the settings file.</summary>
public sealed record ModuleSettingLink(string Key, string Section, string TargetKey, string ButtonTextKey,
    ModuleSettingScope Scope = ModuleSettingScope.User, bool HideWithModule = true, ModuleSettingText? Text = null)
    : ModuleSetting(Key, Section, Scope, HideWithModule, Text);

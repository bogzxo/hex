using System.Text.Json.Nodes;

using Hex.Core;

using Horizon.HIDL;
using Horizon.HIDL.Library;
using Horizon.HIDL.Runtime;
using Horizon.UI.Components;

namespace Hex.Tests;

public sealed class HexSettingsReliabilityTests : IDisposable
{
    private readonly string folder = Directory.CreateTempSubdirectory("hex-settings-reliability-").FullName;

    public void Dispose() => Directory.Delete(folder, recursive: true);

    private static ObjectValue HidlObject(params (string Key, IRuntimeValue Value)[] entries)
    {
        var obj = new HIDLObject();
        foreach (var (key, value) in entries)
            obj.Add(key, value);
        return obj.ToValue();
    }

    [Fact]
    public void Snapshot_isolates_mutable_collections_from_later_mutations()
    {
        var settings = new HexSettings(null);
        settings.SetLanguageOverride(Path.Combine(folder, "a.txt"), "csharp");
        settings.ServerSettings["clangd"] = new JsonObject
        {
            ["clangd"] = new JsonObject { ["fallbackFlags"] = new JsonArray("-std=c++20") }
        };
        settings.SetUser("tab_size", new NumberValue(2));
        settings.ExceptionBreakpoints["all"] = true;
        settings.FileAssociations["*.foo"] = "python";
        settings.AddedServers.Add(new HexAddedServer("zig", "zls", [".zig"], "zls", ["--stdio"]));
        settings.DisabledExtensions.Add("ext-a");
        settings.ExtensionSources.Add("owner/repo");
        settings.CatalogExtensions.Add("cat-a");
        settings.ServerPaths["csharp"] = "csharp-ls";
        settings.ServerLatest["csharp"] = "1.0.0";
        settings.ServerSkipped["csharp"] = "0.9.0";
        settings.ExtensionSettings["ext-a"] = new(StringComparer.OrdinalIgnoreCase) { ["enabled"] = Values.Bool(true) };

        HexSettings snapshot = settings.Snapshot();

        // Mutate live settings in place, including nested JsonObject and ExtensionSettings dictionaries.
        settings.LanguageOverrides.Clear();
        settings.ServerSettings["clangd"]["clangd"]!["fallbackFlags"] = new JsonArray("-std=c++23");
        settings.ServerSettings["pyright"] = new JsonObject();
        settings.SetUser("tab_size", new NumberValue(8));
        settings.ExceptionBreakpoints["all"] = false;
        settings.FileAssociations["*.foo"] = "rust";
        settings.AddedServers.Clear();
        settings.DisabledExtensions.Add("ext-b");
        settings.ExtensionSources.Add("owner/other");
        settings.CatalogExtensions.Clear();
        settings.ServerPaths["csharp"] = "other-ls";
        settings.ServerLatest.Clear();
        settings.ServerSkipped["python"] = "2.0";
        settings.ExtensionSettings["ext-a"]["enabled"] = Values.Bool(false);

        Assert.Equal("csharp", Assert.Single(snapshot.LanguageOverrides).Value);
        Assert.Equal("-std=c++20", snapshot.ServerSettings["clangd"]["clangd"]!["fallbackFlags"]![0]!.GetValue<string>());
        Assert.False(snapshot.ServerSettings.ContainsKey("pyright"));
        Assert.True(snapshot.ExceptionBreakpoints["all"]);
        Assert.Equal("python", snapshot.FileAssociations["*.foo"]);
        Assert.Single(snapshot.AddedServers);
        Assert.Equal(["ext-a"], snapshot.DisabledExtensions.ToArray());
        Assert.Equal(["owner/repo"], snapshot.ExtensionSources);
        Assert.Equal(["cat-a"], snapshot.CatalogExtensions.ToArray());
        Assert.Equal("csharp-ls", snapshot.ServerPaths["csharp"]);
        Assert.Equal("1.0.0", snapshot.ServerLatest["csharp"]);
        Assert.False(snapshot.ServerSkipped.ContainsKey("python"));
        Assert.True(Assert.IsType<BooleanValue>(snapshot.ExtensionSettings["ext-a"]["enabled"]).Value);
    }

    [Fact]
    public void TryApply_replaces_collections_without_duplication_across_reloads()
    {
        var settings = new HexSettings(null);
        ObjectValue serversFirst = HidlObject(("zig", HidlObject(
            ("name", new StringValue("zls")),
            ("extensions", Natives.List([".zig"])),
            ("command", new StringValue("zls")),
            ("args", Natives.List(["--stdio"])))));
        ObjectValue serversSecond = HidlObject(("odin", HidlObject(
            ("name", new StringValue("ols")),
            ("extensions", Natives.List([".odin"])),
            ("command", new StringValue("ols")),
            ("args", Natives.List(Array.Empty<string>())))));

        Assert.True(settings.TryApply("language_servers_added", serversFirst));
        Assert.True(settings.TryApply("language_servers_added", serversFirst));
        Assert.Single(settings.AddedServers);
        Assert.True(settings.TryApply("language_servers_added", serversSecond));
        Assert.Equal("odin", Assert.Single(settings.AddedServers).Language);

        Assert.True(settings.TryApply("disabled_extensions", Natives.List(["alpha", "beta"])));
        Assert.True(settings.TryApply("disabled_extensions", Natives.List(["gamma"])));
        Assert.Equal(["gamma"], settings.DisabledExtensions.ToArray());

        Assert.True(settings.TryApply("extension_sources", Natives.List(["a/b", "c/d"])));
        Assert.True(settings.TryApply("extension_sources", Natives.List(["e/f"])));
        Assert.Equal(["e/f"], settings.ExtensionSources);

        Assert.True(settings.TryApply("catalog_extensions", Natives.List(["cat1"])));
        Assert.True(settings.TryApply("catalog_extensions", Natives.List(["cat2"])));
        Assert.Equal(["cat2"], settings.CatalogExtensions.ToArray());

        Assert.True(settings.TryApply("language_server_paths", HidlObject(("csharp", new StringValue("a")))));
        Assert.True(settings.TryApply("language_server_paths", HidlObject(("python", new StringValue("b")))));
        Assert.False(settings.ServerPaths.ContainsKey("csharp"));
        Assert.Equal("b", settings.ServerPaths["python"]);

        Assert.True(settings.TryApply("language_server_latest", HidlObject(("csharp", new StringValue("1.0")))));
        Assert.True(settings.TryApply("language_server_latest", HidlObject(("rust", new StringValue("2.0")))));
        Assert.False(settings.ServerLatest.ContainsKey("csharp"));
        Assert.Equal("2.0", settings.ServerLatest["rust"]);

        Assert.True(settings.TryApply("language_server_skipped", HidlObject(("csharp", new StringValue("1.0")))));
        Assert.True(settings.TryApply("language_server_skipped", HidlObject(("rust", new StringValue("2.0")))));
        Assert.False(settings.ServerSkipped.ContainsKey("csharp"));
        Assert.Equal("2.0", settings.ServerSkipped["rust"]);
    }

    [Fact]
    public void ServerSettingsObject_preserves_int_long_float_double_bool_and_string()
    {
        var settings = new HexSettings(null);
        settings.ServerSettings["test"] = new JsonObject
        {
            ["intVal"] = JsonValue.Create(42),
            ["longVal"] = JsonValue.Create(123456L),
            ["floatVal"] = JsonValue.Create(1.5f),
            ["doubleVal"] = JsonValue.Create(2.25d),
            ["boolVal"] = JsonValue.Create(true),
            ["textVal"] = JsonValue.Create("hello")
        };

        ObjectValue written = settings.ServerSettingsObject().ToValue();
        ObjectValue server = Assert.IsType<ObjectValue>(written.Properties["test"]);
        Assert.Equal(42f, Assert.IsType<NumberValue>(server.Properties["intVal"]).Value);
        Assert.Equal(123456f, Assert.IsType<NumberValue>(server.Properties["longVal"]).Value);
        Assert.Equal(1.5f, Assert.IsType<NumberValue>(server.Properties["floatVal"]).Value);
        Assert.Equal(2.25f, Assert.IsType<NumberValue>(server.Properties["doubleVal"]).Value);
        Assert.True(Assert.IsType<BooleanValue>(server.Properties["boolVal"]).Value);
        Assert.Equal("hello", Assert.IsType<StringValue>(server.Properties["textVal"]).Value);
    }

    [Fact]
    public void ExtensionSettings_with_case_colliding_keys_do_not_throw_on_load()
    {
        string file = Path.Combine(folder, "nested", "settings.hor");
        var extensions = new HIDLObject()
            .Add("my-ext", new HIDLObject()
                .Add("mode", "fast")
                .Add("Mode", "accurate"));

        Directory.CreateDirectory(Path.GetDirectoryName(file)!);
        File.WriteAllText(file, SettingsSections.Write(file,
            (SettingsSections.EDITOR, new HIDLObject().Add("tab_size", 2f)),
            (SettingsSections.EXTENSIONS, extensions)));

        var loaded = new HexSettings(file);
        Assert.Null(loaded.LoadError);
        Assert.Equal(2, loaded.TabSize);
        Assert.Equal("accurate", Assert.IsType<StringValue>(loaded.ExtensionSettings["my-ext"]["mode"]).Value);
    }

    [Fact]
    public void Save_creates_missing_parent_directory()
    {
        string file = Path.Combine(folder, "deep", "dir", "settings.hor");
        var settings = new HexSettings(file) { TabSize = 6 };
        Assert.Null(settings.Save());
        Assert.True(File.Exists(file));
        Assert.Equal(6, new HexSettings(file).TabSize);
    }

    [Fact]
    public void UserValue_matches_EditorValues_for_non_overridden_and_overridden_keys()
    {
        string ws = Directory.CreateTempSubdirectory("hex-ws-").FullName;
        try
        {
            var settings = new HexSettings(null) { TabSize = 3, CodeFont = "jetbrains" };
            Assert.Null(settings.LoadWorkspace(ws));
            Assert.Null(settings.SetWorkspace("tab_size", new NumberValue(8)));
            Assert.True(settings.TryApply("tab_size", new NumberValue(8)));

            Dictionary<string, IRuntimeValue> effective = settings.EditorValues();
            foreach (HexSettingRow row in HexSettings.Rows)
            {
                if (settings.IsOverridden(row.Key))
                    continue;
                Assert.True(SettingProbe.Same(effective.GetValueOrDefault(row.Key), settings.UserValue(row.Key)), row.Key);
            }

            Assert.Equal(8, settings.TabSize);
            Assert.Equal(3f, Assert.IsType<NumberValue>(settings.UserValue("tab_size")).Value);
        }
        finally
        {
            Directory.Delete(ws, recursive: true);
        }
    }

    [Fact]
    public void EditPredictionsExcludeInForce_caches_until_patterns_change()
    {
        var settings = new HexSettings(null);
        Assert.Same(settings.EditPredictionsExclude, settings.EditPredictionsExcludeInForce);

        Assert.Null(settings.LoadWorkspace(folder));
        Assert.Null(settings.SetWorkspace(HexSettings.EDIT_PREDICTIONS_EXCLUDE, Natives.List(["**/custom.txt"])));
        settings.EditPredictionsExclude = ["**/custom.txt"];

        string[] first = settings.EditPredictionsExcludeInForce;
        string[] second = settings.EditPredictionsExcludeInForce;
        Assert.Same(first, second);
        Assert.Contains("**/custom.txt", first);
        Assert.Contains("**/.env", first);

        settings.EditPredictionsExclude = ["**/other.txt"];
        string[] third = settings.EditPredictionsExcludeInForce;
        Assert.NotSame(first, third);
        Assert.Contains("**/other.txt", third);
        Assert.DoesNotContain("**/custom.txt", third);
    }

    [Fact]
    public void LocalModelPresets_preserves_malformed_json_and_clamps_non_finite_context()
    {
        var settings = new HexSettings(null);
        const string malformed = "{ \"other-model\": { \"context\": 8192 ";
        settings.LocalAiPresets = malformed;

        Assert.True(LocalModelPresets.IsCorrupt(malformed));
        LocalModelPresets.UseProfile(settings, "model-a", "precise");
        Assert.Equal(malformed, settings.LocalAiPresets);

        LocalModelPresets.Save(settings, "model-a", new LocalModelPreset(16384, 0.5, 0.9, 40, 0.05, 1.0, "off", "auto", ""));
        Assert.Equal(malformed, settings.LocalAiPresets);

        LocalModelPresets.Reset(settings, "model-a");
        Assert.Equal(malformed, settings.LocalAiPresets);

        // Non-finite or huge context strings must not overflow (int) cast.
        var model = new LocalModel("file:c:/m/test.gguf", "test", LocalModelSource.File, @"c:\m\test.gguf", 1,
            LocalModelCaps.Chat, null, null, null, null, LocalModelFit.Fits, null);
        settings.LocalAiPresets = """{"file:c:/m/test.gguf":{"context":"Infinity","temperature":"NaN"}}""";
        LocalModelPreset parsedInf = LocalModelPresets.For(model, settings);
        Assert.Equal(LocalModelPresets.Default(model).Context, parsedInf.Context);
        Assert.Equal(LocalModelPresets.Default(model).Temperature, parsedInf.Temperature);

        settings.LocalAiPresets = """{"file:c:/m/test.gguf":{"context":1e20}}""";
        LocalModelPreset parsedHuge = LocalModelPresets.For(model, settings);
        Assert.Equal(1_048_576, parsedHuge.Context);
    }

    [Fact]
    public void HexEditorConfig_invalidates_cache_when_file_stamp_changes_and_matches_globs()
    {
        HexEditorConfig.ClearCache();
        string cfg = Path.Combine(folder, ".editorconfig");
        string target = Path.Combine(folder, "src", "file.cs");
        Directory.CreateDirectory(Path.GetDirectoryName(target)!);

        File.WriteAllText(cfg, "root = true\n\n[*.cs]\nindent_size = 2\n");
        DateTime t1 = new(2026, 1, 1, 0, 0, 0, DateTimeKind.Utc);
        File.SetLastWriteTimeUtc(cfg, t1);
        Assert.Equal(2, HexEditorConfig.For(target).IndentSize);

        File.WriteAllText(cfg, "root = true\n\n[*.{cs,fs}]\nindent_size = 4\n");
        File.SetLastWriteTimeUtc(cfg, t1.AddSeconds(5));
        Assert.Equal(4, HexEditorConfig.For(target).IndentSize);

        Assert.True(HexEditorConfig.Matches("*.{cs,fs}", "src/file.cs"));
        Assert.True(HexEditorConfig.Matches("src/**.cs", "src/sub/file.cs"));
        Assert.True(HexEditorConfig.Matches("file?.cs", "src/file1.cs"));
        Assert.False(HexEditorConfig.Matches("file?.cs", "src/file12.cs"));
    }

    [Fact]
    public void HexSettingsFollower_detects_editor_row_changes_without_false_positives()
    {
        var initial = new HexSettings(null);
        var current = new HexSettings(null);
        using var follower = new HexSettingsFollower("unused.hor", initial, _ => current);
        var seen = new List<SettingsChange>();
        follower.Changed += seen.Add;

        Assert.False(follower.Reload());
        Assert.Empty(seen);

        current.TabSize = 2;
        Assert.True(follower.Reload());
        SettingsChange change = Assert.Single(seen);
        Assert.Equal(["tab_size"], change.Keys);
        Assert.Equal(4, change.Previous.TabSize);
        Assert.Equal(2, change.Current.TabSize);
        Assert.False(follower.Reload());
    }
}

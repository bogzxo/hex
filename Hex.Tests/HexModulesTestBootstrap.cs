using System.Runtime.CompilerServices;

namespace Hex.Tests;

internal static class HexModulesTestBootstrap
{
    [ModuleInitializer]
    internal static void RegisterModules()
    {
        Hex.Module.Horizon.HorizonModulePlugin.Register();
        Hex.Module.Graphics.GraphicsModulePlugin.Register();
        Hex.Module.Designer.DesignerModulePlugin.Register();
        Hex.Module.Notebooks.NotebooksModulePlugin.Register();
        Hex.Module.LocalAi.LocalAiModulePlugin.Register();
        Hex.Module.Agentic.AgenticModulePlugin.Register();
        Hex.Module.Link.LinkModulePlugin.Register();
    }
}

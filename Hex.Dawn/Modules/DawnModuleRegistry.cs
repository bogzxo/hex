using Horizon.UI;

namespace Hex.Dawn;

/// <summary>
/// Decoupled host extension registry in <c>Hex.Dawn</c>. External module assemblies register their
/// implementations here at startup (via <c>[ModuleInitializer]</c> and explicit composition-root calls)
/// so <c>Hex.Dawn</c> holds zero compile-time references to any <c>Hex.Module.*</c> assembly.
/// </summary>
internal static class DawnModuleRegistry
{
    private static Func<HorizonHostContext, IHorizonPreviewService>? horizonFactory;
    private static Func<DawnContext, IHexDesignerService>? designerFactory;
    private static Func<UICompositor, ILayoutDebuggerService>? layoutDebuggerFactory;
    private static Func<Func<string, string, bool>, IHexFileKind>? designerFileKindFactory;
    private static Func<INotebookHost, INotebookModuleService>? notebooksFactory;
    private static Func<ILocalAiHost, ILocalAiModuleService>? localAiFactory;
    private static ILocalAiStaticOps? localAiOps;
    private static Func<string[], int>? localAgentRunner;
    private static Func<IAgenticHost, IAgenticModuleService>? agenticFactory;
    private static IAgenticStaticOps? agenticOps;
    private static Func<ILinkHost, ILinkModuleService>? linkFactory;
    private static IGraphicsService? graphics;

    public static IGraphicsService? Graphics => graphics;
    public static ILocalAiStaticOps? LocalAiOps => localAiOps;
    public static Func<string[], int>? LocalAgentRunner => localAgentRunner;
    public static IAgenticStaticOps? AgenticOps => agenticOps;

    public static void RegisterHorizon(Func<HorizonHostContext, IHorizonPreviewService> factory) =>
        horizonFactory = factory;

    public static void RegisterNotebooks(Func<INotebookHost, INotebookModuleService> factory) =>
        notebooksFactory = factory;

    public static void RegisterLocalAi(Func<ILocalAiHost, ILocalAiModuleService> factory, ILocalAiStaticOps? ops = null, Func<string[], int>? agentRunner = null)
    {
        localAiFactory = factory;
        localAiOps = ops;
        if (agentRunner is not null)
            localAgentRunner = agentRunner;
    }

    public static void RegisterAgentic(Func<IAgenticHost, IAgenticModuleService> factory, IAgenticStaticOps? ops = null)
    {
        agenticFactory = factory;
        agenticOps = ops;
    }

    public static void RegisterLink(Func<ILinkHost, ILinkModuleService> factory) =>
        linkFactory = factory;

    public static void RegisterGraphics(IGraphicsService service) =>
        graphics = service;

    public static void RegisterDesigner(
        Func<DawnContext, IHexDesignerService> factory,
        Func<UICompositor, ILayoutDebuggerService> debuggerFactory,
        Func<Func<string, string, bool>, IHexFileKind> fileKindFactory)
    {
        designerFactory = factory;
        layoutDebuggerFactory = debuggerFactory;
        designerFileKindFactory = fileKindFactory;
    }

    public static IHorizonPreviewService? CreateHorizon(HorizonHostContext context) =>
        horizonFactory?.Invoke(context);

    public static INotebookModuleService? CreateNotebooks(INotebookHost host) =>
        notebooksFactory?.Invoke(host);

    public static ILocalAiModuleService? CreateLocalAi(ILocalAiHost host) =>
        localAiFactory?.Invoke(host);

    public static IAgenticModuleService? CreateAgentic(IAgenticHost host) =>
        agenticFactory?.Invoke(host);

    public static ILinkModuleService? CreateLink(ILinkHost host) =>
        linkFactory?.Invoke(host);

    public static IHexDesignerService? CreateDesigner(DawnContext context) =>
        designerFactory?.Invoke(context);

    public static ILayoutDebuggerService? CreateLayoutDebugger(UICompositor stage) =>
        layoutDebuggerFactory?.Invoke(stage);

    public static IHexFileKind? CreateDesignerFileKind(Func<string, string, bool> openLayout) =>
        designerFileKindFactory?.Invoke(openLayout);
}

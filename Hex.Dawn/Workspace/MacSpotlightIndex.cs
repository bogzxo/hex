using System.Collections.Concurrent;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Text;

using Hex.Core;
using Horizon.Logging;

namespace Hex.Dawn;

/// <summary>Metadata indexed into macOS CoreSpotlight for a workspace root or recently opened file.</summary>
internal readonly record struct SpotlightItemMetadata(
    string UniqueIdentifier,
    string DomainIdentifier,
    string Title,
    string ContentDescription,
    string Path,
    string ContentType,
    IReadOnlyList<string> Keywords);

/// <summary>
/// Throttled background macOS CoreSpotlight indexer for Hex workspaces and recently opened files.
/// Activates only on macOS when running inside a signed <c>.app</c> bundle and <c>CoreSpotlight.framework</c>
/// is available; safe zero-allocation no-op everywhere else.
/// </summary>
internal sealed unsafe class MacSpotlightIndex : IDisposable
{
    public const string WORKSPACE_DOMAIN = "com.bogzxo.hex.workspace";
    public const string FILES_DOMAIN = "com.bogzxo.hex.files";

    private const string OBJC = "/usr/lib/libobjc.A.dylib";
    private const string CORE_SPOTLIGHT = "/System/Library/Frameworks/CoreSpotlight.framework/CoreSpotlight";
    private const float THROTTLE_SECONDS = 2.0f;
    private const int MAX_BATCH_ITEMS = 32;

    private readonly ConcurrentDictionary<string, SpotlightItemMetadata> pending = new(StringComparer.Ordinal);
    private float flushWait;
    private int flushing;
    private bool disposed;

    private static int frameworkChecked;
    private static bool frameworkAvailable;
    private static readonly Lazy<nint> Completion = new(() =>
        MacCompletionBlock.Create((nint)(delegate* unmanaged[Cdecl]<nint, nint, void>)&IndexCompleted));

    /// <summary>
    /// Builds pure cross-platform CoreSpotlight metadata for a file or workspace root.
    /// Uses <c>hex://open?path=...</c> or <c>hex://workspace?path=...</c> as the unique identifier.
    /// </summary>
    public static SpotlightItemMetadata BuildSpotlightMetadata(string path, string? workspaceName = null, bool isWorkspace = false)
    {
        string normalized = NormalizePath(path);
        string uniqueId = isWorkspace
            ? HexUrlRouter.BuildWorkspaceUrl(normalized)
            : HexUrlRouter.BuildOpenFileUrl(normalized);
        string domain = isWorkspace ? WORKSPACE_DOMAIN : FILES_DOMAIN;

        string title = isWorkspace
            ? (!string.IsNullOrWhiteSpace(workspaceName) ? workspaceName.Trim() : FallbackName(normalized))
            : FallbackName(normalized);

        string parent = Path.GetDirectoryName(normalized) ?? string.Empty;
        string description = isWorkspace
            ? $"Hex Workspace · {normalized}"
            : (!string.IsNullOrWhiteSpace(workspaceName) ? $"{workspaceName} · {parent}" : parent);

        string contentType = ClassifyContentType(normalized, isWorkspace);

        var keywords = new List<string>(5);
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        AddKeyword(keywords, seen, "Hex");
        if (isWorkspace)
            AddKeyword(keywords, seen, "Workspace");
        AddKeyword(keywords, seen, title);
        AddKeyword(keywords, seen, workspaceName);
        string ext = Path.GetExtension(normalized).TrimStart('.');
        if (ext.Length > 0)
            AddKeyword(keywords, seen, ext);

        return new SpotlightItemMetadata(uniqueId, domain, title, description, normalized, contentType, keywords);
    }

    /// <summary>Queues a workspace root or <c>.hex-workspace</c> file for throttled Spotlight indexing.</summary>
    public void EnqueueWorkspace(string path, string? workspaceName = null)
    {
        if (disposed || !OperatingSystem.IsMacOS() || !HexBundle.Inside || string.IsNullOrWhiteSpace(path))
            return;

        SpotlightItemMetadata item = BuildSpotlightMetadata(path, workspaceName, isWorkspace: true);
        pending[item.UniqueIdentifier] = item;
    }

    /// <summary>Queues a recently opened file for throttled Spotlight indexing.</summary>
    public void EnqueueRecentFile(string path, string? workspaceName = null)
    {
        if (disposed || !OperatingSystem.IsMacOS() || !HexBundle.Inside || string.IsNullOrWhiteSpace(path))
            return;

        SpotlightItemMetadata item = BuildSpotlightMetadata(path, workspaceName, isWorkspace: false);
        pending[item.UniqueIdentifier] = item;
    }

    /// <summary>
    /// Advances the throttle timer and flushes queued items on a background thread when due.
    /// Allocates nothing when idle.
    /// </summary>
    public void Update(float dt)
    {
        if (disposed || !OperatingSystem.IsMacOS() || !HexBundle.Inside || pending.IsEmpty)
            return;

        flushWait -= dt;
        if (flushWait > 0.0f)
            return;

        if (Interlocked.Exchange(ref flushing, 1) != 0)
            return;

        flushWait = THROTTLE_SECONDS;

        var batch = new List<SpotlightItemMetadata>(Math.Min(MAX_BATCH_ITEMS, pending.Count));
        foreach (string key in pending.Keys)
        {
            if (batch.Count >= MAX_BATCH_ITEMS)
                break;

            if (pending.TryRemove(key, out SpotlightItemMetadata item))
                batch.Add(item);
        }

        if (batch.Count == 0)
        {
            Volatile.Write(ref flushing, 0);
            return;
        }

        _ = Task.Run(() =>
        {
            try
            {
                if (!disposed && OperatingSystem.IsMacOS())
                    IndexBatchMac(batch);
            }
            catch (Exception e)
            {
                Log.Warning($"[Hex] CoreSpotlight indexing failed, {e.GetType().Name}: {e.Message}");
            }
            finally
            {
                Volatile.Write(ref flushing, 0);
            }
        });
    }

    public void Dispose()
    {
        disposed = true;
        pending.Clear();
    }

    [SupportedOSPlatform("macos")]
    private static bool EnsureCoreSpotlight()
    {
        if (Volatile.Read(ref frameworkChecked) != 0)
            return frameworkAvailable;

        bool loaded = NativeLibrary.TryLoad(CORE_SPOTLIGHT, out _)
            && objc_getClass("CSSearchableIndex") != 0
            && objc_getClass("CSSearchableItem") != 0
            && objc_getClass("CSSearchableItemAttributeSet") != 0;

        frameworkAvailable = loaded;
        Volatile.Write(ref frameworkChecked, 1);
        return loaded;
    }

    [SupportedOSPlatform("macos")]
    private static void IndexBatchMac(List<SpotlightItemMetadata> batch)
    {
        if (!EnsureCoreSpotlight())
            return;

        try
        {
            nint pool = objc_autoreleasePoolPush();
            try
            {
                nint indexClass = objc_getClass("CSSearchableIndex");
                if (SendBool(indexClass, sel_registerName("isIndexingAvailable")) == 0)
                    return;

                nint defaultIndex = Send(indexClass, sel_registerName("defaultSearchableIndex"));
                if (defaultIndex == 0)
                    return;

                nint itemsArray = SendIndex(objc_getClass("NSMutableArray"), sel_registerName("arrayWithCapacity:"), (nuint)batch.Count);
                if (itemsArray == 0)
                    return;

                nint attrSetClass = objc_getClass("CSSearchableItemAttributeSet");
                nint itemClass = objc_getClass("CSSearchableItem");
                nint allocSel = sel_registerName("alloc");
                nint initWithTypeSel = sel_registerName("initWithItemContentType:");
                nint initItemSel = sel_registerName("initWithUniqueIdentifier:domainIdentifier:attributeSet:");
                nint setTitleSel = sel_registerName("setTitle:");
                nint setDescSel = sel_registerName("setContentDescription:");
                nint setKeywordsSel = sel_registerName("setKeywords:");
                nint addObjectSel = sel_registerName("addObject:");
                nint releaseSel = sel_registerName("release");
                nint arrayCapSel = sel_registerName("arrayWithCapacity:");
                nint mutArrayClass = objc_getClass("NSMutableArray");

                for (int i = 0; i < batch.Count; i++)
                {
                    SpotlightItemMetadata meta = batch[i];
                    nint nsType = CreateNSString(meta.ContentType);
                    nint attrSet = Send(Send(attrSetClass, allocSel), initWithTypeSel, nsType);
                    if (attrSet == 0)
                        continue;

                    try
                    {
                        SendVoid(attrSet, setTitleSel, CreateNSString(meta.Title));
                        SendVoid(attrSet, setDescSel, CreateNSString(meta.ContentDescription));

                        if (meta.Keywords.Count > 0)
                        {
                            nint kwArray = SendIndex(mutArrayClass, arrayCapSel, (nuint)meta.Keywords.Count);
                            if (kwArray != 0)
                            {
                                for (int k = 0; k < meta.Keywords.Count; k++)
                                {
                                    nint kw = CreateNSString(meta.Keywords[k]);
                                    if (kw != 0)
                                        SendVoid(kwArray, addObjectSel, kw);
                                }
                                SendVoid(attrSet, setKeywordsSel, kwArray);
                            }
                        }

                        nint searchableItem = Send(
                            Send(itemClass, allocSel),
                            initItemSel,
                            CreateNSString(meta.UniqueIdentifier),
                            CreateNSString(meta.DomainIdentifier),
                            attrSet);
                        if (searchableItem != 0)
                        {
                            SendVoid(itemsArray, addObjectSel, searchableItem);
                            SendVoid(searchableItem, releaseSel);
                        }
                    }
                    finally
                    {
                        SendVoid(attrSet, releaseSel);
                    }
                }

                nuint count = SendUInt(itemsArray, sel_registerName("count"));
                if (count == 0)
                    return;
                nint completion = Completion.Value;
                if (completion != 0)
                {
                    Log.Info($"[Hex] CoreSpotlight submitted {count} items.");
                    SendVoid(defaultIndex, sel_registerName("indexSearchableItems:completionHandler:"), itemsArray, completion);
                }
                else
                    Log.Warning("[Hex] CoreSpotlight could not create an indexing completion handler.");
            }
            finally
            {
                objc_autoreleasePoolPop(pool);
            }
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            Log.Warning($"[Hex] CoreSpotlight is unavailable: {e.Message}");
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static void IndexCompleted(nint block, nint error)
    {
        try
        {
            if (error == 0)
            {
                Log.Info("[Hex] CoreSpotlight indexing completed.");
                return;
            }

            nint description = Send(error, sel_registerName("localizedDescription"));
            string? message = Marshal.PtrToStringUTF8(Send(description, sel_registerName("UTF8String")));
            nint code = Send(error, sel_registerName("code"));
            Log.Warning($"[Hex] CoreSpotlight indexing failed ({code}): {message ?? "Unknown error"}");
        }
        catch (Exception)
        {
            // The native completion callback must not throw.
        }
    }


    private static string ClassifyContentType(string path, bool isWorkspace)
    {
        if (isWorkspace)
        {
            return path.EndsWith(HexWorkspace.EXTENSION, StringComparison.OrdinalIgnoreCase)
                ? "com.bogzxo.hex.workspace"
                : "public.folder";
        }

        string ext = Path.GetExtension(path).ToLowerInvariant();
        return ext switch
        {
            ".md" or ".markdown" => "net.daringfireball.markdown",
            ".json" => "public.json",
            ".xml" or ".csproj" or ".props" or ".targets" => "public.xml",
            ".cs" or ".hor" or ".slang" or ".c" or ".cpp" or ".h" or ".hpp" or ".rs" or ".go" or ".py" or ".ts" or ".js" => "public.source-code",
            _ => "public.plain-text"
        };
    }

    private static string NormalizePath(string path)
    {
        try
        {
            return Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
        }
        catch (Exception)
        {
            return path.Trim();
        }
    }

    private static string FallbackName(string path)
    {
        string name = Path.GetFileName(path);
        return string.IsNullOrEmpty(name) ? path : name;
    }

    private static void AddKeyword(List<string> list, HashSet<string> seen, string? value)
    {
        if (!string.IsNullOrWhiteSpace(value))
        {
            string trimmed = value.Trim();
            if (seen.Add(trimmed))
                list.Add(trimmed);
        }
    }

    [SupportedOSPlatform("macos")]
    private static nint CreateNSString(string text)
    {
        int byteCount = Encoding.UTF8.GetByteCount(text);
        Span<byte> buffer = byteCount < 512 ? stackalloc byte[byteCount + 1] : new byte[byteCount + 1];
        Encoding.UTF8.GetBytes(text, buffer);
        buffer[byteCount] = 0;
        fixed (byte* ptr = buffer)
            return SendBytes(objc_getClass("NSString"), sel_registerName("stringWithUTF8String:"), ptr);
    }

    [DllImport(OBJC)]
    private static extern nint objc_getClass([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(OBJC)]
    private static extern nint sel_registerName([MarshalAs(UnmanagedType.LPUTF8Str)] string name);

    [DllImport(OBJC)]
    private static extern nint objc_autoreleasePoolPush();

    [DllImport(OBJC)]
    private static extern void objc_autoreleasePoolPop(nint pool);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint Send(nint receiver, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint Send(nint receiver, nint selector, nint a);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint Send(nint receiver, nint selector, nint a, nint b, nint c);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint SendIndex(nint receiver, nint selector, nuint index);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nuint SendUInt(nint receiver, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern byte SendBool(nint receiver, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern nint SendBytes(nint receiver, nint selector, byte* bytes);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern void SendVoid(nint receiver, nint selector);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern void SendVoid(nint receiver, nint selector, nint a);

    [DllImport(OBJC, EntryPoint = "objc_msgSend")]
    private static extern void SendVoid(nint receiver, nint selector, nint a, nint b);
}

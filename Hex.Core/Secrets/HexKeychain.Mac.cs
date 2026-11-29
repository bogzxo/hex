using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Text;

namespace Hex.Core;

/// <summary>
/// Modern macOS Keychain Services (<c>SecItemCopyMatching</c>, <c>SecItemAdd</c>, <c>SecItemUpdate</c>,
/// <c>SecItemDelete</c>) generic password store for service <c>"com.bogzxo.hex"</c>, usable for both
/// Hex Link wrapping keys and AI / MCP API keys. Non-blocking, NativeAOT-safe, and a safe no-op off macOS.
/// </summary>
internal static unsafe partial class HexKeychain
{
    /// <summary>Default macOS Keychain service identifier shared across Hex secrets.</summary>
    public const string DEFAULT_SERVICE = "com.bogzxo.hex";

    private const string SECURITY = "/System/Library/Frameworks/Security.framework/Security";
    private const string CORE_FOUNDATION = "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation";

    private const int ERR_SEC_SUCCESS = 0;
    private const int ERR_SEC_DUPLICATE_ITEM = -25299;
    private const int ERR_SEC_ITEM_NOT_FOUND = -25300;
    private const uint CF_STRING_ENCODING_UTF8 = 0x08000100;

    private static int symbolsInitialized;
    private static bool symbolsAvailable;
    private static nint kSecClass;
    private static nint kSecClassGenericPassword;
    private static nint kSecAttrService;
    private static nint kSecAttrAccount;
    private static nint kSecValueData;
    private static nint kSecReturnData;
    private static nint kSecMatchLimit;
    private static nint kSecMatchLimitOne;
    private static nint kSecUseAuthenticationUI;
    private static nint kSecUseAuthenticationUIFail;
    private static nint kCFBooleanTrue;
    private static nint kCFTypeDictionaryKeyCallBacks;
    private static nint kCFTypeDictionaryValueCallBacks;

    /// <summary>Normalizes a Keychain service name, falling back to <see cref="DEFAULT_SERVICE"/> when empty.</summary>
    public static string NormalizeService(string? service) =>
        string.IsNullOrWhiteSpace(service) ? DEFAULT_SERVICE : service.Trim();

    /// <summary>Normalizes a Keychain account name, returning null when null or whitespace.</summary>
    public static string? NormalizeAccount(string? account) =>
        string.IsNullOrWhiteSpace(account) ? null : account.Trim();

    /// <summary>
    /// Reads a raw secret from the modern macOS Keychain for <paramref name="account"/> under <paramref name="service"/>.
    /// Returns <c>false</c> off macOS, when not found, or when the Keychain is locked/unavailable.
    /// </summary>
    public static bool TryGetSecret(string account, out byte[]? value, string service = DEFAULT_SERVICE)
    {
        value = null;
        if (!OperatingSystem.IsMacOS())
            return false;

        string? normalizedAccount = NormalizeAccount(account);
        if (normalizedAccount is null)
            return false;

        return TryGetSecretMac(NormalizeService(service), normalizedAccount, out value);
    }

    /// <summary>
    /// Stores or updates a raw secret in the modern macOS Keychain for <paramref name="account"/> under <paramref name="service"/>.
    /// Returns <c>false</c> off macOS or when the Keychain cannot be written.
    /// </summary>
    public static bool TrySetSecret(string account, ReadOnlySpan<byte> value, string service = DEFAULT_SERVICE)
    {
        if (!OperatingSystem.IsMacOS())
            return false;

        string? normalizedAccount = NormalizeAccount(account);
        if (normalizedAccount is null)
            return false;

        return TrySetSecretMac(NormalizeService(service), normalizedAccount, value);
    }

    /// <summary>
    /// Deletes a secret from the modern macOS Keychain. Returns <c>true</c> if deleted or already absent;
    /// returns <c>false</c> off macOS or on Keychain error.
    /// </summary>
    public static bool TryDeleteSecret(string account, string service = DEFAULT_SERVICE)
    {
        if (!OperatingSystem.IsMacOS())
            return false;

        string? normalizedAccount = NormalizeAccount(account);
        if (normalizedAccount is null)
            return false;

        return TryDeleteSecretMac(NormalizeService(service), normalizedAccount);
    }

    /// <summary>Reads a UTF-8 string secret (such as an AI or MCP API key) from the macOS Keychain.</summary>
    public static string? GetString(string account, string service = DEFAULT_SERVICE) =>
        TryGetSecret(account, out byte[]? bytes, service) && bytes is not null
            ? Encoding.UTF8.GetString(bytes)
            : null;

    /// <summary>Stores a UTF-8 string secret (such as an AI or MCP API key) in the macOS Keychain.</summary>
    public static bool SetString(string account, string value, string service = DEFAULT_SERVICE)
    {
        if (!OperatingSystem.IsMacOS() || value is null)
            return false;

        return TrySetSecret(account, Encoding.UTF8.GetBytes(value), service);
    }

    /// <summary>Removes a secret from the macOS Keychain.</summary>
    public static bool Delete(string account, string service = DEFAULT_SERVICE) =>
        TryDeleteSecret(account, service);

    [SupportedOSPlatform("macos")]
    private static bool TryGetSecretMac(string service, string account, out byte[]? value)
    {
        value = null;
        if (!EnsureSymbols())
            return false;

        nint cfService = 0, cfAccount = 0, query = 0, result = 0;
        try
        {
            cfService = CreateCFString(service);
            cfAccount = CreateCFString(account);
            if (cfService == 0 || cfAccount == 0)
                return false;

            nint* keys = stackalloc nint[6];
            nint* vals = stackalloc nint[6];
            int count = 0;
            keys[count] = kSecClass; vals[count++] = kSecClassGenericPassword;
            keys[count] = kSecAttrService; vals[count++] = cfService;
            keys[count] = kSecAttrAccount; vals[count++] = cfAccount;
            keys[count] = kSecReturnData; vals[count++] = kCFBooleanTrue;
            keys[count] = kSecMatchLimit; vals[count++] = kSecMatchLimitOne;
            if (kSecUseAuthenticationUI != 0 && kSecUseAuthenticationUIFail != 0)
            {
                keys[count] = kSecUseAuthenticationUI;
                vals[count++] = kSecUseAuthenticationUIFail;
            }

            query = CFDictionaryCreate(0, keys, vals, count, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks);
            if (query == 0)
                return false;

            int status = SecItemCopyMatching(query, out result);
            if (status != ERR_SEC_SUCCESS || result == 0)
                return false;

            nint length = CFDataGetLength(result);
            if (length < 0 || length > 1024 * 1024)
                return false;

            if (length == 0)
            {
                value = [];
                return true;
            }

            byte* bytes = CFDataGetBytePtr(result);
            if (bytes == null)
                return false;

            value = new ReadOnlySpan<byte>(bytes, (int)length).ToArray();
            return true;
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            return false;
        }
        finally
        {
            Release(result);
            Release(query);
            Release(cfAccount);
            Release(cfService);
        }
    }

    [SupportedOSPlatform("macos")]
    private static bool TrySetSecretMac(string service, string account, ReadOnlySpan<byte> value)
    {
        if (!EnsureSymbols())
            return false;

        nint cfService = 0, cfAccount = 0, cfData = 0, addDict = 0, queryDict = 0, updateDict = 0;
        try
        {
            cfService = CreateCFString(service);
            cfAccount = CreateCFString(account);
            cfData = CreateCFData(value);
            if (cfService == 0 || cfAccount == 0 || cfData == 0)
                return false;

            nint* addKeys = stackalloc nint[5];
            nint* addVals = stackalloc nint[5];
            int addCount = 0;
            addKeys[addCount] = kSecClass; addVals[addCount++] = kSecClassGenericPassword;
            addKeys[addCount] = kSecAttrService; addVals[addCount++] = cfService;
            addKeys[addCount] = kSecAttrAccount; addVals[addCount++] = cfAccount;
            addKeys[addCount] = kSecValueData; addVals[addCount++] = cfData;
            if (kSecUseAuthenticationUI != 0 && kSecUseAuthenticationUIFail != 0)
            {
                addKeys[addCount] = kSecUseAuthenticationUI;
                addVals[addCount++] = kSecUseAuthenticationUIFail;
            }

            addDict = CFDictionaryCreate(0, addKeys, addVals, addCount, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks);
            if (addDict == 0)
                return false;

            int status = SecItemAdd(addDict, 0);
            if (status == ERR_SEC_SUCCESS)
                return true;

            if (status != ERR_SEC_DUPLICATE_ITEM)
                return false;

            nint* qKeys = stackalloc nint[4];
            nint* qVals = stackalloc nint[4];
            int qCount = 0;
            qKeys[qCount] = kSecClass; qVals[qCount++] = kSecClassGenericPassword;
            qKeys[qCount] = kSecAttrService; qVals[qCount++] = cfService;
            qKeys[qCount] = kSecAttrAccount; qVals[qCount++] = cfAccount;
            if (kSecUseAuthenticationUI != 0 && kSecUseAuthenticationUIFail != 0)
            {
                qKeys[qCount] = kSecUseAuthenticationUI;
                qVals[qCount++] = kSecUseAuthenticationUIFail;
            }

            queryDict = CFDictionaryCreate(0, qKeys, qVals, qCount, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks);

            nint* uKeys = stackalloc nint[1];
            nint* uVals = stackalloc nint[1];
            uKeys[0] = kSecValueData;
            uVals[0] = cfData;
            updateDict = CFDictionaryCreate(0, uKeys, uVals, 1, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks);

            if (queryDict == 0 || updateDict == 0)
                return false;

            return SecItemUpdate(queryDict, updateDict) == ERR_SEC_SUCCESS;
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            return false;
        }
        finally
        {
            Release(updateDict);
            Release(queryDict);
            Release(addDict);
            Release(cfData);
            Release(cfAccount);
            Release(cfService);
        }
    }

    [SupportedOSPlatform("macos")]
    private static bool TryDeleteSecretMac(string service, string account)
    {
        if (!EnsureSymbols())
            return false;

        nint cfService = 0, cfAccount = 0, query = 0;
        try
        {
            cfService = CreateCFString(service);
            cfAccount = CreateCFString(account);
            if (cfService == 0 || cfAccount == 0)
                return false;

            nint* keys = stackalloc nint[4];
            nint* vals = stackalloc nint[4];
            int count = 0;
            keys[count] = kSecClass; vals[count++] = kSecClassGenericPassword;
            keys[count] = kSecAttrService; vals[count++] = cfService;
            keys[count] = kSecAttrAccount; vals[count++] = cfAccount;
            if (kSecUseAuthenticationUI != 0 && kSecUseAuthenticationUIFail != 0)
            {
                keys[count] = kSecUseAuthenticationUI;
                vals[count++] = kSecUseAuthenticationUIFail;
            }

            query = CFDictionaryCreate(0, keys, vals, count, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks);
            if (query == 0)
                return false;

            int status = SecItemDelete(query);
            return status is ERR_SEC_SUCCESS or ERR_SEC_ITEM_NOT_FOUND;
        }
        catch (Exception e) when (e is DllNotFoundException or EntryPointNotFoundException)
        {
            return false;
        }
        finally
        {
            Release(query);
            Release(cfAccount);
            Release(cfService);
        }
    }

    [SupportedOSPlatform("macos")]
    private static bool EnsureSymbols()
    {
        if (Volatile.Read(ref symbolsInitialized) != 0)
            return symbolsAvailable;

        bool loaded = false;
        try
        {
            if (NativeLibrary.TryLoad(SECURITY, out nint sec) && NativeLibrary.TryLoad(CORE_FOUNDATION, out nint cf))
            {
                kSecClass = ReadExportPointer(sec, "kSecClass");
                kSecClassGenericPassword = ReadExportPointer(sec, "kSecClassGenericPassword");
                kSecAttrService = ReadExportPointer(sec, "kSecAttrService");
                kSecAttrAccount = ReadExportPointer(sec, "kSecAttrAccount");
                kSecValueData = ReadExportPointer(sec, "kSecValueData");
                kSecReturnData = ReadExportPointer(sec, "kSecReturnData");
                kSecMatchLimit = ReadExportPointer(sec, "kSecMatchLimit");
                kSecMatchLimitOne = ReadExportPointer(sec, "kSecMatchLimitOne");
                kSecUseAuthenticationUI = ReadExportPointer(sec, "kSecUseAuthenticationUI");
                kSecUseAuthenticationUIFail = ReadExportPointer(sec, "kSecUseAuthenticationUIFail");
                kCFBooleanTrue = ReadExportPointer(cf, "kCFBooleanTrue");

                NativeLibrary.TryGetExport(cf, "kCFTypeDictionaryKeyCallBacks", out kCFTypeDictionaryKeyCallBacks);
                NativeLibrary.TryGetExport(cf, "kCFTypeDictionaryValueCallBacks", out kCFTypeDictionaryValueCallBacks);

                loaded = kSecClass != 0
                    && kSecClassGenericPassword != 0
                    && kSecAttrService != 0
                    && kSecAttrAccount != 0
                    && kSecValueData != 0
                    && kSecReturnData != 0
                    && kSecMatchLimit != 0
                    && kSecMatchLimitOne != 0
                    && kCFBooleanTrue != 0
                    && kCFTypeDictionaryKeyCallBacks != 0
                    && kCFTypeDictionaryValueCallBacks != 0;
            }
        }
        catch (Exception)
        {
            loaded = false;
        }

        symbolsAvailable = loaded;
        Volatile.Write(ref symbolsInitialized, 1);
        return loaded;
    }

    [SupportedOSPlatform("macos")]
    private static nint ReadExportPointer(nint library, string name) =>
        NativeLibrary.TryGetExport(library, name, out nint address) && address != 0
            ? *(nint*)address
            : 0;

    [SupportedOSPlatform("macos")]
    private static nint CreateCFString(string text)
    {
        int count = Encoding.UTF8.GetByteCount(text);
        Span<byte> bytes = count < 512 ? stackalloc byte[count] : new byte[count];
        Encoding.UTF8.GetBytes(text, bytes);
        fixed (byte* ptr = bytes)
            return CFStringCreateWithBytes(0, ptr, count, CF_STRING_ENCODING_UTF8, 0);
    }

    [SupportedOSPlatform("macos")]
    private static nint CreateCFData(ReadOnlySpan<byte> data)
    {
        if (data.IsEmpty)
            return CFDataCreate(0, null, 0);

        fixed (byte* ptr = data)
            return CFDataCreate(0, ptr, data.Length);
    }

    [SupportedOSPlatform("macos")]
    private static void Release(nint cfObject)
    {
        if (cfObject != 0)
            CFRelease(cfObject);
    }

    [LibraryImport(SECURITY)]
    private static partial int SecItemCopyMatching(nint query, out nint result);

    [LibraryImport(SECURITY)]
    private static partial int SecItemAdd(nint attributes, nint result);

    [LibraryImport(SECURITY)]
    private static partial int SecItemUpdate(nint query, nint attributesToUpdate);

    [LibraryImport(SECURITY)]
    private static partial int SecItemDelete(nint query);

    [LibraryImport(CORE_FOUNDATION)]
    private static partial nint CFStringCreateWithBytes(nint alloc, byte* bytes, nint numBytes, uint encoding, byte isExternalRepresentation);

    [LibraryImport(CORE_FOUNDATION)]
    private static partial nint CFDataCreate(nint alloc, byte* bytes, nint length);

    [LibraryImport(CORE_FOUNDATION)]
    private static partial nint CFDataGetLength(nint data);

    [LibraryImport(CORE_FOUNDATION)]
    private static partial byte* CFDataGetBytePtr(nint data);

    [LibraryImport(CORE_FOUNDATION)]
    private static partial nint CFDictionaryCreate(nint alloc, nint* keys, nint* values, nint numValues, nint keyCallBacks, nint valueCallBacks);

    [LibraryImport(CORE_FOUNDATION)]
    private static partial void CFRelease(nint cf);
}

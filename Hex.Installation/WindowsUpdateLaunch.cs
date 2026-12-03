using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Security.Principal;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace Hex.Installation;

internal static partial class WindowsUpdateLaunch
{
    [SupportedOSPlatform("windows")]
    internal static string CurrentUserSid()
    {
        using var identity = WindowsIdentity.GetCurrent();
        return identity.User?.Value ?? throw new InvalidOperationException(InstallText.Get("errors.launch_user"));
    }

    [SupportedOSPlatform("windows")]
    internal static bool NeedsShellToken(string? expectedUser)
    {
        using var identity = WindowsIdentity.GetCurrent();
        return IsElevated(identity.AccessToken) || (expectedUser is not null && expectedUser != identity.User?.Value);
    }

    [SupportedOSPlatform("windows")]
    internal static void StartAsShellUser(string executable, string root, IReadOnlyList<string> arguments, string? expectedUser)
    {
        GetWindowThreadProcessId(GetShellWindow(), out uint shell);
        if (shell == 0) throw new InvalidOperationException(InstallText.Get("errors.launch_user"));

        using var process = OpenProcess(0x1000, false, shell); // PROCESS_QUERY_LIMITED_INFORMATION
        if (process.IsInvalid || !OpenProcessToken(process, 0x000a, out var shellToken)) // TOKEN_QUERY | TOKEN_DUPLICATE
            throw LastError();
        using (shellToken)
        {
            using var identity = new WindowsIdentity(shellToken.DangerousGetHandle());
            if (IsElevated(shellToken) || identity.User?.Value != (expectedUser ?? CurrentUserSid()))
                throw new InvalidOperationException(InstallText.Get("errors.launch_user"));

            // CreateProcessWithTokenW requires a primary token with TOKEN_QUERY, TOKEN_DUPLICATE and TOKEN_ASSIGN_PRIMARY.
            if (!DuplicateTokenEx(shellToken, 0x000b, 0, 2, 1, out var primary))
                throw LastError();
            using (primary)
                Start(executable, root, arguments, primary);
        }
    }

    [SupportedOSPlatform("windows")]
    internal static unsafe string? ProcessImage(int pid)
    {
        using var process = OpenProcess(0x1000, false, (uint)pid);
        if (process.IsInvalid) return null;
        var path = new char[32768];
        uint count = (uint)path.Length;
        fixed (char* buffer = path)
            return QueryFullProcessImageName(process, 0, buffer, ref count) ? new string(path, 0, (int)count) : null;
    }

    private static bool IsElevated(SafeAccessTokenHandle token)
    {
        const int tokenElevation = 20;
        if (!GetTokenInformation(token, tokenElevation, out int elevated, sizeof(int), out _))
            throw LastError();
        return elevated != 0;
    }

    private static unsafe void Start(string executable, string root, IReadOnlyList<string> arguments, SafeAccessTokenHandle token)
    {
        if (!CreateEnvironmentBlock(out nint environment, token, false))
            throw LastError();
        try
        {
            var startup = new StartupInfo { Size = sizeof(StartupInfo) };
            char[] command = (CommandLine(executable, arguments) + '\0').ToCharArray();
            fixed (char* buffer = command)
            {
                if (!CreateProcessWithToken(token, 1, executable, buffer, 0x400, environment, root, in startup, out var child))
                    throw LastError();
                CloseHandle(child.Thread);
                CloseHandle(child.Process);
            }
        }
        finally { DestroyEnvironmentBlock(environment); }
    }

    private static Win32Exception LastError() => new(Marshal.GetLastPInvokeError());

    // The Windows C runtime treats backslashes specially only before a quote or the closing delimiter.
    internal static string CommandLine(string executable, IReadOnlyList<string> arguments)
    {
        StringBuilder command = new();
        AppendArgument(command, executable);
        foreach (string argument in arguments)
        {
            command.Append(' ');
            AppendArgument(command, argument);
        }
        return command.ToString();
    }

    private static void AppendArgument(StringBuilder command, string argument)
    {
        if (argument.Length > 0 && !argument.Any(c => c is ' ' or '\t' or '"'))
        {
            command.Append(argument);
            return;
        }

        command.Append('"');
        int slashes = 0;
        foreach (char c in argument)
        {
            if (c == '\\')
            {
                slashes++;
                continue;
            }

            command.Append('\\', c == '"' ? slashes * 2 + 1 : slashes);
            command.Append(c);
            slashes = 0;
        }
        command.Append('\\', slashes * 2);
        command.Append('"');
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct StartupInfo
    {
        public int Size;
        public nint Reserved, Desktop, Title;
        public int X, Y, XSize, YSize, XCountChars, YCountChars, FillAttribute, Flags;
        public short ShowWindow, ReservedCount;
        public nint ReservedData, StandardInput, StandardOutput, StandardError;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct ProcessInformation
    {
        public nint Process, Thread;
        public uint ProcessId, ThreadId;
    }

    [LibraryImport("user32.dll")]
    private static partial nint GetShellWindow();

    [LibraryImport("user32.dll")]
    private static partial uint GetWindowThreadProcessId(nint window, out uint pid);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    private static partial SafeProcessHandle OpenProcess(uint access, [MarshalAs(UnmanagedType.Bool)] bool inherit, uint pid);

    [LibraryImport("kernel32.dll", EntryPoint = "QueryFullProcessImageNameW", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool QueryFullProcessImageName(SafeProcessHandle process, uint flags, char* name, ref uint length);

    [LibraryImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool OpenProcessToken(SafeProcessHandle process, uint access, out SafeAccessTokenHandle token);

    [LibraryImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GetTokenInformation(SafeAccessTokenHandle token, int kind, out int value, int size, out int actual);

    [LibraryImport("advapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DuplicateTokenEx(SafeAccessTokenHandle existing, uint access, nint attributes, int level, int type, out SafeAccessTokenHandle token);

    [LibraryImport("userenv.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CreateEnvironmentBlock(out nint environment, SafeAccessTokenHandle token, [MarshalAs(UnmanagedType.Bool)] bool inherit);

    [LibraryImport("userenv.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool DestroyEnvironmentBlock(nint environment);

    [LibraryImport("advapi32.dll", EntryPoint = "CreateProcessWithTokenW", SetLastError = true, StringMarshalling = StringMarshalling.Utf16)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static unsafe partial bool CreateProcessWithToken(SafeAccessTokenHandle token, uint logon, string executable, char* command,
        uint flags, nint environment, string root, in StartupInfo startup, out ProcessInformation process);

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CloseHandle(nint handle);
}

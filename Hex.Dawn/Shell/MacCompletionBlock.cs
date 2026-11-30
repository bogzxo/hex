using System.Runtime.InteropServices;

namespace Hex.Dawn;

/// <summary>A capture-free Objective-C block. The callback and native storage live for the process.</summary>
internal static unsafe class MacCompletionBlock
{
    internal static nint Create(nint invoke)
    {
        if (!OperatingSystem.IsMacOS() || !NativeLibrary.TryLoad("/usr/lib/libSystem.B.dylib", out nint system) ||
            !NativeLibrary.TryGetExport(system, "_NSConcreteGlobalBlock", out nint globalBlock))
            return 0;

        var descriptor = (BlockDescriptor*)NativeMemory.AllocZeroed((nuint)sizeof(BlockDescriptor));
        descriptor->Size = (nuint)sizeof(Block);
        var block = (Block*)NativeMemory.AllocZeroed((nuint)sizeof(Block));
        block->Isa = globalBlock;
        block->Flags = 1 << 28; // BLOCK_IS_GLOBAL
        block->Invoke = invoke;
        block->Descriptor = descriptor;
        return (nint)block;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct Block
    {
        public nint Isa;
        public int Flags, Reserved;
        public nint Invoke;
        public BlockDescriptor* Descriptor;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct BlockDescriptor
    {
        public nuint Reserved, Size;
    }
}

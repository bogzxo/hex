using Hex.Core;
using Xunit;

namespace Hex.Tests;

public sealed class HexDevDriveTests
{
    [Theory]
    [InlineData("NTFS", null, "Ntfs")]
    [InlineData("ntfs", 0x2000u, "Ntfs")]
    [InlineData("ReFS", 0u, "ReFs")]
    [InlineData("ReFS", 0x2001u, "DevDrive")]
    [InlineData("ReFS", null, "Unknown")]
    [InlineData("FAT32", null, "Other")]
    [InlineData(null, null, "Unknown")]
    public void Classifies_the_filesystem_and_the_Dev_Drive_flag(string? fileSystem, uint? flags, string expected) =>
        Assert.Equal(expected, HexDevDrive.Classify(fileSystem, flags).ToString());

    [Fact]
    public void Does_not_probe_relative_or_network_workspaces()
    {
        Assert.Equal(DevDriveKind.Unknown, HexDevDrive.Detect("relative/workspace"));
        Assert.Equal(DevDriveKind.Unknown, HexDevDrive.Detect(@"\\server\share\workspace"));
    }
}

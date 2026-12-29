# Looks at the programs of a release before anybody signs them: all are there, each is for 64-bit Windows and says that it belongs to this
# version of Hex, none asks for the C runtime, which a new Windows doesn't have, and none was built with the ways in that the tests of the
# installer use.
param([Parameter(Mandatory)][string]$Folder, [Parameter(Mandatory)][string]$Version)
$ErrorActionPreference = 'Stop'

$programs = 'hex-ide.exe', 'hidl.exe', 'horizon-app.exe', 'horizon-player.exe', 'hexrs-setup-window.exe', 'hexrs-start.exe', 'hexrs-start-window.exe'
$faults = @()
foreach ($name in $programs) {
    $path = Join-Path $Folder $name
    if (-not (Test-Path -LiteralPath $path)) { $faults += "$name is missing"; continue }
    $path = (Resolve-Path -LiteralPath $path).ProviderPath
    $about = [Diagnostics.FileVersionInfo]::GetVersionInfo($path)
    if ($about.ProductName -ne 'HexRS') { $faults += "$name says that it belongs to '$($about.ProductName)'" }
    if ($about.ProductVersion -ne $Version) { $faults += "$name says version '$($about.ProductVersion)' and not $Version" }
    if (-not $about.FileDescription) { $faults += "$name doesn't say what it is" }

    $bytes = [IO.File]::ReadAllBytes($path)
    $header = [BitConverter]::ToInt32($bytes, 60)
    if ([BitConverter]::ToUInt16($bytes, $header + 4) -ne 0x8664) { $faults += "$name isn't for 64-bit Windows" }
    $text = [Text.Encoding]::GetEncoding(28591).GetString($bytes)
    if ($text.Contains('HEXRS_TEST_')) { $faults += "$name was built for the tests of the installer" }
    # A machine of GitHub has nobody's name in its folders.
    if (-not $env:CI -and $text.IndexOf("\Users\$env:USERNAME", [StringComparison]::OrdinalIgnoreCase) -ge 0) { $faults += "$name has a folder of whoever built it in it" }
    if ($text.IndexOf("VCRUNTIME140.dll`0", [StringComparison]::OrdinalIgnoreCase) -ge 0) { $faults += "$name asks for the C runtime" }
    '{0,-24} {1,10} bytes  {2}  {3}' -f $name, $bytes.Length, (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLower(), $about.FileDescription
}
foreach ($file in Get-ChildItem -LiteralPath $Folder -Recurse -File -Include *.exe, *.dll) {
    if ($programs -notcontains $file.Name) { $faults += "$($file.Name) doesn't belong here" }
}
if ($faults) { throw ($faults -join "`n") }

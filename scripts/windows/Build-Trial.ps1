#requires -Version 5.1
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$SourceDir,
    [Parameter(Mandatory = $true)][string]$OutputZip
)
. (Join-Path $PSScriptRoot 'Trial-Common.ps1')
Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Assert-TrialX64 {
    param([string]$File)
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($File))
    try {
        if ($reader.ReadUInt16() -ne 0x5A4D) { throw '缺少 Windows 可执行文件头。' }
        $reader.BaseStream.Position = 0x3C
        $reader.BaseStream.Position = $reader.ReadUInt32()
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne 0x8664) { throw '需要 Windows x64 构建结果。' }
    } finally { $reader.Dispose() }
}

function Get-TrialSamples {
    param([string]$Folder)
    Assert-PlainTrialPath $Folder
    foreach ($item in (Get-ChildItem -LiteralPath $Folder -Force)) {
        Assert-PlainTrialPath $item.FullName
        if ($item.PSIsContainer) { Get-TrialSamples $item.FullName }
        else { $item.FullName }
    }
}

$source = (Get-Item -LiteralPath $SourceDir).FullName.TrimEnd([char]'\')
Assert-PlainTrialPath $source
$output = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputZip)
if ([IO.Path]::GetExtension($output) -ne '.zip') { throw '请指定 ZIP 输出文件。' }
Assert-PlainTrialPath $output
if ([IO.File]::Exists($output) -or [IO.File]::Exists($output + '.sha256')) { throw '请指定新的安装包输出文件，已有证据不会被覆盖。' }
[void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($output))

$files = [ordered]@{}
foreach ($name in $TrialRequired) {
    $root = if ($name -eq 'enterprise-agent.exe' -or $name.StartsWith('runtime/')) { $source } else { $PSScriptRoot }
    $path = Get-TrialFile $root $name
    if (-not [IO.File]::Exists($path)) { throw ('缺少试用组件 ' + $name) }
    $files[$name] = $path
}
Assert-TrialX64 $files['enterprise-agent.exe']
Assert-TrialX64 $files['runtime/node.exe']
$sampleDir = Join-Path $source 'runtime\samples'
$samples = @(Get-TrialSamples $sampleDir | Sort-Object)
if ($samples.Count -eq 0) { throw '缺少随包合成样例。' }
foreach ($path in $samples) {
    $name = $path.Substring($source.Length + 1).Replace('\','/')
    $files[$name] = Get-TrialFile $source $name
}
$entries = @(foreach ($name in $files.Keys) {
    [ordered]@{ name = $name; sha256 = (Get-TrialHash $files[$name]) }
})
$manifest = [ordered]@{ product = $TrialProductId; format = 1; arch = 'x64'; files = $entries } | ConvertTo-Json -Depth 6
$bootstrap = @('Install.cmd','Install-Trial.ps1','README-Windows.txt')
$stage = $output + '.' + [guid]::NewGuid().ToString('N') + '.tmp'
try {
    $zip = [IO.Compression.ZipFile]::Open($stage,[IO.Compression.ZipArchiveMode]::Create,[Text.Encoding]::UTF8)
    try {
        foreach ($name in $files.Keys) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,$files[$name],$name,[IO.Compression.CompressionLevel]::Optimal)
        }
        foreach ($name in $bootstrap) {
            [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip,(Join-Path $PSScriptRoot $name),$name)
        }
        $item = $zip.CreateEntry($TrialManifestName)
        $stream = $item.Open()
        try {
            $bytes = [Text.Encoding]::UTF8.GetBytes($manifest)
            $stream.Write($bytes,0,$bytes.Length)
        } finally { $stream.Dispose() }
    } finally { $zip.Dispose() }
    $sha = Get-TrialHash $stage
    [IO.File]::Move($stage,$output)
    $check = [IO.File]::Open($output + '.sha256',[IO.FileMode]::CreateNew,[IO.FileAccess]::Write)
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($sha + '  ' + [IO.Path]::GetFileName($output) + [Environment]::NewLine)
        $check.Write($bytes,0,$bytes.Length)
    } finally { $check.Dispose() }
    Write-Host ('已构建 Windows x64 安装包 ' + $output)
    Write-Host ('SHA256 ' + $sha)
} finally {
    if ([IO.File]::Exists($stage)) { [IO.File]::Delete($stage) }
}

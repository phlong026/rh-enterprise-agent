#requires -Version 5.1
[CmdletBinding()]
param(
    [string]$InstallDir,
    [switch]$Silent,
    [switch]$NoShortcut
)
. (Join-Path $PSScriptRoot 'Trial-Common.ps1')
if (-not [Environment]::Is64BitOperatingSystem) { throw '请使用 64 位 Windows。' }
if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    $local = [Environment]::GetFolderPath([Environment+SpecialFolder]::LocalApplicationData)
    $InstallDir = Join-Path $local 'Programs\Ronghe Enterprise Agent Trial'
}
$target = Get-TrialTarget $InstallDir
$existed = [IO.Directory]::Exists($target)
if ($existed -and [IO.Directory]::GetFileSystemEntries($target).Length -ne 0) {
    throw '目标目录已有文件。请为新版本指定新的空目录，保留原安装用于回退。'
}
$manifest = Read-TrialManifest $PSScriptRoot
Assert-TrialWebView
$manifestSource = Join-Path $PSScriptRoot $TrialManifestName
$manifestHash = Get-TrialHash $manifestSource
$shortcut = $null
if (-not $NoShortcut) {
    $shortcut = Get-TrialShortcut
    if ([IO.File]::Exists($shortcut)) { throw '开始菜单已有同名快捷方式，原安装未改动。可用 -NoShortcut 并行试装。' }
}
foreach ($item in $manifest.files) {
    $sourceFile = Get-TrialFile $PSScriptRoot $item.name
    $destination = Get-TrialFile $target $item.name
    if ($destination.Length -gt 245) { throw '安装路径过长，请选择较短的空目录。' }
    if ((Get-TrialHash $sourceFile) -ne $item.sha256) { throw ('文件不完整，请重新核对安装包 ' + $item.name) }
}

$created = New-Object 'System.Collections.Generic.List[object]'
$manifestDest = Join-Path $target $TrialManifestName
$manifestCopied = $false
$shortcutCreated = $false
$shortcutHash = ''
try {
    [void][IO.Directory]::CreateDirectory($target)
    Assert-PlainTrialPath $target
    if ([IO.Directory]::GetFileSystemEntries($target).Length -ne 0) { throw '目录状态已有变动，请选择新的空目录。' }
    foreach ($item in $manifest.files) {
        $path = Get-TrialFile $target $item.name
        [void][IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path))
        [IO.File]::Copy((Get-TrialFile $PSScriptRoot $item.name),$path,$false)
        $created.Add($item)
        if ((Get-TrialHash $path) -ne $item.sha256) { throw ('安装后摘要不符 ' + $item.name) }
    }
    [IO.File]::Copy($manifestSource,$manifestDest,$false)
    $manifestCopied = $true
    if ((Get-TrialHash $manifestDest) -ne $manifestHash) { throw '安装清单在复制时已变动。' }
    if (-not $NoShortcut) {
        $linkSource = [IO.Path]::Combine([string]$target, [guid]::NewGuid().ToString('N') + '.lnk')
        $shell = New-Object -ComObject WScript.Shell
        $link = $shell.CreateShortcut($linkSource)
        # WScript 的属性需要原生字符串。避免把 Join-Path 管道的 PSObject 传入 COM。
        $link.TargetPath = [IO.Path]::Combine([string]$target, 'enterprise-agent.exe')
        $link.WorkingDirectory = [string]$target
        $link.Description = '荣赫企业 Agent 试用版'
        $link.Save()
        try {
            $shortcutHash = Get-TrialHash $linkSource
            [IO.File]::Copy($linkSource,$shortcut,$false)
            $shortcutCreated = $true
        } finally { [IO.File]::Delete($linkSource) }
    }
    $receipt = [ordered]@{
        product = $TrialProductId
        directory = $target
        manifest = $manifestHash
        shortcutHash = $shortcutHash
    } | ConvertTo-Json
    $stream = [IO.File]::Open((Join-Path $target $TrialReceiptName), [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
    try {
        $bytes = [Text.Encoding]::UTF8.GetBytes($receipt)
        $stream.Write($bytes,0,$bytes.Length)
        $stream.Flush($true)
    } finally { $stream.Dispose() }
} catch {
    if ($shortcutCreated -and [IO.File]::Exists($shortcut) -and (Get-TrialHash $shortcut) -eq $shortcutHash) {
        [IO.File]::Delete($shortcut)
    }
    if ($manifestCopied -and [IO.File]::Exists($manifestDest) -and (Get-TrialHash $manifestDest) -eq $manifestHash) {
        [IO.File]::Delete($manifestDest)
    }
    Remove-TrialOwnedFiles $target ($created.ToArray())
    if (-not $existed -and [IO.Directory]::Exists($target) -and [IO.Directory]::GetFileSystemEntries($target).Length -eq 0) {
        [IO.Directory]::Delete($target,$false)
    }
    throw
}
if (-not $Silent) {
    Write-Host ('已安装到 ' + $target)
    Write-Host '从开始菜单或安装目录中的 enterprise-agent.exe 启动。卸载请先退出应用，再运行 Uninstall.cmd。'
}

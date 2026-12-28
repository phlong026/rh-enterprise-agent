#requires -Version 5.1
[CmdletBinding()]
param([switch]$Silent)
. (Join-Path $PSScriptRoot 'Trial-Common.ps1')
$target = Get-TrialTarget $PSScriptRoot
$receiptPath = Join-Path $target $TrialReceiptName
$manifestPath = Join-Path $target $TrialManifestName
Assert-PlainTrialPath $receiptPath
Assert-PlainTrialPath $manifestPath
$receipt = [IO.File]::ReadAllText($receiptPath,[Text.Encoding]::UTF8) | ConvertFrom-Json
if ($receipt.product -cne $TrialProductId -or $receipt.directory -ne $target -or
    $receipt.manifest -cne (Get-TrialHash $manifestPath)) {
    throw '安装记录与目录或清单不匹配，未删除文件。'
}
$manifest = Read-TrialManifest $target
$uninstallLink = Join-Path $target $TrialUninstallName
Assert-PlainTrialPath $uninstallLink
$removeLink = [IO.File]::Exists($uninstallLink) -and (Get-TrialHash $uninstallLink) -eq $receipt.uninstallLinkHash
if ($removeLink) { Assert-TrialUninstallLink $uninstallLink $target }
$shortcut = $null
if ($receipt.shortcutHash) {
    $shortcut = Get-TrialShortcut
    if ([IO.File]::Exists($shortcut) -and (Get-TrialHash $shortcut) -eq $receipt.shortcutHash) {
        Assert-TrialShortcut $shortcut $target
    } else { $shortcut = $null }
}
if (-not $Silent) {
    Write-Host ('本次移除目录 ' + $target)
    Write-Host '仅移除原始程序文件，工作数据、新增及改动文件会保留。'
    if ((Read-Host '请先退出应用。输入 Y 确认卸载') -ne 'Y') { Write-Host '已取消。'; return }
}
# 预先核对进程锁，避免运行中的文件被部分卸载。
foreach ($item in $manifest.files) {
    if ($item.name -notin @('enterprise-agent.exe','runtime/node.exe')) { continue }
    $file = Get-TrialFile $target $item.name
    if ([IO.File]::Exists($file) -and (Get-TrialHash $file) -eq $item.sha256) {
        $lock = [IO.File]::Open($file,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::None)
        $lock.Dispose()
    }
}
Remove-TrialOwnedFiles $target $manifest.files
if ($shortcut -and [IO.File]::Exists($shortcut) -and (Get-TrialHash $shortcut) -eq $receipt.shortcutHash) {
    [IO.File]::Delete($shortcut)
}
if ($removeLink -and [IO.File]::Exists($uninstallLink) -and (Get-TrialHash $uninstallLink) -eq $receipt.uninstallLinkHash) {
    [IO.File]::Delete($uninstallLink)
}
[IO.File]::Delete($manifestPath)
[IO.File]::Delete($receiptPath)
if ([IO.Directory]::GetFileSystemEntries($target).Length -eq 0) {
    [IO.Directory]::Delete($target,$false)
}
if (-not $Silent) { Write-Host '卸载完成，工作区和改动文件已保留。' }

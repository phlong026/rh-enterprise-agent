#requires -Version 5.1
. (Join-Path $PSScriptRoot 'Trial-Common.ps1')
$area = [IO.Path]::Combine([IO.Path]::GetTempPath(), ('荣赫 测试 ' + [guid]::NewGuid().ToString('N')))
[void][IO.Directory]::CreateDirectory($area)
$uninstall = Join-Path $area $TrialUninstallName
$exe = [IO.Path]::Combine($area,'enterprise-agent.exe')
$file = [IO.Path]::Combine($area,'荣赫企业 Agent 试用版.lnk')
try {
    [IO.File]::WriteAllBytes($exe, [byte[]]@(0))
    New-TrialShortcut $file $area
    Assert-TrialShortcut $file $area
    if ([RongheTrial.ShellLink]::Matches($file,$exe,($area + '其他'),'')) { throw '未识别错误的工作目录。' }
    New-TrialUninstallLink $uninstall $area
    Assert-TrialUninstallLink $uninstall $area
    $settings = Get-TrialUninstallSettings $area
    if ([RongheTrial.ShellLink]::Matches($uninstall,$settings.Program,$settings.WorkingDirectory,($settings.Arguments + ' -Silent'))) { throw '卸载参数变化未被识别。' }
    Write-Host 'Unicode 快捷方式写入及回读成功。'
} finally {
    [IO.File]::Delete($uninstall)
    [IO.File]::Delete($file)
    [IO.File]::Delete($exe)
    [IO.Directory]::Delete($area,$false)
}

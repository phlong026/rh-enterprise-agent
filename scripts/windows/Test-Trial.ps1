#requires -Version 5.1
[CmdletBinding()]
param([Parameter(Mandatory = $true)][string]$ZipPath)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = (Get-Item -LiteralPath $ZipPath).FullName
$output = [IO.Path]::GetDirectoryName($archive)
$reportDest = Join-Path $output 'report.json'
if ([IO.File]::Exists($reportDest)) { throw '输出目录已有报告，请使用新目录，避免覆盖证据。' }
$expectedHash = ([IO.File]::ReadAllText($archive + '.sha256').Trim() -split '\s+')[0]
if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expectedHash) { throw '安装包摘要不符。' }
$area = Join-Path ([IO.Path]::GetTempPath()) ('RH-QA-' + [guid]::NewGuid().ToString('N'))
$unpacked = Join-Path $area '完整 解压'
$dest = Join-Path $area '荣赫 试用'
$checkRoot = Join-Path $area '合成 核对'
$blocked = Join-Path $area '保留原目录'
foreach ($folder in @($area, $dest, $blocked, $checkRoot)) { [void][IO.Directory]::CreateDirectory($folder) }
[IO.Compression.ZipFile]::ExtractToDirectory($archive, $unpacked, [Text.Encoding]::UTF8)
$install = Join-Path $unpacked 'Install.cmd'
. (Join-Path $PSScriptRoot 'Trial-Common.ps1')
$uninstall = Join-Path $dest $TrialUninstallName
$app = Join-Path $dest 'enterprise-agent.exe'
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) '荣赫企业 Agent 试用版.lnk'
$useMenu = $env:GITHUB_ACTIONS -eq 'true'
if ($useMenu -and [IO.File]::Exists($shortcut)) { throw '测试环境已有同名快捷方式。' }

function Invoke-TrialCommand {
    param([string]$Command, [string[]]$Options, [bool]$ExpectOk)
    # 固定使用 cmd 的启动入口，覆盖实际解压后双击路径，不直连安装函数。
    $proc = New-Object System.Diagnostics.ProcessStartInfo
    $proc.FileName = Join-Path ([Environment]::SystemDirectory) 'cmd.exe'
    $proc.WorkingDirectory = $area
    $proc.UseShellExecute = $false
    $quoted = @($Options | ForEach-Object { if ($_ -match '^-') { $_ } else { '"' + $_ + '"' } })
    $proc.Arguments = '/d /s /c ""' + $Command + '" ' + ($quoted -join ' ') + '"'
    $child = [Diagnostics.Process]::Start($proc)
    try {
        if (-not $child.WaitForExit(120000)) { $child.Kill(); throw '安装或卸载超时。' }
        if (($child.ExitCode -eq 0) -ne $ExpectOk) { throw ('安装入口返回码与预期不符，实际为 ' + $child.ExitCode) }
    } finally { $child.Dispose() }
}

function Invoke-TrialUninstall {
    param([string]$Folder, [switch]$ModifyLink)
    $link = Join-Path $Folder $TrialUninstallName
    Assert-TrialUninstallLink $link $Folder
    $settings = Get-TrialUninstallSettings $Folder
    $proc = New-Object System.Diagnostics.ProcessStartInfo
    $proc.FileName = $settings.Program
    $proc.WorkingDirectory = $settings.WorkingDirectory
    $proc.Arguments = $settings.Arguments + ' -Silent'
    $proc.UseShellExecute = $false
    if ($ModifyLink) { [IO.File]::AppendAllText($link,'QA-CHANGED') }
    $child = [Diagnostics.Process]::Start($proc)
    try {
        if (-not $child.WaitForExit(90000)) { $child.Kill(); throw '卸载操作超时。' }
        if ($child.ExitCode -ne 0) { throw ('卸载脚本退出码为 ' + $child.ExitCode) }
    } finally { $child.Dispose() }
}

$keep = Join-Path $blocked '已有文件.txt'
[IO.File]::WriteAllText($keep, 'keep')
Invoke-TrialCommand $install @('-Silent','-InstallDir',$blocked,'-NoShortcut') $false
if ([IO.File]::ReadAllText($keep) -ne 'keep' -or [IO.Directory]::GetFileSystemEntries($blocked).Length -ne 1) {
    throw '拒绝安装时改变了原有目录。'
}
# AC41B 只移动本次临时解压副本，保留原清单。先核对无编码损失的异常原文，再走实际启动入口。
foreach ($component in @('runtime/node.exe','runtime/agent-host.mjs')) {
    $componentPath = Get-TrialFile $unpacked $component
    $componentHash = Get-TrialHash $componentPath
    $held = Join-Path $area ([guid]::NewGuid().ToString('N') + '.held')
    $missingTarget = Join-Path $area ('缺件 ' + [IO.Path]::GetFileName($component))
    [IO.File]::Move($componentPath,$held)
    try {
        $reason = $null
        try {
            & (Join-Path $unpacked 'Install-Trial.ps1') -Silent -InstallDir $missingTarget -NoShortcut
        } catch {
            $reason = $_.Exception.Message
        }
        $expected = '缺少或无法读取安装包组件 ' + $component + '。请完整解压并确认文件可读后重试。安装器不会联网下载。'
        if ($reason -cne $expected) { throw ('缺件提示不符 ' + $component) }
        Invoke-TrialCommand $install @('-Silent','-InstallDir',$missingTarget,'-NoShortcut') $false
        if ([IO.Directory]::Exists($missingTarget) -or [IO.File]::Exists($missingTarget) -or [IO.File]::Exists($componentPath)) {
            throw ('安装器创建了目标或补写了缺失的组件 ' + $component)
        }
    } finally {
        [IO.File]::Move($held,$componentPath)
    }
    if ((Get-TrialHash $componentPath) -ne $componentHash) { throw ('恢复后组件摘要改变 ' + $component) }
    Write-Host ('已核对缺件提示、拒绝安装及原件恢复 ' + $component)
}
$options = @('-Silent','-InstallDir',$dest)
if (-not $useMenu) { $options += '-NoShortcut' }
Invoke-TrialCommand $install $options $true
if (-not [IO.File]::Exists($app)) { throw '安装完成后缺少应用。' }
if ($useMenu) {
    Assert-TrialShortcut $shortcut $dest
}
$before = (Get-FileHash -LiteralPath $app -Algorithm SHA256).Hash
Invoke-TrialCommand $install @('-Silent','-InstallDir',$dest,'-NoShortcut') $false
if ((Get-FileHash -LiteralPath $app -Algorithm SHA256).Hash -ne $before) { throw '重复安装覆盖了已有安装。' }

$info = New-Object System.Diagnostics.ProcessStartInfo
$info.FileName = $app
$info.WorkingDirectory = $dest
$info.Arguments = '--trial-smoke'
$info.UseShellExecute = $false
$info.EnvironmentVariables['TEMP'] = $checkRoot
$info.EnvironmentVariables['TMP'] = $checkRoot
$process = [Diagnostics.Process]::Start($info)
try {
    if (-not $process.WaitForExit(180000)) { $process.Kill(); throw '应用验收未按时结束。' }
    if ($process.ExitCode -ne 0) { throw ('已安装应用验收失败，返回码为 ' + $process.ExitCode) }
    $proofRoot = Join-Path $checkRoot ('Ronghe-Trial-Check-' + $process.Id)
} finally { $process.Dispose() }
$proof = Join-Path $proofRoot 'report.json'
$report = [IO.File]::ReadAllText($proof, [Text.Encoding]::UTF8) | ConvertFrom-Json
if ($report.verified -isnot [bool] -or -not $report.verified -or $report.negative_cases -ne 6 -or
    @($report.artifacts).Count -ne 3 -or $report.architecture -ne 'x86_64' -or $report.os -ne 'windows') {
    throw '应用验收报告的平台、状态或数量不符。'
}
$cases = @($report.negative_evidence)
if ($cases.Count -ne 6) { throw '验收报告缺少逐项异常证据。' }
foreach ($evidence in $cases) {
    if ($evidence.can_finalize -isnot [bool] -or $evidence.can_finalize -or
        $null -eq $evidence.publish_intents -or $evidence.publish_intents -ne 0) {
        throw '异常任务不可定稿，也不能产生发布意图。'
    }
}
$duplicate = $cases[0]
if ($duplicate.case -cne 'B' -or $duplicate.status -cne 'review' -or
    $duplicate.needs_review -isnot [bool] -or -not $duplicate.needs_review -or
    $null -ne $duplicate.net_difference_cents -or $duplicate.group_status -cne 'needs_review' -or
    ($duplicate.flow_rows -join ',') -cne '3,5' -or ($duplicate.ledger_rows -join ',') -cne '3') {
    throw '重复单号未保留准确来源行，或错误给出了确认净差。'
}
$expectedErrors = @('E1:金额:1','E2:币种:3','E3:单据号:2','E4:金额:2','E5:日期:2')
for ($index = 0; $index -lt $expectedErrors.Count; $index++) {
    $bad = $cases[$index + 1]
    if ($bad.status -cne 'failed' -or (@($bad.case,$bad.column,$bad.row) -join ':') -cne $expectedErrors[$index]) {
        throw '异常表格未能定位到预期行和字段。'
    }
}
$artifacts = Join-Path $proofRoot 'com.ronghe.enterprise-agent\artifacts'
$expected = @{recon='荣赫试用-A.xlsx'; weekly='荣赫试用-C.pptx'; minutes='荣赫试用-D.docx'}
foreach ($row in $report.artifacts) {
    if (-not $expected.ContainsKey($row.kind) -or $row.file -cne $expected[$row.kind] -or
        $row.verified -isnot [bool] -or -not $row.verified -or $row.sha256 -cnotmatch '^[0-9a-f]{64}$' -or
        [string]::IsNullOrWhiteSpace($row.receipt)) { throw '业务成果类型或回执不符。' }
    $file = Join-Path $artifacts $expected[$row.kind]
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $row.sha256) { throw '业务成果摘要不符。' }
    $expected.Remove($row.kind)
}
if ($expected.Count -ne 0) { throw '业务成果种类不完整。' }

# 在安装目录启动隔离 WebView，驱动随包的中文界面。验证者为 Rust 宿主。
$info.Arguments = '--trial-ui-smoke'
$process = [Diagnostics.Process]::Start($info)
try {
    if (-not $process.WaitForExit(180000)) { $process.Kill(); throw '界面验收超时。' }
    $uiRoot = Join-Path $checkRoot ('Ronghe-UI-Check-' + $process.Id)
    $uiProof = Join-Path $uiRoot 'ui-report.json'
    if (-not [IO.File]::Exists($uiProof)) { throw ('没有生成界面记录，退出码为 ' + $process.ExitCode) }
    $ui = [IO.File]::ReadAllText($uiProof, [Text.Encoding]::UTF8) | ConvertFrom-Json
    if ($process.ExitCode -ne 0 -or $ui.verified -isnot [bool] -or -not $ui.verified) {
        Write-Host ($ui.jobs | ConvertTo-Json -Compress -Depth 3)
        throw ('界面验收未通过，最后阶段为 ' + $ui.stopped_at)
    }
} finally { $process.Dispose() }
if ($ui.os -ne 'windows' -or $ui.arch -ne 'x86_64' -or $ui.source -ne 'packaged_webview' -or
    $ui.model_calls -ne 0 -or @($ui.artifacts).Count -ne 3) { throw '界面验收平台、来源或成果数量错误。' }
$uiSteps = @{recon=7; weekly=8; minutes=5}
foreach ($item in $ui.artifacts) {
    if (-not $uiSteps.ContainsKey($item.kind) -or $uiSteps[$item.kind] -ne $item.workflow_steps -or
        $item.checklist -ne 2 -or $item.receipt -cnotmatch '^receipt-[0-9a-f]{64}$' -or
        $item.sha256 -cnotmatch '^[0-9a-f]{64}$') { throw '界面验收步骤或回执错误。' }
    $uiSteps.Remove($item.kind)
}
[IO.File]::Copy($uiProof,(Join-Path $output 'ui-report.json'),$false)
Write-Host '已在安装后的 WebView 实测中文首屏、技能导入、激活、传入材料、预览核对、清单确认及另存回执。'

if ($env:GITHUB_ACTIONS -eq 'true') {
    $observer = Join-Path $PSScriptRoot '..\probe-local-model\installed.mjs'
    $fixture = Join-Path $output 'ui-loopback-fixture.json'
    & (Join-Path $dest 'runtime\node.exe') $observer --fixture $app $fixture
    if ($LASTEXITCODE -ne 0 -or -not [IO.File]::Exists($fixture)) { throw '安装版的六次本机协议对照未完成。' }
    $overlap = Join-Path $PSScriptRoot '..\probe-local-model\overlap.mjs'
    $overlapProof = Join-Path $output 'ui-overlap-fixture.json'
    & (Join-Path $dest 'runtime\node.exe') $overlap --fixture $app $overlapProof
    if ($LASTEXITCODE -ne 0 -or -not [IO.File]::Exists($overlapProof)) { throw '安装版的两项任务交错推进及停止验证失败。' }
    $interruptCheck = Join-Path $PSScriptRoot '..\check-installed\interruption.py'
    $interruptProof = Join-Path $output 'interruption.json'
    & python -B $interruptCheck $app $interruptProof
    if ($LASTEXITCODE -ne 0 -or -not [IO.File]::Exists($interruptProof)) { throw '随包办公工具中断或进程回收验证失败。' }
    $qa = Join-Path $PSScriptRoot '..\check-installed\check_installed.py'
    $evidence = Join-Path $output 'offline-audit'
    & python -B $qa $dest --require-workflow --out $evidence
    if ($LASTEXITCODE -ne 0) { throw '已安装程序在无全局 Node、缺件或两次冷启动验收中失败。' }
    $skillQA = Join-Path $PSScriptRoot '..\check-installed\skill_lifecycle.py'
    $skillReport = Join-Path $output 'skill-lifecycle.json'
    & python -B $skillQA $app $skillReport
    if ($LASTEXITCODE -ne 0 -or -not [IO.File]::Exists($skillReport)) { throw '安装副本未能完成个人技能升级和回退复验。' }
    $enterpriseQA = Join-Path $PSScriptRoot '..\enterprise-kit\verify-installed.mjs'
    $kit = Join-Path $output 'Ronghe-Enterprise-Kit.zip'
    $enterpriseReport = Join-Path $output 'installed-enterprise.json'
    & (Join-Path $dest 'runtime\node.exe') $enterpriseQA $kit $app $enterpriseReport
    if ($LASTEXITCODE -ne 0 -or -not [IO.File]::Exists($enterpriseReport)) { throw '安装客户端与企业包未完成配对、离线介质及撤权联验。' }
}

# 模拟安装后修改的文件、用户自行添加的文件。两者均须留在原地。
$modified = Join-Path $dest 'runtime\LICENSE'
$extra = Join-Path $dest '工作资料.txt'
[IO.File]::AppendAllText($modified, 'QA-LOCAL-CHANGE')
[IO.File]::WriteAllText($extra, 'QA-LOCAL-DATA')
Invoke-TrialUninstall $dest -ModifyLink
if (-not [IO.File]::Exists($uninstall) -or -not [IO.File]::ReadAllText($uninstall).EndsWith('QA-CHANGED')) { throw '未保留改动后的卸载入口。' }
if ([IO.File]::Exists($app) -or [IO.File]::Exists((Join-Path $dest 'runtime\node.exe'))) { throw '卸载后仍残留未修改的程序。' }
if (-not [IO.File]::ReadAllText($modified).EndsWith('QA-LOCAL-CHANGE') -or
    [IO.File]::ReadAllText($extra) -ne 'QA-LOCAL-DATA') { throw '卸载改变了用户文件。' }
if ($useMenu -and [IO.File]::Exists($shortcut)) { throw '卸载后仍存在本次创建的快捷方式。' }
foreach ($row in $report.artifacts) {
    if ((Get-FileHash -LiteralPath (Join-Path $artifacts $row.file) -Algorithm SHA256).Hash -ne $row.sha256) {
        throw '卸载影响工作区成果。'
    }
}

# 复验并行安装、未改动时的完整移除，以及安装源缺损时的失败保护。
$second = Join-Path $area '新版本'
Invoke-TrialCommand $install @('-Silent','-InstallDir',$second,'-NoShortcut') $true
Invoke-TrialUninstall $second
if ([IO.Directory]::Exists($second)) { throw '未改动的安装目录没有清理干净。' }
[IO.File]::AppendAllText((Join-Path $unpacked 'runtime\LICENSE'), 'QA-CORRUPT')
Invoke-TrialCommand $install @('-Silent','-InstallDir',$second,'-NoShortcut') $false
if ([IO.File]::Exists((Join-Path $second 'enterprise-agent.exe'))) { throw '损坏的安装包留下了应用文件。' }
[IO.File]::Copy($proof,$reportDest,$false)
Write-Host 'Windows x64 安装、启动、三类成果摘要、六个反例、卸载保留和完整性复验通过。'
Write-Host ('报告已保存到 ' + $reportDest)

#requires -Version 5.1
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$TrialProductId = 'com.ronghe.enterprise-agent.windows-trial'
$TrialManifestName = 'trial-files.json'
$TrialReceiptName = 'trial-install.json'
$TrialUninstallName = '卸载荣赫企业 Agent.lnk'
$TrialRequired = @(
    'enterprise-agent.exe', 'runtime/node.exe', 'runtime/LICENSE', 'runtime/agent-host.mjs',
    'runtime/manifest.json', 'Uninstall-Trial.ps1', 'Trial-Common.ps1'
)

function Assert-TrialWebView {
    # Microsoft Edge WebView2 Evergreen 的计算机级与当前用户级运行时。
    $product = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    $keys = @(
        ('HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\' + $product),
        ('HKEY_CURRENT_USER\Software\Microsoft\EdgeUpdate\Clients\' + $product)
    )
    foreach ($key in $keys) {
        $value = [Microsoft.Win32.Registry]::GetValue($key,'pv',$null)
        $version = $null
        if ([version]::TryParse([string]$value,[ref]$version) -and $version -gt [version]'0.0.0.0') {
            Write-Host ('WebView2 Runtime ' + $version)
            return
        }
    }
    throw '此电脑缺少 Microsoft Edge WebView2 运行时。未安装程序或联网下载，请由管理员按设备要求准备已有的离线运行时。'
}

function Get-TrialHash {
    param([string]$File)
    $stream = [IO.File]::OpenRead($File)
    try {
        $sha = [Security.Cryptography.SHA256]::Create()
        try {
            return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '').ToLowerInvariant()
        } finally { $sha.Dispose() }
    } finally { $stream.Dispose() }
}

function Assert-PlainTrialPath {
    param([string]$Path)
    $part = [IO.Path]::GetFullPath($Path)
    while ($part) {
        if ([IO.Directory]::Exists($part) -or [IO.File]::Exists($part)) {
            if (([IO.File]::GetAttributes($part) -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw '目录含有连接点或符号链接，请使用普通的本机目录。'
            }
        }
        $part = [IO.Path]::GetDirectoryName($part)
    }
}

function Get-TrialTarget {
    param([string]$Path)
    if ($Path -notmatch '^[A-Za-z]:[\\/]' -or $Path.Substring(2) -match '[:*?"<>|]' -or
        $Path -match '(^|[\\/])\.{1,2}([\\/]|$)' -or $Path -match '[. ]([\\/]|$)') {
        throw '请选择带盘符的本机绝对目录，不支持网络路径、相对路径或通配符。'
    }
    $full = [IO.Path]::GetFullPath($Path).TrimEnd([char]'\')
    if ($full.Length -lt 4 -or [IO.File]::Exists($full)) { throw '安装目录无效。' }
    $drive = [IO.DriveInfo]::new([IO.Path]::GetPathRoot($full))
    if ($drive.DriveType -ne [IO.DriveType]::Fixed) { throw '仅支持本机固定磁盘。' }
    Assert-PlainTrialPath $full
    return $full
}

function Get-TrialFile {
    param([string]$Root,[string]$Name)
    $sample = $Name -cmatch '^runtime/samples/(?:[\p{L}\p{N}._() \-]+/)*[\p{L}\p{N}._() \-]+\.(csv|md|txt|png|zip|json|jpg|xlsx|docx|pptx)$'
    if ($Name -cnotin $TrialRequired -and -not $sample) { throw '安装清单包含未授权的文件类型或位置。' }
    foreach ($component in ($Name -split '/')) {
        if ($component -match '(^$|[. ]$|^(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(\.|$))') { throw '安装清单文件名不规范。' }
    }
    $full = [IO.Path]::GetFullPath([IO.Path]::Combine($Root, $Name.Replace('/','\')))
    if (-not $full.StartsWith($Root + '\',[StringComparison]::OrdinalIgnoreCase)) { throw '文件超出安装目录。' }
    Assert-PlainTrialPath $full
    return $full
}

function Read-TrialManifest {
    param([string]$Root)
    $path = Join-Path $Root $TrialManifestName
    Assert-PlainTrialPath $path
    $manifest = [IO.File]::ReadAllText($path,[Text.Encoding]::UTF8) | ConvertFrom-Json
    if ($manifest.product -cne $TrialProductId -or $manifest.format -ne 1 -or $manifest.arch -cne 'x64') {
        throw '安装清单不是受支持的荣赫 Windows x64 试用包。'
    }
    $seen = @{}
    $samples = 0
    foreach ($item in $manifest.files) {
        if ($item.name -isnot [string] -or $item.sha256 -isnot [string] -or $item.sha256 -cnotmatch '^[a-f0-9]{64}$' -or
            $seen.ContainsKey($item.name)) { throw '安装清单摘要或文件名无效。' }
        [void](Get-TrialFile $Root $item.name)
        $seen[$item.name] = $true
        if ($item.name.StartsWith('runtime/samples/')) { $samples++ }
    }
    foreach ($name in $TrialRequired) {
        if (-not $seen.ContainsKey($name)) { throw ('安装清单缺少组件 ' + $name) }
    }
    if ($samples -lt 1) { throw '缺少合成业务样例。' }
    return $manifest
}

function Get-TrialShortcut {
    $folder = [Environment]::GetFolderPath([Environment+SpecialFolder]::Programs)
    if ([string]::IsNullOrEmpty($folder)) { throw '当前用户没有可用的开始菜单。' }
    $path = Join-Path $folder '荣赫企业 Agent 试用版.lnk'
    Assert-PlainTrialPath $path
    return $path
}

function Remove-TrialOwnedFiles {
    param([string]$Root,[object[]]$Files)
    # 仅删除安装清单识别且摘要未变的文件。绝不递归清空安装目录。
    $folders = @{}
    foreach ($item in $Files) {
        $file = Get-TrialFile $Root $item.name
        $folder = [IO.Path]::GetDirectoryName($file)
        while ($folder -ne $Root) {
            if (-not $folder.StartsWith($Root + '\',[StringComparison]::OrdinalIgnoreCase)) { throw '目录越界，已停止。' }
            $folders[$folder] = $true
            $folder = [IO.Path]::GetDirectoryName($folder)
        }
        if (-not [IO.File]::Exists($file)) { continue }
        if ((Get-TrialHash $file) -ne $item.sha256) {
            Write-Host ('已保留改动文件 ' + $item.name)
            continue
        }
        [IO.File]::Delete($file)
    }
    foreach ($folder in ($folders.Keys | Sort-Object -Property Length -Descending)) {
        Assert-PlainTrialPath $folder
        if ([IO.Directory]::Exists($folder) -and [IO.Directory]::GetFileSystemEntries($folder).Length -eq 0) {
            [IO.Directory]::Delete($folder,$false)
        }
    }
}

# WScript.Shell 在非中文系统中不能可靠处理中文目标。显式使用系统 IShellLinkW。
# 接口顺序对应 Windows SDK shobjidl_core.h。无需调用 Resolve 或启动目标文件。
function Initialize-TrialShellLink {
    if ('RongheTrial.ShellLink' -as [type]) { return }
    Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;

namespace RongheTrial {
    [ComImport,Guid("00021401-0000-0000-C000-000000000046")]
    internal class LinkObject { }

    [ComImport,Guid("000214F9-0000-0000-C000-000000000046"),
     InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    internal interface IShellLinkW {
        void GetPath([Out,MarshalAs(UnmanagedType.LPWStr)] StringBuilder value, int capacity, IntPtr data, uint flags);
        void GetIDList(out IntPtr list);
        void SetIDList(IntPtr list);
        void GetDescription([Out,MarshalAs(UnmanagedType.LPWStr)] StringBuilder value, int capacity);
        void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string value);
        void GetWorkingDirectory([Out,MarshalAs(UnmanagedType.LPWStr)] StringBuilder value, int capacity);
        void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string value);
        void GetArguments([Out,MarshalAs(UnmanagedType.LPWStr)] StringBuilder value, int capacity);
        void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string value);
        void GetHotkey(out short key);
        void SetHotkey(short key);
        void GetShowCmd(out int value);
        void SetShowCmd(int value);
        void GetIconLocation([Out,MarshalAs(UnmanagedType.LPWStr)] StringBuilder value, int capacity, out int index);
        void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string value, int index);
        void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string value, uint reserved);
        void Resolve(IntPtr handle, uint flags);
        void SetPath([MarshalAs(UnmanagedType.LPWStr)] string value);
    }

    public static class ShellLink {
        public static void Write(string file, string program, string folder, string label, string args) {
            IShellLinkW link = (IShellLinkW)new LinkObject();
            try {
                link.SetPath(program);
                link.SetWorkingDirectory(folder);
                link.SetDescription(label);
                if (!String.IsNullOrEmpty(args)) link.SetArguments(args);
                ((IPersistFile)link).Save(file,true);
            } finally { Marshal.FinalReleaseComObject(link); }
        }
        public static bool Matches(string file, string program, string folder, string expectedArgs) {
            IShellLinkW link = (IShellLinkW)new LinkObject();
            try {
                ((IPersistFile)link).Load(file,0);
                StringBuilder exe = new StringBuilder(260);
                StringBuilder dir = new StringBuilder(260);
                StringBuilder args = new StringBuilder(1024);
                link.GetPath(exe,exe.Capacity,IntPtr.Zero,0);
                link.GetWorkingDirectory(dir,dir.Capacity);
                link.GetArguments(args,args.Capacity);
                return String.Equals(exe.ToString(),program,StringComparison.OrdinalIgnoreCase)
                    && String.Equals(dir.ToString(),folder,StringComparison.OrdinalIgnoreCase)
                    && String.Equals(args.ToString(),expectedArgs,StringComparison.Ordinal);
            } finally { Marshal.FinalReleaseComObject(link); }
        }
    }
}
'@
}

function New-TrialShortcut {
    param([string]$File,[string]$Folder)
    Initialize-TrialShellLink
    $program = [IO.Path]::Combine($Folder,'enterprise-agent.exe')
    if (-not [IO.File]::Exists($program) -or [IO.File]::Exists($File)) { throw '快捷方式源或目标异常。' }
    [RongheTrial.ShellLink]::Write($File,$program,$Folder,'荣赫企业 Agent 试用版','')
}

function Assert-TrialShortcut {
    param([string]$File,[string]$Folder)
    Initialize-TrialShellLink
    $program = [IO.Path]::Combine($Folder,'enterprise-agent.exe')
    if (-not [RongheTrial.ShellLink]::Matches($File,$program,$Folder,'')) {
        throw '快捷方式与原程序、工作目录或参数不一致。'
    }
}

# 双击后由系统直接启动已安装的卸载脚本。工作目录在安装目录外，移除快捷方式不影响退出码。
function Get-TrialUninstallSettings {
    param([string]$Folder)
    $system = [Environment]::SystemDirectory
    $script = Get-TrialFile $Folder 'Uninstall-Trial.ps1'
    return [pscustomobject]@{
        Program = [IO.Path]::Combine($system,'WindowsPowerShell\v1.0\powershell.exe')
        WorkingDirectory = $system
        Arguments = '-NoLogo -NoProfile -File "' + $script + '"'
    }
}

function New-TrialUninstallLink {
    param([string]$File,[string]$Folder)
    Initialize-TrialShellLink
    $settings = Get-TrialUninstallSettings $Folder
    if (-not [IO.File]::Exists($settings.Program) -or [IO.File]::Exists($File)) { throw '卸载快捷方式源或目标异常。' }
    [RongheTrial.ShellLink]::Write($File,$settings.Program,$settings.WorkingDirectory,'卸载荣赫企业 Agent',$settings.Arguments)
}

function Assert-TrialUninstallLink {
    param([string]$File,[string]$Folder)
    Initialize-TrialShellLink
    Assert-PlainTrialPath $File
    $settings = Get-TrialUninstallSettings $Folder
    if (-not [RongheTrial.ShellLink]::Matches($File,$settings.Program,$settings.WorkingDirectory,$settings.Arguments)) {
        throw '卸载快捷方式与本次程序、工作目录或参数不一致。'
    }
}

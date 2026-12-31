# SvcdPlugin.ps1 - PowerShell 插件的协议壳。
#
# 控制通道是宿主 stdio 管线上的逐行 JSON-RPC 2.0，没有握手。本文件负责帧、
# 就绪探测、停止请求与 MCP 结果形状，插件作者只写一个 handler：
#
#   . "$PSScriptRoot/../lib/SvcdPlugin.ps1"
#   Invoke-SvcdPlugin -Handler ${function:Invoke-Capability} -Capabilities @('echo')
#
# Invoke-SvcdPlugin 接管通道后，协议回复走私有流，公共 stdout 指向 stderr。
# 日志用 Write-SvcdLog（写 stderr），宿主会捕获到 <logs>/<id>.log。
#
# 启动时会接管宿主 stdio 协议通道：协议流移到私有句柄（Windows 上不可继承，
# Unix 上 close-on-exec），公共 stdin/stdout 改成惰性流（stdin -> NUL，
# stdout -> stderr）；handler 与子进程的输出不能污染协议。

$ErrorActionPreference = 'Stop'

# --- 协议通道接管 ------------------------------------------------------

$script:SvcdProtocolIn = $null
$script:SvcdProtocolOut = $null
$script:SvcdProtocolClaimed = $false
$script:SvcdNullIn = $null
$script:SvcdPeerToken = $null
$script:SvcdPeerSeq = 0

function Initialize-SvcdProtocol {
    if ($script:SvcdProtocolClaimed) { return }

    # WebXUI bootstrap 需要排队向宿主发 svcd.call；票据只在脚本作用域保留，
    # 从环境移除，handler 与其子进程看不到。
    $script:SvcdPeerToken = $env:SVCD_PLUGIN_TOKEN
    Remove-Item Env:SVCD_PLUGIN_TOKEN -ErrorAction SilentlyContinue

    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $isUnix = ($PSVersionTable.PSEdition -eq 'Core') -and (-not $IsWindows)
    $STD_INPUT = -10
    $STD_OUTPUT = -11
    $STD_ERROR = -12
    $HANDLE_FLAG_INHERIT = 1
    $GENERIC_READ = [uint32]2147483648
    $FILE_SHARE_READ_WRITE = [uint32]3
    $OPEN_EXISTING = [uint32]3
    $DUPLICATE_SAME_ACCESS = [uint32]2
    $F_SETFD = 2
    $FD_CLOEXEC = 1

    if (-not ('SvcdProtocolNative' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class SvcdProtocolNative {
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern IntPtr GetStdHandle(int nStdHandle);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool SetStdHandle(int nStdHandle, IntPtr hHandle);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool DuplicateHandle(IntPtr hSourceProcessHandle, IntPtr hSourceHandle,
        IntPtr hTargetProcessHandle, out IntPtr lpTargetHandle, uint dwDesiredAccess,
        bool bInheritHandle, uint dwOptions);
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll", SetLastError = true)]
    public static extern bool SetHandleInformation(IntPtr hObject, uint dwMask, uint dwFlags);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    public static extern IntPtr CreateFileW(string lpFileName, uint dwDesiredAccess,
        uint dwShareMode, IntPtr lpSecurityAttributes, uint dwCreationDisposition,
        uint dwFlagsAndAttributes, IntPtr hTemplateFile);
    [DllImport("libc", SetLastError = true)]
    public static extern int dup(int fd);
    [DllImport("libc", SetLastError = true)]
    public static extern int dup2(int oldfd, int newfd);
    [DllImport("libc", SetLastError = true)]
    public static extern int fcntl(int fd, int cmd, int arg);
    [DllImport("libc", SetLastError = true, CharSet = CharSet.Ansi)]
    public static extern int open(string pathname, int flags);
    [DllImport("libc", SetLastError = true)]
    public static extern int close(int fd);
}
'@
    }

    if ($isUnix) {
        $inFd = [SvcdProtocolNative]::dup(0)
        if ($inFd -lt 0) { throw 'cannot duplicate stdin for the protocol channel' }
        if ([SvcdProtocolNative]::fcntl($inFd, $F_SETFD, $FD_CLOEXEC) -lt 0) { throw 'cannot mark protocol stdin close-on-exec' }
        $outFd = [SvcdProtocolNative]::dup(1)
        if ($outFd -lt 0) { throw 'cannot duplicate stdout for the protocol channel' }
        if ([SvcdProtocolNative]::fcntl($outFd, $F_SETFD, $FD_CLOEXEC) -lt 0) { throw 'cannot mark protocol stdout close-on-exec' }
        $nullFd = [SvcdProtocolNative]::open('/dev/null', 0)
        if ($nullFd -lt 0 -or [SvcdProtocolNative]::dup2($nullFd, 0) -lt 0 -or
            [SvcdProtocolNative]::dup2(2, 1) -lt 0) {
            throw 'cannot redirect public stdio to inert streams'
        }
        if ($nullFd -ge 0) { [SvcdProtocolNative]::close($nullFd) | Out-Null }
        $safeIn = New-Object Microsoft.Win32.SafeHandles.SafeFileHandle([IntPtr]$inFd, $true)
        $safeOut = New-Object Microsoft.Win32.SafeHandles.SafeFileHandle([IntPtr]$outFd, $true)
        $inStream = New-Object System.IO.FileStream($safeIn, [System.IO.FileAccess]::Read)
        $outStream = New-Object System.IO.FileStream($safeOut, [System.IO.FileAccess]::Write)
        $script:SvcdProtocolIn = New-Object System.IO.StreamReader($inStream, $utf8)
        $script:SvcdProtocolOut = New-Object System.IO.StreamWriter($outStream, $utf8)
    } else {
        # 趁标准流还指向宿主管线时先保存协议流。
        $inStream = [Console]::OpenStandardInput()
        $outStream = [Console]::OpenStandardOutput()
        $script:SvcdProtocolIn = New-Object System.IO.StreamReader($inStream, $utf8)
        $script:SvcdProtocolOut = New-Object System.IO.StreamWriter($outStream, $utf8)

        $oldIn = [SvcdProtocolNative]::GetStdHandle($STD_INPUT)
        $oldOut = [SvcdProtocolNative]::GetStdHandle($STD_OUTPUT)
        $oldErr = [SvcdProtocolNative]::GetStdHandle($STD_ERROR)
        if ($oldIn -eq [IntPtr]::Zero -or $oldIn -eq [IntPtr](-1) -or
            $oldOut -eq [IntPtr]::Zero -or $oldOut -eq [IntPtr](-1) -or
            $oldErr -eq [IntPtr]::Zero -or $oldErr -eq [IntPtr](-1)) {
            throw 'standard handles are not available for the protocol channel'
        }
        if (-not [SvcdProtocolNative]::SetHandleInformation($oldIn, $HANDLE_FLAG_INHERIT, 0) -or
            -not [SvcdProtocolNative]::SetHandleInformation($oldOut, $HANDLE_FLAG_INHERIT, 0)) {
            throw 'cannot clear inherit flag on the protocol handles'
        }
        $nul = [SvcdProtocolNative]::CreateFileW('NUL', $GENERIC_READ, $FILE_SHARE_READ_WRITE, [IntPtr]::Zero, $OPEN_EXISTING, [uint32]0, [IntPtr]::Zero)
        if ($nul -eq [IntPtr]::Zero -or $nul -eq [IntPtr](-1)) {
            throw 'cannot open NUL for inert stdin'
        }
        if (-not [SvcdProtocolNative]::SetHandleInformation($nul, $HANDLE_FLAG_INHERIT, $HANDLE_FLAG_INHERIT)) {
            throw 'cannot make NUL stdin inheritable'
        }
        $logOut = [IntPtr]::Zero
        if (-not [SvcdProtocolNative]::DuplicateHandle([SvcdProtocolNative]::GetCurrentProcess(), $oldErr,
                [SvcdProtocolNative]::GetCurrentProcess(), [ref]$logOut, [uint32]0, $true, $DUPLICATE_SAME_ACCESS)) {
            throw 'cannot duplicate stderr for the log stream'
        }
        if (-not [SvcdProtocolNative]::SetStdHandle($STD_INPUT, $nul) -or
            -not [SvcdProtocolNative]::SetStdHandle($STD_OUTPUT, $logOut)) {
            throw 'cannot replace public standard handles'
        }
    }

    if ($null -ne $script:SvcdProtocolOut) { $script:SvcdProtocolOut.AutoFlush = $true }
    [Console]::SetOut([Console]::Error)
    $script:SvcdNullIn = New-Object System.IO.StreamReader((New-Object System.IO.MemoryStream))
    [Console]::SetIn($script:SvcdNullIn)
    $script:SvcdProtocolClaimed = $true
}

function Get-SvcdContext {
    # A plugin child gets three directories: its install directory, the log
    # directory and the transient root. Its own state goes to <plugin>\data.
    $pluginDir = $env:SVCD_PLUGIN_DIR
    [pscustomobject]@{
        Id        = if ($env:SVCD_PLUGIN_ID) { $env:SVCD_PLUGIN_ID } else { 'plugin' }
        Version   = if ($env:SVCD_PLUGIN_VERSION) { $env:SVCD_PLUGIN_VERSION } else { '0.0.0' }
        Config    = $env:SVCD_CONFIG
        PluginDir = $pluginDir
        DataDir   = if ($pluginDir) { Join-Path $pluginDir 'data' } else { $null }
        LogDir    = $env:SVCD_LOG_DIR
        TempDir   = $env:SVCD_TEMP_DIR
    }
}

function Write-SvcdLog {
    param(
        [Parameter(Mandatory = $true)][string]$Level,
        [Parameter(Mandatory = $true)][string]$Message
    )
    [Console]::Error.WriteLine("[$Level] $Message")
}

function Send-SvcdMessage {
    param([Parameter(Mandatory = $true)]$Message)
    $json = $Message | ConvertTo-Json -Compress -Depth 32
    $script:SvcdProtocolOut.WriteLine($json)
    $script:SvcdProtocolOut.Flush()
}

function Send-SvcdResult {
    param($Id, [AllowEmptyString()][string]$Text, [bool]$IsError)
    Send-SvcdMessage @{
        jsonrpc = '2.0'
        id      = $Id
        result  = @{
            content = @(@{ type = 'text'; text = $Text })
            isError = $IsError
        }
    }
}

function Send-SvcdError {
    param($Id, [int]$Code, [string]$Message)
    Send-SvcdMessage @{
        jsonrpc = '2.0'
        id      = $Id
        error   = @{ code = $Code; message = $Message }
    }
}

# Push a notification to the host; it mirrors it to UI subscribers.
function Send-SvcdNotification {
    param([Parameter(Mandatory = $true)][string]$Method, $Params)
    Send-SvcdMessage @{ jsonrpc = '2.0'; method = $Method; params = $Params }
}

# 向宿主服务排队一次 svcd.call。WebXUI bootstrap 在 postInstall hook 中调用；
# 宿主在 hook 返回后才处理请求，因此这里不等待回复，主循环会忽略 response frame。
function Send-SvcdPeerCall {
    param(
        [Parameter(Mandatory = $true)][string]$Service,
        [Parameter(Mandatory = $true)][string]$Capability,
        $Arguments = @{}
    )
    if ([string]::IsNullOrEmpty($script:SvcdPeerToken)) { return $false }
    $script:SvcdPeerSeq += 1
    Send-SvcdMessage @{
        jsonrpc = '2.0'
        id      = 900000000 + $script:SvcdPeerSeq
        method  = 'svcd.call'
        params  = @{
            token      = $script:SvcdPeerToken
            service    = $Service
            capability = $Capability
            arguments  = $Arguments
        }
    }
    return $true
}

# Serve the protocol until stdin closes or the host asks us to stop.
function Invoke-SvcdPlugin {
    param(
        [Parameter(Mandatory = $true)][scriptblock]$Handler,
        [string[]]$Capabilities = @()
    )

    try {
        [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
        [Console]::InputEncoding = New-Object System.Text.UTF8Encoding($false)
    } catch {
        # Older hosts: leave the console encoding alone.
    }
    Initialize-SvcdProtocol

    while ($null -ne ($line = $script:SvcdProtocolIn.ReadLine())) {
        if ([string]::IsNullOrWhiteSpace($line)) { continue }

        try {
            $request = $line | ConvertFrom-Json
        } catch {
            Send-SvcdError $null -32700 'parse error'
            continue
        }
        if ($null -eq $request) { continue }
        # svcd.call 的 response frame 没有 method，忽略。
        if ($null -eq $request.PSObject.Properties['method']) { continue }

        $hasId = $null -ne $request.PSObject.Properties['id']
        $id = if ($hasId) { $request.id } else { $null }
        $method = [string]$request.method

        switch ($method) {
            'svcd.ping' {
                Send-SvcdMessage @{ jsonrpc = '2.0'; id = $id; result = @{ ok = $true } }
            }
            'svcd.status' {
                Send-SvcdMessage @{
                    jsonrpc = '2.0'
                    id      = $id
                    result  = @{ summary = 'running'; details = @{} }
                }
            }
            'svcd.shutdown' {
                if ($hasId) { Send-SvcdMessage @{ jsonrpc = '2.0'; id = $id; result = $null } }
                return
            }
            'tools/call' {
                $name = if ($request.params) { [string]$request.params.name } else { '' }
                if ($Capabilities -notcontains $name) {
                    Send-SvcdError $id -32602 "unknown tool: $name"
                    continue
                }
                $arguments = if ($request.params) { $request.params.arguments } else { $null }
                if ($null -eq $arguments) { $arguments = @{} }

                $outcome = & $Handler $name $arguments
                if ($outcome -is [hashtable] -and $outcome.ContainsKey('BlobPath')) {
                    # Large result: the host imports the file and returns a
                    # resource_link. See plugin-manager/docs/plugin-blob.md.
                    Send-SvcdMessage @{
                        jsonrpc = '2.0'
                        id      = $id
                        result  = @{
                            '$blobPath' = [string]$outcome.BlobPath
                            name        = if ($outcome.Name) { [string]$outcome.Name } else { 'blob' }
                            mimeType    = if ($outcome.MimeType) { [string]$outcome.MimeType } else { 'application/octet-stream' }
                        }
                    }
                } elseif ($outcome -is [hashtable] -and $outcome.ContainsKey('Error')) {
                    Send-SvcdResult $id ([string]$outcome.Text) ([bool]$outcome.Error)
                } else {
                    Send-SvcdResult $id ([string]$outcome) $false
                }
            }
            default {
                if ($hasId) { Send-SvcdError $id -32601 "method not found: $method" }
            }
        }
    }
}

# --- helpers a capability usually wants --------------------------------

# Parse the user-editable config copy; missing file means "defaults still apply".
function Get-SvcdConfig {
    param($Context)
    if (-not $Context -or -not $Context.Config) { return $null }
    if (-not (Test-Path -LiteralPath $Context.Config)) { return $null }
    try { return Get-Content -LiteralPath $Context.Config -Raw | ConvertFrom-Json } catch { return $null }
}

# Build a unique path under $SVCD_TEMP_DIR/incoming for a blob result.
function New-SvcdIncomingPath {
    param([string]$Name = 'blob')
    if (-not $env:SVCD_TEMP_DIR) { throw 'SVCD_TEMP_DIR is not set' }
    $dir = Join-Path $env:SVCD_TEMP_DIR 'incoming'
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $safe = ($Name -replace '[^A-Za-z0-9._-]', '_')
    return Join-Path $dir ("{0}-{1}-{2}" -f $safe, $PID, (Get-Random))
}

# Parts of a `$file` package, in manifest order (host names them part-00001 …).
function Get-SvcdFileParts {
    param($File)
    $manifest = Get-Content -LiteralPath $File.manifest -Raw | ConvertFrom-Json
    foreach ($part in $manifest.parts) {
        Join-Path $File.dir ('part-{0:D5}' -f [int]$part.partNumber)
    }
}

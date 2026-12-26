# SvcdPlugin.ps1 - the protocol shell for PowerShell plugins.
#
# The control channel is newline-delimited JSON-RPC 2.0 on the host's stdio
# pipes, with no handshake. This file owns framing, the readiness probe, the
# shutdown request and the MCP result shape. A plugin author writes one handler:
#
#   . "$PSScriptRoot/../lib/SvcdPlugin.ps1"
#   Invoke-SvcdPlugin -Handler ${function:Invoke-Capability} -Capabilities @('echo')
#
# After Invoke-SvcdPlugin claims the channel, protocol replies use a private
# stream and public stdout points at stderr. Log with Write-SvcdLog, which
# writes to stderr and is captured by svcd into <logs>/<id>.log.
#
# Invoke-SvcdPlugin claims the host's stdio protocol channel before serving:
# the protocol streams are moved to private handles (non-inheritable on
# Windows, close-on-exec on Unix) and the public stdin/stdout become inert
# (stdin -> NUL, stdout -> stderr). Handler/child output cannot corrupt the
# protocol; log with Write-SvcdLog (stderr).

$ErrorActionPreference = 'Stop'

# --- protocol channel ownership ----------------------------------------

$script:SvcdProtocolIn = $null
$script:SvcdProtocolOut = $null
$script:SvcdProtocolClaimed = $false
$script:SvcdNullIn = $null

function Initialize-SvcdProtocol {
    if ($script:SvcdProtocolClaimed) { return }

    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $isUnix = ($PSVersionTable.PSEdition -eq 'Core') -and (-not $IsWindows)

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
        if ([SvcdProtocolNative]::fcntl($inFd, 2, 1) -lt 0) { throw 'cannot mark protocol stdin close-on-exec' }
        $outFd = [SvcdProtocolNative]::dup(1)
        if ($outFd -lt 0) { throw 'cannot duplicate stdout for the protocol channel' }
        if ([SvcdProtocolNative]::fcntl($outFd, 2, 1) -lt 0) { throw 'cannot mark protocol stdout close-on-exec' }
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
        # Capture the protocol streams while they still point at the host pipes.
        $inStream = [Console]::OpenStandardInput()
        $outStream = [Console]::OpenStandardOutput()
        $script:SvcdProtocolIn = New-Object System.IO.StreamReader($inStream, $utf8)
        $script:SvcdProtocolOut = New-Object System.IO.StreamWriter($outStream, $utf8)

        $oldIn = [SvcdProtocolNative]::GetStdHandle(-10)
        $oldOut = [SvcdProtocolNative]::GetStdHandle(-11)
        $oldErr = [SvcdProtocolNative]::GetStdHandle(-12)
        if ($oldIn -eq [IntPtr]::Zero -or $oldIn -eq [IntPtr](-1) -or
            $oldOut -eq [IntPtr]::Zero -or $oldOut -eq [IntPtr](-1) -or
            $oldErr -eq [IntPtr]::Zero -or $oldErr -eq [IntPtr](-1)) {
            throw 'standard handles are not available for the protocol channel'
        }
        if (-not [SvcdProtocolNative]::SetHandleInformation($oldIn, 1, 0) -or
            -not [SvcdProtocolNative]::SetHandleInformation($oldOut, 1, 0)) {
            throw 'cannot clear inherit flag on the protocol handles'
        }
        $nul = [SvcdProtocolNative]::CreateFileW('NUL', [uint32]2147483648, [uint32]3, [IntPtr]::Zero, 3, 0, [IntPtr]::Zero)
        if ($nul -eq [IntPtr]::Zero -or $nul -eq [IntPtr](-1)) {
            throw 'cannot open NUL for inert stdin'
        }
        if (-not [SvcdProtocolNative]::SetHandleInformation($nul, 1, 1)) {
            throw 'cannot make NUL stdin inheritable'
        }
        $logOut = [IntPtr]::Zero
        if (-not [SvcdProtocolNative]::DuplicateHandle([SvcdProtocolNative]::GetCurrentProcess(), $oldErr,
                [SvcdProtocolNative]::GetCurrentProcess(), [ref]$logOut, 0, $true, 2)) {
            throw 'cannot duplicate stderr for the log stream'
        }
        if (-not [SvcdProtocolNative]::SetStdHandle(-10, $nul) -or
            -not [SvcdProtocolNative]::SetStdHandle(-11, $logOut)) {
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

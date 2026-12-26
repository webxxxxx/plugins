# PowerShell 协议壳接管测试夹具：handler 读 Console.In 应得到 EOF，子进程/自身 stdout 不污染协议。
. "$PSScriptRoot/../SvcdPlugin.ps1"

function Invoke-Capability {
    param($Name, $Arguments)
    switch ($Name) {
        'echo' { return 'hello' }
        'read' {
            $line = [Console]::In.ReadLine()
            if ($null -eq $line) { return 'read:eof' }
            return "read:$line"
        }
        'token' {
            if ([string]::IsNullOrEmpty($env:SVCD_PLUGIN_TOKEN)) { return 'token:absent' }
            return 'token:present'
        }
        'spawn' {
            if ($PSVersionTable.PSEdition -eq 'Core' -and -not $IsWindows) {
                $null = sh -c 'echo child-stdout-noise'
            } else {
                $null = cmd /c 'echo child-stdout-noise'
            }
            [Console]::WriteLine('stray-from-plugin')
            return 'spawned'
        }
        default { return 'unknown capability' }
    }
}

Invoke-SvcdPlugin -Handler ${function:Invoke-Capability} -Capabilities @('echo', 'read', 'token', 'spawn')

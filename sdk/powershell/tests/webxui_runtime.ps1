param([Parameter(Mandatory = $true)][string]$PluginDir)

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot '..\SvcdPlugin.ps1')
. (Join-Path $PSScriptRoot '..\WebXuiAppRuntime.ps1')
$env:SVCD_PLUGIN_DIR = $PluginDir
$script:SvcdPeerToken = 'fixture-token'
$script:SvcdProtocolOut = New-Object System.IO.StringWriter

function Invoke-Builtin {
    param([string]$Name, [string]$Json)
    $outcome = Invoke-WebXuiAppCapability -Name $Name -Arguments ($Json | ConvertFrom-Json)
    if ($null -eq $outcome -or $outcome.Error) {
        throw "$Name failed: $($outcome.Text)"
    }
    return $outcome.Text
}

function Assert-Contains {
    param([string]$Text, [string]$Needle)
    if (-not $Text.Contains($Needle)) { throw "expected $Needle in $Text" }
}

Assert-Contains (Invoke-Builtin 'ping' '{"message":"hi"}') '"message":"hi"'
Assert-Contains (Invoke-Builtin 'state' '{"op":"save","state":{"title":"old","nested":{"count":1},"rows":[]}}') '"persisted":true'
Assert-Contains (Invoke-Builtin 'state' '{"op":"load"}') '"title":"old"'
Assert-Contains (Invoke-Builtin 'state' '{"op":"get","path":"/nested/count"}') '"value":1'
Assert-Contains (Invoke-Builtin 'state' '{"op":"set","path":"/rows/2/name","value":"x"}') '"name":"x"'
Assert-Contains (Invoke-Builtin 'state' '{"op":"patch","patch":{"nested":{"count":3,"extra":true},"title":null}}') '"extra":true'
Assert-Contains (Invoke-Builtin 'state' '{"op":"get","path":"/nested/extra"}') '"value":true'
try {
    Invoke-Builtin 'state' '{"op":"get","path":"bad"}' | Out-Null
    throw 'bad path should fail'
} catch {
    Assert-Contains $_.Exception.Message 'JSON Pointer'
}
Assert-Contains (Invoke-Builtin 'state' '{"op":"delete"}') '"ok":true'
Assert-Contains (Invoke-Builtin 'state' '{"op":"load"}') '"state":null'

$script:SvcdProtocolOut.GetStringBuilder().Clear() | Out-Null
Assert-Contains (Invoke-Builtin 'bootstrap' '{"database":"webxui/apps/demo.db","migrations":[{"version":1,"name":"create","sql":"CREATE TABLE t (id TEXT);"}]}') '"queued":true'
$frame = $script:SvcdProtocolOut.ToString().Trim()
Assert-Contains $frame '"method":"svcd.call"'
Assert-Contains $frame '"service":"turso"'
Assert-Contains $frame '"capability":"migrate"'
Assert-Contains $frame '"token":"fixture-token"'
Write-Host 'PowerShell webxui runtime ok'

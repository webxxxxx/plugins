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

function Assert-NotContains {
    param([string]$Text, [string]$Needle)
    if ($Text.Contains($Needle)) { throw "unexpected $Needle in $Text" }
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
Assert-Contains (Invoke-Builtin 'state' '{"op":"patch","patch":{"gone":null,"keep":1,"nested":{"drop":null,"kept":2}}}') '"keep":1'
Assert-Contains (Invoke-Builtin 'state' '{"op":"load"}') '"kept":2'
Assert-NotContains (Invoke-Builtin 'state' '{"op":"load"}') '"gone"'
Assert-NotContains (Invoke-Builtin 'state' '{"op":"load"}') '"drop"'
Assert-Contains (Invoke-Builtin 'state' '{"op":"save","state":"not-object"}') '"persisted":true'
Assert-Contains (Invoke-Builtin 'state' '{"op":"patch","patch":{"a":null,"b":1,"z":{"n":null,"v":2}}}') '"b":1'
Assert-Contains (Invoke-Builtin 'state' '{"op":"load"}') '"v":2'
Assert-NotContains (Invoke-Builtin 'state' '{"op":"load"}') '"a":null'
Assert-NotContains (Invoke-Builtin 'state' '{"op":"load"}') '"n":null'
Assert-Contains (Invoke-Builtin 'state' '{"op":"patch","patch":"replacement"}') '"state":"replacement"'

$script:SvcdProtocolOut.GetStringBuilder().Clear() | Out-Null
Assert-Contains (Invoke-Builtin 'bootstrap' '{"database":"webxui/apps/demo.db","migrations":[{"version":1,"name":"create","sql":"CREATE TABLE t (id TEXT);"}]}') '"queued":true'
$frame = $script:SvcdProtocolOut.ToString().Trim()
Assert-Contains $frame '"method":"svcd.call"'
Assert-Contains $frame '"service":"turso"'
Assert-Contains $frame '"capability":"migrate"'
Assert-Contains $frame '"token":"fixture-token"'
Write-Host 'PowerShell webxui runtime ok'

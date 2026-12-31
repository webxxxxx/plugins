# WebXUI 标准应用后端（PowerShell）。
# ping / state / bootstrap 由 SDK 的 WebXuiAppRuntime.ps1 提供。
. (Join-Path $PSScriptRoot '../lib/SvcdPlugin.ps1')
. (Join-Path $PSScriptRoot '../lib/WebXuiAppRuntime.ps1')

$Capabilities = @('ping', 'state', 'bootstrap')

function Invoke-SvcdCapability {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        $Arguments
    )
    $builtin = Invoke-WebXuiAppCapability -Name $Name -Arguments $Arguments
    if ($null -ne $builtin) { return $builtin }
    return @{ Text = "unknown tool: $Name"; Error = $true }
}

Write-SvcdLog 'info' 'starting'
Invoke-SvcdPlugin -Handler ${function:Invoke-SvcdCapability} -Capabilities $Capabilities

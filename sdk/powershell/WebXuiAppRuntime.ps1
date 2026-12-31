# WebXuiAppRuntime.ps1 - WebXUI 标准应用后端 SDK 运行时（ping / state / bootstrap）。
#
# 在 SvcdPlugin.ps1 之后 dot-source。状态文件在 <plugin_dir>/data/state/state.json，
# 语义与 Rust webxui-app-runtime 一致；bootstrap 在 postInstall hook 中向宿主
# 排队 svcd.call("turso", "migrate") 后立即返回，由宿主恢复调度后执行。

function Get-WebXuiDataDir {
    $context = Get-SvcdContext
    if ($context -and $context.DataDir) { return [string]$context.DataDir }
    if ($env:SVCD_PLUGIN_DIR) { return (Join-Path $env:SVCD_PLUGIN_DIR 'data') }
    return $null
}

function Get-WebXuiArgument {
    param($Object, [Parameter(Mandatory = $true)][string]$Name)
    if ($null -eq $Object) { return $null }
    $property = $Object.PSObject.Properties[$Name]
    if ($null -eq $property) { return $null }
    return ,$property.Value
}

function Test-WebXuiArgument {
    param($Object, [Parameter(Mandatory = $true)][string]$Name)
    if ($null -eq $Object) { return $false }
    return ($null -ne $Object.PSObject.Properties[$Name])
}

function New-WebXuiTextOutcome {
    param($Body)
    $text = ConvertTo-Json -InputObject $Body -Depth 100 -Compress
    return @{ Text = $text; Error = $false }
}

function New-WebXuiErrorOutcome {
    param([Parameter(Mandatory = $true)][string]$Message)
    return @{ Text = $Message; Error = $true }
}

function Get-WebXuiPointerTokens {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (-not $Path.StartsWith('/')) {
        throw 'path 必须是以 / 开头的 JSON Pointer'
    }
    $parts = $Path.Substring(1).Split('/')
    $tokens = @()
    foreach ($part in $parts) {
        $tokens += $part.Replace('~1', '/').Replace('~0', '~')
    }
    return ,$tokens
}

function Test-WebXuiIndexToken {
    param([string]$Token)
    return ($Token -match '^[0-9]+$')
}

function ConvertTo-WebXuiArrayList {
    param($Items)
    $list = New-Object System.Collections.ArrayList
    if ($null -ne $Items) {
        foreach ($item in $Items) { [void]$list.Add($item) }
    }
    return ,$list
}

function Test-WebXuiObjectLike {
    param($Value)
    return ($Value -is [System.Management.Automation.PSCustomObject]) -or ($Value -is [System.Collections.IDictionary])
}

function Get-WebXuiPointerValue {
    param($State, [string[]]$Tokens)
    $current = $State
    foreach ($token in $Tokens) {
        if ($null -eq $current) { return $null }
        if ($current -is [System.Collections.IList]) {
            if (-not (Test-WebXuiIndexToken $token)) { return $null }
            $index = [int]$token
            if ($index -lt 0 -or $index -ge $current.Count) { return $null }
            $current = $current[$index]
        } elseif ($current -is [System.Collections.IDictionary]) {
            if (-not $current.Contains($token)) { return $null }
            $current = $current[$token]
        } elseif ($current -is [System.Management.Automation.PSCustomObject]) {
            $property = $current.PSObject.Properties[$token]
            if ($null -eq $property) { return $null }
            $current = $property.Value
        } else {
            return $null
        }
    }
    return ,$current
}

function Set-WebXuiPointerValue {
    param($Current, [string[]]$Tokens, [int]$Index, $Value)
    $token = $Tokens[$Index]
    $last = ($Index -eq ($Tokens.Count - 1))

    if ($Current -is [System.Collections.IList]) {
        if ($Current -isnot [System.Collections.ArrayList]) {
            $Current = ConvertTo-WebXuiArrayList $Current
        }
        if (-not (Test-WebXuiIndexToken $token)) { throw "数组下标非法：$token" }
        $slot = [int]$token
        while ($Current.Count -le $slot) { [void]$Current.Add($null) }
        if ($last) {
            $Current[$slot] = $Value
            return ,$Current
        }
        $nextIsIndex = ($Index + 1 -lt $Tokens.Count) -and (Test-WebXuiIndexToken $Tokens[$Index + 1])
        $child = $Current[$slot]
        if ($null -eq $child -or (($child -isnot [System.Collections.IList]) -and -not (Test-WebXuiObjectLike $child))) {
            $child = if ($nextIsIndex) { ,@() } else { [pscustomobject]@{} }
        }
        $Current[$slot] = Set-WebXuiPointerValue -Current $child -Tokens $Tokens -Index ($Index + 1) -Value $Value
        return ,$Current
    }

    if ($null -eq $Current -or -not (Test-WebXuiObjectLike $Current)) {
        $Current = [pscustomobject]@{}
    }
    if ($last) {
        if ($Current -is [System.Collections.IDictionary]) {
            $Current[$token] = $Value
        } else {
            $Current | Add-Member -NotePropertyName $token -NotePropertyValue $Value -Force
        }
        return $Current
    }

    $nextIsIndex = Test-WebXuiIndexToken $Tokens[$Index + 1]
    $child = $null
    if ($Current -is [System.Collections.IDictionary]) {
        if ($Current.Contains($token)) { $child = $Current[$token] }
    } else {
        $property = $Current.PSObject.Properties[$token]
        if ($null -ne $property) { $child = $property.Value }
    }
    if ($null -eq $child -or (($child -isnot [System.Collections.IList]) -and -not (Test-WebXuiObjectLike $child))) {
        $child = if ($nextIsIndex) { ,@() } else { [pscustomobject]@{} }
    }
    $child = Set-WebXuiPointerValue -Current $child -Tokens $Tokens -Index ($Index + 1) -Value $Value
    if ($Current -is [System.Collections.IDictionary]) {
        $Current[$token] = $child
    } else {
        $Current | Add-Member -NotePropertyName $token -NotePropertyValue $child -Force
    }
    return $Current
}

function Copy-WebXuiJsonValue {
    param($Value)
    if ($null -eq $Value) { return $null }
    $text = ConvertTo-Json -InputObject $Value -Depth 100 -Compress
    $converted = ($text | ConvertFrom-Json)
    return ,$converted
}

function Merge-WebXuiPatch {
    param($Base, $Patch)
    if (-not (Test-WebXuiObjectLike $Patch)) {
        return Copy-WebXuiJsonValue $Patch
    }
    if (-not (Test-WebXuiObjectLike $Base)) {
        return Copy-WebXuiJsonValue $Patch
    }
    if ($Patch -is [System.Collections.IDictionary]) {
        $pairs = @()
        foreach ($key in $Patch.Keys) { $pairs += @{ Name = [string]$key; Value = $Patch[$key] } }
    } else {
        $pairs = @()
        foreach ($property in $Patch.PSObject.Properties) { $pairs += @{ Name = $property.Name; Value = $property.Value } }
    }
    foreach ($pair in $pairs) {
        $name = $pair.Name
        $value = $pair.Value
        if ($null -eq $value) {
            if ($Base -is [System.Collections.IDictionary]) {
                $Base.Remove($name)
            } else {
                $Base.PSObject.Properties.Remove($name)
            }
            continue
        }
        $child = $null
        if ($Base -is [System.Collections.IDictionary]) {
            if ($Base.Contains($name)) { $child = $Base[$name] }
        } else {
            $property = $Base.PSObject.Properties[$name]
            if ($null -ne $property) { $child = $property.Value }
        }
        if (Test-WebXuiObjectLike $value) {
            $next = Merge-WebXuiPatch -Base $child -Patch $value
            if ($Base -is [System.Collections.IDictionary]) {
                $Base[$name] = $next
            } else {
                $Base | Add-Member -NotePropertyName $name -NotePropertyValue $next -Force
            }
        } else {
            $next = Copy-WebXuiJsonValue $value
            if ($Base -is [System.Collections.IDictionary]) {
                $Base[$name] = $next
            } else {
                $Base | Add-Member -NotePropertyName $name -NotePropertyValue $next -Force
            }
        }
    }
    return $Base
}

function Read-WebXuiState {
    param([Parameter(Mandatory = $true)][string]$Path)
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return $null }
    try {
        $text = Get-Content -LiteralPath $Path -Raw -Encoding UTF8
        if ([string]::IsNullOrWhiteSpace($text)) { return $null }
        $state = ($text | ConvertFrom-Json)
        return ,$state
    } catch {
        return $null
    }
}

function Write-WebXuiState {
    param([Parameter(Mandatory = $true)][string]$Path, $State)
    $temp = "$Path.tmp-$PID"
    try {
        $parent = Split-Path -Parent $Path
        if ($parent) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }
        if ($null -eq $State) {
            $text = 'null'
        } else {
            $text = ConvertTo-Json -InputObject $State -Depth 100
        }
        [System.IO.File]::WriteAllText($temp, $text, (New-Object System.Text.UTF8Encoding($false)))
        if (Test-Path -LiteralPath $Path) { Remove-Item -LiteralPath $Path -Force }
        Move-Item -LiteralPath $temp -Destination $Path -Force
        return $true
    } catch {
        try { Remove-Item -LiteralPath $temp -Force -ErrorAction SilentlyContinue } catch {}
        return $false
    }
}

function Invoke-WebXuiStateCall {
    param($Arguments)
    $dataDir = Get-WebXuiDataDir
    if ([string]::IsNullOrEmpty($dataDir)) {
        return New-WebXuiErrorOutcome 'state 需要插件 data 目录'
    }
    $path = Join-Path (Join-Path $dataDir 'state') 'state.json'
    $op = [string](Get-WebXuiArgument $Arguments 'op')
    switch ($op) {
        'load' {
            $state = Read-WebXuiState $path
            return New-WebXuiTextOutcome ([ordered]@{ ok = $true; state = $state })
        }
        'save' {
            if (-not (Test-WebXuiArgument $Arguments 'state')) {
                return New-WebXuiErrorOutcome 'state 的 save 需要 state'
            }
            $state = Get-WebXuiArgument $Arguments 'state'
            $persisted = Write-WebXuiState -Path $path -State $state
            return New-WebXuiTextOutcome ([ordered]@{ ok = $true; persisted = $persisted; state = $state })
        }
        'delete' {
            Remove-Item -LiteralPath $path -Force -ErrorAction SilentlyContinue
            return New-WebXuiTextOutcome ([ordered]@{ ok = $true })
        }
        'get' {
            if (-not (Test-WebXuiArgument $Arguments 'path')) {
                return New-WebXuiErrorOutcome 'state 的 get 需要 path'
            }
            try {
                $tokens = Get-WebXuiPointerTokens ([string](Get-WebXuiArgument $Arguments 'path'))
            } catch {
                return New-WebXuiErrorOutcome $_.Exception.Message
            }
            $state = Read-WebXuiState $path
            $value = Get-WebXuiPointerValue -State $state -Tokens $tokens
            return New-WebXuiTextOutcome ([ordered]@{ ok = $true; value = $value })
        }
        'set' {
            if (-not (Test-WebXuiArgument $Arguments 'path')) {
                return New-WebXuiErrorOutcome 'state 的 set 需要 path'
            }
            if (-not (Test-WebXuiArgument $Arguments 'value')) {
                return New-WebXuiErrorOutcome 'state 的 set 需要 value'
            }
            try {
                $tokens = Get-WebXuiPointerTokens ([string](Get-WebXuiArgument $Arguments 'path'))
                $state = Read-WebXuiState $path
                $state = Set-WebXuiPointerValue -Current $state -Tokens $tokens -Index 0 -Value (Get-WebXuiArgument $Arguments 'value')
            } catch {
                return New-WebXuiErrorOutcome $_.Exception.Message
            }
            $persisted = Write-WebXuiState -Path $path -State $state
            return New-WebXuiTextOutcome ([ordered]@{ ok = $true; persisted = $persisted; state = $state })
        }
        'patch' {
            if (-not (Test-WebXuiArgument $Arguments 'patch')) {
                return New-WebXuiErrorOutcome 'state 的 patch 需要 patch'
            }
            $patch = Get-WebXuiArgument $Arguments 'patch'
            if (-not (Test-WebXuiObjectLike $patch)) {
                return New-WebXuiErrorOutcome 'state 的 patch 必须是对象'
            }
            $state = Read-WebXuiState $path
            $state = Merge-WebXuiPatch -Base $state -Patch $patch
            $persisted = Write-WebXuiState -Path $path -State $state
            return New-WebXuiTextOutcome ([ordered]@{ ok = $true; persisted = $persisted; state = $state })
        }
        default {
            return New-WebXuiErrorOutcome "state 不支持 op：$op"
        }
    }
}

function Invoke-WebXuiBootstrap {
    param($Arguments)
    $database = Get-WebXuiArgument $Arguments 'database'
    $migrations = Get-WebXuiArgument $Arguments 'migrations'
    if ($database -isnot [string] -or [string]::IsNullOrEmpty($database)) {
        return New-WebXuiErrorOutcome 'bootstrap 需要 database'
    }
    if ($null -eq $migrations -or $migrations -isnot [System.Collections.IList]) {
        return New-WebXuiErrorOutcome 'bootstrap 需要 migrations 数组'
    }
    $queued = Send-SvcdPeerCall -Service 'turso' -Capability 'migrate' -Arguments @{
        database   = $database
        migrations = $migrations
    }
    if (-not $queued) {
        return New-WebXuiErrorOutcome 'bootstrap 需要宿主 Peer 票据'
    }
    return @{ Text = '{"queued":true}'; Error = $false }
}

function Invoke-WebXuiAppCapability {
    param(
        [Parameter(Mandatory = $true)][string]$Name,
        $Arguments
    )
    switch ($Name) {
        'ping' {
            $message = 'pong'
            $candidate = Get-WebXuiArgument $Arguments 'message'
            if ($candidate -is [string]) { $message = $candidate }
            return New-WebXuiTextOutcome ([ordered]@{ ok = $true; message = $message })
        }
        'state' {
            return Invoke-WebXuiStateCall $Arguments
        }
        'bootstrap' {
            return Invoke-WebXuiBootstrap $Arguments
        }
        default {
            return $null
        }
    }
}

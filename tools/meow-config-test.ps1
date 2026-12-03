<#
meow 的配置层（Windows 版）：
  <插件目录>\config            我们自己那份（端口/DNS/规则集/监听器），唯一真源，允许占位符
  <插件目录>\data\config.yaml  meow 实际启动用的那份：config 渲染 + 订阅那几块
  <插件目录>\state             我们自己的，只缓存代理类型（off / pc / router）

渲染那一步（config → data\config.yaml，含订阅合并）是真实现：现编 plugins/meow/cfg。

和 tools/meow-config-test.sh 对应：meow.ps1 只能在 PowerShell 里跑，所以只取它的函数定义
（按语法树抽取，不执行脚本最后的 switch），在假布局上调用，再检查配置与状态。

用法：powershell -File tools/meow-config-test.ps1 [-Repo <仓库根>]
#>
param([string]$Repo = (Join-Path $PSScriptRoot '..'))

$ErrorActionPreference = 'Stop'
$Repo = (Resolve-Path $Repo).Path
$Script = Join-Path $Repo 'plugins/meow/platforms/meow.ps1'
$Work = Join-Path ([System.IO.Path]::GetTempPath()) ("meow-config-test-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $Work | Out-Null

function Fail([string]$Message) {
    Write-Error "FAIL: $Message"
    exit 1
}

# Windows PowerShell 5.1 没有 utf8NoBOM 这个编码名，统一自己写。
function Write-Text([string]$Path, [string]$Text) {
    [System.IO.File]::WriteAllText($Path, $Text, (New-Object System.Text.UTF8Encoding($false)))
}

function Read-Text([string]$Path) {
    return [System.IO.File]::ReadAllText($Path)
}

# 只取函数定义，脚本末尾的 switch 不执行（那会去启动 meow）。
# 返回 scriptblock，由调用方在脚本作用域点源进来——在函数里点源只会定义在函数作用域内。
function Get-FunctionBlocks([string]$Path) {
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile($Path, [ref]$null, [ref]$errors)
    if ($errors -and $errors.Count) {
        $errors | ForEach-Object { Write-Error "parse error: $($_.Message)" }
        exit 1
    }
    $blocks = @()
    foreach ($function in $ast.FindAll({ param($node) $node -is [System.Management.Automation.Language.FunctionDefinitionAst] }, $true)) {
        $blocks += [scriptblock]::Create($function.Extent.Text)
    }
    return $blocks
}

function Get-MeowConfig {
    @(
        '# 订阅配置（示例）'
        'mixed-port: 7891'
        'proxies:'
        '  - name: node-1'
        '    type: direct'
        'tun:'
        '  enable: false'
        'dns:'
        '  enable: true'
        '  listen: 127.0.0.1:5353'
        'secret: p@ss word'
        'rules:'
        '  - MATCH,DIRECT'
    ) -join "`n"
}

# 假插件目录，并把脚本里那些路径变量指过去。
function New-Fixture([string]$Name) {
    $plugin = Join-Path $Work $Name
    $payload = Join-Path $plugin '1.3.0/payload'
    New-Item -ItemType Directory -Force -Path (Join-Path $payload 'bin') | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $payload 'yacd') | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $payload 'lib') | Out-Null
    Copy-Item (Join-Path $Repo 'plugins/meow/package/payload/config.yaml') (Join-Path $payload 'config.yaml')
    Copy-Item (Join-Path $Repo 'plugins/meow/package/payload/Country.mmdb') (Join-Path $payload 'Country.mmdb')
    Copy-Item (Join-Path $Repo 'plugins/meow/package/payload/cn_domains.yaml') (Join-Path $payload 'cn_domains.yaml')
    Write-Text (Join-Path $plugin 'config') (Get-MeowConfig)

    $script:PLUGIN_ROOT = $plugin
    $script:ROOT = $payload
    $script:DATA = Join-Path $plugin '.data/meow'
    $script:PIDFILE = Join-Path $DATA 'meow.pid'
    $script:CONFIG = Join-Path $plugin 'config'
    $script:LEGACY_CONFIG = Join-Path $plugin 'meow.yaml'
    $script:STATE = Join-Path $plugin 'state'
    $script:TEMPLATE = Join-Path $payload 'config.yaml'
    $script:MEOW = Join-Path $payload 'bin/meow.exe'
    $script:RUNTIME = Join-Path $DATA 'config.yaml'
    $script:RENDER = $CfgBin
    New-Item -ItemType Directory -Force -Path $DATA | Out-Null
    return $plugin
}

function Expect([string]$Path, [string]$Key, [string]$Value, [string]$Label) {
    $actual = Get-ConfigValue $Path $Key
    if ($actual -ne $Value) { Fail "$Label`: $Key 期望 '$Value'，实际 '$actual'" }
}

# 渲染是 Rust 那份（plugins/meow/cfg，零依赖）：这里现编一个给假布局用。
# 合并语义（订阅那几块、占位符、幂等）由它自己的 cargo test 盯着，这里只看接没接上。
$CfgBin = Join-Path $Repo 'plugins/meow/cfg/target/release/meow-cfg.exe'
& cargo build --quiet --release --manifest-path (Join-Path $Repo 'plugins/meow/cfg/Cargo.toml')
if ($LASTEXITCODE -ne 0) { Fail 'meow-cfg 编译失败' }
if (-not (Test-Path -LiteralPath $CfgBin)) { Fail "找不到编出来的 meow-cfg（$CfgBin）" }

foreach ($block in (Get-FunctionBlocks $Script)) { . $block }

# ---- 原生命令的 stderr 是日志，不是 terminating error ----
# Windows PowerShell 5.1 在 $ErrorActionPreference='Stop' 下会把 `2>&1` 收到的
# stderr 变成异常：meow-cfg 渲染成功时写一行日志，切形态的服务就会直接退出
# （宿主显示 “service exited”）。Invoke-NativeCapture 必须吸收它。
try {
    $native = Invoke-NativeCapture $env:ComSpec @('/d', '/c', 'echo native-stderr 1>&2')
    if ($native.Code -ne 0) { Fail 'native-stderr: 退出码不是 0' }
} catch {
    Fail "native-stderr: stderr 逃逸成了异常：$($_.Exception.Message)"
}

# ---- TUN 就绪判断：meow-rs 的 auto-route 装的是 fake-ip 网段路由，不是 0/1 ----
$script:CONFIG = Join-Path $Work 'fake-route.yaml'
Write-Text $CONFIG (@('dns:', '  fake-ip-range: 198.18.0.1/16') -join "`n")
if ((Get-FakeIpPrefix) -ne '198.18.0.0/16') {
    Fail "fake-ip-prefix: 198.18.0.1/16 没有正规化成 198.18.0.0/16（实际 '$(Get-FakeIpPrefix)'）"
}
Write-Text $CONFIG (@('dns:', '  fake-ip-range: 10.99.0.7/24') -join "`n")
if ((Get-FakeIpPrefix) -ne '10.99.0.0/24') {
    Fail "fake-ip-prefix: 10.99.0.7/24 没有正规化成 10.99.0.0/24"
}

# TUN 就绪要认 fake-ip 网段，不是只看进程。用假 Get-TunAdapter / Get-NetRoute 模拟真实
# 路由表：现在只问 meow-tun 网卡自己的路由，不再全表扫一遍再过滤。
function Get-TunAdapter { return @([pscustomobject]@{ Name = 'meow-tun' }) }
function Get-NetRoute {
    param([string]$InterfaceAlias, [string]$AddressFamily)
    if ($InterfaceAlias -ne 'meow-tun') { return @() }
    return @([pscustomobject]@{
        DestinationPrefix = '198.18.0.0/16'
        InterfaceAlias    = 'meow-tun'
    })
}
Write-Text $CONFIG (@('dns:', '  fake-ip-range: 198.18.0.1/16') -join "`n")
if (-not (Test-TunReady)) { Fail 'tun-ready: 198.18.0.0/16 路由没被认成 TUN 就绪' }
Write-Text $CONFIG (@('dns:', '  fake-ip-range: 10.99.0.7/24') -join "`n")
if (Test-TunReady) { Fail 'tun-ready: 非 fake-ip 路由不该被认成 TUN 就绪' }
Remove-Item Function:\Get-NetRoute -ErrorAction SilentlyContinue
Remove-Item Function:\Get-TunAdapter -ErrorAction SilentlyContinue

# ---- 缺省 off：刚装好不接管流量，tun 关掉、tproxy 不开 ----
# 缺省要是 pc（tun），没有订阅、没有可用出口时整机流量会被导进一个转不出去的内核，
# 表现就是断网。
$plugin = New-Fixture 'default'
Prepare-Config
Apply-Settings (Get-Mode) | Out-Null
if ((Get-Mode) -ne 'off') { Fail 'default: state 缺省不是 off' }
if ((Read-Text $STATE) -notmatch '(?m)^proxy-mode: off') { Fail 'default: state 里没写下 off' }
if ((Get-BlockScalar $CONFIG 'tun' 'enable') -ne 'false') { Fail 'default: tun 没关掉' }
if ((Get-BlockScalar $CONFIG 'dns' 'enhanced-mode') -eq 'fake-ip') { Fail 'default: 缺省不该开 fake-ip' }
Expect $CONFIG 'mixed-port' '7891' 'default'
Expect $CONFIG 'tproxy-port' '' 'default'
if ((Read-Text $CONFIG) -notmatch 'node-1') { Fail 'default: 订阅内容被弄丢了' }
if ((Read-Text $CONFIG) -match 'proxy-mode:') { Fail 'default: state 的键写进了配置' }

# ---- pc（页面上的 tun）：tun + fake-ip，用户写的 mixed-port 不动，代理类型落进 state ----
$plugin = New-Fixture 'pc'
Prepare-Config
Set-ModeCache 'pc'
Apply-Settings (Get-Mode) | Out-Null
if ((Get-BlockScalar $CONFIG 'tun' 'enable') -ne 'true') { Fail 'pc: tun.enable 没打开' }
if ((Get-BlockScalar $CONFIG 'dns' 'enhanced-mode') -ne 'fake-ip') { Fail 'pc: dns.enhanced-mode 不是 fake-ip' }
Expect $CONFIG 'mixed-port' '7891' 'pc'
Expect $CONFIG 'tproxy-port' '' 'pc'
if ((Read-Text $CONFIG) -notmatch 'node-1') { Fail 'pc: 订阅内容被弄丢了' }
if ((Get-Mode) -ne 'pc') { Fail 'pc: state 里没有 proxy-mode' }
if ((Read-Text $CONFIG) -match 'proxy-mode:') { Fail 'pc: state 的键写进了配置' }

# ---- 用户改 mixed-port，跟着走；重复跑幂等 ----
Write-Text $CONFIG ((Read-Text $CONFIG) -replace '(?m)^mixed-port: 7891', 'mixed-port: 1080')
Apply-Settings (Get-Mode) | Out-Null
Expect $CONFIG 'mixed-port' '1080' 'pc 改端口'
$before = Read-Text $CONFIG
Apply-Settings (Get-Mode) | Out-Null
if ((Read-Text $CONFIG) -ne $before) { Fail 'pc: 第二次跑改了文件' }

# ---- off：不启动 tun、也不开 tproxy，只剩 mixed-port ----
if (-not (Apply-Settings 'off')) { Fail 'off: Apply-Settings 失败' }
if ((Get-BlockScalar $CONFIG 'tun' 'enable') -ne 'false') { Fail 'off: tun 没关掉' }
Expect $CONFIG 'mixed-port' '1080' 'off'
Expect $CONFIG 'tproxy-port' '' 'off'
if ((Read-Text $CONFIG) -notmatch 'node-1') { Fail 'off: 订阅被弄丢了' }
if (Apply-Settings 'router') { Fail 'off: Windows 上 router 应该被拒' }

# ---- meow 序列化出来的 "tun: null" 和我们补的真块：同一个键两份，meow 直接拒 ----
# 订阅一更新，meow 就把 config 重写一遍，没设过的段写成 "tun: null"；老版本又在末尾补过
# 一份 "tun:"。两份凑到一起就是 duplicate entry with key "tun"，插件再也起不来。启动时
# 要丢掉 null 那份、只留真块，而且真块里的内容一个字不能动。
$plugin = New-Fixture 'duplicate-null'
Write-Text $CONFIG (@(
    'mixed-port: 7891'
    'proxies:'
    '  - name: node-1'
    '    type: direct'
    'tun: null'
    'rules:'
    '  - MATCH,DIRECT'
    ''
    'tun:'
    '  enable: false'
    '  stack: gvisor'
) -join "`n")
Prepare-Config
Apply-Settings 'pc' | Out-Null
$text = Read-Text $CONFIG
$tuns = ([regex]::Matches($text, '(?m)^tun:')).Count
if ($tuns -ne 1) { Fail "duplicate-null: tun 还有 $tuns 份" }
if ((Get-BlockScalar $CONFIG 'tun' 'enable') -ne 'true') { Fail 'duplicate-null: tun.enable 没打开' }
if ((Get-BlockScalar $CONFIG 'tun' 'stack') -ne 'gvisor') { Fail 'duplicate-null: 真块里的 stack 被删了' }
if ($text -notmatch 'node-1') { Fail 'duplicate-null: 订阅内容被弄丢了' }
if ($text -notmatch 'MATCH,DIRECT') { Fail 'duplicate-null: 规则被弄丢了' }
$once = Read-Text $CONFIG
Prepare-Config
Apply-Settings 'pc' | Out-Null
if ((Read-Text $CONFIG) -ne $once) { Fail 'duplicate-null: 第二次跑改了文件' }

# ---- 只有 "tun: null"（还没补过块）：换成真块头再写键，不能写成两份 ----
$plugin = New-Fixture 'null-only'
Write-Text $CONFIG (@('mixed-port: 7891', 'tun: null') -join "`n")
Prepare-Config
Apply-Settings 'off' | Out-Null
if (([regex]::Matches((Read-Text $CONFIG), '(?m)^tun:')).Count -ne 1) { Fail 'null-only: tun 写成了两份' }
if ((Get-BlockScalar $CONFIG 'tun' 'enable') -ne 'false') { Fail 'null-only: enable 没写进去' }
if ((Read-Text $CONFIG) -match 'tun: null') { Fail 'null-only: null 还留着' }


# ---- 页面上的代理类型：off / tun / tproxy ↔ off / pc / router ----
$plugin = New-Fixture 'modes'
if ((Get-ModeFromLabel 'tun') -ne 'pc') { Fail 'modes: tun 没映射成 pc' }
if ((Get-ModeFromLabel 'tproxy') -ne 'router') { Fail 'modes: tproxy 没映射成 router' }
if ((Get-ModeFromLabel 'off') -ne 'off') { Fail 'modes: off 没映射成 off' }
if ((Get-ModeFromLabel 'turbo') -ne '') { Fail 'modes: 非法标签应该返回空' }
if ((Get-ModeLabel 'pc') -ne 'tun') { Fail 'modes: pc 没映射回 tun' }

Set-ModeCache 'off'
if ((Get-Mode) -ne 'off') { Fail 'modes: Set-ModeCache 没写进 state' }
$twice = Read-Text $STATE
Set-ModeCache 'off'
if ((Read-Text $STATE) -ne $twice) { Fail 'modes: Set-ModeCache 不幂等' }
if ((Read-Text $STATE) -notmatch '# meow 插件的状态') { Fail 'modes: state 没有说明文字' }
if ((Read-Text $CONFIG) -match 'proxy-mode:') { Fail 'modes: 代理类型写进了 meow 的配置' }

# ---- 能力：读状态（带 secret 给面板用）、拒绝不支持的标签 ----
$json = Get-ModeJson
if ($json -notmatch '"mode":"off"') { Fail "capabilities: Get-ModeJson 没报出代理类型（$json）" }
if ($json -notmatch '"running":false') { Fail "capabilities: running 不对（$json）" }
if ($json -notmatch '"allowed":\["off","tun"\]') { Fail "capabilities: allowed 不对（$json）" }
if ($json -notmatch '"secret":"p@ss word"') { Fail "capabilities: secret 没带给面板（$json）" }

$read = Invoke-Capability 'mode' @{}
if ($read -notmatch '"mode":"off"') { Fail "capabilities: mode 能力读状态不对（$read）" }
$refused = Invoke-Capability 'mode' @{ mode = 'tproxy' }
if (-not ($refused -is [hashtable] -and $refused.Error)) { Fail 'capabilities: Windows 上 tproxy 应该被拒' }
if ((Get-Mode) -ne 'off') { Fail 'capabilities: 被拒的 tproxy 改了 state' }
$bad = Invoke-Capability 'mode' @{ mode = 'turbo' }
if (-not ($bad -is [hashtable] -and $bad.Error)) { Fail 'capabilities: 非法标签应该被拒' }

Write-Output 'meow proxy mode capability (windows): ok'

# ---- 包里带的 Country.mmdb：第一次落地到数据目录，之后不覆盖 ----
$plugin = New-Fixture 'geodata'
Seed-DataFiles
$target = Join-Path $DATA 'Country.mmdb'
if (-not (Test-Path -LiteralPath $target)) { Fail 'geodata: 数据目录里没有 Country.mmdb' }
if ((Get-Item -LiteralPath $target).Length -ne (Get-Item -LiteralPath (Join-Path $ROOT 'Country.mmdb')).Length) { Fail 'geodata: 落下去的不是包里那份' }
Write-Text $target 'updated-by-meow'
Seed-DataFiles
if ((Read-Text $target) -ne 'updated-by-meow') { Fail 'geodata: 覆盖了已有的库' }

foreach ($name in @('GeoLite2-ASN.mmdb', 'geosite.dat')) {
    $placeholder = Join-Path $DATA $name
    if (-not (Test-Path -LiteralPath $placeholder)) { Fail "geodata: 没有 $name 的空占位" }
    if ((Get-Item -LiteralPath $placeholder).Length -ne 0) { Fail "geodata: $name 的占位不是空的" }
}

# ---- 放在 config 旁边（<插件目录>\<名字>）的库也算数：搬进数据目录 ----
$plugin = New-Fixture 'geodata-beside'
Write-Text (Join-Path $plugin 'geosite.dat') "real-geosite`n"
Write-Text (Join-Path $plugin 'GeoLite2-ASN.mmdb') "real-asn`n"
Seed-DataFiles
if ((Read-Text (Join-Path $DATA 'geosite.dat')) -notmatch 'real-geosite') { Fail 'geodata: config 旁边的 geosite.dat 没搬进数据目录' }
if ((Read-Text (Join-Path $DATA 'GeoLite2-ASN.mmdb')) -notmatch 'real-asn') { Fail 'geodata: config 旁边的 GeoLite2-ASN.mmdb 没搬进数据目录' }

# ---- @DATA@ / %DATA% 占位符：渲染进 data\config.yaml 时才换成真路径 ----
# 我们自己的 config 里留着占位符是正常状态；meow 读的是运行时那份，里面必须是真路径，
# 否则 GeoIP 库按字面路径打不开。
$plugin = New-Fixture 'data-placeholder'
Write-Text $CONFIG (@(
    'mixed-port: 7890'
    'geodata:'
    "  mmdb-path: '@DATA@/Country.mmdb'"
    "  geosite-path: '%DATA%/geosite.dat'"
    'rules:'
    '  - GEOIP,lan,DIRECT,no-resolve'
) -join "`n")
Prepare-Config
if (-not (Render-Runtime)) { Fail '@DATA@: 渲染失败' }
if ((Read-Text $RUNTIME) -match '@DATA@|%DATA%') { Fail '@DATA@: 运行时配置里还剩占位符' }
$data = (Get-DataPath)
if ((Read-Text $RUNTIME) -notmatch [regex]::Escape("mmdb-path: '${data}/Country.mmdb'")) {
    Fail "@DATA@: mmdb-path 没换成数据目录（$((Read-Text $RUNTIME) -split "`n" | Where-Object { $_ -match 'mmdb-path' })）"
}
if ((Read-Text $RUNTIME) -notmatch [regex]::Escape("geosite-path: '${data}/geosite.dat'")) {
    Fail '%DATA%: geosite-path 没换成数据目录'
}
if ((Read-Text $CONFIG) -notmatch '@DATA@') { Fail '@DATA@: 我们自己的 config 不该被换掉' }
$once = Read-Text $RUNTIME
if (-not (Render-Runtime)) { Fail '@DATA@: 第二次渲染失败' }
if ((Read-Text $RUNTIME) -ne $once) { Fail '@DATA@: 第二次渲染改了文件' }

# ---- 订阅那几块：加订阅时 meow 重写运行时配置，我们自己的 config 一个字不动 ----
$plugin = New-Fixture 'runtime-merge'
Write-Text $RUNTIME (@(
    'mixed-port: 7891'
    'proxies:'
    '- name: node-sub'
    '  type: ss'
    '  server: 1.2.3.4'
    'proxy-groups:'
    '- name: PROXY'
    '  type: select'
    '  proxies:'
    '  - node-sub'
    'rules:'
    '- MATCH,PROXY'
    'subscriptions:'
    '- name: s1'
    '  url: https://example.com/sub'
) -join "`n")
Prepare-Config
if (-not (Render-Runtime)) { Fail 'runtime: 渲染失败' }
$runtimeText = Read-Text $RUNTIME
if ($runtimeText -notmatch 'node-sub') { Fail 'runtime: 订阅的 proxies 没合进来' }
if ($runtimeText -notmatch 'name: PROXY') { Fail 'runtime: 订阅的 proxy-groups 没合进来' }
if ($runtimeText -notmatch '- MATCH,PROXY') { Fail 'runtime: 订阅的 rules 没合进来' }
if ($runtimeText -notmatch 'https://example.com/sub') {
    Fail 'runtime: 订阅列表没搬（重启之后页面里就看不到订阅了）'
}
foreach ($key in 'proxies', 'proxy-groups', 'rules', 'subscriptions') {
    $count = ([regex]::Matches($runtimeText, "(?m)^${key}:")).Count
    if ($count -ne 1) { Fail "runtime: $key 出现了 $count 份" }
}
if ((Read-Text $CONFIG) -match 'node-sub') { Fail 'runtime: 订阅内容被写进了我们自己的 config' }
$once = Read-Text $RUNTIME
if (-not (Render-Runtime)) { Fail 'runtime: 第二次渲染失败' }
if ((Read-Text $RUNTIME) -ne $once) { Fail 'runtime: 第二次渲染改了文件' }

# ---- pre-rules：我们自己的规则排在订阅那几千条前面，而且只写一条 ----
$plugin = New-Fixture 'pre-rules'
Write-Text $CONFIG (@(
    'mixed-port: 7890'
    'pre-rules:'
    '- SUB-RULE,cn-direct'
    'sub-rules:'
    '  cn-direct:'
    '  - DOMAIN-SUFFIX,webx.xin,DIRECT'
) -join "`n")
Write-Text $RUNTIME (@('mixed-port: 7890', 'rules:', '- MATCH,PROXY') -join "`n")
Prepare-Config
if (-not (Render-Runtime)) { Fail 'pre-rules: 渲染失败' }
$got = Read-Text $RUNTIME
if ($got -notmatch '(?m)^rules:\r?\n- SUB-RULE,cn-direct$') {
    Fail "pre-rules: 没排到 rules 的头上（$got）"
}
if ($got -notmatch '- MATCH,PROXY') { Fail 'pre-rules: 订阅的规则被弄丢了' }
if ($got -match '(?m)^pre-rules:') { Fail 'pre-rules: 这个键不能留在运行时配置里（meow 不认识）' }
if ((Read-Text $CONFIG) -notmatch 'SUB-RULE,cn-direct') { Fail 'pre-rules: 我们自己的 config 被改了' }
if (-not (Render-Runtime)) { Fail 'pre-rules: 第二次渲染失败' }
if ((Read-Text $RUNTIME) -ne $got) { Fail 'pre-rules: 渲染了两遍' }

# ---- 能力 import：只取上传配置里的 proxies / proxy-groups / rules ----
# 真正的合并与校验在 meow-cfg（cargo test 盯着），这里看 meow.ps1 有没有接上、前置检查对不对。
$plugin = New-Fixture 'import'
$payload = Join-Path $plugin '1.3.0/payload'
$out = Import-Config @{ yaml = '' }
if ($out.Text -notmatch '"ok":false') { Fail 'import: 空参数居然成功了' }
$out = Import-Config @{ yaml = "proxies:`n- name: x`n  type: direct`n" }
if ($out.Text -notmatch '"ok":false') { Fail 'import: 没有运行时配置时该拒绝' }

# 真 meow 的 -t 用桩替代：只回 0（内容能不能跑由 meow-cfg 的测试和 sh harness 盯）
$meowCmd = Join-Path $payload 'bin/meow.cmd'
Write-Text $meowCmd ("@echo off" + "`r`n" + "exit /b 0" + "`r`n")
$script:MEOW = $meowCmd
Write-Text $RUNTIME "mixed-port: 7890`nsubscriptions:`n- name: mj`n  url: https://example.com/sub`n"
$ownBefore = Read-Text $CONFIG
$out = Import-Config @{ yaml = "mixed-port: 1111`nsecret: x`nproxies:`n- name: old-node`n  type: direct`nrules:`n- MATCH,DIRECT`n" }
if ($out.Text -notmatch '"ok":true') { Fail "import: 导入失败（$($out.Text)）" }
$got = Read-Text $RUNTIME
if ($got -notmatch 'old-node') { Fail 'import: 旧配置的节点没进来' }
if ($got -notmatch 'https://example.com/sub') { Fail 'import: 订阅列表被弄丢了' }
if ($got -match 'secret: x') { Fail 'import: 旧配置里别的键也进来了' }
if ((Read-Text $CONFIG) -ne $ownBefore) { Fail 'import: 我们自己的 config 被改了' }

# 大文件走宿主上传：yaml 是 {"$blob": id, "path": "…"} 这样的对象，按 path 读。
$blobYaml = Join-Path $DATA 'blob-upload.yaml'
Write-Text $blobYaml "proxies:`n- name: blob-node`n  type: direct`n"
$out = Import-Config @{ yaml = @{ path = $blobYaml } }
if ($out.Text -notmatch '"ok":true') { Fail "import: blob 形式失败（$($out.Text)）" }
if ((Read-Text $RUNTIME) -notmatch 'blob-node') { Fail 'import: blob 里的节点没进来' }


# 订阅被删干净（meow 写的是空列表）：不能把 config 里旧的节点搬回来。
$plugin = New-Fixture 'runtime-empty'
Write-Text $CONFIG (@('mixed-port: 7890', 'proxies:', '- name: own-node', '  type: direct', 'rules:', '- MATCH,DIRECT') -join "`n")
Write-Text $RUNTIME (@('mixed-port: 7890', 'proxies: []', 'proxy-groups: []', 'rules: []', 'subscriptions: []') -join "`n")
Prepare-Config
if (-not (Render-Runtime)) { Fail 'runtime-empty: 渲染失败' }
if ((Read-Text $RUNTIME) -match 'own-node') { Fail 'runtime-empty: 订阅删了又把旧节点搬回来了' }
if ((Read-Text $RUNTIME) -notmatch '(?m)^rules: \[\]') { Fail 'runtime-empty: rules 没跟着订阅清空' }

# meow 对「没设过」的段写成 null：不算订阅内容，config 里自己写的那份照用。
$plugin = New-Fixture 'runtime-null'
Write-Text $CONFIG (@('mixed-port: 7890', 'proxies:', '- name: own-node', '  type: direct') -join "`n")
Write-Text $RUNTIME (@('mixed-port: 7890', 'proxies: null', 'rules: null', 'subscriptions: null') -join "`n")
Prepare-Config
if (-not (Render-Runtime)) { Fail 'runtime-null: 渲染失败' }
if ((Read-Text $RUNTIME) -notmatch 'own-node') { Fail 'runtime-null: proxies 是 null 时该用 config 里那份' }

# ---- listeners 里那条 tproxy：网关形态的入口，Windows 上留着没用还占端口 ----
$plugin = New-Fixture 'tproxy-listener'
Write-Text $CONFIG (@(
    'mixed-port: 7891'
    'listeners:'
    '  - name: tproxy'
    '    type: tproxy'
    '    port: 7893'
    '    listen: 0.0.0.0'
    '    firewall: false'
    '  - name: hy2'
    '    type: hysteria2'
    '    port: 8443'
    'rules:'
    '  - MATCH,DIRECT'
) -join "`n")
Prepare-Config
Apply-Settings 'pc' | Out-Null
$text = Read-Text $CONFIG
if ($text -match 'type: tproxy') { Fail 'tproxy-listener: 那条 tproxy 没摘掉' }
if ($text -notmatch 'type: hysteria2') { Fail 'tproxy-listener: 别人的 listener 被删了' }
if ($text -notmatch '- name: hy2') { Fail 'tproxy-listener: 别人的 listener 名字被动了' }

# ---- meow 自己重写过的配置：条目顶格写，那条 tproxy 一样要摘掉 ----
# 在路由器面板上"添加订阅"之后，meow 会把整份配置按结构体重写：注释没了、条目顶格、
# 没设过的键摊成 null。这份配置拷到 Windows 上，那条 tproxy 入口必须在 pc 形态里摘干净，
# 别的条目和后面的顶层键一个字都不能动。
$plugin = New-Fixture 'tproxy-listener-canonical'
Write-Text $CONFIG (@(
    'mixed-port: null'
    'routing-mark: null'
    'listeners:'
    '- name: tproxy-tcp'
    '  type: tproxy'
    '  port: 7893'
    '  listen: 0.0.0.0'
    '  firewall: false'
    '  max-connections: 4096'
    '- name: hy2'
    '  type: hysteria2'
    '  port: 8443'
    'tun: null'
    'max-connections: 4096'
    'rules:'
    '- MATCH,DIRECT'
) -join "`n")
Prepare-Config
Apply-Settings 'pc' | Out-Null
$text = Read-Text $CONFIG
if ($text -match 'type: tproxy') { Fail 'tproxy-listener-canonical: 顶格写的 tproxy 没摘掉' }
if ($text -notmatch 'type: hysteria2') { Fail 'tproxy-listener-canonical: 别人的 listener 被删了' }
if ($text -notmatch 'MATCH,DIRECT') { Fail 'tproxy-listener-canonical: 规则被吃掉了' }
if ($text -notmatch 'max-connections: 4096') { Fail 'tproxy-listener-canonical: 后面的顶层键被吃掉了' }
if ($text -match 'routing-mark') { Fail 'tproxy-listener-canonical: routing-mark 没摘掉（Windows 不需要）' }

# ---- cn_domains 的表是古典写法：behavior 不能是 domain ----
# domain 型把 "DOMAIN-SUFFIX,00cdn.com" 当成一个域名塞进 trie，永远匹配不到，日志还一声
# 不响；1.3.5 之前的模板就是这么写的，启动时就地改过来。别的 provider 一个字不动。
$plugin = New-Fixture 'cn-behavior'
Seed-DataFiles   # 迁移要看数据目录里那份表是不是古典写法
Write-Text $CONFIG (@(
    'mixed-port: 7890'
    'rule-providers:'
    '  cn_domains:'
    '    type: file'
    '    behavior: domain'
    '    path: cn_domains.yaml'
    '  other:'
    '    type: file'
    '    behavior: domain'
    '    path: other.yaml'
    'rules:'
    '  - RULE-SET,cn_domains,DIRECT'
) -join "`n")
Prepare-Config
$text = Read-Text $CONFIG
if ($text -notmatch '(?m)^    behavior: classical') { Fail 'cn-behavior: cn_domains 的 behavior 没改成 classical' }
if (([regex]::Matches($text, 'behavior: domain')).Count -ne 1) { Fail 'cn-behavior: 别人的 behavior 也被改了' }
$template = Read-Text (Join-Path $Repo 'plugins/meow/package/payload/config.yaml')
if ($template -notmatch '(?m)^    behavior: classical') { Fail 'cn-behavior: 模板里的 behavior 不是 classical' }

# ---- 1.3.11/1.3.12 模板里那套 DNS fallback：国内连不上，境外域名卡满 5 秒还返回空答案 ----
# fallback-filter 把默认解析器给的境外答案判成「该走 fallback」，于是每条查询都等超时，
# 最后一条答案都没有（实测 5009 ms、无 Answer；删掉这段是 54 ms、有 Answer）。
$plugin = New-Fixture 'dns-fallback'
Write-Text $CONFIG (@(
    'mixed-port: 7891'
    'dns:'
    '  enable: true'
    '  nameserver:'
    '  - 223.5.5.5'
    '  fallback-filter:'
    '    geoip: true'
    '  fallback:'
    '    - https://dns.google/dns-query'
    '    - https://1.1.1.1/dns-query'
    '    - tls://8.8.8.8:853'
) -join "`n")
Prepare-Config
$text = Read-Text $CONFIG
if ($text -match 'dns\.google') { Fail 'dns-fallback: 模板那套 fallback 还在' }
if ($text -match 'fallback-filter') { Fail 'dns-fallback: fallback-filter 还在' }
if ($text -notmatch '(?m)^  - 223\.5\.5\.5') { Fail 'dns-fallback: nameserver 被删了' }
$once = $text
Prepare-Config
if ((Read-Text $CONFIG) -ne $once) { Fail 'dns-fallback: 第二次跑改了文件' }

# 用户自己配的 fallback（不是模板那三条）一个字不动。
$plugin = New-Fixture 'dns-fallback-own'
Write-Text $CONFIG (@(
    'mixed-port: 7891'
    'dns:'
    '  nameserver:'
    '  - 223.5.5.5'
    '  fallback:'
    '    - https://doh.example/dns-query'
) -join "`n")
Prepare-Config
$own = Read-Text $CONFIG
if ($own -notmatch 'doh\.example') { Fail 'dns-fallback-own: 用户自己的 fallback 被删了' }
if ($own -notmatch '(?m)^  fallback:') { Fail 'dns-fallback-own: fallback 块没了' }


# ---- 迁移：1.2/1.3 的 meow.yaml 搬回 config，旧开关搬进 state ----
$plugin = New-Fixture 'migrate'
Write-Text (Join-Path $plugin 'meow.yaml') (Get-MeowConfig)
Write-Text $CONFIG (@(
    '# meow 插件的设置：meow 不读这个文件，也不会改它。'
    'proxy-mode: off'
    'mixed-port: 7890'
    'tproxy-port: 7893'
    'routing-mark: 9527'
    'lan-interface: br-lan'
    'dns-port: 1053'
) -join "`n")
Prepare-Config
if (Test-Path (Join-Path $plugin 'meow.yaml')) { Fail 'migrate: meow.yaml 没搬走' }
if ((Read-Text $CONFIG) -notmatch 'node-1') { Fail 'migrate: 订阅没搬进 config' }
if ((Get-Mode) -ne 'off') { Fail 'migrate: 旧代理类型没搬进 state' }
if ((Get-ConfigValue $STATE 'lan-interface') -ne 'br-lan') { Fail 'migrate: lan-interface 没搬进 state' }
if ((Read-Text $CONFIG) -match 'proxy-mode:') { Fail 'migrate: 配置里还留着我们的键' }

# ---- 迁移：更老的布局（开关和订阅写在一起）----
$plugin = New-Fixture 'migrate-old'
Write-Text $CONFIG ((Get-MeowConfig) -replace '(?m)^mixed-port: 7891', "mixed-port: 7891`nproxy-mode: off`nlan-interface: br-wan")
Prepare-Config
if ((Read-Text $CONFIG) -match 'proxy-mode:') { Fail 'migrate-old: proxy-mode 还留在 config 里' }
if ((Read-Text $CONFIG) -match 'lan-interface:') { Fail 'migrate-old: lan-interface 还留在 config 里' }
if ((Get-ConfigValue $STATE 'lan-interface') -ne 'br-wan') { Fail 'migrate-old: lan-interface 没搬进 state' }

# ---- DNS：meow 把网卡 DNS 改成 127.0.0.1，强杀后没人恢复，stop 要自己修 ----
# 用两个同名函数把 cmdlet 换掉：既能测保存，也能测恢复，而且不碰本机网络。
$script:POLUTED = $false
$script:DNS_CALLS = New-Object System.Collections.Generic.List[string]

function Get-DnsClientServerAddress {
    [CmdletBinding()] param([string]$AddressFamily)
    $servers = if ($script:POLUTED) { @('127.0.0.1') } else { @('192.168.1.1') }
    [pscustomobject]@{ InterfaceAlias = 'eth0'; AddressFamily = $AddressFamily; ServerAddresses = $servers }
}

function Set-DnsClientServerAddress {
    [CmdletBinding()] param([string]$InterfaceAlias, [switch]$ResetServerAddresses, [string[]]$ServerAddresses)
    if ($ResetServerAddresses) {
        $script:DNS_CALLS.Add("reset:$InterfaceAlias")
    } else {
        $script:DNS_CALLS.Add("set:$InterfaceAlias=$($ServerAddresses -join ',')")
    }
}

function Clear-DnsClientCache { [CmdletBinding()] param() }

$plugin = New-Fixture 'dns'
$script:DNS_BACKUP = Join-Path $DATA 'dns-backup.json'

Save-DnsState
if (-not (Test-Path $script:DNS_BACKUP)) { Fail 'dns: 没保存备份' }
if ((Read-Text $script:DNS_BACKUP) -match '127.0.0.1') { Fail 'dns: 备份里不该有 loopback' }

$script:DNS_CALLS.Clear()
Restore-DnsState
if ($script:DNS_CALLS.Count -ne 0) { Fail 'dns: 没被污染时不该动网卡' }

$script:POLUTED = $true
$script:DNS_CALLS.Clear()
Restore-DnsState
$calls = $script:DNS_CALLS -join ' '
if ($calls -notmatch 'reset:eth0') { Fail "dns: 没把 loopback 重置回 DHCP（$calls）" }
if ($calls -notmatch 'set:eth0=192\.168\.1\.1') { Fail "dns: 没按备份恢复（$calls）" }

Write-Output 'meow dns guard (windows): ok'

# ---- pidfile：宿主强杀之后 pidfile 会留下，pid 被复用时不能当成 meow；收尾不杀进程 ----
# 收尾会先问一句「有没有 meow-tun 网卡」。测试机可能真开着 tun，钉成没有，免得跑一遍
# 测试把用户的路由删了。
function Get-TunAdapter { return @() }
$plugin = New-Fixture 'pidfile'
$self = (Get-Process -Id $PID).Path
$decoy = Start-Process -FilePath $self -ArgumentList '-NoProfile -Command "Start-Sleep -Seconds 60"' -PassThru
Write-Text $PIDFILE ("{0}`n" -f $decoy.Id)
$script:MEOW = Join-Path $ROOT 'bin/meow.exe'
if ((Get-RunningPid) -ne 0) { Fail 'pidfile: 复用 pid 的无关进程被当成 meow 了' }
$script:MEOW = $self
if ((Get-RunningPid) -ne $decoy.Id) { Fail 'pidfile: 路径对上的进程反而认不出来' }
$script:MEOW = Join-Path $ROOT 'bin/meow.exe'
Stop-Cleanup
if (Test-Path -LiteralPath $PIDFILE) { Fail 'pidfile: 收尾之后 pidfile 还在' }
if (-not (Get-Process -Id $decoy.Id -ErrorAction SilentlyContinue)) { Fail 'pidfile: 收尾把无关进程杀了' }
Stop-Process -Id $decoy.Id -Force -ErrorAction SilentlyContinue

Write-Output 'meow pidfile/stop (windows): ok'

# ---- 选中的形态起不来：自动降成 off，别让插件一直起不来 ----
# pc（页面上的 tun）在没提权 / 网卡被占时一起来就退；宿主重启后撞的还是同一堵墙，插件和
# 页面于是永远打不开。这时先把代理类型降成 off 起一个普通的 mixed-port，修好再重选。
# 这一段假定有权限（没权限的拦截在最后单独测）：让 Start-WithFallback 真的去试 pc。
function Test-Elevated { return $true }
$plugin = New-Fixture 'fallback'
Prepare-Config
Set-ModeCache 'pc'
$null = Apply-Settings 'pc'
# 只让 off 起得来：pc 形态一律按「起不来」处理（函数重定义会顶掉前面点源进来的那份）。
function Start-MeowChild {
    if ((Get-Mode) -eq 'pc') { return 0 }
    return 4242
}
if (-not (Start-WithFallback)) { Fail 'fallback: 降成 off 之后应该能起来' }
if ((Get-Mode) -ne 'off') { Fail 'fallback: 没把代理类型降成 off' }
if ((Get-BlockScalar $CONFIG 'tun' 'enable') -ne 'false') { Fail 'fallback: 降成 off 之后 tun 没关掉' }

# 起来了就别动用户选的形态。
$plugin = New-Fixture 'fallback-ok'
Prepare-Config
Set-ModeCache 'pc'
$null = Apply-Settings 'pc'
function Start-MeowChild { return 4242 }
if (-not (Start-WithFallback)) { Fail 'fallback-ok: 起来时不该报失败' }
if ((Get-Mode) -ne 'pc') { Fail 'fallback-ok: 起来了还把代理类型降级了' }

# ---- 启动等待：端口一开就返回，不再固定睡 1.5 秒 ----
# meow 60 ms 就监听了，旧实现 6×250 ms 全在空等；这里钉住「事件驱动」。
$listener = New-Object System.Net.Sockets.TcpListener ([System.Net.IPAddress]::Loopback), 0
$listener.Start()
$openPort = ([System.Net.IPEndPoint]$listener.LocalEndpoint).Port
if (-not (Test-PortOpen $openPort 500)) { Fail "wait-ready: 监听中的 :$openPort 没认出来" }

$clock = [System.Diagnostics.Stopwatch]::StartNew()
if (-not (Wait-MeowReady (Get-Process -Id $PID) 'off' $openPort)) { Fail 'wait-ready: 端口开着还说没起来' }
if ($clock.ElapsedMilliseconds -gt 800) { Fail "wait-ready: 端口已开还等了 $($clock.ElapsedMilliseconds) ms" }

$listener.Stop()
if (Test-PortOpen $openPort 200) { Fail 'wait-ready: 端口关掉了还当成开着' }

# 进程没了：立刻失败，不等满超时。
$dead = Start-Process -FilePath (Get-Process -Id $PID).Path -ArgumentList '-NoProfile -Command "exit 0"' -PassThru
$dead.WaitForExit()
$clock.Restart()
if (Wait-MeowReady $dead 'off' $openPort) { Fail 'wait-ready: 进程没了还报起来' }
if ($clock.ElapsedMilliseconds -gt 800) { Fail "wait-ready: 进程没了还磨了 $($clock.ElapsedMilliseconds) ms" }

# pc 形态：TUN 路由一出现就返回。
function Test-TunReady { return $true }
if (-not (Wait-MeowReady (Get-Process -Id $PID) 'pc' 0)) { Fail 'wait-ready: pc 形态 TUN 就绪后没返回' }

# pc 形态建不起网卡（没提权 / 没 Wintun）：3 秒就放弃，不再等满 10 秒。
function Test-TunReady { return $false }
function Get-TunAdapter { return @() }
$clock.Restart()
if (Wait-MeowReady (Get-Process -Id $PID) 'pc' 0) { Fail 'wait-ready: 没有 TUN 网卡还报就绪' }
if ($clock.ElapsedMilliseconds -gt 5000) { Fail "wait-ready: TUN 没建起来还等满 $($clock.ElapsedMilliseconds) ms" }

Write-Output 'meow startup wait (windows): ok'

# ---- 清路由只看 meow-tun 网卡：别人的路由一个字不动 ----
$script:ROUTE_QUERIES = New-Object System.Collections.Generic.List[string]
$script:ROUTE_REMOVED = New-Object System.Collections.Generic.List[string]
function Get-TunAdapter { return @([pscustomobject]@{ Name = 'meow-tun' }, [pscustomobject]@{ Name = 'meow-tun-2' }) }
function Get-NetRoute {
    [CmdletBinding()] param([string]$InterfaceAlias, [string]$AddressFamily)
    $script:ROUTE_QUERIES.Add([string]$InterfaceAlias)
    return @([pscustomobject]@{ DestinationPrefix = '198.18.0.0/16'; InterfaceAlias = $InterfaceAlias })
}
function Remove-NetRoute {
    [CmdletBinding()] param([Parameter(ValueFromPipeline = $true)]$InputObject, [switch]$Confirm)
    process { if ($InputObject) { $script:ROUTE_REMOVED.Add([string]$InputObject.InterfaceAlias) } }
}
Clear-TunRoutes
if (($script:ROUTE_QUERIES -join ',') -ne 'meow-tun,meow-tun-2') {
    Fail "clear-routes: 没按网卡查（$($script:ROUTE_QUERIES -join ',')）"
}
if (($script:ROUTE_REMOVED -join ',') -ne 'meow-tun,meow-tun-2') {
    Fail "clear-routes: 没删掉 tun 网卡上的路由（$($script:ROUTE_REMOVED -join ',')）"
}

Write-Output 'meow tun routes (windows): ok'

# ---- 起停收尾只看「碰没碰过 TUN」：off 形态不再扫路由 / 枚举网卡 DNS ----
$script:NET_CALLS = New-Object System.Collections.Generic.List[string]
function Clear-TunRoutes { $script:NET_CALLS.Add('routes') }
function Restore-DnsState { $script:NET_CALLS.Add('dns') }
function Get-TunAdapter { return @() }
$plugin = New-Fixture 'net-state'

Set-ModeCache 'off'
$script:NET_CALLS.Clear()
Reset-NetworkState 'off'
if ($script:NET_CALLS.Count -ne 0) {
    Fail "net-state: off 形态不该扫路由/DNS（$($script:NET_CALLS -join ',')）"
}

Set-ModeCache 'pc'
$script:NET_CALLS.Clear()
Reset-NetworkState 'off'
if (($script:NET_CALLS -join ',') -ne 'routes,dns') {
    Fail "net-state: 上一次是 pc 时要清（$($script:NET_CALLS -join ',')）"
}

Set-ModeCache 'off'
function Get-TunAdapter { return @([pscustomobject]@{ Name = 'meow-tun' }) }
$script:NET_CALLS.Clear()
Reset-NetworkState 'off'
if (($script:NET_CALLS -join ',') -ne 'routes,dns') {
    Fail "net-state: 网卡还在时要清（$($script:NET_CALLS -join ',')）"
}

Set-ModeCache 'off'
function Get-TunAdapter { return @() }
$script:NET_CALLS.Clear()
Reset-NetworkState 'pc'
if (($script:NET_CALLS -join ',') -ne 'routes,dns') {
    Fail "net-state: 要切 pc 时要清（$($script:NET_CALLS -join ',')）"
}

Write-Output 'meow network cleanup gate (windows): ok'

# ---- 没提权就切 tun：立刻说清楚，别让 meow 白撞 5 个网卡名（每个 ~0.5 s）再回退 ----
# 实测：非管理员下 meow 建 Wintun 网卡是 5 次「拒绝访问」，插件再等 3 秒才判失败，
# 页面看到的就是「切 tun 卡 4 秒又弹回 off」。提权与否一眼就能看出来，没必要让孩子跑。
$plugin = New-Fixture 'tun-no-admin'
Prepare-Config
Set-ModeCache 'off'
function Test-Elevated { return $false }
if ((Get-TunBlockReason) -eq '') { Fail 'tun-no-admin: 没提权时应该给出阻止原因' }
if (Switch-Mode 'tun') { Fail 'tun-no-admin: 没提权时 Switch-Mode 不该成功' }
if ((Get-Mode) -ne 'off') { Fail 'tun-no-admin: 没提权时不该把 tun 落进 state' }
$refused = Invoke-Capability 'mode' @{ mode = 'tun' }
if (-not ($refused -is [hashtable])) { Fail 'tun-no-admin: 能力返回值应该仍是 hashtable' }
if ($refused.Error) { Fail 'tun-no-admin: 应该按「模式没变成想要的那个」返回，不是报错（页面靠它展示原因）' }
if ($refused.Text -notmatch '"mode":"off"') { Fail "tun-no-admin: 返回里没报出还是 off（$($refused.Text)）" }
if ($refused.Text -notmatch '"note":"[^"]*管理员') { Fail "tun-no-admin: 返回里没带上原因（$($refused.Text)）" }
if ((Read-Text $STATE) -match 'proxy-mode: pc') { Fail 'tun-no-admin: state 被写成 pc 了' }

# 提权（管理员，或装成服务后的 LocalSystem）之后不该再拦。
function Test-Elevated { return $true }
if ((Get-TunBlockReason) -ne '') { Fail 'tun-no-admin: 提权之后不该再拦 tun' }

Write-Output 'meow tun permission preflight (windows): ok'

Remove-Item -Recurse -Force $Work

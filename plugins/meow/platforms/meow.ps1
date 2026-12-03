<#
meow：Windows 上的生命周期包装（Linux/macOS 用同目录的 meow.sh）。

由清单指过来（platforms/windows.json 把 exec/lifecycle 换成这个脚本、interpreter 换成
powershell；platforms/unix.json 给 unix 三元组，指向同目录的 meow.sh + sh）：
  powershell -NoProfile -ExecutionPolicy Bypass -File meow.ps1 start|stop|status|mode

三个文件，各管各的：
  $PLUGIN_ROOT\config            我们自己那份（控制台改的就是它）：端口、DNS、规则集、监听器……
                                 是唯一真源。里面可以写 @DATA@ / %DATA% 占位符，不用自己换成
                                 真路径——渲染时才换。
  $PLUGIN_ROOT\data\config.yaml  meow 实际启动用的那份（-f 指它）：每次 start 从 config 渲染
                                 出来，再把订阅生成的 proxies / proxy-groups / rules 合进来
                                 （从上一份运行时配置里搬）。面板上「添加订阅」时 meow 重写
                                 的也是这一份——我们自己的 config 一个字不动。
  $PLUGIN_ROOT\state             我们自己的：只缓存代理类型（页面上的 off / tun / tproxy）。
  $PLUGIN_ROOT\data              运行数据：meow 的 geo 库、pid、-d 指过来的缓存、上面那份
                                 config.yaml 与它的 .bak。宿主升级时保留；升级前的老位置在
                                 <data>\meow，启动时搬进来。

Windows 上没有 nftables / pf，本机透明代理只有 TUN（Wintun）一条路：pc 形态会自动把
tun 和 dns.fake-ip 打开（这两样必须成对，缺一个 meow 就一条路由都不装）。网关形态
（proxy-mode: router）依赖 iptables，Windows 不支持。

三种形态就是页面 A 顶部的代理类型选择器（state 里没有 proxy-mode 时缺省 off）：
  off    不启动 tun，也不开 tproxy：meow 只当普通 HTTP/SOCKS 代理（mixed-port）。
         刚装好的缺省值：既没有订阅也没有可用的出口，这时要是在 tun 形态下起来，
         整机流量会被导进一个转不出去的内核，表现就是断网。
  tun    就是 proxy-mode: pc —— tun + fake-ip。
  tproxy 就是 proxy-mode: router —— 只有 Linux 有，Windows 明确拒绝。

start 是常驻的看护进程：meow 是自己的子进程，通道能力（页面调它）在同一进程里；
孩子意外退出时看门狗结束本进程，宿主会跑 stop 收尾再按策略重启或报错。

清单里 exec.ready 是 notify：宿主先发一条 svcd.ping，收到回复才算启动成功，之后这条路
才是能力通道（ready: exec 的 stdout 只进日志，页面调不到任何能力）。

日志：stderr 由宿主收集；status 往 stdout 打一行 JSON。
#>
param(
    [Parameter(Position = 0)][string]$Action = 'status'
)

$ErrorActionPreference = 'Stop'

$HERE = Split-Path -Parent $MyInvocation.MyCommand.Path          # payload\bin
$ROOT = Split-Path -Parent $HERE                                 # payload\
# 宿主给插件的三个目录之一是 SVCD_PLUGIN_DIR（安装目录）；手跑时没有它，就按脚本自己
# 的位置往上三层推（<插件>\<版本>\payload\bin\meow.ps1）。
$PLUGIN_ROOT = if ($env:SVCD_PLUGIN_DIR) { $env:SVCD_PLUGIN_DIR } else { Split-Path -Parent (Split-Path -Parent $ROOT) }
# 插件的数据只能落在插件目录里：<插件目录>\data。宿主升级、卸载（不带 --purge）都保留
# 它，meow 的 geo 库、pid、日志因此不会丢。
$DATA = Join-Path $PLUGIN_ROOT 'data'
$PIDFILE = Join-Path $DATA 'meow.pid'
$CONFIG = Join-Path $PLUGIN_ROOT 'config'            # 我们自己那份（控制台改它）：唯一真源，允许占位符
$RUNTIME = Join-Path $DATA 'config.yaml'             # meow 实际启动用的：config 渲染 + 订阅那几块
$LEGACY_CONFIG = Join-Path $PLUGIN_ROOT 'meow.yaml'  # 1.2/1.3 的布局：meow 的配置曾放这里
$TEMPLATE = Join-Path $ROOT 'config.yaml'            # 包里的出厂模板
$STATE = Join-Path $PLUGIN_ROOT 'state'              # 我们自己的：只缓存代理类型
$MEOW = Join-Path $HERE 'meow.exe'
if (-not (Test-Path -LiteralPath $MEOW)) { $MEOW = Join-Path $HERE 'meow' }
# 配置层的实现（Rust，和 Linux 那份是同一个）：渲染 config → data\config.yaml。
$RENDER = Join-Path $HERE 'meow-cfg.exe'
if (-not (Test-Path -LiteralPath $RENDER)) { $RENDER = Join-Path $HERE 'meow-cfg' }
$SDK = Join-Path (Join-Path $ROOT 'lib') 'SvcdPlugin.ps1'

# 1.2/1.3 把数据放在插件目录之外，两种老位置：默认根布局下是 <data>\meow（插件目录的
# 上上级同名目录），手跑时是 <插件目录>\.data\meow。第一次启动搬进来：geo 库跟着走。
function Move-LegacyData {
    if (Test-Path -LiteralPath $DATA) { return }
    $old = @(Join-Path (Split-Path -Parent (Split-Path -Parent $PLUGIN_ROOT)) 'meow')
    $old += (Join-Path $PLUGIN_ROOT '.data\meow')
    foreach ($path in $old) {
        if (-not (Test-Path -LiteralPath $path)) { continue }
        try {
            Move-Item -LiteralPath $path -Destination $DATA
            Write-Note "旧数据 $path 已搬到 $DATA"
        } catch {
            Write-Note "旧数据 $path 搬不动（$($_.Exception.Message)），就地不动"
        }
        return
    }
}

# 通道能力（页面 A 的代理类型选择器）用 SDK；sync 会把 sdk/powershell 的副本刷到 payload/lib。
if (Test-Path -LiteralPath $SDK) { . $SDK }

function Write-Note([string]$Text) {
    [Console]::Error.WriteLine("meow: $Text")
}

# meow 的 geo 库和 rule-provider 的表都只在它的「家目录」（-d，也就是 <插件目录>\data）里找：
# file 型 provider 的 path 还受 resolve_contained 约束，指不到数据目录外面。所以放在 config
# 旁边（<插件目录>\<名字>，手搭的那套就是这么放的）也得搬进来才算数：
#   Country.mmdb / cn_domains.yaml  包里带的，见 payload；
#   GeoLite2-ASN.mmdb / geosite.dat 见下面空的占位。
# 数据目录里已经有了就不动——那可能是 meow 自己更新过的。
function Seed-DataFiles {
    foreach ($name in @('Country.mmdb', 'cn_domains.yaml', 'GeoLite2-ASN.mmdb', 'geosite.dat')) {
        $target = Join-Path $DATA $name
        if (Test-Path -LiteralPath $target -PathType Leaf) { continue }
        $beside = Join-Path $PLUGIN_ROOT $name
        $source = $null
        if (Test-Path -LiteralPath $beside -PathType Leaf) {
            $source = $beside
        } elseif (Test-Path -LiteralPath (Join-Path $ROOT $name) -PathType Leaf) {
            $source = Join-Path $ROOT $name
        }
        if (-not $source) { continue }
        try {
            Copy-Item -LiteralPath $source -Destination $target -Force
            Write-Note "已把 $source 放进 $DATA"
        } catch {
            Write-Note "$name 放不进 $DATA（$($_.Exception.Message)）"
        }
    }
    # 这两份 meow 只在文件缺失时去 GitHub 下，而 GEOIP / GEOSITE / IP-ASN 规则一用到就下：
    # 设备的上游还没通时那一步会一直卡着，插件跟着起不来。放个空文件占位，meow 就当它存在。
    foreach ($name in @('GeoLite2-ASN.mmdb', 'geosite.dat')) {
        $target = Join-Path $DATA $name
        if (Test-Path -LiteralPath $target -PathType Leaf) { continue }
        try {
            New-Item -ItemType File -Force -Path $target | Out-Null
            Write-Note "已放一个空的 $name 占位，免得 meow 去 GitHub 下（有真的就替换掉它）"
        } catch {
            Write-Note "$name 占位放不进 $DATA（$($_.Exception.Message)）"
        }
    }
}

# 迁移要打日志，所以放在 Write-Note 之后；之后所有路径都指进 <插件目录>\data。
Move-LegacyData
New-Item -ItemType Directory -Force -Path $DATA | Out-Null
Seed-DataFiles

function Write-Utf8([string]$Path, [string]$Text) {
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Text, $utf8)
}

function Write-Lines([string]$Path, $Lines) {
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllLines($Path, $Lines, $utf8)
}

# 调 meow-cfg / meow 这类原生命令时，stderr 是正常日志，不是 PowerShell 错误。
# Windows PowerShell 5.1 在 $ErrorActionPreference='Stop' 下会把 `2>&1` 收到的
# stderr 当成 terminating error——meow-cfg 渲染成功时也会写一行“已从…渲染”，
# 于是切形态时服务直接退出。这里在调用期间临时改成 Continue，只取输出和退出码。
function Invoke-NativeCapture([string]$File, [string[]]$Arguments) {
    $previous = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $output = @(& $File @Arguments 2>&1)
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previous
    }
    return [pscustomobject]@{ Output = $output; Code = $code }
}

# ---- 我们的设置 ----

# 顶层标量（行首 key: value），去掉行尾注释和引号。
function Get-ConfigValue([string]$Path, [string]$Key) {
    if (-not (Test-Path -LiteralPath $Path)) { return '' }
    $pattern = '^\s*' + [regex]::Escape($Key) + '\s*:\s*(.*)$'
    foreach ($line in [System.IO.File]::ReadAllLines($Path)) {
        if ($line -match $pattern) {
            $value = $Matches[1] -replace '\s*#.*$', ''
            return $value.Trim().Trim('"').Trim("'")
        }
    }
    return ''
}

function Get-Mode {
    # 缺省 off：刚装好不接管流量。不能缺省 pc（tun）：没有订阅、没有可用出口时
    # TUN + fake-ip 会把整机流量导进一个转不出去的内核，表现就是断网。
    $mode = Get-ConfigValue $STATE 'proxy-mode'
    if (-not $mode) { return 'off' }
    if ($mode -notin @('off', 'pc', 'router')) {
        Write-Note "缓存里 proxy-mode 只能是 off、pc 或 router（现在是 '$mode'），按 off 处理"
        return 'off'
    }
    return $mode
}

# 页面上的三个选项 ↔ 实际形态：tun ↔ pc，tproxy ↔ router。
function Get-ModeLabel([string]$Mode) {
    switch ($Mode) {
        'pc' { return 'tun' }
        'router' { return 'tproxy' }
        default { return 'off' }
    }
}

function Get-ModeFromLabel([string]$Label) {
    switch ($Label) {
        'off' { return 'off' }
        'tun' { return 'pc' }
        'tproxy' { return 'router' }
        default { return '' }
    }
}

# 只改我们自己的 config：替换同名顶层键，别的行（注释、其它开关）原样保留。
function Set-StateValue([string]$Key, [string]$Value) {
    $lines = @()
    if (Test-Path -LiteralPath $STATE) { $lines = @([System.IO.File]::ReadAllLines($STATE)) }
    $pattern = '^' + [regex]::Escape($Key) + ':\s*'
    $out = @()
    $done = $false
    foreach ($line in $lines) {
        if ($line -match $pattern) {
            $out += ($Key + ': ' + $Value)
            $done = $true
        } else {
            $out += $line
        }
    }
    if (-not $done) { $out += ($Key + ': ' + $Value) }
    Write-Lines $STATE $out
}

# 读某个顶层块下的标量（缩进的那一行），去掉引号；没有就返回空串。
function Get-BlockScalar([string]$Path, [string]$Block, [string]$Key) {
    if (-not (Test-Path -LiteralPath $Path)) { return '' }
    $inBlock = $false
    $keyPattern = '^\s+' + [regex]::Escape($Key) + ':\s*(\S+)'
    $blockPattern = '^' + [regex]::Escape($Block) + ':\s*$'
    foreach ($line in [System.IO.File]::ReadAllLines($Path)) {
        if ($line -match '^[^\s#]') {
            $inBlock = ($line -match $blockPattern)
            continue
        }
        if ($inBlock -and $line -match $keyPattern) {
            return ($Matches[1] -replace '["'']', '').Trim()
        }
    }
    return ''
}

# ---- meow 配置的小编辑 ----
# 只做三件事：改顶层标量、删顶层键、改块内标量。注释、顺序、缩进都原样保留——
# 这份文件里有订阅和规则，不能被重新序列化。

function Set-TopKey([string]$Path, [string]$Key, [string]$Value) {
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.AddRange([System.IO.File]::ReadAllLines($Path))
    $pattern = '^' + [regex]::Escape($Key) + ':\s*'
    $done = $false
    for ($i = 0; $i -lt $lines.Count; $i++) {
        if (-not $done -and $lines[$i] -match $pattern) {
            $lines[$i] = "${Key}: $Value"
            $done = $true
        }
    }
    if (-not $done) { $lines.Add("${Key}: $Value") }
    Write-Lines $Path $lines
}

# 删掉顶层键和它下面的缩进行（整块跟着走）。
function Remove-TopKey([string]$Path, [string]$Key) {
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.AddRange([System.IO.File]::ReadAllLines($Path))
    $pattern = '^' + [regex]::Escape($Key) + ':\s*'
    $out = New-Object System.Collections.Generic.List[string]
    $skip = $false
    foreach ($line in $lines) {
        if ($line -match '^[^\s#]') {
            $skip = ($line -match $pattern)
            if (-not $skip) { $out.Add($line) }
            continue
        }
        if (-not $skip) { $out.Add($line) }
    }
    Write-Lines $Path $out
}

# listeners: 里我们补的那条 tproxy 入口（- name: tproxy 加它下面的缩进项）。网关形态只在
# Linux 上有，Windows 这边不会补；但配置可能是从 Linux 同步/拷过来的，留着它既占一个端口，
# 又可能让 meow 在 Windows 上起不来。别人的 listener 一个字不动。
function Remove-TproxyListener([string]$Path) {
    $lines = [System.IO.File]::ReadAllLines($Path)
    $out = New-Object System.Collections.Generic.List[string]
    $inBlock = $false
    $i = 0
    while ($i -lt $lines.Count) {
        $line = $lines[$i]
        $isItem = ($line -match '^[ \t]*-([ \t]|$)')
        if (-not $isItem) {
            # 列表条目顶格写也算，它不是“块结束”；只有别的顶层键才结束 listeners 块。
            if ($line -match '^[^ \t#]') { $inBlock = ($line -match '^listeners:\s*$') }
            $out.Add($line)
            $i++
            continue
        }
        # 一个条目连它下面缩进的字段一起拿出来：要看 type 才知道是不是 tproxy 入口。
        $j = $i + 1
        while ($j -lt $lines.Count -and $lines[$j] -notmatch '^[ \t]*-([ \t]|$)' -and
            $lines[$j] -notmatch '^[^ \t#]') { $j++ }
        $item = @($lines[$i..($j - 1)])
        $name = ''
        $type = ''
        foreach ($body in $item) {
            if (-not $name -and $body -match '^[ \t]*-?[ \t]*name:[ \t]*([^ \t#]+)') {
                $name = $Matches[1].Trim('"')
            }
            if (-not $type -and $body -match '^[ \t]*-?[ \t]*type:[ \t]*([^ \t#]+)') {
                $type = $Matches[1].Trim('"')
            }
        }
        $ours = $inBlock -and (($name -match '^tproxy(-[A-Za-z0-9_.-]+)?$') -or
            ($type -eq 'tproxy') -or ($item[0] -match '^[ \t]*-[ \t]*tproxy[ \t]*$'))
        if (-not $ours) { foreach ($body in $item) { $out.Add($body) } }
        $i = $j
    }
    Write-Lines $Path $out
}

# 块里的键：有就替换，没有就补在块尾；连块都没有就整块追加。
# 块头只认 "<块>:"、"<块>: null"、"<块>: ~"、"<块>: {}" 这几种：后三种是 meow 对「这个段
# 没设过」的序列化，先换成真块头再补键。不这么办，键会补到文件末尾，跟原来的空块头凑成
# 同一个键的第二份，meow 直接报 duplicate entry with key。
function Set-BlockKey([string]$Path, [string]$Block, [string]$Key, [string]$Value) {
    $lines = New-Object System.Collections.Generic.List[string]
    $lines.AddRange([System.IO.File]::ReadAllLines($Path))
    $blockPattern = '^' + [regex]::Escape($Block) + ':\s*$'
    $unsetPattern = '^' + [regex]::Escape($Block) + ':\s*(null|~|\{\})\s*(#.*)?$'
    $keyPattern = '^[ \t]+' + [regex]::Escape($Key) + ':\s*'
    $inBlock = $false
    $seen = $false
    $done = $false
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $line = $lines[$i]
        if ($line -match '^[^\s#]') {
            if ($inBlock -and -not $done) {
                $lines.Insert($i, "  ${Key}: $Value")
                $i++
                $done = $true
            }
            $unset = ($line -match $unsetPattern)
            $inBlock = ($line -match $blockPattern) -or $unset
            if ($inBlock) {
                $seen = $true
                if ($unset) { $lines[$i] = "${Block}:" }
            }
            continue
        }
        if ($inBlock -and -not $done -and $line -match $keyPattern) {
            $lines[$i] = "  ${Key}: $Value"
            $done = $true
        }
    }
    if ($inBlock -and -not $done) { $lines.Add("  ${Key}: $Value"); $done = $true }
    if (-not $seen) {
        $lines.Add('')
        $lines.Add("${Block}:")
        $lines.Add("  ${Key}: $Value")
    }
    Write-Lines $Path $lines
}

# 顶层键写两遍，YAML 一个字符都不认：meow 报 duplicate entry with key "tun" 就再也起不来。
# meow 会把没设过的段序列化成 "<键>: null"（添加订阅时它就把 config 重写一遍），老版本又在
# 末尾补过一份真块，同一个键就出现两次。这里只丢 null / ~ / {} 这种纯占位的那一份，真块（以及
# 块里的内容）原样留着；两份都是有内容的块属于没见过的写法，不猜，留给 meow 自己报错。
function Repair-NullDuplicates([string]$Path) {
    $lines = [System.IO.File]::ReadAllLines($Path)
    $counts = @{}
    foreach ($line in $lines) {
        if ($line -match '^([A-Za-z0-9_.-]+):') {
            $k = $Matches[1]
            $counts[$k] = if ($counts.ContainsKey($k)) { $counts[$k] + 1 } else { 1 }
        }
    }
    $out = New-Object System.Collections.Generic.List[string]
    $changed = $false
    foreach ($line in $lines) {
        if ($line -match '^([A-Za-z0-9_.-]+):\s*(null|~|\{\})\s*(#.*)?$' -and
            $counts[$Matches[1]] -gt 1) {
            $changed = $true
            continue
        }
        $out.Add($line)
    }
    if ($changed) {
        Write-Lines $Path $out
        Write-Note '配置里重复的 null 占位已清掉，同一个键只留真块'
    }
}

# 包里那份 cn_domains.yaml 是 mihomo 的古典写法（DOMAIN-SUFFIX,… / DOMAIN,… /
# DOMAIN-WILDCARD,…），而 1.3.5 之前的模板把它声明成 behavior: domain。domain 型把每条原样
# 当域名塞进 trie，"DOMAIN-SUFFIX,00cdn.com" 于是成了一条永远匹配不到的字面域名——不报错、
# 不给警告，规则集等于空的。旧配置里的 domain 就地改成 classical；别的 provider 一个字不动。
function Repair-CnDomainsBehavior([string]$Path) {
    # 只在数据目录里那份表确实是古典写法时才动。用户自己换成一张纯域名表的话，
    # behavior: domain 反而是对的。
    $payload = Join-Path $DATA 'cn_domains.yaml'
    if (-not (Test-Path -LiteralPath $payload -PathType Leaf)) { return }
    if (([System.IO.File]::ReadAllText($payload)) -notmatch 'DOMAIN-') { return }
    $lines = [System.IO.File]::ReadAllLines($Path)
    $out = New-Object System.Collections.Generic.List[string]
    $inProviders = $false
    $ours = -1
    $changed = $false
    foreach ($line in $lines) {
        if ($line -match '^[^\s#]') {
            $inProviders = ($line -match '^rule-providers:\s*$')
            $ours = -1
            $out.Add($line)
            continue
        }
        if ($inProviders) {
            $body = $line.Trim()
            $indent = $line.Length - $line.TrimStart().Length
            if ($indent -gt 0) {
                if ($body -match '^cn_domains:\s*$') {
                    $ours = $indent
                    $out.Add($line)
                    continue
                }
                if ($ours -ge 0 -and $indent -le $ours) { $ours = -1 }
                if ($ours -ge 0 -and $body -match '^behavior:\s*domain\s*$') {
                    $out.Add(($line -replace 'domain\s*$', 'classical'))
                    $changed = $true
                    continue
                }
            }
        }
        $out.Add($line)
    }
    if ($changed) {
        Write-Lines $Path $out
        Write-Note 'rule-providers.cn_domains 的 behavior 改成 classical（那份表是古典写法）'
    }
}

# @DATA@ 是写进 YAML 里的：Windows 路径的反斜杠在双引号标量里会被当成转义
# （\P 直接让配置解析失败）。正斜杠两边都认，也不会让 YAML 翻脸。
function Repair-DnsFallback([string]$Path) {
    # 1.3.11 / 1.3.12 的出厂模板在 dns 里带了一套 fallback（dns.google、1.1.1.1 的 DoH 加
    # 8.8.8.8 的 DoT），国内一条都连不上；同一段里的 fallback-filter 会把默认解析器给的境外
    # 答案判成「该走 fallback」，于是每个新域名都等满 5 秒、最后返回空答案（实测 5009 ms、
    # 无答案；删掉这段是 54 ms、有答案）。1.3.10 及更早的模板没有这一段，所以同一个 provider
    # 在老设备上并不慢。只在模板那三条服务器齐全时才动手，用户自己换过的 fallback 不动。
    $text = [System.IO.File]::ReadAllText($Path)
    foreach ($server in 'https://dns.google/dns-query', 'https://1.1.1.1/dns-query', 'tls://8.8.8.8:853') {
        if ($text -notmatch [regex]::Escape($server)) { return }
    }
    $lines = [System.IO.File]::ReadAllLines($Path)
    $out = New-Object System.Collections.Generic.List[string]
    $inDns = $false
    $cut = -1
    $changed = $false
    foreach ($line in $lines) {
        if ($line -match '^[^\s#]') {
            $inDns = ($line -match '^dns:\s*$')
            $cut = -1
            $out.Add($line)
            continue
        }
        if (-not $inDns) { $out.Add($line); continue }
        $body = $line.Trim()
        $indent = $line.Length - $line.TrimStart().Length
        # fallback / fallback-filter 的块头：连它自己的内容一起丢掉。
        if ($body -match '^fallback(-filter)?:\s*(#.*)?$') {
            $cut = $indent
            $changed = $true
            continue
        }
        if ($cut -ge 0 -and $indent -gt $cut) { continue }
        $cut = -1
        $out.Add($line)
    }
    if ($changed) {
        Write-Lines $Path $out
        Write-Note '删掉了模板里那套连不上的 DNS fallback（dns.google / 1.1.1.1 的 DoH 国内不通，境外域名会卡满 5 秒还返回空答案）；要按域名分流就自己加一组能用的 DoH'
    }
}

function Get-DataPath {
    return ($DATA -replace '\\', '/')
}

# 这份文件看起来是不是 meow 的配置（旧布局把两者放在同一个文件里）。
# 我们的全部状态就这一份：代理类型。配置在 <插件目录>/config（meow 自己的那份）。
function Write-State([string]$Mode) {
    $text = @(
        '# meow 插件的状态：只记代理类型，页面上的 off / tun / tproxy 就是它。',
        '# meow 的配置在 <插件目录>/config（订阅、代理组、规则、端口都在那里）。',
        "proxy-mode: $Mode",
        ''
    ) -join "`r`n"
    Write-Utf8 $STATE $text
}

function Set-ModeCache([string]$Mode) {
    if (-not (Test-Path -LiteralPath $STATE -PathType Leaf)) { Write-State $Mode; return }
    Set-StateValue 'proxy-mode' $Mode
}

# 老布局里我们的键混在 meow 的配置里：搬进 state，再从配置里删掉。
function Migrate-State([string]$Path) {
    foreach ($key in 'proxy-mode', 'lan-interface', 'dns-port') {
        $value = Get-ConfigValue $Path $key
        if (-not $value -or $value -eq 'null') { continue }
        if ($key -eq 'proxy-mode') {
            if ($value -in @('off', 'pc', 'router')) { Set-ModeCache $value }
            else { Write-Note "迁移时忽略未知的 proxy-mode '$value'" }
        } else {
            Set-StateValue $key $value
        }
    }
}

# meow 不认识我们的键（proxy-mode 现在住在 state，另外两个是 router 的可选项）。
function Remove-OurKeys([string]$Path) {
    Remove-TopKey $Path 'proxy-mode'
    Remove-TopKey $Path 'lan-interface'
    Remove-TopKey $Path 'dns-port'
}

# 保证我们自己的 config 就位且干净（迁移同 meow.sh）。meow 实际启动用的那份由
# Render-Runtime 从这里渲染，所以这里只管这一份。
function Prepare-Config {
    if (Test-Path -LiteralPath $LEGACY_CONFIG -PathType Leaf) {
        if (Test-Path -LiteralPath $CONFIG -PathType Leaf) { Migrate-State $CONFIG }
        Move-Item -LiteralPath $LEGACY_CONFIG -Destination $CONFIG -Force
        Write-Note "已把 meow.yaml 搬回 config（代理类型记在 $STATE）"
    }
    if (-not (Test-Path -LiteralPath $CONFIG -PathType Leaf)) {
        if (-not (Test-Path -LiteralPath $TEMPLATE -PathType Leaf)) {
            Write-Note 'payload/config.yaml missing'
            exit 1
        }
        # 模板里的占位符原样留着：换成真路径是渲染那一步的事，我们这份保持可搬。
        Write-Utf8 $CONFIG ([System.IO.File]::ReadAllText($TEMPLATE))
    }
    # 这份里留着 @DATA@ / %DATA% 是正常状态，渲染到 data\config.yaml 时才换成真路径
    # （见 Render-Runtime）。老版本生成的那份里可能已经是绝对路径，也一样用。
    # 更老的布局把我们的键和订阅写在一起：先搬进 state，再从配置里摘掉。
    Migrate-State $CONFIG
    Remove-OurKeys $CONFIG
    Repair-NullDuplicates $CONFIG
    Repair-CnDomainsBehavior $CONFIG
    Repair-DnsFallback $CONFIG
    if (-not (Test-Path -LiteralPath $STATE -PathType Leaf)) { Write-State (Get-Mode) }
}

# 按形态把受管键写进 meow 的配置：pc 形态要 tun + fake-ip（成对，缺一个就没有路由），
# off 形态把 tun 关掉、只留 mixed-port。
function Apply-Settings([string]$Mode) {
    # 端口以 meow 的配置为准（用户改成别的就跟着走），没有才用默认值。
    $mixed = Get-ConfigValue $CONFIG 'mixed-port'
    if (-not $mixed -or $mixed -eq 'null') { $mixed = '7890' }
    if ($mixed -notmatch '^\d+$') {
        Write-Note "mixed-port 不是端口：'$mixed'"
        return $false
    }
    Set-TopKey $CONFIG 'mixed-port' $mixed

    # 订阅里带进来的 tproxy 端口在 Windows 上没有意义。
    Remove-TopKey $CONFIG 'tproxy-port'
    Remove-TopKey $CONFIG 'routing-mark'
    # listeners: 里那条 tproxy 入口也一样（Linux 的网关形态留下的，或者配置从那边拷过来的）。
    Remove-TproxyListener $CONFIG

    switch ($Mode) {
        'off' {
            # 不接管：不启动 tun，也不开 tproxy，meow 只当普通 HTTP/SOCKS 代理。
            Set-BlockKey $CONFIG 'tun' 'enable' 'false'
            return $true
        }
        'pc' {
            Set-BlockKey $CONFIG 'tun' 'enable' 'true'
            Set-BlockKey $CONFIG 'tun' 'auto-route' 'true'
            Set-BlockKey $CONFIG 'tun' 'dns-hijack' '[any:53]'
            Set-BlockKey $CONFIG 'dns' 'enable' 'true'
            Set-BlockKey $CONFIG 'dns' 'enhanced-mode' 'fake-ip'
            Set-BlockKey $CONFIG 'dns' 'fake-ip-range' '198.18.0.1/16'
            return $true
        }
        default {
            Write-Note 'Windows 上不支持 tproxy（proxy-mode: router）—— 网关形态要 iptables，只有 Linux 有'
            return $false
        }
    }
}

# 渲染：把我们自己的 config（可以带 @DATA@ / %DATA% 占位符）连同上一份运行时配置里
# 订阅生成的那几块，写成 meow 真正启动用的 data\config.yaml。
# 这件事在 Rust 那份里（plugins/meow/cfg，打包成 payload/bin/meow-cfg.exe）：Linux 和
# Windows 共用一套实现，不用在这两个脚本里各写一遍。
function Render-Runtime {
    if (-not (Test-Path -LiteralPath $RENDER -PathType Leaf)) {
        Write-Note "缺少 $RENDER（打包时没把 meow-cfg 放进 payload/bin？）"
        return $false
    }
    # 它的 stdout / stderr 都不能漏进我们的协议口：统一抄到 stderr。
    $result = Invoke-NativeCapture $RENDER @('render', '--config', $CONFIG, '--runtime', $RUNTIME, '--data', $DATA)
    foreach ($line in $result.Output) { [Console]::Error.WriteLine($line) }
    return ($result.Code -eq 0)
}

# ---- 进程与网络 ----

function Get-RunningPid {
    if (-not (Test-Path -LiteralPath $PIDFILE)) { return 0 }
    $raw = (Get-Content -LiteralPath $PIDFILE -ErrorAction SilentlyContinue | Select-Object -First 1)
    if (-not $raw) { return 0 }
    $parsed = 0
    if (-not [int]::TryParse($raw.Trim(), [ref]$parsed)) { return 0 }
    $proc = Get-Process -Id $parsed -ErrorAction SilentlyContinue
    if (-not $proc) { return 0 }
    # 宿主负责终止：Windows 直接强杀整棵进程树，pidfile 会留下来，而那个 pid 可能已经
    # 被复用给别的进程。只看 Get-Process 会把别人的进程当成 meow（status 谎报 running、
    # 切代理类型时还会杀错人）。自己的子进程一定能读到 Path，读不到就当作不是我们的。
    $path = ''
    try { $path = $proc.Path } catch { }
    if ($path) {
        if ($path -ne $MEOW) { return 0 }
    } elseif ($proc.ProcessName -ne [System.IO.Path]::GetFileNameWithoutExtension($MEOW)) {
        return 0
    }
    return $parsed
}

# meow 的 TUN 网卡在不在。用 NetworkInterface（新进程里 ~20 ms）而不是 Get-NetAdapter
# ——后者第一次调用要建 CIM 会话，实测 0.5 s，而每次起停都要问一次。
function Get-TunAdapter {
    return @([System.Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces() |
        Where-Object { $_.Name -like 'meow-tun*' })
}

# 停掉 meow 时它是被强杀的，来不及撤 auto-route 装的路由；TUN 适配器是持久的，
# 这些路由会留下并把整机流量导进一个没人读的网卡（表现就是“停止后上不了网”）。
# 网卡不在就没有路由可清：先问一句，off 形态一次 CIM 都不用碰。
function Clear-TunRoutes {
    foreach ($adapter in (Get-TunAdapter)) {
        Get-NetRoute -InterfaceAlias $adapter.Name -ErrorAction SilentlyContinue |
            Remove-NetRoute -Confirm:$false -ErrorAction SilentlyContinue
    }
}

# 起停时的网络收尾：只有 TUN（pc）形态会装路由、改网卡 DNS，off 形态从来不动这两样。
# 先花 20 ms 问一句「上一次碰没碰过」——网卡还在、state 还是 pc、或者这次要切 pc；
# 都不是就直接返回，不再为一次普通重启付 0.5 s 的 CIM 冷启动。
function Reset-NetworkState([string]$Mode) {
    $touched = (@(Get-TunAdapter).Count -gt 0) -or ((Get-Mode) -eq 'pc') -or ($Mode -eq 'pc')
    if (-not $touched) { return }
    try {
        # 不留半套路由：宁可直连，也别把整机流量导进死网卡。
        Clear-TunRoutes
    } catch {
        Write-Note "清理 TUN 路由失败：$($_.Exception.Message)"
    }
    try {
        # 强杀时 meow 的 DnsGuard 来不及恢复，网卡 DNS 会停在 loopback，整机就没法解析域名了。
        Restore-DnsState
    } catch {
        Write-Note "恢复网卡 DNS 失败：$($_.Exception.Message)"
    }
}

# meow 在 Windows 上为了 TUN 的 DNS 劫持，会把**所有网卡的 DNS 改成 127.0.0.1 / ::1**，
# 只在它自己正常退出时（Drop）恢复。我们 stop 是强杀、关机更是直接终止进程，恢复不会
# 发生：网卡 DNS 停在 loopback，整机解析不了域名，重启也不会好（网卡 DNS 是持久设置），
# 只有“网络重置”能救。所以启动前记一份真实 DNS，停止后（和每次启动前）自己恢复。
$DNS_BACKUP = Join-Path $DATA 'dns-backup.json'

function Get-LoopbackDnsAdapters {
    $found = @()
    foreach ($family in 'IPv4', 'IPv6') {
        $found += Get-DnsClientServerAddress -AddressFamily $family -ErrorAction SilentlyContinue |
            Where-Object {
                $_.ServerAddresses -and
                (($_.ServerAddresses -contains '127.0.0.1') -or ($_.ServerAddresses -contains '::1'))
            }
    }
    return $found
}

# 启动前把各网卡真实的 DNS 存下来（跳过 loopback，那说明上一次没恢复干净）。
function Save-DnsState {
    $entries = @()
    foreach ($family in 'IPv4', 'IPv6') {
        $entries += Get-DnsClientServerAddress -AddressFamily $family -ErrorAction SilentlyContinue |
            Where-Object {
                $_.ServerAddresses -and
                -not ($_.ServerAddresses -contains '127.0.0.1') -and
                -not ($_.ServerAddresses -contains '::1')
            } |
            ForEach-Object {
                [pscustomobject]@{
                    Alias   = $_.InterfaceAlias
                    Family  = $family
                    Servers = @($_.ServerAddresses)
                }
            }
    }
    if ($entries.Count -eq 0) { return }
    $json = ConvertTo-Json -InputObject @($entries) -Depth 4
    Write-Utf8 $DNS_BACKUP $json
}

# 只处理被 meow 改成 loopback 的网卡：先重置回 DHCP（和 meow 自己的安全网一致），
# 再用我们存的那份精确恢复。没有 loopback 残留时什么都不做。
function Restore-DnsState {
    $stale = @(Get-LoopbackDnsAdapters)
    if ($stale.Count -eq 0) { return }
    foreach ($entry in $stale) {
        Set-DnsClientServerAddress -InterfaceAlias $entry.InterfaceAlias -ResetServerAddresses -ErrorAction SilentlyContinue
    }
    if (Test-Path -LiteralPath $DNS_BACKUP) {
        try {
            $backup = Get-Content -LiteralPath $DNS_BACKUP -Raw | ConvertFrom-Json
            foreach ($entry in @($backup)) {
                Set-DnsClientServerAddress -InterfaceAlias $entry.Alias -ServerAddresses @($entry.Servers) -ErrorAction SilentlyContinue
            }
        } catch { }
    }
    Clear-DnsClientCache -ErrorAction SilentlyContinue
    Write-Note '已把 meow 改过的网卡 DNS 恢复回去'
}

# Wintun 建网卡要管理员。以服务（LocalSystem）跑的 svcd 不算 UAC 意义上的「提权」，
# 但权限够——所以 SYSTEM 也要放行，否则装成服务之后 TUN 反而被我们挡住。
function Test-Elevated {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    if ($identity.IsSystem) { return $true }
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

# TUN 起不来的前置条件，能一眼看出来就别让孩子去撞：没提权时 meow 会把 meow-tun…meow-tun-4
# 这 5 个名字挨个建一遍（每次 ~0.5 s）才回滚 tun.enable，用户看到的是「切 tun 卡 4 秒又弹
# 回 off」。返回空串表示可以试。
function Get-TunBlockReason {
    if (Test-Elevated) { return '' }
    return 'svcd 不是以管理员身份运行的，Wintun 建不了网卡：用管理员身份重启 svcd（或 svcd install-service 装成服务）后再选 tun'
}

function Quote-Arg([string]$Value) {
    if ($Value -match '[\s"]') {
        return '"' + ($Value -replace '"', '\"') + '"'
    }
    return $Value
}

# meow-rs 的 Windows TUN v1 是 fake-ip 模式：auto-route 装的是 dns.fake-ip-range
# 那条网段路由（默认 198.18.0.0/16），不是 mihomo 的 0/1 + 128/1 分流默认路由。
# 把配置里的 fake-ip-range 正规化成网段，才能判断数据面真的起来了。
function Get-FakeIpPrefix {
    $range = Get-BlockScalar $CONFIG 'dns' 'fake-ip-range'
    if ($range -notmatch '^([0-9.]+)/([0-9]+)$') { return '' }
    try {
        $ip = [System.Net.IPAddress]::Parse($Matches[1])
        $bits = [int]$Matches[2]
        if ($bits -lt 0 -or $bits -gt 32) { return '' }
        $bytes = $ip.GetAddressBytes()
        $net = New-Object byte[] 4
        for ($i = 0; $i -lt 4; $i++) {
            $take = [Math]::Max(0, [Math]::Min(8, $bits - ($i * 8)))
            $mask = if ($take -eq 0) { 0 } elseif ($take -eq 8) { 255 } else { 256 - [int][Math]::Pow(2, 8 - $take) }
            $net[$i] = [byte]($bytes[$i] -band $mask)
        }
        return ([System.Net.IPAddress]::new($net).ToString() + '/' + $bits)
    } catch {
        return ''
    }
}

# Windows 上 meow 的 TUN 起不来时进程不一定退出：它会记一条 TUN listener error，
# 把 tun.enable 在内存里回滚成 false，然后继续跑 mixed-port。只看进程活着会把
# 「没接管」误报成 tun。fake-ip 网段路由出现，才说明 TUN 真的接管了。
function Test-TunReady {
    try {
        $fake = Get-FakeIpPrefix
        foreach ($adapter in (Get-TunAdapter)) {
            foreach ($route in @(Get-NetRoute -InterfaceAlias $adapter.Name -ErrorAction SilentlyContinue)) {
                $prefix = [string]$route.DestinationPrefix
                # mihomo 的 0/1 + 128/1 也接受，兼容以后切到全局路由。
                if ($prefix -eq '0.0.0.0/1' -or $prefix -eq '128.0.0.0/1') { return $true }
                if ($fake) {
                    if ($prefix -eq $fake) { return $true }
                } elseif ($prefix -match '/16$') {
                    return $true
                }
            }
        }
        return $false
    } catch {
        return $false
    }
}

# 端口探针：比「睡够 1.5 秒再看进程」准，也比 Get-NetTCPConnection（新进程里冷启动 0.65 s）
# 便宜。连不上就是没监听——meow 绑的是 0.0.0.0，127.0.0.1 一定连得到。
function Test-PortOpen([int]$Port, [int]$TimeoutMs = 200) {
    if (-not $Port) { return $false }
    $client = New-Object System.Net.Sockets.TcpClient
    try {
        $task = $client.ConnectAsync('127.0.0.1', $Port)
        if (-not $task.Wait($TimeoutMs)) { return $false }
        return [bool]$client.Connected
    } catch {
        return $false
    } finally {
        try { $client.Close() } catch { }
    }
}

# 起来 != 起来了：等它真的在监听（off）或者真的接管了（pc）。以前是固定睡 6×250 ms，
# pc 形态 40×250 ms——meow 其实 60 ms 就监听了，那 1.5–10 秒全在空等。
# 每 100 ms 看一次：进程没了立刻失败，端口/路由一出现立刻成功。
function Wait-MeowReady($Process, [string]$Mode, [int]$MixedPort) {
    $wantTun = ($Mode -eq 'pc')
    $limit = if ($wantTun) { 100 } else { 30 }   # pc 10 s（建 Wintun 要几秒）；off 3 s
    for ($i = 0; $i -lt $limit; $i++) {
        if (-not (Get-Process -Id $Process.Id -ErrorAction SilentlyContinue)) { return $false }
        if ($wantTun) {
            if (Test-TunReady) { return $true }
            # 3 秒还没见到 TUN 网卡，说明它根本没建起来（没提权 / Wintun 不可用），
            # 再等满 10 秒只是让用户多等。
            if ($i -ge 30 -and @(Get-TunAdapter).Count -eq 0) { return $false }
        } elseif ($MixedPort -le 0) {
            # mixed-port 0 是「关掉这个监听」的写法，没端口可探：活过 1.5 秒就算起来了，
            # 和固定睡眠那版一致（否则会把一个正常的 TUN-only 配置判成起不来）。
            if ($i -ge 15) { return $true }
        } elseif (Test-PortOpen $MixedPort) {
            return $true
        }
        Start-Sleep -Milliseconds 100
    }
    return $false
}

function Start-MeowChild {
    if (-not (Test-Path -LiteralPath $MEOW -PathType Leaf)) {
        Write-Note "missing $MEOW"
        return 0
    }
    # 先渲染：meow 跑的是 data\config.yaml，不直接读我们那份。
    if (-not (Render-Runtime)) { return 0 }

    $check = Invoke-NativeCapture $MEOW @('-d', $DATA, '-f', $RUNTIME, '-t')
    $validate = $check.Output
    if ($check.Code -ne 0) {
        # 失败不一定是配置问题：exe 根本起不来（缺运行库、架构不对）也走这里。
        $text = ($validate | Out-String)
        if ($text -match 'not recognized|无法启动|cannot find|side-by-side|0xc000007b') {
            Write-Note '这个 meow.exe 在这台机器上跑不起来（不是配置问题）：'
        } else {
            Write-Note '配置校验失败（meow -t）：'
        }
        foreach ($line in $validate) { [Console]::Error.WriteLine("  $line") }
        return 0
    }

    $mode = Get-Mode
    if ($mode -eq 'off') {
        Write-Note '代理类型是 off —— 只开 mixed-port，不接管系统流量（页面上选 tun 才接管）'
    }
    # -d 是 meow 的家目录：缓存落在这里，指到插件自己的 data\，不要指 payload（版本目录）。
    $meowArgs = @('-d', $DATA, '-f', $RUNTIME, '--ext-ui', (Join-Path $ROOT 'yacd'))
    $quoted = ($meowArgs | ForEach-Object { Quote-Arg $_ }) -join ' '
    Write-Note "meow starting mode=$mode (data=$DATA, config=$RUNTIME)"
    # meow 的日志默认走 stdout，而 stdout 是我们的协议口：不能让它混进去，
    # 也不能让它继承通道的 stdin（那会跟宿主抢帧）。日志落到数据目录里的一份文件。
    $meowLog = Join-Path $DATA 'meow.out.log'
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $MEOW
    $psi.Arguments = $quoted
    $psi.UseShellExecute = $false
    $psi.WorkingDirectory = $DATA
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardInput = $true
    $proc = [System.Diagnostics.Process]::Start($psi)
    if (-not $proc) {
        Write-Note '起 meow 失败'
        return 0
    }
    Write-Utf8 $PIDFILE ("{0}`n" -f $proc.Id)
    # 起来了不等于起来了：没提权（TUN 要 Wintun）或网卡被占时 meow 会秒退；更隐蔽的是
    # TUN listener 失败后进程不退出、只回滚 tun.enable，页面和 status 却还会报 tun。
    # pc 形态等 meow-tun* 上的 0/1 + 128/1 路由真的出现，off 形态等 mixed-port 能连上；
    # 两者都是一出现就返回，进程没了也立刻失败——不再固定睡满。
    $wantTun = ($mode -eq 'pc')
    $mixedPort = 0
    $mixedText = Get-ConfigValue $CONFIG 'mixed-port'
    if ($mixedText -match '^\d+$') { $mixedPort = [int]$mixedText }
    $ready = [bool](Wait-MeowReady $proc $mode $mixedPort)
    if (-not $ready) {
        if ($wantTun) {
            Write-Note 'TUN 没建起来（需要管理员权限、Wintun 可用；也可能网卡被占）'
        } else {
            Write-Note 'meow 起来就退了（端口被占，或者配置里有它不认的东西）'
        }
        Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
        # 等它真的退出再释放 7890/9090，否则回退 off 的新进程会撞同一个端口。
        for ($i = 0; $i -lt 20; $i++) {
            if (-not (Get-Process -Id $proc.Id -ErrorAction SilentlyContinue)) { break }
            Start-Sleep -Milliseconds 250
        }
        Stop-Cleanup
        return 0
    }
    # 用一个 runspace 把它的 stdout 抄进日志文件：主线程要留在通道读循环里。
    $pump = [PowerShell]::Create()
    $null = $pump.AddScript({
        param($Reader, $Log)
        $writer = $null
        try {
            $writer = New-Object System.IO.StreamWriter($Log, $true, (New-Object System.Text.UTF8Encoding($false)))
            $writer.AutoFlush = $true
            while ($null -ne ($line = $Reader.ReadLine())) { $writer.WriteLine($line) }
        } catch { } finally { if ($writer) { $writer.Dispose() } }
    }).AddArgument($proc.StandardOutput).AddArgument($meowLog)
    $null = $pump.BeginInvoke()
    return $proc.Id
}

# 选中的形态没起来就退回 off：宁可只留一个 mixed-port 的普通代理，也别让孩子一直起不来
# （Windows 上 meow 一退，看门狗就结束本进程；宿主按策略重启，撞的还是同一堵墙，插件和
# 页面于是永远打不开）。返回 $true 表示已经起来了，可能是降级成 off 起来的。
function Start-WithFallback {
    $mode = Get-Mode
    if ($mode -eq 'pc') {
        $blocked = Get-TunBlockReason
        if ($blocked) {
            Write-Note "TUN 不试了：$blocked"
            Write-Note '代理类型已经降成 off（插件照常起；提权之后再在页面上重新选 tun）'
            Set-ModeCache 'off'
            if (-not (Apply-Settings 'off')) { return $false }
            return [bool](Start-MeowChild)
        }
    }
    if (Start-MeowChild) { return $true }
    if ($mode -eq 'off') { return $false }
    Write-Note "$mode 形态没起来，代理类型已经降成 off（插件照常起；修好之后在页面上重新选 tun）"
    Set-ModeCache 'off'
    if (-not (Apply-Settings 'off')) { return $false }
    return [bool](Start-MeowChild)
}

# 孩子自己死了（不是我们在切换）就结束本进程：宿主看到 exit，会先跑 stop 收尾、再按策略
# 重启或报错。PowerShell 没有 fork，主线程又阻塞在通道读上，所以用一个 runspace 盯 pidfile；
# 主动切换期间挂 hold 文件，看门狗就不把「孩子被我们杀掉」当成崩溃。
function Start-Watchdog {
    $hold = Join-Path $DATA 'switching'
    $script:WATCHER = [PowerShell]::Create()
    $null = $script:WATCHER.AddScript({
        param($PidFile, $HoldFile)
        Start-Sleep -Seconds 3
        while ($true) {
            Start-Sleep -Seconds 2
            if (Test-Path -LiteralPath $HoldFile) { continue }
            $text = ''
            try { $text = [System.IO.File]::ReadAllText($PidFile) } catch { }
            $child = 0
            if (-not [int]::TryParse($text.Trim(), [ref]$child)) { [Environment]::Exit(1) }
            if (-not (Get-Process -Id $child -ErrorAction SilentlyContinue)) { [Environment]::Exit(1) }
        }
    }).AddArgument($PIDFILE).AddArgument($hold)
    $null = $script:WATCHER.BeginInvoke()
}

# ---- 能力：代理类型（页面 A 的顶部选择器） ----

# 读：{"mode":"off|tun|tproxy","proxy-mode":"off|pc|router","running":bool,"secret":...}
# secret 是 meow 面板要的密钥（订阅里常常自带），页面把它传给 iframe，面板就不用每次手输。
function Get-ModeJson {
    $mode = Get-Mode
    $running = if (Get-RunningPid) { 'true' } else { 'false' }
    $mixed = ''
    $secret = ''
    if (Test-Path -LiteralPath $CONFIG -PathType Leaf) {
        $value = Get-ConfigValue $CONFIG 'mixed-port'
        if ($value -match '^\d+$') { $mixed = ',"mixed-port":' + $value }
        $secret = Get-ConfigValue $CONFIG 'secret'
    }
    $secret = $secret.Replace('\', '\\').Replace('"', '\"')
    return '{"mode":"' + (Get-ModeLabel $mode) + '","proxy-mode":"' + $mode +
        '","running":' + $running + ',"allowed":["off","tun"]' + ',"secret":"' + $secret + '"' + $mixed + '}'
}

# 写：把页面上的代理类型落成 proxy-mode，重启孩子。成功返回 $true。
function Switch-Mode([string]$Label) {
    $target = Get-ModeFromLabel $Label
    if (-not $target) {
        Write-Note "代理类型只能是 off / tun / tproxy（收到 '$Label'）"
        return $false
    }
    if ($target -eq 'router') {
        Write-Note 'Windows 上没有 tproxy：网关形态要 iptables，只有 Linux 有'
        return $false
    }
    if ((Get-Mode) -eq $target -and (Get-RunningPid)) { return $true }
    if ($target -eq 'pc') {
        # 没提权时别切：先杀掉正在跑的 off 内核、再让 pc 撞 5 次、再回退，白白折腾 4 秒。
        $blocked = Get-TunBlockReason
        if ($blocked) {
            Write-Note "不切 tun：$blocked"
            return $false
        }
    }

    $hold = Join-Path $DATA 'switching'
    New-Item -ItemType File -Force -Path $hold | Out-Null
    try {
        Set-ModeCache $target
        $null = Stop-Meow
        if (-not (Apply-Settings (Get-Mode))) { return $false }
        # 切形态时 state 已经指向新形态了，但旧形态可能刚留下路由/DNS：按目标形态再收一遍
        # （网卡还在的话 Reset-NetworkState 自己也会认出来）。
        Reset-NetworkState $target
        if ($target -eq 'pc') {
            try { $null = Save-DnsState } catch { Write-Note "备份网卡 DNS 失败：$($_.Exception.Message)" }
        }
        return [bool](Start-WithFallback)
    } catch {
        # 切形态时任何一步抛异常都不能让服务直接退出：先尽量回到 off，保住
        # meow 进程和页面通道。真正的失败原因留在日志里，页面按回退结果展示。
        Write-Note "切换代理类型失败：$($_.Exception.Message)"
        $fallback = $false
        try {
            $null = Stop-Meow
            Set-ModeCache 'off'
            if (Apply-Settings 'off') {
                $fallback = [bool](Start-MeowChild)
            }
        } catch {
            Write-Note "回退 off 也失败：$($_.Exception.Message)"
        }
        return $fallback
    } finally {
        Remove-Item -LiteralPath $hold -ErrorAction SilentlyContinue
    }
}

# 导入一份旧的 config.yaml：只取 proxies / proxy-groups / rules 三块，合进运行时那份。
# 我们自己的 config 不动、订阅列表也不动。导入完让 meow 自己认一遍，认不了就退回原来那份。
function Import-Config($Arguments) {
    # yaml 可能是内容原文，也可能是宿主把上传物化之后的 {"$blob": id, "path": "…"}。
    $value = $null
    if ($Arguments) {
        if ($Arguments -is [System.Collections.IDictionary]) {
            if ($Arguments.Contains('yaml')) { $value = $Arguments['yaml'] }
        } elseif ($Arguments.PSObject.Properties['yaml']) {
            $value = $Arguments.yaml
        }
    }
    $source = ''
    if ($value -is [string]) {
        $source = $value
    } elseif ($value -is [System.Collections.IDictionary]) {
        if ($value.Contains('path')) { $source = [string]$value['path'] }
    } elseif ($value -and $value.PSObject.Properties['path']) {
        $source = [string]$value.path
    }
    if (-not $source) { return @{ Text = '{"ok":false,"error":"没有收到 yaml 字段（配置内容）"}'; Error = $false } }
    if (-not (Test-Path -LiteralPath $RENDER -PathType Leaf)) {
        return @{ Text = '{"ok":false,"error":"缺少 meow-cfg（打包时没放进 payload/bin？）"}'; Error = $false }
    }
    if (-not (Test-Path -LiteralPath $RUNTIME -PathType Leaf)) {
        return @{ Text = '{"ok":false,"error":"还没有 data\\config.yaml：先 start 一次再导入"}'; Error = $false }
    }
    $from = $source
    if ($value -is [string]) {
        $from = Join-Path $DATA 'import.upload.yaml'
        Write-Utf8 $from $value
    }
    $backup = Join-Path $DATA 'import.backup.yaml'
    Copy-Item -LiteralPath $RUNTIME -Destination $backup -Force
    $result = Invoke-NativeCapture $RENDER @('import', '--config', $CONFIG, '--runtime', $RUNTIME, '--data', $DATA, '--from', $from)
    $out = $result.Output
    $code = $result.Code
    if ($value -is [string]) { Remove-Item -LiteralPath $from -ErrorAction SilentlyContinue }
    if ($code -ne 0) {
        Copy-Item -LiteralPath $backup -Destination $RUNTIME -Force
        Remove-Item -LiteralPath $backup -ErrorAction SilentlyContinue
        $why = ($out | Out-String).Trim()
        $why = $why.Replace('"', "'").Replace("`r", ' ').Replace("`n", ' ')
        return @{ Text = ('{"ok":false,"error":"' + $why + '"}'); Error = $false }
    }
    $verify = Invoke-NativeCapture $MEOW @('-d', $DATA, '-f', $RUNTIME, '-t')
    $check = $verify.Output
    if ($verify.Code -ne 0) {
        Copy-Item -LiteralPath $backup -Destination $RUNTIME -Force
        Remove-Item -LiteralPath $backup -ErrorAction SilentlyContinue
        $why = (($check | Select-Object -First 3) | Out-String).Trim()
        $why = $why.Replace('"', "'").Replace("`r", ' ').Replace("`n", ' ')
        return @{ Text = ('{"ok":false,"error":"导入的配置 meow 不认（' + $why + '），已经退回原来那份"}'); Error = $false }
    }
    Remove-Item -LiteralPath $backup -ErrorAction SilentlyContinue
    return @{ Text = (($out | Out-String).Trim()); Error = $false }
}

function Invoke-Capability($Name, $Arguments) {
    try {
        if ($Name -eq 'import') { return (Import-Config $Arguments) }
        if ($Name -eq 'tray_state') {
            return @{ Text = ('{"checked":{"mode":"' + (Get-ModeLabel (Get-Mode)) + '"}}'); Error = $false }
        }
        if ($Name -ne 'mode') { return @{ Text = "unknown tool: $Name"; Error = $true } }
        $label = ''
        # 宿主给的是 ConvertFrom-Json 的 PSCustomObject，测试里给的是 hashtable，两种都认。
        if ($Arguments) {
            if ($Arguments -is [System.Collections.IDictionary]) {
                if ($Arguments.Contains('mode')) { $label = [string]$Arguments['mode'] }
            } elseif ($Arguments.PSObject.Properties['mode']) {
                $label = [string]$Arguments.mode
            }
        }
        if (-not $label) { return (Get-ModeJson) }
        $blocked = ''
        if ((Get-ModeFromLabel $label) -eq 'pc') { $blocked = Get-TunBlockReason }
        if ($blocked) {
            # 页面靠「返回的 mode 和想要的不一样」展示回退；把原因一并带回去，别只让它说
            # 「见日志」。这里不落 state、也不重启：内核都没动过，按钮可以立刻恢复。
            Write-Note "不切 tun：$blocked"
            $note = $blocked.Replace('\', '\\').Replace('"', '\"')
            return @{ Text = ('{"mode":"' + (Get-ModeLabel (Get-Mode)) + '","note":"' + $note + '"}'); Error = $false }
        }
        if (-not (Switch-Mode $label)) { return @{ Text = '切换代理类型失败（原因见日志）'; Error = $true } }
        return (Get-ModeJson)
    } catch {
        # 能力钩子是服务里的一个调用，不能因为一次切换/导入把整个服务带走。
        Write-Note "能力 $Name 失败：$($_.Exception.Message)"
        $why = $_.Exception.Message.Replace('"', "'").Replace("`r", ' ').Replace("`n", ' ')
        return @{ Text = ('{"ok":false,"error":"' + $why + '"}'); Error = $true }
    }
}

# 收尾：进程已经不在时要做的事。强杀和断电都会留下这些东西（pidfile、auto-route 装的
# 路由、被 meow 改成 loopback 的网卡 DNS），所以 stop 钩子和每次 start 之前都跑一遍。
# 这里不发任何信号：宿主负责终止，pidfile 里的 pid 可能早就被复用了。
function Stop-Cleanup {
    Remove-Item -LiteralPath $PIDFILE -ErrorAction SilentlyContinue
    # 收尾要看「上一次碰没碰过 TUN」：off 形态起停都不该扫路由、枚举网卡 DNS。
    Reset-NetworkState ''
}

# 结束孩子进程：只给「我们自己要重启它」的路径用（切代理类型、通道结束）。宿主停止
# 插件时不走这里——它先杀完整棵树，然后 stop 钩子跑 Stop-Cleanup。
function Stop-Meow {
    $procId = Get-RunningPid
    if (-not $procId) {
        Stop-Cleanup
        Write-Output 'not running'
        return
    }
    try { Stop-Process -Id $procId -Force -ErrorAction Stop } catch { }
    for ($i = 0; $i -lt 10; $i++) {
        if (-not (Get-Process -Id $procId -ErrorAction SilentlyContinue)) { break }
        Start-Sleep -Milliseconds 300
    }
    Stop-Cleanup
    Write-Output "stopped (pid $procId)"
}

function Show-Status {
    $mode = 'off'
    if (Test-Path -LiteralPath $STATE -PathType Leaf) { $mode = Get-Mode }

    $tun = $false
    $mixed = ''
    if (Test-Path -LiteralPath $CONFIG -PathType Leaf) {
        $tun = ((Get-BlockScalar $CONFIG 'tun' 'enable') -eq 'true')
        $mixed = Get-ConfigValue $CONFIG 'mixed-port'
        if ($mixed -eq 'null') { $mixed = '' }
    }
    $pidValue = Get-RunningPid
    $tunJson = if ($tun) { 'true' } else { 'false' }
    $mixedJson = ''
    if ($mixed -match '^\d+$') { $mixedJson = ',"mixed-port":' + $mixed }
    $proxyJson = ',"proxy":"' + (Get-ModeLabel $mode) + '"'
    # 两个分支只差前半句，信封只写一次。
    $head = if ($pidValue) { '"running":true,"pid":' + $pidValue } else { '"running":false' }
    Write-Output ('{' + $head + ',"mode":"' + $mode + '"' + $proxyJson + ',"controller":"127.0.0.1:9090","tun":' + $tunJson + $mixedJson + '}')
}

function Show-Mode {
    Write-Output "config: $STATE"
    Write-Output "meow  : $CONFIG"
    Write-Output "runtime: $RUNTIME"
    Write-Output ("mode  : " + (Get-Mode))
    if (Test-Path -LiteralPath $CONFIG -PathType Leaf) {
        Write-Output ("tun   : " + (Get-BlockScalar $CONFIG 'tun' 'enable'))
        Write-Output ("dns   : " + (Get-BlockScalar $CONFIG 'dns' 'enhanced-mode'))
        Write-Output ("mixed : " + (Get-ConfigValue $CONFIG 'mixed-port'))
    }
    Write-Output "meow  : $MEOW"
    Write-Output "data  : $DATA"
}

switch ($Action) {
    'start' {
        Prepare-Config
        $mode = Get-Mode
        if (-not (Apply-Settings $mode)) { exit 1 }
        $running = Get-RunningPid
        if ($running) {
            Write-Note "already running (pid $running)"
            exit 1
        }
        if (-not (Test-Path -LiteralPath $SDK)) {
            Write-Note "缺少通道 SDK（$SDK），页面上的代理类型开关不可用"
            exit 1
        }
        # 上一次被强杀留下的路由和 loopback DNS 先清掉，否则新的 tun 起来也接管不了，
        # 而且残留的 DNS 会让这台机器看起来“彻底断网”。off 形态这两样都不会有，
        # Reset-NetworkState 问一句就返回（省掉 0.9 s 的 CIM 冷启动）。
        Reset-NetworkState $mode
        # 只有 pc 形态会让 meow 去改网卡 DNS；off 形态没必要枚举一遍再写备份。
        if ($mode -eq 'pc') {
            try { $null = Save-DnsState } catch { Write-Note "备份网卡 DNS 失败：$($_.Exception.Message)" }
        }
        Remove-Item -LiteralPath (Join-Path $DATA 'switching') -ErrorAction SilentlyContinue
        if (-not (Start-WithFallback)) { exit 1 }
        Start-Watchdog
        # 常驻：从 stdin 收帧、往 stdout 回结果，直到宿主 shutdown（或看门狗结束本进程）。
        try {
            Invoke-SvcdPlugin -Handler ${function:Invoke-Capability} -Capabilities @('mode', 'import', 'tray_state')
        } finally {
            $null = Stop-Meow
        }
        exit 0
    }
    'stop' {
        # 宿主负责终止（Windows 直接强杀整棵树），到这里时看护进程和 meow 都已经不在：
        # 只收尾，不杀进程。
        Stop-Cleanup
        Write-Output 'stopped'
        exit 0
    }
    'status' {
        Show-Status
        exit 0
    }
    'mode' {
        Prepare-Config
        # 先把受管键写一遍（和 start 一样），再渲染，打印出来的就是 meow 实际要用的配置。
        $mode = Get-Mode
        if (-not (Apply-Settings $mode)) { exit 1 }
        if (-not (Render-Runtime)) { exit 1 }
        Show-Mode
        exit 0
    }
    default {
        Write-Note "usage: meow.ps1 start|stop|status|mode"
        exit 2
    }
}

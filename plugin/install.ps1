# Installs Colchis from its GitHub release.
#   irm https://draconitic.com/colchis/install.ps1 | iex
# COLCHIS_BIN_DIR chooses the folder, COLCHIS_VERSION a version such as 0.2.0.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$dir = if ($env:COLCHIS_BIN_DIR) { $env:COLCHIS_BIN_DIR } else { "$env:LOCALAPPDATA\Programs\colchis" }
$file = 'colchis-windows-x86_64.tar.gz'
$from = 'https://github.com/draconitic-labs/colchis/releases'
$from = if ($env:COLCHIS_VERSION) { "$from/download/v$env:COLCHIS_VERSION" } else { "$from/latest/download" }

$tmp = Join-Path ([IO.Path]::GetTempPath()) "colchis-$PID"
New-Item -ItemType Directory -Force $tmp, $dir | Out-Null
try {
    Invoke-WebRequest -UseBasicParsing "$from/$file" -OutFile "$tmp\$file"
    Invoke-WebRequest -UseBasicParsing "$from/$file.sha256" -OutFile "$tmp\sum"
    $want = ((Get-Content "$tmp\sum" -Raw) -split '\s+')[0]
    if ((Get-FileHash "$tmp\$file" -Algorithm SHA256).Hash -ne $want) { throw "The checksum of $file does not match." }
    & "$env:SystemRoot\System32\tar.exe" -xzf "$tmp\$file" -C $dir colchis.exe
    if ($LASTEXITCODE) { throw "Could not unpack $file." }
} finally {
    Remove-Item -Recurse -Force $tmp
}

$user = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($user -split ';') -notcontains $dir) {
    [Environment]::SetEnvironmentVariable('Path', "$user;$dir".TrimStart(';'), 'User')
}
if (($env:Path -split ';') -notcontains $dir) { $env:Path += ";$dir" }

"$(& "$dir\colchis.exe" --version) is in $dir, and that folder is on your PATH."
''
'  colchis https://www.rfc-editor.org/rfc/rfc9110.html --find "what does 422 mean"'
'  colchis get pypi.package numpy'
''
'For an agent:'
''
'  claude mcp add -s user colchis -- colchis mcp'
'  codex mcp add colchis -- colchis mcp'

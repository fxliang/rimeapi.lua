param(
  [Parameter(Mandatory = $true)]
  [ValidateSet('x64', 'x86')]
  [string]$Architecture
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$source = Join-Path $root 'LuaJIT/src'
if (-not (Test-Path (Join-Path $source 'msvcbuild.bat'))) {
  throw "Missing LuaJIT submodule at $source; initialize it with 'git submodule update --init LuaJIT'."
}
if (-not $env:INCLUDE) {
  throw 'Building LuaJIT requires an initialized Visual Studio developer environment.'
}
if ($env:VSCMD_ARG_TGT_ARCH -and $env:VSCMD_ARG_TGT_ARCH -ne $Architecture) {
  throw "Visual Studio environment targets $($env:VSCMD_ARG_TGT_ARCH), but -Architecture is $Architecture. Open the matching VS developer prompt."
}

Push-Location $source
try {
  & cmd.exe /d /c 'msvcbuild.bat static'
  if ($LASTEXITCODE -ne 0) { throw 'LuaJIT static runtime build failed' }
  Copy-Item (Join-Path $source 'luajit.exe') (Join-Path $root 'luajit.exe') -Force
}
finally {
  Pop-Location
}

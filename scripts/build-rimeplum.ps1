param(
  [Parameter(Mandatory = $true)]
  [ValidateSet('x64', 'x86')]
  [string]$Architecture
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'rust/rimeplum/Cargo.toml'
$target = if ($Architecture -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'i686-pc-windows-msvc' }
$luaTargetDir = Join-Path $root "build/rimeplum/$Architecture-lua54"
$luaJitTargetDir = Join-Path $root "build/rimeplum/$Architecture-luajit"
$cliDir = Join-Path $root 'rust/rime-cli'
$patchFile = Join-Path $root 'rime-cli-ssl-revoke-best-effort.patch'

if (-not (Test-Path (Join-Path $cliDir 'crates/rime-plum/Cargo.toml'))) {
  throw "Missing rime-cli submodule at $cliDir; initialize submodules with 'git submodule update --init --recursive'"
}

# Apply local submodule patches for the build, then restore the submodule.
$patchApplied = $false
if (Test-Path $patchFile) {
  & git -C $cliDir apply --reverse --check $patchFile 1>$null 2>$null
  if ($LASTEXITCODE -eq 0) {
    Write-Host "build-rimeplum: patch already applied: $(Split-Path -Leaf $patchFile)"
  } else {
    & git -C $cliDir apply --check $patchFile 1>$null 2>$null
    if ($LASTEXITCODE -ne 0) { throw "Cannot apply patch: $patchFile" }
    & git -C $cliDir apply $patchFile 1>$null 2>$null
    if ($LASTEXITCODE -ne 0) { throw "Failed to apply patch: $patchFile" }
    $patchApplied = $true
    Write-Host "build-rimeplum: applied $(Split-Path -Leaf $patchFile)"
  }
}

try {
  $output = Join-Path $root 'build/rimeplum/package'
  if (-not (Test-Path (Join-Path $root 'lua5.4.lib'))) {
    throw "Missing static Lua library: lua5.4.lib. Build the Lua runtime before building rimeplum."
  }
  $luaJitSource = Join-Path $root 'LuaJIT/src'
  if (-not (Test-Path (Join-Path $luaJitSource 'msvcbuild.bat'))) {
    throw "Missing LuaJIT submodule at $luaJitSource; initialize it with 'git submodule update --init LuaJIT'."
  }
  if (-not $env:INCLUDE) {
    throw 'Building LuaJIT requires an initialized Visual Studio developer environment. Run this script from a VS developer PowerShell.'
  }
  if ($env:VSCMD_ARG_TGT_ARCH -and $env:VSCMD_ARG_TGT_ARCH -ne $Architecture) {
    throw "Visual Studio environment targets $($env:VSCMD_ARG_TGT_ARCH), but -Architecture is $Architecture. Open the matching VS developer prompt."
  }
  $luaJitLibDir = Join-Path $root 'LuaJIT-static'
  New-Item -ItemType Directory -Force -Path $luaJitLibDir | Out-Null
  New-Item -ItemType Directory -Force -Path $output | Out-Null
  rustup target add $target

  $env:LUA_LIB_NAME = 'lua5.4'
  $env:LUA_LIB = $root
  $env:LUA_LINK = 'static'
  cargo build --manifest-path $manifest --release --target $target --target-dir $luaTargetDir `
    --config "target.$target.rustflags=['-Ctarget-feature=+crt-static']"
  if ($LASTEXITCODE -ne 0) { throw 'Lua 5.4 rimeplum build failed' }
  $built = Join-Path $luaTargetDir "$target/release/rimeplum.dll"
  Copy-Item $built (Join-Path $output 'rimeplum_lua.dll') -Force
  Copy-Item $built (Join-Path $root 'rimeplum_lua.dll') -Force

  Push-Location $luaJitSource
  try {
    & cmd.exe /d /c 'msvcbuild.bat static'
    if ($LASTEXITCODE -ne 0) { throw 'LuaJIT static library build failed' }
    Copy-Item (Join-Path $luaJitSource 'lua51.lib') (Join-Path $luaJitLibDir 'lua51.lib') -Force
    Copy-Item (Join-Path $luaJitSource 'luajit.exe') (Join-Path $output 'luajit.exe') -Force
    Copy-Item (Join-Path $luaJitSource 'luajit.exe') (Join-Path $root 'luajit.exe') -Force
  }
  finally {
    Pop-Location
  }

  $env:LUA_LIB_NAME = 'lua51'
  $env:LUA_LIB = $luaJitLibDir
  $env:LUA_LINK = 'static'

  cargo build --manifest-path $manifest --release --target $target --target-dir $luaJitTargetDir `
    --no-default-features --features luajit `
    --config "target.$target.rustflags=['-Ctarget-feature=+crt-static']"
  if ($LASTEXITCODE -ne 0) { throw 'LuaJIT rimeplum rebuild failed' }
  $luaJitBuilt = Join-Path $luaJitTargetDir "$target/release/rimeplum.dll"
  Copy-Item $luaJitBuilt (Join-Path $output 'rimeplum_luajit.dll') -Force
  Copy-Item $luaJitBuilt (Join-Path $root 'rimeplum_luajit.dll') -Force
}
finally {
  if ($patchApplied) {
    & git -C $cliDir apply --reverse $patchFile 1>$null 2>$null
  }
}

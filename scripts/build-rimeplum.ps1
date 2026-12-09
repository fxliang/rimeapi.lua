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

if (-not (Test-Path (Join-Path $cliDir 'crates/rime-plum/Cargo.toml'))) {
  throw "Missing rime-cli submodule at $cliDir; initialize submodules with 'git submodule update --init --recursive'"
}

$output = Join-Path $root 'build/rimeplum/package'
foreach ($library in @('lua5.4.lib', 'LuaJIT-static/lua51.lib')) {
  if (-not (Test-Path (Join-Path $root $library))) {
    throw "Missing static Lua library: $library. Build the Lua runtimes before building rimeplum."
  }
}
New-Item -ItemType Directory -Force -Path $output | Out-Null
rustup target add $target

$env:LUA_LIB_NAME = 'lua5.4'
$env:LUA_LIB = $root
$env:LUA_LINK = 'static'
cargo build --manifest-path $manifest --release --target $target --target-dir $luaTargetDir
if ($LASTEXITCODE -ne 0) { throw 'Lua 5.4 rimeplum build failed' }
Copy-Item (Join-Path $luaTargetDir "$target/release/rimeplum.dll") (Join-Path $output 'rimeplum_lua.dll') -Force

$env:LUA_LIB_NAME = 'lua51'
$env:LUA_LIB = Join-Path $root 'LuaJIT-static'
$env:LUA_LINK = 'static'

cargo build --manifest-path $manifest --release --target $target --target-dir $luaJitTargetDir `
  --no-default-features --features luajit
if ($LASTEXITCODE -ne 0) { throw 'LuaJIT rimeplum rebuild failed' }
Copy-Item (Join-Path $luaJitTargetDir "$target/release/rimeplum.dll") (Join-Path $output 'rimeplum_luajit.dll') -Force

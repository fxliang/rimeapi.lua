param(
  [Parameter(Mandatory = $true)]
  [ValidateSet('x64', 'x86')]
  [string]$Architecture
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'rust/rime-assistant/Cargo.toml'
$target = if ($Architecture -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'i686-pc-windows-msvc' }
$targetDir = Join-Path $root "build/rime-assistant/$Architecture"
rustup target add $target
if ($LASTEXITCODE -ne 0) { throw 'Cannot install Rust target' }
cargo test --locked --manifest-path $manifest --target $target --target-dir $targetDir `
  --config "target.$target.rustflags=['-Ctarget-feature=+crt-static']"
if ($LASTEXITCODE -ne 0) { throw 'rime-assistant tests failed' }
cargo build --locked --release --manifest-path $manifest --target $target --target-dir $targetDir `
  --config "target.$target.rustflags=['-Ctarget-feature=+crt-static']"
if ($LASTEXITCODE -ne 0) { throw 'rime-assistant build failed' }
Copy-Item (Join-Path $targetDir "$target/release/rime-assistant.exe") (Join-Path $root 'rime-assistant.exe') -Force

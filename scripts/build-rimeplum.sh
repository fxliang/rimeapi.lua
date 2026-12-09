#!/usr/bin/env sh
# Build the rimeplum Lua modules for both Lua 5.4 and LuaJIT.
#
# The Rust crate lives in rust/rimeplum and reuses the rime-plum crate from a
# sibling checkout (default: ../rime-cli/crates/rime-plum).
#
# Outputs (next to this repository's Lua files):
#   rimeplum_lua.so/.dylib/.dll      Lua 5.4
#   rimeplum_luajit.so/.dylib/.dll   LuaJIT
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
crate="$root/rust/rimeplum"
manifest="$crate/Cargo.toml"

if ! command -v cargo >/dev/null 2>&1; then
  echo "build-rimeplum: cargo not found in PATH" >&2
  exit 1
fi

if [ ! -f "$manifest" ]; then
  echo "build-rimeplum: missing manifest: $manifest" >&2
  exit 1
fi

case "$(uname -s)" in
  Darwin)
    libext=dylib
    libprefix=lib
    ;;
  MINGW* | MSYS* | CYGWIN*)
    libext=dll
    libprefix=
    ;;
  *)
    libext=so
    libprefix=lib
    ;;
esac

profile=${RIMEPLUM_PROFILE:-release}
if [ "$profile" = release ]; then
  profile_flag=--release
  profile_dir=release
else
  profile_flag=
  profile_dir=debug
fi

build() {
  name=$1
  shift
  # shellcheck disable=SC2086
  case "$(uname -s)" in
    Darwin)
      cargo rustc --manifest-path "$manifest" $profile_flag \
        --target-dir "$root/build/rimeplum/$name" "$@" -- \
        -C link-arg=-undefined -C link-arg=dynamic_lookup
      ;;
    MINGW* | MSYS* | CYGWIN*)
      LUA_LIB_NAME=lua51 LUA_LIB="$root/LuaJIT/src" cargo build \
        --manifest-path "$manifest" $profile_flag \
        --target-dir "$root/build/rimeplum/$name" "$@"
      ;;
    *)
      cargo build --manifest-path "$manifest" $profile_flag \
        --target-dir "$root/build/rimeplum/$name" "$@"
      ;;
  esac
}

copy_module() {
  name=$1
  output=$2
  src="$root/build/rimeplum/$name/$profile_dir/${libprefix}rimeplum.$libext"
  if [ ! -f "$src" ]; then
    echo "build-rimeplum: expected artifact not found: $src" >&2
    exit 1
  fi
  cp "$src" "$root/$output"
  echo "built $output"
}

build lua54
case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*) ;;
  *) copy_module lua54 "rimeplum_lua.$libext" ;;
esac

build luajit --no-default-features --features luajit
copy_module luajit "rimeplum_luajit.$libext"

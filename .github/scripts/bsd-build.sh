#!/usr/bin/env bash
set -euo pipefail

case "${TARGET:?set TARGET to a BSD Rust target}" in
  x86_64-unknown-freebsd)
    os=freebsd
    bsd_arch=amd64
    machine='Advanced Micro Devices X86-64'
    loader=/libexec/ld-elf.so.1
    libc=libc.so.7 ;;
  aarch64-unknown-freebsd)
    os=freebsd
    bsd_arch=arm64
    machine=AArch64
    loader=/libexec/ld-elf.so.1
    libc=libc.so.7 ;;
  x86_64-unknown-netbsd)
    os=netbsd
    bsd_arch=amd64
    machine='Advanced Micro Devices X86-64'
    loader=/libexec/ld.elf_so
    libc=libc.so.12 ;;
  *) echo "Unsupported BSD target: $TARGET" >&2; exit 2 ;;
esac

if ! command -v clang >/dev/null 2>&1 || ! command -v ld.lld >/dev/null 2>&1; then
  if command -v apt-get >/dev/null 2>&1; then
    sudo apt-get update -qq
    sudo apt-get install -y -qq clang lld
  else
    echo "clang and ld.lld are required to cross-compile $TARGET" >&2
    exit 1
  fi
fi

if [[ $os == freebsd ]]; then
  release=14.4-RELEASE
else
  release=10.2
fi

work=$(mktemp -d)
stage=""
trap 'rm -rf "$work" ${stage:+"$stage"}' EXIT

cache_root="${BSD_SYSROOT_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/p2p-vpn-bsd-sysroot}"
sysroot="$cache_root/$TARGET-$release"

if [[ ! -f "$sysroot/.ready" ]]; then
  mkdir -p "$cache_root"
  stage=$(mktemp -d "$cache_root/.stage.XXXXXX")
  if [[ $os == freebsd ]]; then
    url="https://download.freebsd.org/releases/$bsd_arch/$release/base.txz"
    echo "Fetching FreeBSD $release ($bsd_arch) sysroot..."
    curl -fsSL "$url" -o "$work/base.txz"
    tar -xJf "$work/base.txz" -C "$stage" \
      ./lib ./usr/lib ./usr/include ./libexec/ld-elf.so.1
    rm -f "$work/base.txz"
  else
    base_url="https://cdn.netbsd.org/pub/NetBSD/NetBSD-$release/$bsd_arch/binary/sets"
    echo "Fetching NetBSD $release ($bsd_arch) sysroot..."
    curl -fsSL "$base_url/base.tar.xz" -o "$work/base.tar.xz"
    tar -xJf "$work/base.tar.xz" -C "$stage" \
      ./lib ./usr/lib ./usr/include
    rm -f "$work/base.tar.xz"
    curl -fsSL "$base_url/comp.tar.xz" -o "$work/comp.tar.xz"
    tar -xJf "$work/comp.tar.xz" -C "$stage" \
      ./usr/include ./usr/lib
    rm -f "$work/comp.tar.xz"
  fi

  # Rewrite absolute symlinks inside the extracted sysroot (e.g. usr/lib/libfoo.so -> /lib/libfoo.so.N)
  # so both clang and lld resolve them cleanly inside $sysroot.
  find "$stage" -type l | while IFS= read -r link; do
    dest=$(readlink "$link")
    if [[ $dest == /* ]]; then
      rel=$(realpath --relative-to="$(dirname "$link")" "$stage$dest" 2>/dev/null || true)
      if [[ -n $rel ]]; then
        ln -sfn "$rel" "$link"
      fi
    fi
  done

  rm -rf "$sysroot"
  mv "$stage" "$sysroot"
  stage=""
  touch "$sysroot/.ready"
else
  echo "Using cached $os $release ($bsd_arch) sysroot: $sysroot"
fi

wrapper="$work/cc-wrapper.sh"
cat > "$wrapper" <<EOF
#!/usr/bin/env bash
exec clang --target=$TARGET --sysroot="$sysroot" -fuse-ld=lld "\$@"
EOF
chmod +x "$wrapper"

ar_bin=$(command -v llvm-ar || command -v ar)
target_env_lower=${TARGET//-/_}
target_env_upper=$(printf '%s' "$target_env_lower" | tr '[:lower:]' '[:upper:]')

export "CC_${target_env_lower}=$wrapper"
export "AR_${target_env_lower}=$ar_bin"
export "CARGO_TARGET_${target_env_upper}_LINKER=$wrapper"

cargo build --release --locked --bin p2p-vpn --target "$TARGET" --target-dir target

elf=$(LC_ALL=C readelf -WhldAV "target/$TARGET/release/p2p-vpn")
grep -E 'OS/ABI:|Machine:|Requesting program interpreter:|NEEDED' <<<"$elf"
require() {
  if [[ $elf != *"$1"* ]]; then
    echo "Expected $1 in $TARGET ELF metadata" >&2
    exit 1
  fi
}
require "Requesting program interpreter: $loader]"
require "Shared library: [$libc]"
grep -Eq "Machine: +$machine$" <<<"$elf"
if [[ $os == freebsd ]]; then
  require "OS/ABI:                            UNIX - FreeBSD"
fi

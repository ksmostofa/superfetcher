#!/bin/sh
# Installs the latest superfetcher into ~/.local/bin after checking its checksum.
#   curl -fsSL https://raw.githubusercontent.com/ksmostofa/superfetcher/main/install.sh | sh
set -eu
repo=ksmostofa/superfetcher
to=${SUPERFETCHER_BIN:-$HOME/.local/bin}
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) target=x86_64-unknown-linux-musl ;;
  Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-musl ;;
  Linux-armv7* | Linux-armv8l) target=armv7-unknown-linux-musleabihf ;;
  Linux-armv6*) target=arm-unknown-linux-musleabihf ;;
  Linux-i?86) target=i686-unknown-linux-musl ;;
  Linux-riscv64) target=riscv64gc-unknown-linux-musl ;;
  FreeBSD-amd64) target=x86_64-unknown-freebsd ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  *) echo "No ready-made build for $(uname -sm). With Rust: cargo install --git https://github.com/$repo" >&2; exit 1 ;;
esac
file=superfetcher-$target.tar.gz
from=https://github.com/$repo/releases/latest/download
tmp=$(mktemp -d)
cd "$tmp"
get() { if command -v curl >/dev/null; then curl -fsSLO "$1"; elif command -v wget >/dev/null; then wget -q "$1"; else fetch -q "$1"; fi; }
get "$from/$file"
get "$from/SHA256SUMS"
want=$(grep " $file\$" SHA256SUMS | cut -d' ' -f1)
got=$( (sha256sum "$file" 2>/dev/null || shasum -a 256 "$file" 2>/dev/null || sha256 -q "$file") | cut -d' ' -f1)
if [ -z "$want" ] || [ "$want" != "$got" ]; then
  echo "The download does not match its checksum. Nothing was installed." >&2
  exit 1
fi
tar xzf "$file"
mkdir -p "$to"
install -m 755 "superfetcher-$target/superfetcher" "$to/superfetcher"
echo "Installed $("$to/superfetcher" --version) in $to"
case ":$PATH:" in *":$to:"*) ;; *) echo "Add $to to your PATH to run it by name." ;; esac
"$to/superfetcher" setup
echo
echo "Open it from your app menu, or run: superfetcher app"

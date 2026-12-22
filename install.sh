#!/bin/sh
# Installs the latest superfetcher into ~/.local/bin after checking its checksum.
#   curl -fsSL https://raw.githubusercontent.com/ksmostofa/superfetcher/main/install.sh | sh
set -eu
repo=ksmostofa/superfetcher
to=${SUPERFETCHER_BIN:-$HOME/.local/bin}
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) target=x86_64-unknown-linux-musl ;;
  Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-musl ;;
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  *) echo "No ready-made build for $(uname -sm). With Rust: cargo install --git https://github.com/$repo" >&2; exit 1 ;;
esac
file=superfetcher-$target.tar.gz
from=https://github.com/$repo/releases/latest/download
tmp=$(mktemp -d)
cd "$tmp"
curl -fsSLO "$from/$file"
curl -fsSLO "$from/SHA256SUMS"
want=$(grep " $file\$" SHA256SUMS | cut -d' ' -f1)
got=$( (sha256sum "$file" 2>/dev/null || shasum -a 256 "$file") | cut -d' ' -f1)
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

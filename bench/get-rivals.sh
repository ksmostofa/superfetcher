#!/bin/sh
# Fetches the other downloaders (x86_64 Linux) into the folder $1.
# curl, wget, aria2, axel and Chrome come from the system.
set -eu
mkdir -p "$1/surge" "$1/hydra" "$1/fluxdown" "$1/gopeed"; cd "$1"
get() { curl -fsSL -o "$1" "$2"; echo "$3  $1" | sha256sum -c -; }
get surge.tgz https://github.com/SurgeDM/Surge/releases/download/v0.13.1/Surge_0.13.1_linux_amd64.tar.gz a050169ebb42994213caed0a3095c85b9c7853ebaf3823ff70c79328388c48f4
get hydra.tgz https://github.com/ja7ad/hydra/releases/download/v1.2.0/hydra-cli-1.2.0-linux-amd64.tar.gz 9d766651667cceff6308f00c6d7d2e6f9b4ce16ab730a538ba96b8101ff3aa6a
get flux.tgz https://github.com/zerx-lab/FluxDown/releases/download/v0.6.14/FluxDown-CLI-0.6.14-linux-x64.tar.gz 5b0a4efc2d007a551d95c89f9cdccb0da11a6b419328049ecf06febe16769082
tar xzf surge.tgz -C surge; tar xzf hydra.tgz -C hydra; tar xzf flux.tgz -C fluxdown
# Gopeed has a command line but no ready-made file for it
if command -v go >/dev/null; then
  git clone -q --depth 1 -b v2.0.0 https://github.com/GopeedLab/gopeed gopeed-src
  (cd gopeed-src && go build -o ../gopeed/gopeed ./cmd/gopeed) || echo "Gopeed could not be built"
fi
# Free Download Manager is closed: this is the maker's own package, unpacked. The address always gives
# the newest version, so a different sum is not a fault, but it is another program than the one we tested.
if command -v dpkg-deb >/dev/null; then
  curl -fsSL -o fdm.deb https://files2.freedownloadmanager.org/6/latest/freedownloadmanager.deb
  echo "7313eb2ba7096df50b17519049024df702f9eef093389db60bc63a6753b8fa60  fdm.deb" | sha256sum -c - || echo "FDM is newer than 6.37.0.7199"
  dpkg-deb -f fdm.deb Version; dpkg-deb -x fdm.deb fdm
fi

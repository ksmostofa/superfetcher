#!/bin/sh
# Fetches the other downloaders (x86_64 Linux) into the folder $1.
# curl, wget, aria2, axel and Chrome come from the system.
set -eu
mkdir -p "$1/surge" "$1/hydra" "$1/fluxdown" "$1/gopeed" "$1/mdm" "$1/aria2next"; cd "$1"
get() { curl -fsSL -o "$1" "$2"; echo "$3  $1" | sha256sum -c -; }
get surge.tgz https://github.com/SurgeDM/Surge/releases/download/v0.13.1/Surge_0.13.1_linux_amd64.tar.gz a050169ebb42994213caed0a3095c85b9c7853ebaf3823ff70c79328388c48f4
get hydra.tgz https://github.com/ja7ad/hydra/releases/download/v1.2.0/hydra-cli-1.2.0-linux-amd64.tar.gz 9d766651667cceff6308f00c6d7d2e6f9b4ce16ab730a538ba96b8101ff3aa6a
get flux.tgz https://github.com/zerx-lab/FluxDown/releases/download/v0.6.14/FluxDown-CLI-0.6.14-linux-x64.tar.gz 5b0a4efc2d007a551d95c89f9cdccb0da11a6b419328049ecf06febe16769082
get mdm.tgz https://github.com/ZuanCrisp/Mister-Download-Manager/releases/download/v0.6.1/MisterDownloadManager-0.6.1-linux-x86_64.tar.gz b2b35b757d575698e91cba8f940cd8004ef84616f9d55d6b4896d8fc8c49d5e0
get aria2next/aria2-next-3.1.5-linux-x86_64 https://github.com/AnInsomniacy/aria2-next/releases/download/v3.1.5/aria2-next-3.1.5-linux-x86_64 628dc97a0b467e108050e8a454b88ec9e94014605bbc1145a458a9a2de64f119
chmod +x aria2next/*; tar xzf mdm.tgz -C mdm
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
# Internet Download Manager is for Windows, so it runs in Wine: same files for everyone, no screen needed.
get wine.tar.xz https://github.com/Kron4ek/Wine-Builds/releases/download/11.23/wine-11.23-amd64-wow64.tar.xz 9f5cda8a0f5f8ca0e08337fd133952ae49f0eddf9f63a6879ccec47cdfcc294d
get idm.exe https://download.internetdownloadmanager.com/idman643build21.exe 8be8f81888e387ab4a801e9012339e1e254295fd6377197ce56afa1ef374131c
mkdir -p idm; tar xJf wine.tar.xz -C idm --strip-components 1; rm wine.tar.xz
(
  export HOME="$PWD" USER=bench WINEPREFIX="$PWD/idm/pre" WINEDEBUG=-all WINEDLLOVERRIDES='winemenubuilder.exe,winebrowser.exe=d;mscoree,mshtml=' PATH="$PWD/idm/bin:$PATH"
  unset DISPLAY WAYLAND_DISPLAY
  key='HKCU\Software\DownloadManager'
  idm="idm/pre/drive_c/Program Files (x86)/Internet Download Manager"
  { wine wineboot -i; wine reg add 'HKCU\Software\Wine\Drivers' /v Graphics /d null /f; } >/dev/null 2>&1
  for try in 1 2 3; do
    wineserver -k; wineserver -w  # "no screen" counts from the next start
    wine idm.exe /skipdlgs >/dev/null 2>&1
    n=0; until [ -f "$idm/IDMan.exe" ] || [ $n = 40 ]; do sleep 1; n=$((n + 1)); done
    [ -f "$idm/IDMan.exe" ] && break
  done
  sleep 15  # it is still settling in
  # Without its link to browsers, which needs a part of Windows that Wine does not have
  for v in EnableDriver StEnableBFEMsg LaunchOnStart; do wine reg add "$key" /v $v /t REG_DWORD /d 0 /f >/dev/null; done
  # As many connections as aria2 and axel get; 8 is its default, and 32 is no faster
  wine reg add "$key" /v MaxConnectionsNumber /t REG_DWORD /d 16 /f >/dev/null
  wineserver -k; wineserver -w; [ -f "$idm/IDMan.exe" ]
) || echo "IDM could not be installed"

#!/bin/sh
# Fetches the other downloaders (x86_64 Linux) into the folder $1.
set -eu
mkdir -p "$1/surge" "$1/hydra"; cd "$1"
get() { curl -fsSL -o "$1" "$2"; echo "$3  $1" | sha256sum -c -; }
get surge.tgz https://github.com/SurgeDM/Surge/releases/download/v0.13.1/Surge_0.13.1_linux_amd64.tar.gz a050169ebb42994213caed0a3095c85b9c7853ebaf3823ff70c79328388c48f4
get hydra.tgz https://github.com/ja7ad/hydra/releases/download/v1.2.0/hydra-cli-1.2.0-linux-amd64.tar.gz 9d766651667cceff6308f00c6d7d2e6f9b4ce16ab730a538ba96b8101ff3aa6a
tar xzf surge.tgz -C surge; tar xzf hydra.tgz -C hydra

#!/bin/bash
# Points the package at a published release: packaging/aur/update.sh 1.2.3
set -euo pipefail
version=${1:-}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Not a version: $version" >&2; exit 1; }
cd "$(dirname "$0")"
url=https://github.com/Kwiasek/talkwisp/releases/download/v$version
file=talkwisp-$version-linux-x86_64.tar.gz
sum=$(curl -fsSL --retry 5 --retry-all-errors "$url/SHA256SUMS.txt" | awk -v f="$file" '$2 == f {print $1}')
[[ $sum =~ ^[0-9a-f]{64}$ ]] || { echo "No checksum of $file" >&2; exit 1; }
sed -i -E "s/^pkgver=.*/pkgver=$version/; s/^pkgrel=.*/pkgrel=1/; s/^sha256sums=.*/sha256sums=('$sum')/" PKGBUILD
sed -i -E "s/^(\tpkgver = ).*/\1$version/; s/^(\tpkgrel = ).*/\11/; s|^(\tsource = ).*|\1$url/$file|; s/^(\tsha256sums = ).*/\1$sum/" .SRCINFO

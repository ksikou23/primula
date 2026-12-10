#!/bin/bash
# Builds the apt and dnf repositories as a static site, signed with the only secret key in the
# GnuPG home, whose passphrase is in GPG_PASSPHRASE.
# Usage: build-repository.sh <folder of .deb and .rpm files> <site folder to create> <site URL>
# Needs apt-utils and createrepo-c.
set -euo pipefail

packages=$1
site=$2
url=$3

sign() {
  gpg --batch --yes --pinentry-mode loopback --passphrase-fd 3 "$@" 3<<<"$GPG_PASSPHRASE"
}

mkdir -p "$site/deb" "$site/rpm"
cp "$packages"/*.deb "$site/deb/"
cp "$packages"/*.rpm "$site/rpm/"
gpg --armor --export > "$site/primula-packages.asc"

release=$(mktemp)
(
  cd "$site/deb"
  # apt picks the packages of its own architecture from the list.
  apt-ftparchive packages . > Packages
  gzip -9 --keep Packages
  apt-ftparchive -o APT::FTPArchive::Release::Origin=Primula \
    -o APT::FTPArchive::Release::Label=Primula release . > "$release"
  # mktemp makes the file readable only by its owner.
  install -m 644 "$release" Release
)
rm "$release"
sign --clearsign --output "$site/deb/InRelease" "$site/deb/Release"
sign --armor --detach-sign --output "$site/deb/Release.gpg" "$site/deb/Release"

createrepo_c --quiet "$site/rpm"
sign --armor --detach-sign --output "$site/rpm/repodata/repomd.xml.asc" "$site/rpm/repodata/repomd.xml"

# The key is inside the file, so that adding the repository takes a single download.
{
  echo "Types: deb"
  echo "URIs: $url/deb/"
  echo "Suites: ./"
  echo "Signed-By:"
  sed 's/^$/./; s/^/ /' "$site/primula-packages.asc"
} > "$site/primula.sources"

# The signed list holds the packages' hashes, so the packages themselves are not signed.
cat > "$site/primula.repo" <<REPO
[primula]
name=Primula
baseurl=$url/rpm
enabled=1
gpgcheck=0
repo_gpgcheck=1
gpgkey=$url/primula-packages.asc
REPO

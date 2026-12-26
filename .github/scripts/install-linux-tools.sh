#!/usr/bin/env bash
# Installs the system libraries of GPUI and cargo-audit on an Ubuntu runner.
set -euo pipefail

sudo apt-get update
sudo apt-get install --yes --no-install-recommends \
  libasound2-dev libfontconfig-dev libwayland-dev libx11-xcb-dev libxkbcommon-x11-dev

version=0.22.2
name=cargo-audit-x86_64-unknown-linux-musl-v$version
checksum=7fb9497f8594b389e5fce5ef9b92db08432996895b2e0c5a0167a69ed445c428
folder=$(mktemp -d)
curl --fail --silent --show-error --location --output "$folder/audit.tgz" \
  "https://github.com/rustsec/rustsec/releases/download/cargo-audit%2Fv$version/$name.tgz"
echo "$checksum  $folder/audit.tgz" | sha256sum --check --strict
tar --extract --gzip --file "$folder/audit.tgz" --directory "$folder"
install "$folder/$name/cargo-audit" ~/.cargo/bin/

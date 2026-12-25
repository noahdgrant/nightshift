#!/bin/sh
# The pinned scanners scan-secrets.sh and scan-dependencies.sh use.
#   scanner.sh install        downloads each one, checks its checksum and keeps it
#   scanner.sh path <name>    prints where one is kept; fails when it is not installed
# They are kept outside the clone, so every workspace shares one copy. The version is in
# the path, so another version on the machine is never used in their place.
# To move a version, change it and its checksums here: the release publishes both.
set -eu

pin() {
  case "$1" in
    betterleaks)
      version=2.0.3
      base=https://github.com/betterleaks/betterleaks/releases/download/v$version
      case "$platform" in
        Linux-x86_64) file=betterleaks_${version}_linux_x64.tar.gz sum=08300905d9c526a19712779ba05084a734ed9fdcc633da72a8ec4a708a6ba2ac ;;
        Linux-aarch64) file=betterleaks_${version}_linux_arm64.tar.gz sum=8790663ed57553f56aa8b750773c745fc900a5bf88055a224317fea37f096927 ;;
        Darwin-x86_64) file=betterleaks_${version}_darwin_x64.tar.gz sum=3a6dd8b2ccef0d6afedb5cffa32b5fcdafd19dda249f4df6a7366ab3f3c364a4 ;;
        Darwin-arm64) file=betterleaks_${version}_darwin_arm64.tar.gz sum=66b4ee570aeb0a8183503c89f39c5f619a526756ddc07ceaf67e7903754b7fce ;;
        *) file='' ;;
      esac ;;
    osv-scanner)
      version=2.8.1
      base=https://github.com/google/osv-scanner/releases/download/v$version
      case "$platform" in
        Linux-x86_64) file=osv-scanner_linux_amd64 sum=57f5f728d1d2e5fe74c38e9e900d3ce707316b206360cfc3a798eb997d183b1f ;;
        Linux-aarch64) file=osv-scanner_linux_arm64 sum=883a9bd165b837e92a745ec87d7a307d663420009f553d1a78415a399a7d63fc ;;
        Darwin-x86_64) file=osv-scanner_darwin_amd64 sum=a4c9f489224ef5e0696fb7bb4d85bacdf24b668107af0c072f91298d68662c45 ;;
        Darwin-arm64) file=osv-scanner_darwin_arm64 sum=93c32a5854767fe0d99a5065ee082d9d9f62a20499b3dae2d0d7d21e62d84fe5 ;;
        *) file='' ;;
      esac ;;
    *) echo "scanner.sh: no scanner named '$1'" >&2; exit 2 ;;
  esac
  kept=${XDG_CACHE_HOME:-$HOME/.cache}/nightshift/scanners/$1-$version/$1
}

checksum() {
  if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d ' ' -f 1
}

install() {
  pin "$1"
  [ ! -x "$kept" ] || { echo "$1 $version is installed"; return; }
  [ -n "$file" ] || { echo "scanner.sh: $1 $version has no pinned build for $platform" >&2; exit 1; }
  mkdir -p "$(dirname "$kept")"
  # Beside its final place, so the last step is a rename and a broken download is never run.
  tmp=$(mktemp -d "$(dirname "$kept")/download.XXXXXX")
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL --retry 3 --connect-timeout 10 --max-time 120 -o "$tmp/$file" "$base/$file"
  got=$(checksum "$tmp/$file")
  [ "$got" = "$sum" ] || { echo "scanner.sh: $file has checksum $got, not the pinned $sum" >&2; exit 1; }
  case "$file" in
    *.tar.gz) tar -xzf "$tmp/$file" -C "$tmp" "$1" ;;
    *) mv "$tmp/$file" "$tmp/$1" ;;
  esac
  chmod +x "$tmp/$1"
  mv "$tmp/$1" "$kept"
  rm -rf "$tmp"
  echo "installed $1 $version"
}

platform=$(uname -s)-$(uname -m)
case "${1-}" in
  install)
    install betterleaks
    install osv-scanner
    ;;
  path)
    pin "${2-}"
    [ -x "$kept" ] || { echo "$2 $version is not installed: run scripts/scanner.sh install" >&2; exit 1; }
    echo "$kept"
    ;;
  *) echo "usage: scanner.sh install | path <name>" >&2; exit 2 ;;
esac

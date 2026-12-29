#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
elf=${1:?Specify the Android binary path}
info=$(readelf -W -h -l -d "$elf")
require() {
    grep -Eq "$1" <<<"$info" || { echo "Invalid ELF: missing $1" >&2; exit 1; }
}
require 'Machine: +AArch64'
require 'Type: +DYN'
require 'Requesting program interpreter: /system/bin/linker64\]'
require 'FLAGS_1.*PIE'
require 'NEEDED.*\[libc\.so\]'
while read -r lib; do
    case "$lib" in
        libc.so|libm.so|libdl.so) ;;
        *) echo "Unexpected dependency (not listed in architecture.md): $lib" >&2; exit 1 ;;
    esac
done < <(sed -n 's/.*(NEEDED).*\[\([^]]*\)\].*/\1/p' <<<"$info")
echo "Verified Android ARM64 PIE ELF at $elf"

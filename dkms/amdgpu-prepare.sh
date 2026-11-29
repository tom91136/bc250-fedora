#!/bin/bash
# usage: amdgpu-prepare.sh KERNELVER
# runs inside DKMS builds, which may be part of a dnf transaction, so it must not call dnf
set -euo pipefail
kver=$1
nvr=${kver%.*}
[[ $nvr =~ \.fc([0-9]+) ]] || { echo "$kver is not a Fedora kernel" >&2; exit 1; }
key=/usr/share/pki/rpm-gpg/RPM-GPG-KEY-fedora-${BASH_REMATCH[1]}-primary
srpm=kernel-$nvr.src.rpm

keyring=$(mktemp -d)
trap 'rm -rf "$keyring"' EXIT
private=(--define "_dbpath $keyring" --define "_keyring fs" --define "_keyringpath $keyring")
rpmkeys "${private[@]}" --import "$key"
keyid=$(rpmkeys "${private[@]}" --list | awk '{ print substr($1, length($1) - 7) }')

curl -fsSL --retry 3 -o "$srpm" \
    "https://kojipkgs.fedoraproject.org/packages/kernel/${nvr%-*}/${nvr#*-}/data/signed/$keyid/src/$srpm"
rpmkeys "${private[@]}" --define "_pkgverify_level all" --checksig "$srpm"
got=$(rpm "${private[@]}" -qp --qf '%{NAME}-%{VERSION}-%{RELEASE}' "$srpm")
[ "$got" = "kernel-$nvr" ] || { echo "$srpm contains $got" >&2; exit 1; }

rpm2cpio "$srpm" >srpm.cpio
cpio -id --quiet '*linux-*.tar.xz' <srpm.cpio
rm "$srpm" srpm.cpio
tar -xf linux-*.tar.xz --strip-components=1 --wildcards '*/drivers/gpu/drm/amd/*'
rm linux-*.tar.xz
python3 apply_bc250_patches.py drivers/gpu/drm/amd

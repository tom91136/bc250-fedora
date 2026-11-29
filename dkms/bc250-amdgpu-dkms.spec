Name:           bc250-amdgpu-dkms
Version:        %{?pkg_version}%{!?pkg_version:0}
Release:        1%{?dist}
Summary:        Patched amdgpu kernel module for the AMD BC-250, built with DKMS
License:        GPL-2.0-only AND MIT
URL:            https://github.com/tom91136/bc250-fedora
Source0:        bc250-%{version}.tar.gz
BuildArch:      noarch
Requires:       dkms
Requires:       python3
Requires:       curl
Requires:       cpio
Requires:       tar
Requires:       xz
Requires:       fedora-gpg-keys
Requires(post): dkms
Requires(preun): dkms

%description
DKMS source for the BC-250 amdgpu patches. Each build downloads the signed
Fedora kernel source package that matches the target kernel, verifies it,
patches drivers/gpu/drm/amd and compiles amdgpu.

%prep
%autosetup -n bc250-%{version}

%install
d=%{buildroot}%{_usrsrc}/bc250-amdgpu-%{version}
install -D -m 0755 -t $d dkms/amdgpu-prepare.sh kernel/apply_bc250_patches.py
sed 's/@VERSION@/%{version}/' dkms/amdgpu.conf > $d/dkms.conf

%post
/usr/lib/dkms/common.postinst bc250-amdgpu %{version}

%preun
dkms remove -m bc250-amdgpu -v %{version} --all --rpm_safe_upgrade

%files
%license LICENSE LICENSES/GPL-2.0.txt
%{_usrsrc}/bc250-amdgpu-%{version}

Name:           bc250-nct6687-dkms
Version:        %{?pkg_version}%{!?pkg_version:0}
Release:        1%{?dist}
Summary:        Nuvoton NCT6686D Super I/O driver for the AMD BC-250, built with DKMS
License:        GPL-2.0-or-later AND MIT
URL:            https://github.com/tom91136/bc250-fedora
Source0:        bc250-%{version}.tar.gz
BuildArch:      noarch
Requires:       dkms
Requires(post): dkms
Requires(preun): dkms

%description
DKMS source for the nct6687 hardware monitoring driver with PWM fan control.

%prep
%autosetup -n bc250-%{version}

%install
d=%{buildroot}%{_usrsrc}/bc250-nct6687-%{version}
install -D -m 0644 -t $d dkms/nct6687/*
sed 's/@VERSION@/%{version}/' dkms/nct6687.conf > $d/dkms.conf

%post
/usr/lib/dkms/common.postinst bc250-nct6687 %{version}

%preun
dkms remove -m bc250-nct6687 -v %{version} --all --rpm_safe_upgrade

%files
%license LICENSE LICENSES/GPL-2.0.txt
%{_usrsrc}/bc250-nct6687-%{version}

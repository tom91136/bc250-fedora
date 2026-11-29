Name:           bc250-rocm
Version:        %{?pkg_version}%{!?pkg_version:0}
Release:        1%{?dist}
Summary:        ROCm enablement for the AMD BC-250 (Cyan Skillfish, gfx1013)

License:        MIT
URL:            https://github.com/tom91136/bc250-fedora
Source0:        bc250-%{version}.tar.gz

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gcc
BuildRequires:  systemd-rpm-macros

Requires:       bc250-amdgpu-dkms = %{version}-%{release}
Requires:       bc250-nct6687-dkms = %{version}-%{release}
Requires:       dracut
Requires:       amd-gpu-firmware
Requires:       systemd
%{?systemd_requires}

Recommends:     rocm-runtime
Recommends:     rocm-opencl

%description
Enables ROCm and OpenCL on the AMD BC-250 (Cyan Skillfish, gfx1013) with the
stock Fedora ROCm packages. It sets the options of the patched amdgpu driver and
the TTM memory limit, links the navi12 SDMA firmware in place of the
cyan_skillfish2 files, disables sleep and hibernation, and configures the
sensors. The bc250 tool sets the GPU clock and the CMOS VRAM split, and runs the
governor and fan curve services. The kernel modules come from bc250-amdgpu-dkms
and bc250-nct6687-dkms.

%global debug_package %{nil}

%prep
%autosetup -n bc250-%{version}

%build
cd userspace/tool
cargo build --release

%check
cd userspace/tool
cargo test

%install
install -D -m 0755 -t %{buildroot}%{_bindir} userspace/tool/target/release/bc250

c=userspace/config
install -D -m 0644 -t %{buildroot}%{_modprobedir} $c/modprobe.d/*.conf
install -D -m 0644 -t %{buildroot}%{_modulesloaddir} $c/modules-load.d/*.conf
install -D -m 0644 -t %{buildroot}%{_prefix}/lib/dracut/dracut.conf.d $c/dracut.conf.d/*.conf
install -D -m 0644 -t %{buildroot}%{_prefix}/lib/systemd/sleep.conf.d $c/sleep.conf.d/*.conf
install -D -m 0644 -t %{buildroot}%{_sysconfdir}/sensors.d $c/sensors.d/*.conf
install -D -m 0644 -t %{buildroot}%{_sysconfdir}/profile.d $c/bc250-rocm.sh
install -D -m 0644 -t %{buildroot}%{_unitdir} $c/bc250-governor.service $c/bc250-fan.service
install -D -m 0644 $c/80-bc250.preset %{buildroot}%{_presetdir}/80-bc250.preset

d=%{buildroot}%{_prefix}/lib/firmware/updates/amdgpu
install -d $d
for f in sdma sdma1; do
    ln -s ../../amdgpu/navi12_$f.bin.xz $d/cyan_skillfish2_$f.bin.xz
done

d=%{buildroot}/etc/systemd/system
install -d $d
for t in sleep suspend hybrid-sleep suspend-then-hibernate; do
    ln -s /dev/null $d/$t.target
done

%post
%systemd_post bc250-fan.service bc250-governor.service

%preun
%systemd_preun bc250-fan.service bc250-governor.service

%postun
%systemd_postun_with_restart bc250-fan.service bc250-governor.service

%posttrans
dracut --regenerate-all --force || echo "bc250-rocm: dracut failed, the initramfs is out of date" >&2

%postuntrans
if [ "$1" -eq 0 ]; then
    dracut --regenerate-all --force || echo "bc250-rocm: dracut failed, the initramfs is out of date" >&2
fi

%files
%license LICENSE LICENSES/MIT-bc250_memcfg.txt LICENSES/MIT-cyan-skillfish-governor.txt
%{_bindir}/bc250
%{_modprobedir}/bc250.conf
%{_modprobedir}/bc250-sensors.conf
%{_modulesloaddir}/bc250-sensors.conf
%{_prefix}/lib/dracut/dracut.conf.d/bc250.conf
%{_prefix}/lib/systemd/sleep.conf.d/bc250.conf
%config(noreplace) %{_sysconfdir}/sensors.d/bc250-sensors.conf
%config(noreplace) %{_sysconfdir}/profile.d/bc250-rocm.sh
%{_unitdir}/bc250-governor.service
%{_unitdir}/bc250-fan.service
%{_presetdir}/80-bc250.preset
%{_prefix}/lib/firmware/updates/amdgpu/
/etc/systemd/system/*.target

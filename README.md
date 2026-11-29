# bc250-fedora

[![build](https://github.com/tom91136/bc250-fedora/actions/workflows/build.yml/badge.svg)](https://github.com/tom91136/bc250-fedora/actions/workflows/build.yml)
[![License](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

Fedora packages for running ROCm and OpenCL on the AMD BC-250 (Cyan Skillfish, `gfx1013`) with the stock Fedora ROCm
packages.

**Requires x86_64 Fedora, one of the releases listed in the [Makefile](Makefile)**

Features

 * All 40 compute units
 * GPU clock control, with a governor service
 * Fan curve service and the `nct6687` fan and sensor driver
 * Fixes for PASID and compute TLB flushes
 * No display hot plug warnings at boot
 * Sleep and unimplemented GPU resets are refused
 * A `bc250` command line tool for status, fans, GPU clock, and the CMOS VRAM split

The following packages are provided:

 * `bc250-amdgpu-dkms`, the patched `amdgpu` driver
 * `bc250-nct6687-dkms`, the `nct6687` driver
 * `bc250-rocm`, which contains the module options, navi12 SDMA firmware links, sleep target masks, sensor
   configuration, and the `bc250` tool with its services

## How to use

For all 8 CPU cores and the ACPI fixes, update the BIOS with
[AMD-BC-250-UEFI-v2.2-Firmware-Menu-Script](https://github.com/Forbidden-Darkness/AMD-BC-250-UEFI-v2.2-Firmware-Menu-Script).
The 40 compute units do not depend on it, the patched `amdgpu` driver enables them.

**NOTE: Flash firmware at your own risk. Back up the ROM first, and make sure the board is stable with all 8 cores.**

On the board, add the repository, install `bc250-rocm`, and reboot:

```bash
sudo dnf config-manager addrepo --from-repofile=https://tom91136.github.io/bc250-fedora/bc250-fedora.repo
sudo dnf install bc250-rocm
sudo reboot
```

DKMS rebuilds both modules for each new kernel, and the initramfs is regenerated when `bc250-rocm` is installed or
removed. The `amdgpu` build downloads the matching kernel source package from Fedora Koji and verifies its signature,
so make sure the board has network access.

## Quick start

To see the state of the board:

```bash
sudo bc250 status
```

To list the commands for the fans, GPU clock, and CMOS VRAM split:

```bash
bc250 help
```

**NOTE: Login shells get `HSA_OVERRIDE_GFX_VERSION=10.1.0` for Fedora's ROCm libraries, unset it for programs built for
`gfx1013`.**

## How to build

Prerequisites:

 * x86_64 Fedora, one of the releases listed in the `Makefile`
 * `make`, `rpm-build`, and `dnf5-plugins`

Clone the project and then in project root:

```bash
sudo dnf install make rpm-build dnf5-plugins
sudo dnf builddep dkms/*.spec userspace/*.spec
make
```

The RPMs are written to `build/rpms`. Versions are at the top of the `Makefile`.

## Testing

On CI, the workflow installs the packages, builds the DKMS modules, checks the firmware links and sleep masks, boots the
stock kernel under QEMU with both modules, and removes the packages. The board test is only compiled there.

To test on a board, make sure `make`, `gcc-c++`, `ocl-icd-devel`, `opencl-headers`, and `rocm-opencl` are installed,
then in project root:

```bash
make build/board
sudo make test
```

This checks the driver options, the SDMA firmware, the 40 compute units, memory that is freed and allocated again under
compute load, copies through SDMA, and the kernel log. If `hipcc` and `rocm-hip-devel` are installed, run
`make build/board build/hip` first to also test native HIP code.

## Release process

1. Raise `VERSION` in the `Makefile`, as `dnf` only upgrades what has a new version. Add new Fedora releases to `FEDORA`
   there too.
2. Push `main` and make sure the workflow passes.
3. Tag with the same version and push the tag:
   ```bash
   git tag v<Maj>.<Min>.<Patch>
   git push --tags
   gh run watch
   ```
4. The `publish` job signs the RPMs and creates the release, then `deploy` updates the repository.
5. Verify on a board with `sudo dnf upgrade --refresh`.

If only `deploy` fails, run `gh run rerun --failed`. If `publish` fails after the release exists, run
`gh release delete v<Maj>.<Min>.<Patch>` first.

Before the first release:

1. Create the signing key, keep a backup, and store it as a secret:
   ```bash
   gpg --batch --passphrase '' --quick-generate-key 'bc250-fedora packages' rsa4096 sign never
   gpg --armor --export-secret-keys 'bc250-fedora packages' | gh secret set RPM_SIGNING_KEY
   ```
2. Under Settings, Pages, set the source to GitHub Actions.
3. Under Settings, Environments, `github-pages`, allow `v*` tags.

## Acknowledgements

Borrowed code keeps its own licence, with the texts in [LICENSES](LICENSES):

| Files | Taken from | Licence |
|---|---|---|
| `kernel/apply_bc250_patches.py` | [duggasco/bc250-40cu-unlock](https://github.com/duggasco/bc250-40cu-unlock) (40-CU unlock), [GabriWar/bc250-rocm-working](https://github.com/GabriWar/bc250-rocm-working) and [akandr/bc250-rocm](https://github.com/akandr/bc250-rocm) (runlist flush), anrp in [ROCm/ROCm#6313](https://github.com/ROCm/ROCm/issues/6313) (PASID flush), akandr (reset handling) | GPL-2.0-only |
| `tests/hip.cpp`, the stale translation check in `tests/board.cpp` | [akandr/bc250-rocm](https://github.com/akandr/bc250-rocm) | AGPL-3.0-or-later |
| `userspace/tool/src/cmos.rs` | [fanoush/bc250_memcfg](https://github.com/fanoush/bc250_memcfg), from a utility by ethkey | MIT |
| Safe points in `userspace/tool/src/gfx.rs` | [filippor/cyan-skillfish-governor](https://github.com/filippor/cyan-skillfish-governor) | MIT |
| `dkms/nct6687` | vendored driver with its own notices | GPL-2.0-or-later |

## Licence

The packaging and original code are under the MIT licence, see [LICENSE](LICENSE).

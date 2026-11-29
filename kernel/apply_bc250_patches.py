#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-only
# Copyright (c) 2026 Artur Andrzejczak <andrzejczak.artur@gmail.com>
# Copyright (c) 2026 gabriwar
# Modified by Wei-Chen Lin, 2026, from:
#   40-CU unlock: duggasco <duggasco@gmail.com>, duggasco/bc250-40cu-unlock (GPL-2.0)
#   runlist flush: GabriWar/bc250-rocm-working, akandr/bc250-rocm
#   PASID flush: anrp (ROCm/ROCm#6313), akandr/bc250-rocm
#   reset handling: akandr/bc250-rocm
"""apply_bc250_patches.py - Apply the BC-250 kernel driver patches to unpatched sources.

Every edit must match exactly once, otherwise the script fails.

Applies:
1. 40-CU unlock parameter & hardware register writes to gfx_v10_0.c
2. PASID TLB MMIO flush (ROCm#6313 fix) to gmc_v10_0.c
3. Runlist-rebuild compute TLB invalidation to amdkfd (kfd_device_queue_manager.[ch], kfd_chardev.c, kfd_svm.c)
4. GPU recovery unreachable fix & fail unimplemented MODE1/MODE2 resets to amdgpu_device.c, amdgpu_smu.c
5. Suspend & freeze interlock (-EOPNOTSUPP) to amdgpu_drv.c
6. SMU clock control, clock readback and GPU load sensor to cyan_skillfish_ppt.c, smu_types.h

Usage:
    python3 apply_bc250_patches.py [--dry-run] <kernel_source_root_or_drivers_dir>
"""

import sys
import os
import re

MARK = "BC-250 ROCm patch"

def log(msg):
    print(f"[bc250-patcher] {msg}")

def find_amd_dir(root):
    """Locate drivers/gpu/drm/amd directory."""
    candidates = [
        root,
        os.path.join(root, "drivers/gpu/drm/amd"),
        os.path.join(root, "amd"),
    ]
    for c in candidates:
        if os.path.isdir(c) and os.path.exists(os.path.join(c, "amdgpu/gfx_v10_0.c")):
            return os.path.abspath(c)
    # Search downward
    for dirpath, dirnames, filenames in os.walk(root):
        if "gfx_v10_0.c" in filenames and dirpath.endswith("amdgpu"):
            return os.path.abspath(os.path.dirname(dirpath))
    return None

class PatchError(Exception):
    pass

def only(matches, what):
    matches = list(matches)
    if len(matches) != 1:
        raise PatchError(f"{what} matched {len(matches)} times")
    return matches[0]

def body_of(src, fname):
    """Return (start, end) offsets of a function body by balanced braces."""
    m = only(re.finditer(r"^[\w \t*]*\b" + re.escape(fname) + r"\s*\([^;]*?\)\s*\{", src, re.M | re.S),
             f"definition of {fname}")
    i = src.index("{", m.start())
    depth = 0
    for j in range(i, len(src)):
        if src[j] == "{":
            depth += 1
        elif src[j] == "}":
            depth -= 1
            if depth == 0:
                return (i, j)
    raise PatchError(f"unbalanced braces in {fname}")

def edit(src, pattern, repl, scope=None):
    """Replace the single match of pattern, in the whole source or in the body of scope."""
    start, end = body_of(src, scope) if scope else (0, len(src))
    part = src[start:end]
    m = only(re.finditer(pattern, part, re.S), f"{pattern!r} in {scope or 'file'}")
    return src[:start] + part[:m.start()] + repl(m) + part[m.end():] + src[end:]

def hook_after_flush_in(src, fname, pdd_name, site, comment):
    """Insert the runlist rebuild call after the kfd_flush_tlb inside fname."""
    def hook(m):
        indent = m.group(1)
        return (m.group(0) + "\n" +
                f"{indent}/* {comment} ({MARK}) */\n" +
                f"{indent}kfd_bc250_flush_by_runlist({pdd_name}->dev, {site});")
    return edit(src, r"([ \t]*)kfd_flush_tlb\(" + re.escape(pdd_name) + r"[^;]*\);", hook, fname)

def patch_file(path, transform, marker, dry_run=False):
    with open(path, "r", encoding="utf-8", errors="replace") as f:
        content = f.read()

    if marker in content:
        raise PatchError(f"already contains {marker!r}")

    new_content = transform(content)

    if dry_run:
        log(f"[dry-run] Would patch: {os.path.basename(path)}")
        return

    backup = path + ".bc250-orig"
    if not os.path.exists(backup):
        with open(backup, "w", encoding="utf-8") as f:
            f.write(content)

    with open(path, "w", encoding="utf-8") as f:
        f.write(new_content)
    log(f"Successfully patched: {os.path.basename(path)}")

# 1. 40-CU unlock in gfx_v10_0.c
GFX10_PARAM = '''
/* BC-250 40 CU unlock: clears harvest mask + enables SPI dispatch to all WGPs */
static int bc250_cc_write_mode = 3;
module_param(bc250_cc_write_mode, int, 0444);
MODULE_PARM_DESC(bc250_cc_write_mode,
	"BC-250: 0=off 1=probe-SE0SH0 2=clear-SE0SH0 3=clear-all-SAs (default 3) 4=probe-all-SAs");
#define BC250_PCI_DEVICE_ID 0x13FE
'''

GFX10_UNLOCK_BLOCK = '''
	/* BC-250: unlock harvested CUs -- CC (enumeration) + SPI (dispatch) + RLC (power) */
	if (bc250_cc_write_mode > 0 && adev->pdev->device == BC250_PCI_DEVICE_ID) {
		int bc_se, bc_sh;
		for (bc_se = 0; bc_se < adev->gfx.config.max_shader_engines; bc_se++) {
			for (bc_sh = 0; bc_sh < adev->gfx.config.max_sh_per_se; bc_sh++) {
				u32 bc_cc_orig, bc_cc_after, bc_spi_orig, bc_spi_after;
				if (bc250_cc_write_mode == 2 && (bc_se > 0 || bc_sh > 0))
					continue;
				gfx_v10_0_select_se_sh(adev, bc_se, bc_sh, 0xffffffff, 0);
				bc_cc_orig = RREG32_SOC15(GC, 0, mmCC_GC_SHADER_ARRAY_CONFIG);
				WREG32_SOC15(GC, 0, mmCC_GC_SHADER_ARRAY_CONFIG, 0);
				bc_cc_after = RREG32_SOC15(GC, 0, mmCC_GC_SHADER_ARRAY_CONFIG);
				bc_spi_orig = RREG32_SOC15(GC, 0, mmSPI_PG_ENABLE_STATIC_WGP_MASK);
				WREG32_SOC15(GC, 0, mmSPI_PG_ENABLE_STATIC_WGP_MASK, 0x1f);
				bc_spi_after = RREG32_SOC15(GC, 0, mmSPI_PG_ENABLE_STATIC_WGP_MASK);
				WREG32_SOC15(GC, 0, mmRLC_PG_ALWAYS_ON_WGP_MASK, 0x1f);
				if (bc250_cc_write_mode == 1 || bc250_cc_write_mode == 4) {
					WREG32_SOC15(GC, 0, mmCC_GC_SHADER_ARRAY_CONFIG, bc_cc_orig);
					WREG32_SOC15(GC, 0, mmSPI_PG_ENABLE_STATIC_WGP_MASK, bc_spi_orig);
					dev_info(adev->dev,
						"bc250-40cu-probe: se=%d sh=%d CC=0x%08x->0x%08x SPI=0x%08x->0x%08x (restored)",
						bc_se, bc_sh, bc_cc_orig, bc_cc_after, bc_spi_orig, bc_spi_after);
				} else {
					dev_info(adev->dev,
						"bc250-40cu-enable: mode=%d se=%d sh=%d CC=0x%08x->0x%08x SPI=0x%08x->0x%08x",
						bc250_cc_write_mode, bc_se, bc_sh,
						bc_cc_orig, bc_cc_after, bc_spi_orig, bc_spi_after);
				}
			}
		}
		gfx_v10_0_select_se_sh(adev, 0xffffffff, 0xffffffff, 0xffffffff, 0);
	}
'''

def patch_gfx10(s):
    s = edit(s, r'#include "amdgpu\.h"', lambda m: GFX10_PARAM.strip() + "\n" + m.group(0))
    return edit(s, r"mutex_lock\(&adev->grbm_idx_mutex\);", lambda m: m.group(0) + "\n" + GFX10_UNLOCK_BLOCK,
                "gfx_v10_0_get_cu_info")

# 2. PASID TLB flush parameter in gmc_v10_0.c
GMC10_PARAM = '''
/* BC-250: 0=route PASID TLB flushes via MMIO, not KIQ (ROCm#6313, default 0) */
static int bc250_flush_pasid_kiq = 0;
module_param(bc250_flush_pasid_kiq, int, 0444);
MODULE_PARM_DESC(bc250_flush_pasid_kiq, "BC-250: 0=flush_pasid_uses_kiq=false (ROCm#6313, default 0)");
'''

def patch_gmc10(s):
    s = edit(s, r"\nstatic int gmc_v10_0_ecc_interrupt_state\(",
             lambda m: "\n" + GMC10_PARAM.strip() + "\n" + m.group(0))
    repl = ('if (adev->pdev && adev->pdev->device == 0x13FE)\n'
            '\t\tadev->gmc.flush_pasid_uses_kiq = bc250_flush_pasid_kiq ? !amdgpu_emu_mode : false; /* BC-250 */\n'
            '\telse\n'
            '\t\tadev->gmc.flush_pasid_uses_kiq = !amdgpu_emu_mode;')
    return edit(s, r"adev->gmc\.flush_pasid_uses_kiq = !amdgpu_emu_mode;", lambda m: repl)

# 3. Runlist flush in amdkfd
DQM_C_CODE = '''
/* BC-250/gfx1013: invalidate the compute TLB by rebuilding the runlist */
#define BC250_PCI_DEVICE_ID 0x13FE

static int bc250_flush_by_runlist = 3;
module_param(bc250_flush_by_runlist, int, 0644);
MODULE_PARM_DESC(bc250_flush_by_runlist,
	"BC-250: bitmask, rebuild runlist to invalidate TLB: 1=on unmap, 2=on map (default 3)");

int kfd_bc250_flush_by_runlist(struct kfd_node *dev, int site)
{
	struct device_queue_manager *dqm;
	int r;

	if (!(bc250_flush_by_runlist & site) || !dev || !dev->adev || !dev->adev->pdev)
		return 0;
	if (dev->adev->pdev->device != BC250_PCI_DEVICE_ID)
		return 0;

	dqm = dev->dqm;
	if (!dqm || dqm->sched_policy == KFD_SCHED_POLICY_NO_HWS)
		return 0;

	dqm_lock(dqm);
	r = execute_queues_cpsch(dqm, KFD_UNMAP_QUEUES_FILTER_DYNAMIC_QUEUES, 0,
				 USE_DEFAULT_GRACE_PERIOD);
	dqm_unlock(dqm);

	if (r)
		dev_err_ratelimited(dev->adev->dev,
			"BC-250: runlist rebuild flush failed (%d)\\n", r);
	return r;
}
'''

def patch_dqm_c(s):
    return s + "\n" + DQM_C_CODE

def patch_dqm_h(s):
    return edit(s, r"#endif /\* KFD_DEVICE_QUEUE_MANAGER_H_ \*/",
                lambda m: "\n/* BC-250 */\nint kfd_bc250_flush_by_runlist(struct kfd_node *dev, int site);\n\n" + m.group(0))

def patch_chardev(s):
    s = hook_after_flush_in(s, "kfd_ioctl_unmap_memory_from_gpu", "peer_pdd", 1, "BC-250: unmap TLB invalidation")
    return hook_after_flush_in(s, "kfd_ioctl_map_memory_to_gpu", "peer_pdd", 2, "BC-250: map TLB invalidation")

def patch_svm(s):
    s = edit(s, r'#include "kfd_svm\.h"', lambda m: m.group(0) + '\n#include "kfd_device_queue_manager.h"')
    s = hook_after_flush_in(s, "svm_range_unmap_from_gpus", "pdd", 1, "BC-250: SVM unmap")
    return hook_after_flush_in(s, "svm_range_map_to_gpus", "pdd", 2, "BC-250: SVM map")

# 4. Safe GPU recovery & fail unimplemented resets
def patch_amdgpu_device(s):
    s = edit(s, r'\n\s*/\*\s*Skip soft reset check in fatal error mode\s*\*/\s*if\s*\(!amdgpu_ras_is_poison_mode_supported\(adev\)\)\s*return\s+true;',
             lambda m: "")

    repl = ('\t\tif (adev->firmware.load_type == AMDGPU_FW_LOAD_PSP &&\n'
            '\t\t    !adev->psp.funcs->mode1_reset) {\n'
            '\t\t\tdev_err(adev->dev, "PSP mode1 reset is not implemented for this ASIC\\n");\n'
            '\t\t\tret = -EOPNOTSUPP;\n'
            '\t\t} else {\n'
            '\t\t\tret = psp_gpu_reset(adev);\n'
            '\t\t}')
    return edit(s, r'(dev_info\(adev->dev,\s*"GPU psp mode1 reset\\n"\);\s*\n)(\s*ret\s*=\s*psp_gpu_reset\(adev\);)',
                lambda m: m.group(1) + repl)

def patch_amdgpu_smu(s):
    check = "\tif (!smu->ppt_funcs->mode2_reset)\n\t\treturn -EOPNOTSUPP;\n"
    return edit(s, r'if\s*\(!smu->pm_enabled\)\s*return\s+-EOPNOTSUPP;\s*\n', lambda m: m.group(0) + check,
                "smu_mode2_reset")

def patch_dm_irq(s):
    skip = ("\n\t\t/* BC-250: the display engine has two hot plug pins */\n"
            "\t\tif (adev->pdev->device == 0x13FE && (i - DC_IRQ_SOURCE_HPD1) % 6 >= 2)\n"
            "\t\t\tcontinue;\n")
    return edit(s, r"for \(i = DC_IRQ_SOURCE_HPD1; i <= DC_IRQ_SOURCE_HPD6RX; i\+\+\) \{",
                lambda m: m.group(0) + skip, "amdgpu_dm_hpd_init")

def patch_trace_header(s):
    return edit(s, r"#define TRACE_INCLUDE_PATH \.\./\.\./drivers/gpu/drm/amd/amdgpu",
                lambda m: "#define TRACE_INCLUDE_PATH . /* BC-250 */")

# 5. Suspend & freeze abort (-EOPNOTSUPP) in amdgpu_drv.c
BC250_SUSPEND_ABORT_BLOCK = '''\
\t/* BC-250 (Cyan Skillfish) does not support sleep/suspend */
\tif (adev->pdev && adev->pdev->device == 0x13FE) {
\t\tdev_warn(adev->dev, "BC-250: sleep/suspend is not supported by hardware/firmware (aborted)\\n");
\t\treturn -EOPNOTSUPP;
\t}
'''

def patch_amdgpu_drv(s):
    for target in ["amdgpu_pmops_prepare", "amdgpu_pmops_suspend", "amdgpu_pmops_freeze"]:
        s = edit(s, r"struct amdgpu_device\s*\*adev\s*=\s*drm_to_adev\(drm_dev\);",
                 lambda m: m.group(0) + "\n" + BC250_SUSPEND_ABORT_BLOCK, target)
    return s

# 6. SMU clock control, readback and GPU load for cyan_skillfish_ppt.c
SMU_TYPES_MSGS = '''
	__SMU_DUMMY_MAP(ForceGfxFreq),            \\
	__SMU_DUMMY_MAP(UnforceGfxFreq),          \\
	__SMU_DUMMY_MAP(GetGfxVid),               \\'''

CS_MSG_MAP = '''
	MSG_MAP(ForceGfxFreq,                   PPSMC_MSG_ForceGfxFreq,			0),
	MSG_MAP(UnforceGfxFreq,                 PPSMC_MSG_UnForceGfxFreq,		0),
	MSG_MAP(GetGfxclkFrequency,             PPSMC_MSG_GetGfxFrequency,		0),
	MSG_MAP(GetGfxVid,                      PPSMC_MSG_GetGfxVid,			0),'''

CS_METRICS_OVERRIDE = '''
	/* BC-250: the metrics table layout does not match the PMFW, ask it directly */
	if (member == METRICS_CURR_GFXCLK)
		return smu_cmn_send_smc_msg_with_param(smu, SMU_MSG_GetGfxclkFrequency, 0, value);
	if (member == METRICS_VOLTAGE_VDDGFX) {
		ret = smu_cmn_send_smc_msg_with_param(smu, SMU_MSG_GetGfxVid, 0, value);
		if (!ret)
			*value = 1550 - *value * 25 / 4;
		return ret;
	}
'''

CS_LOAD_SENSOR = '''	case AMDGPU_PP_SENSOR_GPU_LOAD:
		*(uint32_t *)data = cyan_skillfish_gfx_busy(smu);
		*size = 4;
		break;
'''

CS_HELPERS = '''static uint32_t cyan_skillfish_gfx_busy(struct smu_context *smu)
{
	struct amdgpu_device *adev = smu->adev;
	uint32_t busy = 0;
	int i;

	for (i = 0; i < 100; i++) {
		if (RREG32_SOC15(GC, 0, mmGRBM_STATUS) & GRBM_STATUS__GUI_ACTIVE_MASK)
			busy++;
		udelay(5);
	}

	return busy;
}

static uint32_t cyan_skillfish_committed_sclk;

static int cyan_skillfish_set_gfx_vddc(struct smu_context *smu)
{
	uint32_t vddc = cyan_skillfish_user_settings.vddc;

	if (vddc == CYAN_SKILLFISH_VDDC_MAGIC)
		return smu_cmn_send_smc_msg(smu, SMU_MSG_UnforceGfxVid, NULL);

	/* PMFW accepts SVI2 VID code: vid = (1.55 - voltage) * 160 */
	return smu_cmn_send_smc_msg_with_param(smu, SMU_MSG_ForceGfxVid,
					       (1550 - vddc) * 160 / 1000, NULL);
}

/* raise the voltage before the clock and lower it after */
static int cyan_skillfish_commit_gfx(struct smu_context *smu)
{
	uint32_t sclk = cyan_skillfish_user_settings.sclk;
	bool up = sclk > cyan_skillfish_committed_sclk;
	int ret;

	if (up) {
		ret = cyan_skillfish_set_gfx_vddc(smu);
		if (ret)
			return ret;
	}

	ret = smu_cmn_send_smc_msg_with_param(smu, SMU_MSG_ForceGfxFreq, sclk, NULL);
	if (ret)
		return ret;

	if (!up) {
		ret = cyan_skillfish_set_gfx_vddc(smu);
		if (ret)
			return ret;
	}

	cyan_skillfish_committed_sclk = sclk;
	return 0;
}

'''

CS_COMMIT = '''ret = cyan_skillfish_commit_gfx(smu);
		if (ret) {
			dev_err(smu->adev->dev, "Set sclk/vddc failed!\\n");
			return ret;
		}

		break;'''

def patch_smu_types(s):
    return edit(s, r"\n[ \t]*__SMU_DUMMY_MAP\(UnforceGfxVid\),[ \t]*\\", lambda m: m.group(0) + SMU_TYPES_MSGS)

def patch_cyan_skillfish(s):
    steps = [
        (r'#include "soc15_common\.h"\n',
         lambda m: m.group(0) + '#include "asic_reg/gc/gc_10_1_0_offset.h"\n'
                              '#include "asic_reg/gc/gc_10_1_0_sh_mask.h"\n', None),
        (r"(#define CYAN_SKILLFISH_SCLK_MIN\s+)1000\b", lambda m: m.group(1) + "350", None),
        (r"\n[ \t]*MSG_MAP\(UnforceGfxVid,[^\n]*\),", lambda m: m.group(0) + CS_MSG_MAP, None),
        (r"int ret = 0;\n", lambda m: m.group(0) + CS_METRICS_OVERRIDE, "cyan_skillfish_get_smu_metrics_data"),
        (r"(\n)(static int cyan_skillfish_read_sensor\()", lambda m: m.group(1) + CS_HELPERS + m.group(2), None),
        (r"\tdefault:\n\t\tret = -EOPNOTSUPP;", lambda m: CS_LOAD_SENSOR + m.group(0), "cyan_skillfish_read_sensor"),
        (r"ret = smu_cmn_send_smc_msg_with_param\(smu, SMU_MSG_RequestGfxclk,.*?\n\t\t}\n\n\t\tbreak;",
         lambda m: CS_COMMIT, "cyan_skillfish_od_edit_dpm_table"),
        (r"(int ret = 0;\n)\tuint32_t vid;\n", lambda m: m.group(1), "cyan_skillfish_od_edit_dpm_table"),
    ]
    for pattern, repl, scope in steps:
        s = edit(s, pattern, repl, scope)
    return s

def main():
    args = sys.argv[1:]
    dry_run = False
    target_dir = None

    for arg in args:
        if arg == "--dry-run":
            dry_run = True
        elif not arg.startswith("-"):
            target_dir = arg

    if not target_dir:
        print(f"Usage: {sys.argv[0]} [--dry-run] <path-to-kernel-tree-or-amd-drivers-dir>")
        sys.exit(1)

    amd_dir = find_amd_dir(target_dir)
    if not amd_dir:
        sys.exit(f"Could not find drivers/gpu/drm/amd under {target_dir}")

    log(f"Found AMD DRM drivers directory at: {amd_dir}")

    patches = [
        ("amdgpu/gfx_v10_0.c", patch_gfx10, "bc250_cc_write_mode"),
        ("amdgpu/gmc_v10_0.c", patch_gmc10, "bc250_flush_pasid_kiq"),
        ("amdkfd/kfd_device_queue_manager.c", patch_dqm_c, "kfd_bc250_flush_by_runlist"),
        ("amdkfd/kfd_device_queue_manager.h", patch_dqm_h, "kfd_bc250_flush_by_runlist"),
        ("amdkfd/kfd_chardev.c", patch_chardev, "kfd_bc250_flush_by_runlist"),
        ("amdkfd/kfd_svm.c", patch_svm, "kfd_bc250_flush_by_runlist"),
        ("amdgpu/amdgpu_device.c", patch_amdgpu_device, "PSP mode1 reset is not implemented"),
        ("pm/swsmu/amdgpu_smu.c", patch_amdgpu_smu, "!smu->ppt_funcs->mode2_reset"),
        ("amdgpu/amdgpu_drv.c", patch_amdgpu_drv, "BC-250: sleep/suspend is not supported"),
        ("display/amdgpu_dm/amdgpu_dm_irq.c", patch_dm_irq, "the display engine has two hot plug pins"),
        ("amdgpu/amdgpu_trace.h", patch_trace_header, "#define TRACE_INCLUDE_PATH . /* BC-250 */"),
        ("pm/swsmu/inc/smu_types.h", patch_smu_types, "__SMU_DUMMY_MAP(ForceGfxFreq)"),
        ("pm/swsmu/smu11/cyan_skillfish_ppt.c", patch_cyan_skillfish, "cyan_skillfish_commit_gfx"),
    ]

    for path, transform, marker in patches:
        try:
            patch_file(os.path.join(amd_dir, path), transform, marker, dry_run=dry_run)
        except (OSError, PatchError) as e:
            sys.exit(f"[bc250-patcher] {path}: {e}")
    log("All BC-250 patches applied")

if __name__ == "__main__":
    main()

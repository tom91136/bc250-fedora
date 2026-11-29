// Status inspection for AMD BC-250 ROCm, memory, and governor

use crate::cmos;
use crate::gfx::Gfx;
use std::fs;
use std::path::Path;

const EXPECTED_PARAMS: [&str; 5] =
    ["bc250_cc_write_mode", "bc250_flush_pasid_kiq", "bc250_flush_by_runlist", "gpu_recovery", "sched_policy"];

pub fn show_status() {
    // 1. Kernel and PCI hardware
    println!("System:");
    let kernel_release = fs::read_to_string("/proc/sys/kernel/osrelease")
        .unwrap_or_else(|_| "unknown".into());
    println!("Kernel:      {}", kernel_release.trim());

    let gpu_pci = Path::new("/sys/bus/pci/devices/0000:01:00.0");
    if gpu_pci.exists() {
        let vendor = fs::read_to_string(gpu_pci.join("vendor")).unwrap_or_default();
        let device = fs::read_to_string(gpu_pci.join("device")).unwrap_or_default();
        if vendor.trim() == "0x1002" && device.trim() == "0x13fe" {
            println!("BC-250 GPU:  Detected [0000:01:00.0, Cyan Skillfish (1002:13fe)]");
        } else {
            println!("BC-250 GPU:  Not found (PCI 0000:01:00.0 is {}:{})", vendor.trim(), device.trim());
        }
    } else {
        println!("BC-250 GPU:  Not found at 0000:01:00.0");
    }

    // 2. AMDGPU module parameters
    println!("\nDriver parameters:");
    let params_dir = Path::new("/sys/module/amdgpu/parameters");
    if params_dir.exists() {
        for p in EXPECTED_PARAMS {
            let val = fs::read_to_string(params_dir.join(p))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|_| "[NOT IN MODULE]".to_string());
            println!("  {:<26} = {}", p, val);
        }
    } else {
        println!("  amdgpu module is not loaded");
    }

    // 3. Compute Units (CUs)
    println!("\nCompute units:");
    let mut simd_count = 0;
    if let Ok(entries) = fs::read_dir("/sys/class/kfd/kfd/topology/nodes") {
        for entry in entries.flatten() {
            let props_file = entry.path().join("properties");
            if let Ok(content) = fs::read_to_string(props_file) {
                for line in content.lines() {
                    if line.starts_with("simd_count") {
                        if let Some(val_str) = line.split_whitespace().nth(1) {
                            if let Ok(val) = val_str.parse::<u32>() {
                                if val > simd_count {
                                    simd_count = val;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    match simd_count {
        80 => println!("  Active CUs: 40 (simd_count 80) -> Unlock is ACTIVE"),
        48 => println!("  Active CUs: 24 (simd_count 48) -> Stock harvested (Unlock inactive)"),
        0 => println!("  Active CUs: Unknown (no KFD nodes found)"),
        n => println!("  Active CUs: {} (simd_count {})", n / 2, n),
    }

    // 4. SDMA Microcode Status
    println!("\nSDMA microcode:");
    let cyan_fw = "/lib/firmware/updates/amdgpu/cyan_skillfish2_sdma.bin.xz";
    let navi_fw = "/lib/firmware/amdgpu/navi12_sdma.bin.xz";
    if Path::new(navi_fw).exists() {
        let cyan_bytes = fs::read(cyan_fw).unwrap_or_default();
        let navi_bytes = fs::read(navi_fw).unwrap_or_default();
        if cyan_bytes == navi_bytes {
            println!("  SDMA Firmware: SUBSTITUTED (matches navi12, large DMA transfers stable)");
        } else {
            println!("  SDMA Firmware: STOCK (cyan_skillfish2 != navi12, transfers > 16KB will hang!)");
        }
    }

    // 5. CMOS Memory Configuration & System RAM
    println!("\nMemory:");
    match cmos::read_cmos() {
        Ok(conf) => {
            let uma = conf.uma_size;
            let clk = conf.clock_speed;
            println!("  CMOS VRAM Carve: {} MB ({:.1} GB VRAM)", uma, uma as f32 / 1024.0);
            println!("  CMOS ClockSpeed: {} MHz (GDDR6)", clk);
        }
        Err(e) => {
            println!("  CMOS VRAM Carve: Unavailable ({})", e);
        }
    }

    if let Ok(meminfo) = fs::read_to_string("/proc/meminfo") {
        let mut total_kb = 0u64;
        let mut avail_kb = 0u64;
        for line in meminfo.lines() {
            if line.starts_with("MemTotal:") {
                total_kb = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
            } else if line.starts_with("MemAvailable:") {
                avail_kb = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
        }
        println!("  Linux System RAM: {:.2} GiB total, {:.2} GiB available",
            total_kb as f64 / 1024.0 / 1024.0,
            avail_kb as f64 / 1024.0 / 1024.0
        );
    }

    if let Ok(swaps) = fs::read_to_string("/proc/swaps") {
        let has_zram = swaps.lines().any(|l| l.contains("zram"));
        if has_zram {
            println!("  ZRAM Swap:        ACTIVE");
        } else {
            println!("  ZRAM Swap:        NOT ACTIVE");
        }
    }

    // 6. GPU Idle Governor & Clock
    println!("\nGPU clock:");
    match Gfx::open().and_then(|gfx| gfx.current()) {
        Ok((freq, voltage)) => println!("  Current GPU Clock:   {} MHz ({} mV)", freq, voltage),
        Err(e) => println!("  Current GPU Clock:   [{}]", e),
    }

    let perf_mode = Path::new(crate::governor::PERF_MODE_TRIGGER).exists();
    if perf_mode {
        println!("  Performance Mode:    FORCED ON (Pinned to {} MHz)", crate::governor::MAX_FREQ_MHZ);
    } else {
        println!("  Performance Mode:    DYNAMIC (Scaling {} MHz -> {} MHz)", crate::governor::MIN_FREQ_MHZ, crate::governor::MAX_FREQ_MHZ);
    }

    // 7. Sleep / Suspend Protection
    println!("\nSleep:");
    let suspend_disabled = Path::new("/usr/lib/systemd/sleep.conf.d/bc250.conf").exists();

    if suspend_disabled {
        println!("  Suspend Protection:  ACTIVE (sleep and hibernation disabled in systemd, amdgpu refuses them)");
    } else {
        println!("  Suspend Protection:  INACTIVE (Warning: entering s2idle will freeze machine!)");
    }

    // 8. Cooling, Sensors & Fan Control
    println!("\nCooling:");
    let sensors = crate::fan::read_sensors();
    match &sensors.superio_driver {
        Some(drv) => {
            let mode = if crate::fan::superio_writable(drv) { "Read+Write (PWM Active)" } else { "Read-Only (nct6683)" };
            println!("  Super I/O Controller: {} [{}]", drv, mode);
        }
        None => {
            println!("  Super I/O Controller: NOT LOADED");
        }
    }

    let cpu_t = sensors.cpu_temp.map(|t| format!("{:.1}°C", t)).unwrap_or_else(|| "N/A".into());
    let gpu_t = sensors.gpu_temp.map(|t| format!("{:.1}°C", t)).unwrap_or_else(|| "N/A".into());
    let vrm_t = sensors.vrm_temp.map(|t| format!("{:.1}°C", t)).unwrap_or_else(|| "N/A".into());
    println!("  CPU Temperature:      {}", cpu_t);
    println!("  GPU Temperature:      {}", gpu_t);
    if sensors.vrm_temp.is_some() {
        println!("  VRM MOS Temperature:  {}", vrm_t);
    }

    let j1_fan = sensors.fans.iter().find(|f| f.channel == crate::fan::DEFAULT_FAN_CHANNEL);
    if let Some(f) = j1_fan {
        let pct = ((f.pwm as f32 / 255.0) * 100.0).round() as u8;
        println!("  CPU Fan (J1):         {} RPM | PWM: {}/255 ({}%)", f.rpm, f.pwm, pct);
    } else if !sensors.fans.is_empty() {
        for f in &sensors.fans {
            if f.rpm > 0 || f.pwm > 0 {
                let pct = ((f.pwm as f32 / 255.0) * 100.0).round() as u8;
                println!("  Fan #{}: {:<14} {} RPM ({}%)", f.channel, f.label, f.rpm, pct);
            }
        }
    }

    let fan_svc = Path::new("/run/systemd/units/invocation:bc250-fan.service").exists()
        || std::process::Command::new("systemctl")
            .args(["is-active", "--quiet", "bc250-fan.service"])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

    if fan_svc {
        println!("  Fan Daemon Service:   ACTIVE (Dynamic thermal curve active)");
    } else {
        println!("  Fan Daemon Service:   INACTIVE (Enable with: sudo systemctl enable --now bc250-fan.service)");
    }
}


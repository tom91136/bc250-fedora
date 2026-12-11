// Dynamic GPU Governor for AMD BC-250 (Cyan Skillfish)

use crate::gfx::{drm_device_file, Gfx};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const PERF_MODE_TRIGGER: &str = "/run/bc250/perf_mode";
pub const MIN_FREQ_MHZ: u32 = 350;
pub const MAX_FREQ_MHZ: u32 = 1850;
pub const MAX_FREQ_ENV: &str = "BC250_MAX_MHZ";
const THROTTLE_FREQ_MHZ: u32 = 1000;
const THROTTLE_TEMP_MILLICELSIUS: u32 = 85_000;
const RECOVERY_TEMP_MILLICELSIUS: u32 = 75_000;
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

static RUNNING: AtomicBool = AtomicBool::new(true);

extern "C" {
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
}

extern "C" fn stop(_: i32) {
    RUNNING.store(false, Ordering::Relaxed);
}

fn find_gpu_temp_path() -> Option<PathBuf> {
    for card_num in 0..4 {
        let hwmon_glob = format!("/sys/class/drm/card{}/device/hwmon", card_num);
        if let Ok(entries) = fs::read_dir(&hwmon_glob) {
            for entry in entries.flatten() {
                let temp_path = entry.path().join("temp1_input");
                if temp_path.exists() {
                    return Some(temp_path);
                }
            }
        }
    }
    None
}

// Boards with weak cooling hang the gfx ring under sustained load at full boost
fn max_freq_mhz() -> u32 {
    match std::env::var(MAX_FREQ_ENV) {
        Err(_) => MAX_FREQ_MHZ,
        Ok(v) => match v.trim().parse::<u32>() {
            Ok(f) => f.clamp(MIN_FREQ_MHZ, MAX_FREQ_MHZ),
            Err(_) => {
                eprintln!("[bc250-governor] Ignoring {}={:?}: not a number of MHz", MAX_FREQ_ENV, v);
                MAX_FREQ_MHZ
            }
        },
    }
}

fn read_u32(path: &Path) -> u32 {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0)
}

pub fn run_governor() -> Result<(), String> {
    let gfx = Gfx::open()?;

    let busy_path = drm_device_file("gpu_busy_percent")
        .ok_or_else(|| "Could not locate gpu_busy_percent in /sys/class/drm/card*/device/".to_string())?;
    println!("[bc250-governor] GPU usage source: {}", busy_path.display());

    let temp_path = find_gpu_temp_path();
    if let Some(ref p) = temp_path {
        println!("[bc250-governor] Temperature sensor: {}", p.display());
    }

    unsafe {
        signal(SIGINT, stop);
        signal(SIGTERM, stop);
    }

    let scaled = scale(&gfx, &busy_path, temp_path.as_deref());
    println!("[bc250-governor] Stopping governor, unforcing clocks...");
    scaled.and(gfx.restore())
}

fn scale(gfx: &Gfx, busy_path: &Path, temp_path: Option<&Path>) -> Result<(), String> {
    let max_freq = max_freq_mhz();
    let throttle_freq = THROTTLE_FREQ_MHZ.min(max_freq);

    // Set initial clock to idle base
    let mut current_freq = MIN_FREQ_MHZ;
    gfx.set_frequency(current_freq)?;
    println!("[bc250-governor] Started frequency scaling: {} MHz idle -> {} MHz boost", MIN_FREQ_MHZ, max_freq);

    let mut last_adjust = Instant::now();
    let mut load_samples = Vec::new();
    let mut is_throttled = false;

    while RUNNING.load(Ordering::Relaxed) {
        // 1. Check if user requested fixed performance mode
        let perf_mode = Path::new(PERF_MODE_TRIGGER).exists();

        if perf_mode {
            if current_freq != max_freq {
                println!("[bc250-governor] Performance mode active: pinning to {} MHz", max_freq);
                gfx.set_frequency(max_freq)?;
                current_freq = max_freq;
            }
            std::thread::sleep(Duration::from_millis(500));
            continue;
        }

        // 2. Sample GPU load
        let busy = read_u32(busy_path);
        load_samples.push(busy);
        if load_samples.len() > 6 {
            load_samples.remove(0);
        }

        // 3. Thermal throttling check
        if let Some(tp) = temp_path {
            let temp = read_u32(tp);
            if temp >= THROTTLE_TEMP_MILLICELSIUS && !is_throttled {
                println!("[bc250-governor] Temperature reached {}°C, throttling to {} MHz", temp / 1000, throttle_freq);
                is_throttled = true;
                current_freq = throttle_freq;
                gfx.set_frequency(current_freq)?;
            } else if temp <= RECOVERY_TEMP_MILLICELSIUS && is_throttled {
                println!("[bc250-governor] Temperature cooled to {}°C, resuming dynamic scaling", temp / 1000);
                is_throttled = false;
            }
        }

        // 4. Adjust frequency every 100 ms
        if !is_throttled && last_adjust.elapsed() >= Duration::from_millis(100) {
            let avg_load: u32 = if !load_samples.is_empty() {
                load_samples.iter().sum::<u32>() / load_samples.len() as u32
            } else {
                0
            };

            let target_freq = if avg_load >= 60 {
                max_freq
            } else if avg_load >= 30 {
                // Progressive step up
                (current_freq + 200).min(max_freq)
            } else if avg_load >= 15 {
                current_freq
            } else {
                // Progressive step down towards idle
                if current_freq > MIN_FREQ_MHZ {
                    (current_freq.saturating_sub(100)).max(MIN_FREQ_MHZ)
                } else {
                    MIN_FREQ_MHZ
                }
            };

            if target_freq != current_freq {
                if let Err(e) = gfx.set_frequency(target_freq) {
                    eprintln!("[bc250-governor] Failed to set frequency to {} MHz: {}", target_freq, e);
                } else {
                    current_freq = target_freq;
                }
            }

            last_adjust = Instant::now();
        }

        std::thread::sleep(Duration::from_millis(50));
    }

    Ok(())
}

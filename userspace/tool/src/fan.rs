// AMD BC-250 Hardware Fan & Sensor Management (NCT6686D / nct6687)

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

pub const DEFAULT_FAN_CHANNEL: u8 = 2; // Header J1 (CPU_FAN1) maps to PWM2 / Pump Fan on NCT6686

#[derive(Debug, Clone)]
pub struct FanChannel {
    pub channel: u8,
    pub label: String,
    pub rpm: u32,
    pub pwm: u8,
    pub pwm_enable: u8,
}

#[derive(Debug, Clone, Default)]
pub struct SensorReadings {
    pub cpu_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub vrm_temp: Option<f32>,
    pub system_temp: Option<f32>,
    pub fans: Vec<FanChannel>,
    pub superio_driver: Option<String>,
    pub superio_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurvePreset {
    Aggressive,
    Standard,
    Quiet,
    Full,
}

impl CurvePreset {
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "aggressive" | "agg" | "default" => Some(CurvePreset::Aggressive),
            "standard" | "balanced" | "std" => Some(CurvePreset::Standard),
            "quiet" | "silent" => Some(CurvePreset::Quiet),
            "full" | "max" | "100" => Some(CurvePreset::Full),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            CurvePreset::Aggressive => "aggressive",
            CurvePreset::Standard => "standard",
            CurvePreset::Quiet => "quiet",
            CurvePreset::Full => "full",
        }
    }

    /// Returns curve points as (Temp_C, Fan_Percent)
    pub fn points(&self) -> &'static [(f32, u8)] {
        match self {
            // Aggressive: 40% idle floor for VRM/GDDR6 cooling, ramps quickly to 100% by 72°C
            CurvePreset::Aggressive => &[
                (30.0, 40),
                (45.0, 55),
                (55.0, 70),
                (65.0, 85),
                (72.0, 100),
            ],
            // Standard: moderate curve reaching 100% at 80°C
            CurvePreset::Standard => &[
                (35.0, 30),
                (50.0, 50),
                (60.0, 65),
                (70.0, 80),
                (80.0, 100),
            ],
            // Quiet: low idle floor, allows higher temps before ramping
            CurvePreset::Quiet => &[
                (40.0, 25),
                (55.0, 40),
                (65.0, 55),
                (75.0, 75),
                (85.0, 100),
            ],
            CurvePreset::Full => &[
                (0.0, 100),
                (100.0, 100),
            ],
        }
    }

    /// Compute target fan percentage (0-100) based on temperature
    pub fn calculate_percentage(&self, temp_c: f32) -> u8 {
        if *self == CurvePreset::Full {
            return 100;
        }

        let pts = self.points();
        if temp_c <= pts[0].0 {
            return pts[0].1;
        }
        if temp_c >= pts[pts.len() - 1].0 {
            return pts[pts.len() - 1].1;
        }

        for i in 0..pts.len() - 1 {
            let (t0, p0) = pts[i];
            let (t1, p1) = pts[i + 1];
            if temp_c >= t0 && temp_c <= t1 {
                let ratio = (temp_c - t0) / (t1 - t0);
                let pct = p0 as f32 + ratio * (p1 as f32 - p0 as f32);
                return pct.round().clamp(0.0, 100.0) as u8;
            }
        }

        pts[pts.len() - 1].1
    }

    /// Compute target PWM value (0-255)
    pub fn calculate_pwm(&self, temp_c: f32) -> u8 {
        let pct = self.calculate_percentage(temp_c);
        ((pct as f32 / 100.0) * 255.0).round().clamp(0.0, 255.0) as u8
    }
}

fn is_superio(name: &str) -> bool {
    ["nct6686", "nct6687", "nct6683"].iter().any(|chip| name.starts_with(chip))
}

pub fn superio_writable(driver: &str) -> bool {
    driver.contains("6687") || Path::new("/sys/module/nct6687").exists()
}

pub fn find_superio_hwmon() -> Option<(String, PathBuf)> {
    let hwmon_root = Path::new("/sys/class/hwmon");
    if let Ok(entries) = fs::read_dir(hwmon_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if let Ok(name) = fs::read_to_string(p.join("name")) {
                let n = name.trim();
                if is_superio(n) {
                    return Some((n.to_string(), p));
                }
            }
        }
    }
    None
}

pub fn read_sensors() -> SensorReadings {
    let mut readings = SensorReadings::default();
    let hwmon_root = Path::new("/sys/class/hwmon");

    if let Ok(entries) = fs::read_dir(hwmon_root) {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = fs::read_to_string(p.join("name")).unwrap_or_default();
            let n = name.trim();

            if n == "k10temp" {
                if let Ok(t_str) = fs::read_to_string(p.join("temp1_input")) {
                    if let Ok(milli) = t_str.trim().parse::<f32>() {
                        readings.cpu_temp = Some(milli / 1000.0);
                    }
                }
            } else if n == "amdgpu" {
                if let Ok(t_str) = fs::read_to_string(p.join("temp1_input")) {
                    if let Ok(milli) = t_str.trim().parse::<f32>() {
                        readings.gpu_temp = Some(milli / 1000.0);
                    }
                }
            } else if is_superio(n) {
                readings.superio_driver = Some(n.to_string());
                readings.superio_path = Some(p.clone());

                // Read named temps
                for i in 1..=16 {
                    let label_file = p.join(format!("temp{}_label", i));
                    let input_file = p.join(format!("temp{}_input", i));
                    if let (Ok(lbl), Ok(val)) = (fs::read_to_string(&label_file), fs::read_to_string(&input_file)) {
                        let l = lbl.trim();
                        if let Ok(milli) = val.trim().parse::<f32>() {
                            let temp = milli / 1000.0;
                            if l.contains("VRM") {
                                readings.vrm_temp = Some(temp);
                            } else if l == "System" && readings.system_temp.is_none() {
                                readings.system_temp = Some(temp);
                            } else if l == "CPU" && readings.cpu_temp.is_none() {
                                readings.cpu_temp = Some(temp);
                            }
                        }
                    }
                }

                // Read fans 1-8
                for i in 1..=8 {
                    let fan_input = p.join(format!("fan{}_input", i));
                    let fan_label = p.join(format!("fan{}_label", i));
                    let pwm_file = p.join(format!("pwm{}", i));
                    let pwm_enable_file = p.join(format!("pwm{}_enable", i));

                    if fan_input.exists() || pwm_file.exists() {
                        let rpm = fs::read_to_string(&fan_input)
                            .ok()
                            .and_then(|s| s.trim().parse::<u32>().ok())
                            .unwrap_or(0);

                        let raw_label = fs::read_to_string(&fan_label)
                            .map(|s| s.trim().to_string())
                            .unwrap_or_default();

                        let label = match i as u8 {
                            2 => "CPU Fan (J1)".to_string(),
                            1 => "Multi-Fan F1 (J4003)".to_string(),
                            n => if !raw_label.is_empty() && raw_label != "Pump Fan" {
                                raw_label
                            } else {
                                format!("System Fan #{}", n.saturating_sub(2))
                            },
                        };

                        let pwm = fs::read_to_string(&pwm_file)
                            .ok()
                            .and_then(|s| s.trim().parse::<u8>().ok())
                            .unwrap_or(0);

                        let pwm_enable = fs::read_to_string(&pwm_enable_file)
                            .ok()
                            .and_then(|s| s.trim().parse::<u8>().ok())
                            .unwrap_or(0);

                        readings.fans.push(FanChannel {
                            channel: i,
                            label,
                            rpm,
                            pwm,
                            pwm_enable,
                        });
                    }
                }
            }
        }
    }

    // Fallback for GPU if not captured via /sys/class/hwmon
    if readings.gpu_temp.is_none() {
        if let Ok(val) = fs::read_to_string("/sys/class/drm/card0/device/hwmon/hwmon1/temp1_input")
            .or_else(|_| fs::read_to_string("/sys/class/drm/card0/device/hwmon/hwmon0/temp1_input"))
        {
            if let Ok(milli) = val.trim().parse::<f32>() {
                readings.gpu_temp = Some(milli / 1000.0);
            }
        }
    }

    readings
}

pub fn set_fan_pwm(channel: u8, pwm: u8) -> Result<(), String> {
    let (_, superio_path) = find_superio_hwmon()
        .ok_or_else(|| "Nuvoton Super I/O chip not detected. Is nct6687 driver loaded?".to_string())?;

    let channels: Vec<u8> = if channel == 0 {
        vec![1, 2] // set both main channels
    } else {
        vec![channel]
    };

    for ch in channels {
        let enable_path = superio_path.join(format!("pwm{}_enable", ch));
        let pwm_path = superio_path.join(format!("pwm{}", ch));

        if !pwm_path.exists() {
            return Err(format!("PWM channel {} does not exist on {}", ch, superio_path.display()));
        }

        // 1 = manual control
        if enable_path.exists() {
            fs::write(&enable_path, b"1\n")
                .map_err(|e| format!("Failed to set manual PWM mode on {}: {}", enable_path.display(), e))?;
        }

        fs::write(&pwm_path, format!("{}\n", pwm).as_bytes())
            .map_err(|e| format!("Failed to write PWM value to {}: {}", pwm_path.display(), e))?;
    }

    Ok(())
}

pub fn set_fan_auto(channel: u8) -> Result<(), String> {
    let (_, superio_path) = find_superio_hwmon()
        .ok_or_else(|| "Nuvoton Super I/O chip not detected.".to_string())?;

    let channels: Vec<u8> = if channel == 0 {
        vec![1, 2]
    } else {
        vec![channel]
    };

    for ch in channels {
        let enable_path = superio_path.join(format!("pwm{}_enable", ch));
        if enable_path.exists() {
            // Mode 5 = Smart Fan / Auto mode on Nuvoton chips
            let _ = fs::write(&enable_path, b"5\n").or_else(|_| fs::write(&enable_path, b"2\n"));
        }
    }

    Ok(())
}

pub fn show_fan_status() {
    let sensors = read_sensors();

    println!("Sensors:");
    match &sensors.superio_driver {
        Some(drv) => {
            let mode = if superio_writable(drv) { "Read+Write (PWM Fan Control Available)" } else { "Read-Only (Install nct6687 for fan control)" };
            println!("Super I/O Chip:      {} [{}]", drv, mode);
        }
        None => {
            println!("Super I/O Chip:      NOT LOADED");
        }
    }

    let cpu_str = sensors.cpu_temp.map(|t| format!("{:.1}°C", t)).unwrap_or_else(|| "N/A".into());
    let gpu_str = sensors.gpu_temp.map(|t| format!("{:.1}°C", t)).unwrap_or_else(|| "N/A".into());
    let vrm_str = sensors.vrm_temp.map(|t| format!("{:.1}°C", t)).unwrap_or_else(|| "N/A".into());
    let sys_str = sensors.system_temp.map(|t| format!("{:.1}°C", t)).unwrap_or_else(|| "N/A".into());

    println!("CPU Temp (Tctl):     {}", cpu_str);
    println!("GPU Temp (edge):     {}", gpu_str);
    println!("VRM MOS Temp:        {}", vrm_str);
    println!("Motherboard Temp:    {}", sys_str);

    println!("\nFan channels:");
    if sensors.fans.is_empty() {
        println!("  No fan telemetry available. (Requires nct6687 or nct6683 driver)");
    } else {
        for f in &sensors.fans {
            let pct = ((f.pwm as f32 / 255.0) * 100.0).round() as u8;
            let mode_str = match f.pwm_enable {
                1 => "Manual PWM",
                2 => "Thermal Curve",
                5 => "SmartFan Auto",
                _ => "Auto/BIOS",
            };
            let primary = if f.channel == DEFAULT_FAN_CHANNEL { " [Primary Heatsink Header J1]" } else { "" };
            println!("  Channel {}: {:<22} | {:>4} RPM | PWM: {:>3}/255 ({:>3}%) | Mode: {}{}",
                f.channel, f.label, f.rpm, f.pwm, pct, mode_str, primary);
        }
    }

    let service_active = Path::new("/run/systemd/units/invocation:bc250-fan.service").exists()
        || check_service_running("bc250-fan.service");
    println!("\nFan service:");
    if service_active {
        println!("  bc250-fan.service:   ACTIVE (Running dynamic curve)");
    } else {
        println!("  bc250-fan.service:   INACTIVE (Start with: sudo systemctl enable --now bc250-fan.service)");
    }
}

fn check_service_running(unit: &str) -> bool {
    std::process::Command::new("systemctl")
        .args(["is-active", "--quiet", unit])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn run_fan_daemon(preset: CurvePreset, channel: u8, foreground: bool) {
    if foreground {
        println!("[bc250] Fan curve {} on channel {}, Ctrl+C to stop", preset.as_str(), channel);
    }

    let mut current_pwm = 128u8;
    let mut hold_cycles = 0usize;

    // Apply baseline right away
    let _ = set_fan_pwm(channel, current_pwm);

    loop {
        let sensors = read_sensors();

        // Effective temp is the highest between CPU and GPU
        let eff_temp = match (sensors.cpu_temp, sensors.gpu_temp) {
            (Some(c), Some(g)) => c.max(g),
            (Some(c), None) => c,
            (None, Some(g)) => g,
            (None, None) => 60.0, // safe fallback
        };

        let target_pwm = preset.calculate_pwm(eff_temp);

        // Hysteresis & Smoothing:
        // - Ramp up immediately if target > current
        // - Wait 3 cycles (6s) before stepping down to prevent fan oscillation
        if target_pwm > current_pwm {
            current_pwm = target_pwm;
            hold_cycles = 0;
            let _ = set_fan_pwm(channel, current_pwm);
        } else if target_pwm < current_pwm {
            hold_cycles += 1;
            if hold_cycles >= 3 {
                // Step down smoothly by at most 15 units per cycle
                let step = 15.min(current_pwm - target_pwm);
                current_pwm -= step;
                hold_cycles = 0;
                let _ = set_fan_pwm(channel, current_pwm);
            }
        } else {
            hold_cycles = 0;
        }

        if foreground {
            let cpu_s = sensors.cpu_temp.map(|t| format!("{:.1}°C", t)).unwrap_or_else(|| "?".into());
            let gpu_s = sensors.gpu_temp.map(|t| format!("{:.1}°C", t)).unwrap_or_else(|| "?".into());
            let rpm = sensors.fans.iter().find(|f| f.channel == channel).map(|f| f.rpm).unwrap_or(0);
            let pct = ((current_pwm as f32 / 255.0) * 100.0).round() as u8;
            print!("\r[Fan] Max: {:.1}°C (CPU: {}, GPU: {}) -> PWM: {}/255 ({}%) | {} RPM   ",
                eff_temp, cpu_s, gpu_s, current_pwm, pct, rpm);
            let _ = std::io::Write::flush(&mut std::io::stdout());
        }

        thread::sleep(Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_aggressive_curve_points() {
        let preset = CurvePreset::Aggressive;
        // Below 30°C: 40% idle floor
        assert_eq!(preset.calculate_percentage(25.0), 40);
        assert_eq!(preset.calculate_percentage(30.0), 40);

        // 45°C: 55%
        assert_eq!(preset.calculate_percentage(45.0), 55);

        // 55°C: 70%
        assert_eq!(preset.calculate_percentage(55.0), 70);

        // 65°C: 85%
        assert_eq!(preset.calculate_percentage(65.0), 85);

        // 72°C+: 100% full speed
        assert_eq!(preset.calculate_percentage(72.0), 100);
        assert_eq!(preset.calculate_percentage(85.0), 100);

        // PWM calculations
        assert_eq!(preset.calculate_pwm(25.0), 102); // 40% of 255
        assert_eq!(preset.calculate_pwm(72.0), 255); // 100% of 255
    }

    #[test]
    fn test_curve_presets_parsing() {
        assert_eq!(CurvePreset::from_str("aggressive"), Some(CurvePreset::Aggressive));
        assert_eq!(CurvePreset::from_str("standard"), Some(CurvePreset::Standard));
        assert_eq!(CurvePreset::from_str("quiet"), Some(CurvePreset::Quiet));
        assert_eq!(CurvePreset::from_str("full"), Some(CurvePreset::Full));
        assert_eq!(CurvePreset::from_str("nonexistent"), None);
    }
}


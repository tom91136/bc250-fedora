// SPDX-License-Identifier: MIT
// Copyright (c) 2025 Marcus Medom Ryding
// Safe points from filippor/cyan-skillfish-governor default-config.toml
// GPU clock and voltage control through amdgpu's pp_od_clk_voltage (AMD BC-250 / Cyan Skillfish)

use std::fs;
use std::path::PathBuf;

// Proven safe frequency (MHz) and voltage (mV) points for Cyan Skillfish
pub const SAFE_POINTS: &[(u32, u32)] = &[
    (500, 700),
    (1000, 800),
    (1175, 850),
    (1500, 900),
    (1600, 910),
    (1700, 920),
    (1850, 930),
    (2000, 960),
];

pub fn voltage_for_freq(freq: u32) -> u32 {
    if freq <= SAFE_POINTS[0].0 {
        return SAFE_POINTS[0].1;
    }
    for i in 0..SAFE_POINTS.len() - 1 {
        let (f_low, v_low) = SAFE_POINTS[i];
        let (f_high, v_high) = SAFE_POINTS[i + 1];
        if freq >= f_low && freq <= f_high {
            let span = f_high - f_low;
            let offset = freq - f_low;
            let v_delta = v_high - v_low;
            return v_low + (v_delta * offset) / span;
        }
    }
    SAFE_POINTS.last().unwrap().1
}

fn od_value(text: &str, section: &str, unit: &str) -> Option<u32> {
    let mut lines = text.lines().skip_while(|l| l.trim() != section);
    lines.nth(1)?.split_whitespace().nth(1)?.strip_suffix(unit)?.parse().ok()
}

pub fn drm_device_file(name: &str) -> Option<PathBuf> {
    (0..4)
        .map(|card| PathBuf::from(format!("/sys/class/drm/card{}/device/{}", card, name)))
        .find(|p| p.exists())
}

pub struct Gfx {
    od: PathBuf,
}

impl Gfx {
    pub fn open() -> Result<Self, String> {
        drm_device_file("pp_od_clk_voltage")
            .map(|od| Self { od })
            .ok_or_else(|| "pp_od_clk_voltage not found under /sys/class/drm/card*/device/".to_string())
    }

    fn write(&self, cmd: &str) -> Result<(), String> {
        fs::write(&self.od, cmd).map_err(|e| format!("{} <- {:?}: {}", self.od.display(), cmd.trim(), e))
    }

    pub fn set_frequency(&self, freq_mhz: u32) -> Result<(), String> {
        self.write(&format!("vc 0 {} {}\n", freq_mhz, voltage_for_freq(freq_mhz)))?;
        self.write("c\n")
    }

    pub fn restore(&self) -> Result<(), String> {
        self.write("r\n")?;
        self.write("c\n")
    }

    pub fn current(&self) -> Result<(u32, u32), String> {
        let text = fs::read_to_string(&self.od).map_err(|e| format!("{}: {}", self.od.display(), e))?;
        od_value(&text, "OD_SCLK:", "Mhz")
            .zip(od_value(&text, "OD_VDDC:", "mV"))
            .ok_or_else(|| format!("unexpected {} contents", self.od.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_od_parse() {
        let text = "OD_SCLK:\n0: 1500Mhz *\nOD_VDDC:\n0: 900mV *\nOD_RANGE:\nSCLK:     350Mhz       2000Mhz\n";
        assert_eq!(od_value(text, "OD_SCLK:", "Mhz"), Some(1500));
        assert_eq!(od_value(text, "OD_VDDC:", "mV"), Some(900));
    }

    #[test]
    fn test_voltage_curve() {
        assert_eq!(voltage_for_freq(350), 700);
        assert_eq!(voltage_for_freq(1850), 930);
        assert_eq!(voltage_for_freq(1100), 828);
    }
}

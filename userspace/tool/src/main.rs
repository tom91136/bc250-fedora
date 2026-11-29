// AMD BC-250 control tool and GPU governor

mod cmos;
mod fan;
mod gfx;
mod governor;
mod status;

use std::env;
use std::fs;
use std::path::Path;

fn print_help() {
    println!(r#"USAGE:
    bc250 <COMMAND> [OPTIONS]

COMMANDS:
    status              Display full hardware, 40-CU unlock, firmware, and governor status
    fan [SUBCOMMAND]    Monitor and control cooling fans (NCT6686 Super I/O)
                        - status: View fan RPMs, PWM %, and CPU/GPU/VRM temps
                        - set <PCT|PWM>: Set manual fan speed (e.g. `bc250 fan set 80%`)
                        - curve [PRESET]: Run live interactive fan curve (aggressive, standard, quiet)
                        - auto: Restore automatic/BIOS fan control
    vram [SIZE_MB]      Read or set CMOS VRAM carve (e.g. `bc250 vram 1024` for 1GB VRAM)
    governor            Run the dynamic SMU GPU frequency governor daemon (foreground)
    perf <on|off>       Toggle GPU performance boost mode (lock to 1850 MHz or dynamic)
    clock [FREQ_MHZ]    Directly query or set GPU clock via SMU (e.g. `bc250 clock 1850`)
    help                Print this help message

EXAMPLES:
    sudo bc250 status             # Inspect CUs, SDMA firmware, CMOS VRAM, and SMU clocks
    sudo bc250 fan                # Inspect cooling fan RPM, PWM duty cycle, and thermal zones
    sudo bc250 fan set 85%        # Set primary heatsink fan (J1) to 85% speed
    sudo bc250 vram 1024          # Set VRAM to 1 GB (gives ~14.5 GB RAM to Linux)
    sudo bc250 perf on            # Lock GPU at max boost for benchmarks
    sudo bc250 perf off           # Return to dynamic power-saving governor
    sudo bc250 governor           # Run governor daemon (typically run via systemd)
"#);
}

fn main() {
    let args: Vec<String> = env::args().collect();

    if args.len() < 2 {
        print_help();
        return;
    }

    let cmd = args[1].to_lowercase();
    match cmd.as_str() {
        "status" => {
            status::show_status();
        }
        "fan" | "fans" => {
            if args.len() < 3 || args[2] == "status" {
                fan::show_fan_status();
            } else {
                match args[2].to_lowercase().as_str() {
                    "set" => {
                        if args.len() < 4 {
                            eprintln!("Usage: bc250 fan set <PERCENT% | PWM (0-255)> [CHANNEL]");
                            eprintln!("Example: bc250 fan set 80%     (Sets primary heatsink fan J1 to 80%)");
                            eprintln!("         bc250 fan set 255     (Sets fan to 100% PWM)");
                            std::process::exit(1);
                        }
                        let val_str = &args[3];
                        let channel = args.get(4)
                            .and_then(|s| s.parse::<u8>().ok())
                            .unwrap_or(fan::DEFAULT_FAN_CHANNEL);

                        let pwm: u8 = if val_str.ends_with('%') {
                            let pct_str = val_str.trim_end_matches('%');
                            match pct_str.parse::<f32>() {
                                Ok(p) => ((p.clamp(0.0, 100.0) / 100.0) * 255.0).round() as u8,
                                Err(_) => {
                                    eprintln!("Invalid percentage: {}", val_str);
                                    std::process::exit(1);
                                }
                            }
                        } else {
                            match val_str.parse::<u8>() {
                                Ok(v) => v,
                                Err(_) => {
                                    eprintln!("Invalid PWM value: {} (expected 0-255 or 0-100%)", val_str);
                                    std::process::exit(1);
                                }
                            }
                        };

                        let pct = ((pwm as f32 / 255.0) * 100.0).round() as u8;
                        println!("[bc250] Setting fan channel {} to PWM {}/255 ({}%)...", channel, pwm, pct);
                        if let Err(e) = fan::set_fan_pwm(channel, pwm) {
                            eprintln!("[bc250] [ERROR] Failed to set fan PWM: {} (run with sudo)", e);
                            std::process::exit(1);
                        }
                        println!("[bc250] Fan PWM applied.");
                    }
                    "auto" => {
                        let channel = args.get(3)
                            .and_then(|s| s.parse::<u8>().ok())
                            .unwrap_or(fan::DEFAULT_FAN_CHANNEL);
                        println!("[bc250] Restoring auto control on fan channel {}...", channel);
                        if let Err(e) = fan::set_fan_auto(channel) {
                            eprintln!("[bc250] [ERROR] Failed to restore auto mode: {} (run with sudo)", e);
                            std::process::exit(1);
                        }
                        println!("[bc250] Auto mode restored.");
                    }
                    "curve" => {
                        let preset_name = args.get(3).map(|s| s.as_str()).unwrap_or("aggressive");
                        let preset = fan::CurvePreset::from_str(preset_name).unwrap_or(fan::CurvePreset::Aggressive);
                        let channel = args.get(4)
                            .and_then(|s| s.parse::<u8>().ok())
                            .unwrap_or(fan::DEFAULT_FAN_CHANNEL);
                        fan::run_fan_daemon(preset, channel, true);
                    }
                    "daemon" => {
                        let mut preset = fan::CurvePreset::Aggressive;
                        let mut channel = fan::DEFAULT_FAN_CHANNEL;
                        let mut i = 3;
                        while i < args.len() {
                            if args[i] == "--curve" && i + 1 < args.len() {
                                preset = fan::CurvePreset::from_str(&args[i + 1]).unwrap_or(fan::CurvePreset::Aggressive);
                                i += 2;
                            } else if args[i] == "--channel" && i + 1 < args.len() {
                                channel = args[i + 1].parse().unwrap_or(fan::DEFAULT_FAN_CHANNEL);
                                i += 2;
                            } else {
                                preset = fan::CurvePreset::from_str(&args[i]).unwrap_or(preset);
                                i += 1;
                            }
                        }
                        fan::run_fan_daemon(preset, channel, false);
                    }
                    unknown => {
                        eprintln!("Unknown fan command: '{}'. Use 'status', 'set', 'curve', 'auto', or 'daemon'.", unknown);
                        std::process::exit(1);
                    }
                }
            }
        }
        "vram" | "mem" => {
            if args.len() >= 3 {
                let size_str = &args[2];
                match size_str.parse::<u16>() {
                    Ok(size) => {
                        println!("[bc250] Setting CMOS UMA_SIZE to {} MB...", size);
                        match cmos::set_uma_size(size) {
                            Ok(aligned) => {
                                println!("[bc250] UMA_SIZE set to {} MB (aligned to 16 MB).", aligned);
                                println!("[bc250] Reboot the machine for the BIOS/AGESA memory split to take effect.");
                            }
                            Err(e) => {
                                eprintln!("[bc250] [ERROR] Failed to set UMA_SIZE: {}", e);
                                std::process::exit(1);
                            }
                        }
                    }
                    Err(_) => {
                        eprintln!("[bc250] [ERROR] Invalid size: '{}'. Expected integer MB (e.g. 1024, 2048, 4096)", size_str);
                        std::process::exit(1);
                    }
                }
            } else {
                println!("[bc250] Reading CMOS memory configuration...");
                match cmos::read_cmos() {
                    Ok(conf) => {
                        cmos::print_memconf(&conf);
                    }
                    Err(e) => {
                        eprintln!("[bc250] [ERROR] {}", e);
                        std::process::exit(1);
                    }
                }
            }
        }
        "governor" | "daemon" => {
            if let Err(e) = governor::run_governor() {
                eprintln!("[bc250-governor] [ERROR] {}", e);
                std::process::exit(1);
            }
        }
        "perf" => {
            if args.len() < 3 {
                eprintln!("Usage: bc250 perf <on|off>");
                std::process::exit(1);
            }
            let trigger_dir = Path::new("/run/bc250");
            let trigger_file = Path::new(governor::PERF_MODE_TRIGGER);

            match args[2].to_lowercase().as_str() {
                "on" | "enable" | "1" => {
                    let _ = fs::create_dir_all(trigger_dir);
                    if let Err(e) = fs::write(trigger_file, "1\n") {
                        eprintln!("[bc250] Failed to enable performance mode: {} (run with sudo)", e);
                        std::process::exit(1);
                    }
                    println!("[bc250] Performance mode ENABLED: GPU locked to 1850 MHz boost.");
                }
                "off" | "disable" | "0" => {
                    if trigger_file.exists() {
                        let _ = fs::remove_file(trigger_file);
                    }
                    println!("[bc250] Performance mode DISABLED: Dynamic scaling restored ({} MHz -> {} MHz).", governor::MIN_FREQ_MHZ, governor::MAX_FREQ_MHZ);
                }
                _ => {
                    eprintln!("Unknown perf option: {}. Use 'on' or 'off'.", args[2]);
                    std::process::exit(1);
                }
            }
        }
        "clock" | "freq" => {
            match gfx::Gfx::open() {
                Ok(gfx) => {
                    if args.len() >= 3 {
                        if let Ok(freq) = args[2].parse::<u32>() {
                            println!("[bc250] Setting GPU frequency to {} MHz...", freq);
                            if let Err(e) = gfx.set_frequency(freq) {
                                eprintln!("[bc250] [ERROR] Failed to set frequency: {}", e);
                                std::process::exit(1);
                            }
                            println!("[bc250] Clock set successfully.");
                        } else {
                            eprintln!("Invalid frequency: {}", args[2]);
                            std::process::exit(1);
                        }
                    } else {
                        match gfx.current() {
                            Ok((f, v)) => {
                                println!("Current GPU clock: {} MHz ({} mV)", f, v);
                            }
                            Err(e) => {
                                eprintln!("[bc250] [ERROR] Query failed: {}", e);
                                std::process::exit(1);
                            }
                        }
                    }
                }
                Err(e) => {
                    eprintln!("[bc250] [ERROR] {}", e);
                    std::process::exit(1);
                }
            }
        }
        "help" | "--help" | "-h" => {
            print_help();
        }
        unknown => {
            eprintln!("Unknown command: '{}'. Run 'bc250 help' for available commands.", unknown);
            std::process::exit(1);
        }
    }
}

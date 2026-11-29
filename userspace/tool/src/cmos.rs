// SPDX-License-Identifier: MIT
// Copyright (c) 2026 fanoush
// Ported from fanoush/bc250_memcfg main.cpp
// CMOS NVRAM reader and writer for AMD BC-250 memory configuration

extern "C" {
    fn iopl(level: i32) -> i32;
}

pub const LINUX_TOOL_SIGNATURE: u32 = 0x42435041; // "APCB"
pub const ABL_SIGNATURE: u32 = 0x4C424124;        // "$ABL"
pub const CMOS_BAD_ERROR_CODE: u32 = 0x42534D43;  // "CMSB"
pub const WATCH_DOG_TIMER_FIRED: u32 = 0x46544457;// "WDTF"
pub const CHECKSUM_ERROR_CODE: u32 = 0x454B4843;  // "CHKE"
pub const SIGNATURE_ERROR_CODE: u32 = 0x45474953; // "SIGE"

#[repr(C, packed)]
#[derive(Debug, Clone, Copy)]
pub struct MemConf {
    pub signature: u32,  // 0x90
    pub checksum: u16,   // 0x94
    pub clock_speed: u16,// 0x96
    pub t_cl: u8,        // 0x98
    pub t_ras: u8,       // 0x99
    pub t_rcdrd: u8,     // 0x9A
    pub t_rcdwr: u8,     // 0x9B
    pub t_rcab: u8,      // 0x9C
    pub t_rcpb: u8,      // 0x9D
    pub t_rpab: u8,      // 0x9E
    pub t_rppb: u8,      // 0x9F
    pub t_rrds: u8,      // 0xA0
    pub t_rrdl: u8,      // 0xA1
    pub t_rtp: u8,       // 0xA2
    pub t_faw: u8,       // 0xA3
    pub t_ref: u16,      // 0xA4
    pub rfcpb: u16,      // 0xA6
    pub t_rfc: u16,      // 0xA8
    pub uma_size: u16,   // 0xAA (in MB, 16MB aligned)
}

#[inline]
unsafe fn outb(port: u16, val: u8) {
    std::arch::asm!("out dx, al", in("dx") port, in("al") val, options(nostack, preserves_flags));
}

#[inline]
unsafe fn inb(port: u16) -> u8 {
    let val: u8;
    std::arch::asm!("in al, dx", out("al") val, in("dx") port, options(nostack, preserves_flags));
    val
}

#[inline]
unsafe fn io_index_read_byte(index_port: u16, data_port: u16, offset: u8) -> u8 {
    outb(index_port, offset);
    inb(data_port)
}

#[inline]
unsafe fn io_index_write_byte(index_port: u16, data_port: u16, offset: u8, val: u8) {
    outb(index_port, offset);
    outb(data_port, val);
}

pub fn calc_checksum(data: &[u8]) -> u16 {
    let mut sum: u16 = 0;
    for &b in data {
        sum = sum.wrapping_add(b as u16);
    }
    sum
}

pub fn read_cmos() -> Result<MemConf, String> {
    unsafe {
        if iopl(3) != 0 {
            return Err("Failed to obtain I/O port permissions (iopl(3)). Run as root.".into());
        }
        let cmos_port = 0x72u16;
        let mut raw = [0u8; std::mem::size_of::<MemConf>()];
        for (i, byte) in raw.iter_mut().enumerate() {
            *byte = io_index_read_byte(cmos_port, cmos_port + 1, (0x90 + i) as u8);
        }
        let conf = std::ptr::read_unaligned(raw.as_ptr() as *const MemConf);
        Ok(conf)
    }
}

pub fn set_uma_size(size_mb: u16) -> Result<u16, String> {
    if !(256..=16384).contains(&size_mb) {
        return Err("UMA_SIZE must be between 256 and 16384 MB".into());
    }
    let aligned_size = size_mb & 0xFFF0; // 16MB alignment

    unsafe {
        if iopl(3) != 0 {
            return Err("Failed to obtain I/O port permissions (iopl(3)). Run as root.".into());
        }
        let cmos_port = 0x72u16;
        let mut raw = [0u8; std::mem::size_of::<MemConf>()];
        for (i, byte) in raw.iter_mut().enumerate() {
            *byte = io_index_read_byte(cmos_port, cmos_port + 1, (0x90 + i) as u8);
        }
        let mut conf = std::ptr::read_unaligned(raw.as_ptr() as *const MemConf);
        conf.uma_size = aligned_size;
        conf.signature = LINUX_TOOL_SIGNATURE;

        let conf_bytes = std::slice::from_raw_parts(
            &conf as *const MemConf as *const u8,
            std::mem::size_of::<MemConf>(),
        );
        let mut new_raw = [0u8; std::mem::size_of::<MemConf>()];
        new_raw.copy_from_slice(conf_bytes);

        // Checksum calculation: sum of bytes starting at offset 6 (ClockSpeed) through end
        let chk = calc_checksum(&new_raw[6..]);
        conf.checksum = chk;

        let final_bytes = std::slice::from_raw_parts(
            &conf as *const MemConf as *const u8,
            std::mem::size_of::<MemConf>(),
        );

        for (i, byte) in final_bytes.iter().enumerate() {
            io_index_write_byte(cmos_port, cmos_port + 1, (0x90 + i) as u8, *byte);
        }
        Ok(aligned_size)
    }
}

pub fn print_memconf(conf: &MemConf) {
    let sig = conf.signature;
    let chk = conf.checksum;
    let clk = conf.clock_speed;
    let t_cl = conf.t_cl;
    let t_ras = conf.t_ras;
    let t_rcdrd = conf.t_rcdrd;
    let t_rcdwr = conf.t_rcdwr;
    let t_rcab = conf.t_rcab;
    let t_rcpb = conf.t_rcpb;
    let t_rpab = conf.t_rpab;
    let t_rppb = conf.t_rppb;
    let t_rrds = conf.t_rrds;
    let t_rrdl = conf.t_rrdl;
    let t_rtp = conf.t_rtp;
    let t_faw = conf.t_faw;
    let t_ref = conf.t_ref;
    let rfcpb = conf.rfcpb;
    let t_rfc = conf.t_rfc;
    let uma = conf.uma_size;

    let sig_name = match sig {
        LINUX_TOOL_SIGNATURE => "LINUX_TOOL_SIGNATURE",
        ABL_SIGNATURE => "ABL_SIGNATURE",
        CMOS_BAD_ERROR_CODE => "CMOS_BAD_ERROR_CODE",
        WATCH_DOG_TIMER_FIRED => "WATCH_DOG_TIMER_FIRED",
        CHECKSUM_ERROR_CODE => "CHECKSUM_ERROR_CODE",
        SIGNATURE_ERROR_CODE => "SIGNATURE_ERROR_CODE",
        _ => "UNKNOWN_SIGNATURE",
    };

    println!("Signature    : 0x{:08X} ({})", sig, sig_name);
    println!("Checksum     : 0x{:04X}", chk);
    println!("ClockSpeed   : {} MHz", clk);
    println!("tCL          : {:02}", t_cl);
    println!("tRAS         : {:02}", t_ras);
    println!("tRCDRD       : {:02}", t_rcdrd);
    println!("tRCDWR       : {:02}", t_rcdwr);
    println!("tRCAb        : {:02}", t_rcab);
    println!("tRCPb        : {:02}", t_rcpb);
    println!("tRPAb        : {:02}", t_rpab);
    println!("tRPPb        : {:02}", t_rppb);
    println!("tRRDS        : {:02}", t_rrds);
    println!("tRRDL        : {:02}", t_rrdl);
    println!("tRTP         : {:02}", t_rtp);
    println!("tFAW         : {:02}", t_faw);
    println!("tREF         : {:04}", t_ref);
    println!("RFCPb        : {:04}", rfcpb);
    println!("tRFC         : {:04}", t_rfc);
    println!("UMA_SIZE     : {} MB ({:.1} GB VRAM)", uma, uma as f32 / 1024.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_calc_checksum() {
        let dummy = [0x01u8, 0x02, 0x03, 0x04];
        assert_eq!(calc_checksum(&dummy), 10);
    }

    #[test]
    fn test_uma_alignment() {
        let size = 1000u16;
        let aligned = size & 0xFFF0;
        assert_eq!(aligned, 992);
        assert_eq!(aligned % 16, 0);
    }
}

// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use crc::{Algorithm, Crc, NoTable};

#[derive(Clone, Copy)]
pub enum Kind {
    C8(&'static Algorithm<u8>),
    C16(&'static Algorithm<u16>),
    C32(&'static Algorithm<u32>),
    Xor8,
    Sum8,
    Lrc8,
    Sum16,
    Sum32,
}

pub struct Entry {
    pub name: &'static str,
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Order {
    Auto,
    Big,
    Little,
}

impl Order {
    pub fn label(self) -> &'static str {
        match self {
            Order::Auto => "Usual order",
            Order::Big => "High byte first",
            Order::Little => "Low byte first",
        }
    }
}

pub fn find(name: &str) -> Option<usize> {
    CATALOG.iter().position(|entry| entry.name.eq_ignore_ascii_case(name))
}

pub fn compute(index: usize, data: &[u8], order: Order) -> Vec<u8> {
    let Some(entry) = CATALOG.get(index) else {
        return Vec::new();
    };
    let (value, bytes, reflected): (u64, usize, bool) = match entry.kind {
        Kind::C8(algorithm) => (Crc::<u8, NoTable>::new(algorithm).checksum(data) as u64, 1, algorithm.refout),
        Kind::C16(algorithm) => (Crc::<u16, NoTable>::new(algorithm).checksum(data) as u64, (algorithm.width as usize).div_ceil(8), algorithm.refout),
        Kind::C32(algorithm) => (Crc::<u32, NoTable>::new(algorithm).checksum(data) as u64, (algorithm.width as usize).div_ceil(8), algorithm.refout),
        Kind::Xor8 => (data.iter().fold(0u8, |acc, byte| acc ^ byte) as u64, 1, false),
        Kind::Sum8 => (data.iter().fold(0u8, |acc, byte| acc.wrapping_add(*byte)) as u64, 1, false),
        Kind::Lrc8 => (data.iter().fold(0u8, |acc, byte| acc.wrapping_add(*byte)).wrapping_neg() as u64, 1, false),
        Kind::Sum16 => (data.iter().fold(0u16, |acc, byte| acc.wrapping_add(*byte as u16)) as u64, 2, false),
        Kind::Sum32 => (data.iter().fold(0u32, |acc, byte| acc.wrapping_add(*byte as u32)) as u64, 4, false),
    };
    let little = match order {
        Order::Auto => reflected,
        Order::Big => false,
        Order::Little => true,
    };
    let mut out: Vec<u8> = (0..bytes).map(|index| (value >> (8 * (bytes - 1 - index))) as u8).collect();
    if little {
        out.reverse();
    }
    out
}

pub static CATALOG: &[Entry] = &[
    Entry { name: "CRC-16/MODBUS", kind: Kind::C16(&crc::CRC_16_MODBUS) },
    Entry { name: "CRC-32/ISO-HDLC", kind: Kind::C32(&crc::CRC_32_ISO_HDLC) },
    Entry { name: "CRC-16/XMODEM", kind: Kind::C16(&crc::CRC_16_XMODEM) },
    Entry { name: "CRC-16/IBM-3740", kind: Kind::C16(&crc::CRC_16_IBM_3740) },
    Entry { name: "CRC-16/KERMIT", kind: Kind::C16(&crc::CRC_16_KERMIT) },
    Entry { name: "CRC-16/ARC", kind: Kind::C16(&crc::CRC_16_ARC) },
    Entry { name: "CRC-8/SMBUS", kind: Kind::C8(&crc::CRC_8_SMBUS) },
    Entry { name: "CRC-8/MAXIM-DOW", kind: Kind::C8(&crc::CRC_8_MAXIM_DOW) },
    Entry { name: "CRC-32/ISCSI", kind: Kind::C32(&crc::CRC_32_ISCSI) },
    Entry { name: "CRC-3/GSM", kind: Kind::C8(&crc::CRC_3_GSM) },
    Entry { name: "CRC-3/ROHC", kind: Kind::C8(&crc::CRC_3_ROHC) },
    Entry { name: "CRC-4/G-704", kind: Kind::C8(&crc::CRC_4_G_704) },
    Entry { name: "CRC-4/INTERLAKEN", kind: Kind::C8(&crc::CRC_4_INTERLAKEN) },
    Entry { name: "CRC-5/EPC-C1G2", kind: Kind::C8(&crc::CRC_5_EPC_C1G2) },
    Entry { name: "CRC-5/G-704", kind: Kind::C8(&crc::CRC_5_G_704) },
    Entry { name: "CRC-5/USB", kind: Kind::C8(&crc::CRC_5_USB) },
    Entry { name: "CRC-6/CDMA2000-A", kind: Kind::C8(&crc::CRC_6_CDMA2000_A) },
    Entry { name: "CRC-6/CDMA2000-B", kind: Kind::C8(&crc::CRC_6_CDMA2000_B) },
    Entry { name: "CRC-6/DARC", kind: Kind::C8(&crc::CRC_6_DARC) },
    Entry { name: "CRC-6/G-704", kind: Kind::C8(&crc::CRC_6_G_704) },
    Entry { name: "CRC-6/GSM", kind: Kind::C8(&crc::CRC_6_GSM) },
    Entry { name: "CRC-7/MMC", kind: Kind::C8(&crc::CRC_7_MMC) },
    Entry { name: "CRC-7/ROHC", kind: Kind::C8(&crc::CRC_7_ROHC) },
    Entry { name: "CRC-7/UMTS", kind: Kind::C8(&crc::CRC_7_UMTS) },
    Entry { name: "CRC-8/AUTOSAR", kind: Kind::C8(&crc::CRC_8_AUTOSAR) },
    Entry { name: "CRC-8/BLUETOOTH", kind: Kind::C8(&crc::CRC_8_BLUETOOTH) },
    Entry { name: "CRC-8/CDMA2000", kind: Kind::C8(&crc::CRC_8_CDMA2000) },
    Entry { name: "CRC-8/DARC", kind: Kind::C8(&crc::CRC_8_DARC) },
    Entry { name: "CRC-8/DVB-S2", kind: Kind::C8(&crc::CRC_8_DVB_S2) },
    Entry { name: "CRC-8/GSM-A", kind: Kind::C8(&crc::CRC_8_GSM_A) },
    Entry { name: "CRC-8/GSM-B", kind: Kind::C8(&crc::CRC_8_GSM_B) },
    Entry { name: "CRC-8/HITAG", kind: Kind::C8(&crc::CRC_8_HITAG) },
    Entry { name: "CRC-8/I-432-1", kind: Kind::C8(&crc::CRC_8_I_432_1) },
    Entry { name: "CRC-8/I-CODE", kind: Kind::C8(&crc::CRC_8_I_CODE) },
    Entry { name: "CRC-8/LTE", kind: Kind::C8(&crc::CRC_8_LTE) },
    Entry { name: "CRC-8/MIFARE-MAD", kind: Kind::C8(&crc::CRC_8_MIFARE_MAD) },
    Entry { name: "CRC-8/NRSC-5", kind: Kind::C8(&crc::CRC_8_NRSC_5) },
    Entry { name: "CRC-8/OPENSAFETY", kind: Kind::C8(&crc::CRC_8_OPENSAFETY) },
    Entry { name: "CRC-8/ROHC", kind: Kind::C8(&crc::CRC_8_ROHC) },
    Entry { name: "CRC-8/SAE-J1850", kind: Kind::C8(&crc::CRC_8_SAE_J1850) },
    Entry { name: "CRC-8/TECH-3250", kind: Kind::C8(&crc::CRC_8_TECH_3250) },
    Entry { name: "CRC-8/WCDMA", kind: Kind::C8(&crc::CRC_8_WCDMA) },
    Entry { name: "CRC-10/ATM", kind: Kind::C16(&crc::CRC_10_ATM) },
    Entry { name: "CRC-10/CDMA2000", kind: Kind::C16(&crc::CRC_10_CDMA2000) },
    Entry { name: "CRC-10/GSM", kind: Kind::C16(&crc::CRC_10_GSM) },
    Entry { name: "CRC-11/FLEXRAY", kind: Kind::C16(&crc::CRC_11_FLEXRAY) },
    Entry { name: "CRC-11/UMTS", kind: Kind::C16(&crc::CRC_11_UMTS) },
    Entry { name: "CRC-12/CDMA2000", kind: Kind::C16(&crc::CRC_12_CDMA2000) },
    Entry { name: "CRC-12/DECT", kind: Kind::C16(&crc::CRC_12_DECT) },
    Entry { name: "CRC-12/GSM", kind: Kind::C16(&crc::CRC_12_GSM) },
    Entry { name: "CRC-12/UMTS", kind: Kind::C16(&crc::CRC_12_UMTS) },
    Entry { name: "CRC-13/BBC", kind: Kind::C16(&crc::CRC_13_BBC) },
    Entry { name: "CRC-14/DARC", kind: Kind::C16(&crc::CRC_14_DARC) },
    Entry { name: "CRC-14/GSM", kind: Kind::C16(&crc::CRC_14_GSM) },
    Entry { name: "CRC-15/CAN", kind: Kind::C16(&crc::CRC_15_CAN) },
    Entry { name: "CRC-15/MPT1327", kind: Kind::C16(&crc::CRC_15_MPT1327) },
    Entry { name: "CRC-16/CDMA2000", kind: Kind::C16(&crc::CRC_16_CDMA2000) },
    Entry { name: "CRC-16/CMS", kind: Kind::C16(&crc::CRC_16_CMS) },
    Entry { name: "CRC-16/DDS-110", kind: Kind::C16(&crc::CRC_16_DDS_110) },
    Entry { name: "CRC-16/DECT-R", kind: Kind::C16(&crc::CRC_16_DECT_R) },
    Entry { name: "CRC-16/DECT-X", kind: Kind::C16(&crc::CRC_16_DECT_X) },
    Entry { name: "CRC-16/DNP", kind: Kind::C16(&crc::CRC_16_DNP) },
    Entry { name: "CRC-16/EN-13757", kind: Kind::C16(&crc::CRC_16_EN_13757) },
    Entry { name: "CRC-16/GENIBUS", kind: Kind::C16(&crc::CRC_16_GENIBUS) },
    Entry { name: "CRC-16/GSM", kind: Kind::C16(&crc::CRC_16_GSM) },
    Entry { name: "CRC-16/IBM-SDLC", kind: Kind::C16(&crc::CRC_16_IBM_SDLC) },
    Entry { name: "CRC-16/ISO-IEC-14443-3-A", kind: Kind::C16(&crc::CRC_16_ISO_IEC_14443_3_A) },
    Entry { name: "CRC-16/LJ1200", kind: Kind::C16(&crc::CRC_16_LJ1200) },
    Entry { name: "CRC-16/M17", kind: Kind::C16(&crc::CRC_16_M17) },
    Entry { name: "CRC-16/MAXIM-DOW", kind: Kind::C16(&crc::CRC_16_MAXIM_DOW) },
    Entry { name: "CRC-16/MCRF4XX", kind: Kind::C16(&crc::CRC_16_MCRF4XX) },
    Entry { name: "CRC-16/NRSC-5", kind: Kind::C16(&crc::CRC_16_NRSC_5) },
    Entry { name: "CRC-16/OPENSAFETY-A", kind: Kind::C16(&crc::CRC_16_OPENSAFETY_A) },
    Entry { name: "CRC-16/OPENSAFETY-B", kind: Kind::C16(&crc::CRC_16_OPENSAFETY_B) },
    Entry { name: "CRC-16/PROFIBUS", kind: Kind::C16(&crc::CRC_16_PROFIBUS) },
    Entry { name: "CRC-16/RIELLO", kind: Kind::C16(&crc::CRC_16_RIELLO) },
    Entry { name: "CRC-16/SPI-FUJITSU", kind: Kind::C16(&crc::CRC_16_SPI_FUJITSU) },
    Entry { name: "CRC-16/T10-DIF", kind: Kind::C16(&crc::CRC_16_T10_DIF) },
    Entry { name: "CRC-16/TELEDISK", kind: Kind::C16(&crc::CRC_16_TELEDISK) },
    Entry { name: "CRC-16/TMS37157", kind: Kind::C16(&crc::CRC_16_TMS37157) },
    Entry { name: "CRC-16/UMTS", kind: Kind::C16(&crc::CRC_16_UMTS) },
    Entry { name: "CRC-16/USB", kind: Kind::C16(&crc::CRC_16_USB) },
    Entry { name: "CRC-17/CAN-FD", kind: Kind::C32(&crc::CRC_17_CAN_FD) },
    Entry { name: "CRC-21/CAN-FD", kind: Kind::C32(&crc::CRC_21_CAN_FD) },
    Entry { name: "CRC-24/BLE", kind: Kind::C32(&crc::CRC_24_BLE) },
    Entry { name: "CRC-24/FLEXRAY-A", kind: Kind::C32(&crc::CRC_24_FLEXRAY_A) },
    Entry { name: "CRC-24/FLEXRAY-B", kind: Kind::C32(&crc::CRC_24_FLEXRAY_B) },
    Entry { name: "CRC-24/INTERLAKEN", kind: Kind::C32(&crc::CRC_24_INTERLAKEN) },
    Entry { name: "CRC-24/LTE-A", kind: Kind::C32(&crc::CRC_24_LTE_A) },
    Entry { name: "CRC-24/LTE-B", kind: Kind::C32(&crc::CRC_24_LTE_B) },
    Entry { name: "CRC-24/OPENPGP", kind: Kind::C32(&crc::CRC_24_OPENPGP) },
    Entry { name: "CRC-24/OS-9", kind: Kind::C32(&crc::CRC_24_OS_9) },
    Entry { name: "CRC-30/CDMA", kind: Kind::C32(&crc::CRC_30_CDMA) },
    Entry { name: "CRC-31/PHILIPS", kind: Kind::C32(&crc::CRC_31_PHILIPS) },
    Entry { name: "CRC-32/AIXM", kind: Kind::C32(&crc::CRC_32_AIXM) },
    Entry { name: "CRC-32/AUTOSAR", kind: Kind::C32(&crc::CRC_32_AUTOSAR) },
    Entry { name: "CRC-32/BASE91-D", kind: Kind::C32(&crc::CRC_32_BASE91_D) },
    Entry { name: "CRC-32/BZIP2", kind: Kind::C32(&crc::CRC_32_BZIP2) },
    Entry { name: "CRC-32/CD-ROM-EDC", kind: Kind::C32(&crc::CRC_32_CD_ROM_EDC) },
    Entry { name: "CRC-32/CKSUM", kind: Kind::C32(&crc::CRC_32_CKSUM) },
    Entry { name: "CRC-32/JAMCRC", kind: Kind::C32(&crc::CRC_32_JAMCRC) },
    Entry { name: "CRC-32/MEF", kind: Kind::C32(&crc::CRC_32_MEF) },
    Entry { name: "CRC-32/MPEG-2", kind: Kind::C32(&crc::CRC_32_MPEG_2) },
    Entry { name: "CRC-32/XFER", kind: Kind::C32(&crc::CRC_32_XFER) },
    Entry { name: "XOR-8", kind: Kind::Xor8 },
    Entry { name: "SUM-8", kind: Kind::Sum8 },
    Entry { name: "LRC-8 (two's complement sum)", kind: Kind::Lrc8 },
    Entry { name: "SUM-16", kind: Kind::Sum16 },
    Entry { name: "SUM-32", kind: Kind::Sum32 },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        let check = b"123456789";
        assert_eq!(compute(find("CRC-16/MODBUS").unwrap(), check, Order::Auto), vec![0x37, 0x4B]);
        assert_eq!(compute(find("CRC-32/ISO-HDLC").unwrap(), check, Order::Big), vec![0xCB, 0xF4, 0x39, 0x26]);
        assert_eq!(compute(find("CRC-16/XMODEM").unwrap(), check, Order::Auto), vec![0x31, 0xC3]);
        assert_eq!(compute(find("CRC-8/SMBUS").unwrap(), check, Order::Auto), vec![0xF4]);
        assert_eq!(compute(find("XOR-8").unwrap(), &[0x01, 0x03, 0x02], Order::Auto), vec![0x00]);
        assert_eq!(compute(find("LRC-8 (two's complement sum)").unwrap(), &[0x01, 0x03], Order::Auto), vec![0xFC]);
        assert_eq!(compute(find("CRC-16/MODBUS").unwrap(), &[0x01, 0x03, 0x00, 0x00, 0x00, 0x0A], Order::Auto), vec![0xC5, 0xCD]);
        assert!(CATALOG.len() >= 100);
    }
}

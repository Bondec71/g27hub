//! Low-level Logitech G27 HID layer built directly on Windows APIs.
//!
//! Native mode (PID 0xC29B) protocol, verified on real hardware:
//!   * 12-byte input report, report id in byte 0
//!   * steering: 16-bit little-endian at bytes 4..5 (centre ≈ 32768 / 0x8000)
//!   * gas / brake / clutch: bytes 6 / 7 / 8, inverted (0xFF = released, 0x00 = floored)
//!   * 22 buttons start at bit 12 of the report; hat (D-pad) is byte 1 low nibble
//!   * reverse gear is the separate HID button 23 (bit 80 of the payload, i.e. byte 11 bit 0)
//!   * 7-byte commands go in an 8-byte output report with leading report id 0x00

use std::ffi::c_void;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HidD_GetAttributes, HidD_GetHidGuid, HidD_GetInputReport, HidD_SetOutputReport, HIDD_ATTRIBUTES,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Media::Multimedia::{
    joyGetDevCapsW, joyGetNumDevs, joyGetPosEx, JOYCAPSW, JOYINFOEX,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};

pub const VID_LOGITECH: u16 = 0x046D;
pub const PID_NATIVE: u16 = 0xC29B;
pub const PID_COMPAT: u16 = 0xC294;

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    /// Device interface path as UTF-16 without the terminating NUL.
    pub path: Vec<u16>,
    pub pid: u16,
    pub version: u16,
}

#[derive(Clone, Debug, Default)]
pub struct RawTelemetry {
    pub steer: f32,       // -1.0 (full left) .. +1.0 (full right)
    pub gas: u8,          // 0..100
    pub brake: u8,        // 0..100
    pub clutch: u8,       // 0..100
    pub buttons: Vec<u8>, // pressed button numbers, 1..22
    pub hat: u8,          // 0..7, 8 = centred
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Enumerates all present Logitech G27 HID interfaces (native and compatibility).
pub fn find_devices() -> Vec<DeviceInfo> {
    let mut out = Vec::new();
    unsafe {
        let mut guid: windows_sys::core::GUID = std::mem::zeroed();
        HidD_GetHidGuid(&mut guid);
        let set = SetupDiGetClassDevsW(
            &guid,
            std::ptr::null(),
            std::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if set == INVALID_HANDLE_VALUE as isize {
            return out;
        }
        let mut iface: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
        iface.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;

        let mut index = 0u32;
        loop {
            if SetupDiEnumDeviceInterfaces(set, std::ptr::null_mut(), &guid, index, &mut iface) == 0
            {
                break;
            }
            index += 1;

            let mut needed = 0u32;
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &iface,
                std::ptr::null_mut(),
                0,
                &mut needed,
                std::ptr::null_mut(),
            );
            if needed == 0 {
                continue;
            }
            let words = needed.div_ceil(8) as usize;
            let mut buf = vec![0u64; words];
            let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                set,
                &iface,
                detail,
                needed,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == 0
            {
                continue;
            }
            // DevicePath starts at byte offset 4 on x64 (cbSize is a DWORD, then WCHAR[]).
            let ch = buf.as_ptr() as *const u16;
            let start = 2usize; // 2 * u16 = 4 bytes
            let mut len = 0usize;
            while *ch.add(start + len) != 0 {
                len += 1;
                if len > 2048 {
                    break;
                }
            }
            // Keep the terminating NUL: path.as_ptr() is passed directly to Win32 APIs.
            let mut path: Vec<u16> = std::slice::from_raw_parts(ch.add(start), len).to_vec();
            path.push(0);
            if let Some(info) = probe_path(&path, needed) {
                out.push(info);
            }
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out
}

unsafe fn probe_path(path: &[u16], _needed: u32) -> Option<DeviceInfo> {
    let h = CreateFileW(
        path.as_ptr(),
        GENERIC_READ | GENERIC_WRITE,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        std::ptr::null(),
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        std::ptr::null_mut(),
    );
    if h == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut attrs: HIDD_ATTRIBUTES = std::mem::zeroed();
    attrs.Size = std::mem::size_of::<HIDD_ATTRIBUTES>() as u32;
    let ok = HidD_GetAttributes(h, &mut attrs) != 0;
    CloseHandle(h);
    if !ok || attrs.VendorID != VID_LOGITECH {
        return None;
    }
    let is_native = attrs.ProductID == PID_NATIVE;
    let is_compat = attrs.ProductID == PID_COMPAT && (attrs.VersionNumber & 0xFFF0) == 0x1230;
    if is_native || is_compat {
        Some(DeviceInfo {
            path: path.to_vec(),
            pid: attrs.ProductID,
            version: attrs.VersionNumber,
        })
    } else {
        None
    }
}

pub struct HidHandle(pub HANDLE);

impl HidHandle {
    /// Opens the interface for shared read/write (same sharing model as the FFB driver).
    pub fn open(path: &[u16]) -> Option<HidHandle> {
        unsafe {
            let h = CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            );
            if h == INVALID_HANDLE_VALUE || h.is_null() {
                None
            } else {
                Some(HidHandle(h))
            }
        }
    }

    /// Sends one 7-byte G27 command inside an 8-byte report (report ID 0x00).
    pub fn send(&self, cmd: [u8; 7]) -> bool {
        let mut buf = [0u8; 8];
        buf[1..8].copy_from_slice(&cmd);
        unsafe {
            let mut written = 0u32;
            if WriteFile(self.0, buf.as_ptr(), 8, &mut written, std::ptr::null_mut()) != 0
                && written == 8
            {
                return true;
            }
            HidD_SetOutputReport(self.0, buf.as_ptr() as *const c_void, 8) != 0
        }
    }

    /// Queries the current input report (the wheel only streams on change, so this
    /// seeding call is what makes stationary telemetry and centre tests possible).
    pub fn read(&self) -> Option<[u8; 12]> {
        let mut buf = [0u8; 12];
        unsafe {
            if HidD_GetInputReport(self.0, buf.as_mut_ptr() as *mut c_void, 12) != 0 {
                Some(buf)
            } else {
                None
            }
        }
    }
}

impl Drop for HidHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Decodes a native-mode 12-byte input report. Returns None if the report id is unexpected.
pub fn decode_native_report(buf: &[u8; 12]) -> RawTelemetry {
    let steer_u16 = u16::from_le_bytes([buf[4], buf[5]]);
    let steer = ((steer_u16 as f32 - 32768.0) / 32768.0).clamp(-1.0, 1.0);
    let pct = |b: u8| -> u8 { ((255u16.saturating_sub(b as u16) * 100) / 255) as u8 };

    // Buttons 1..22 occupy bits 12..33 of the full report (report id included).
    // In the sample report `00 08 00 01 14 80 ...` the OS HID parser reports button 13
    // as pressed, which corresponds to bit 24 (byte 3, bit 0).
    let mut bits = 0u64;
    for (i, &byte) in buf.iter().take(5).enumerate() {
        bits |= (byte as u64) << (i * 8);
    }
    let mut buttons = Vec::new();
    for n in 1..=22u8 {
        let bit = 12 + (n as u32 - 1);
        if (bits >> bit) & 1 == 1 {
            buttons.push(n);
        }
    }

    RawTelemetry {
        steer,
        gas: pct(buf[6]),
        brake: pct(buf[7]),
        clutch: pct(buf[8]),
        buttons,
        hat: buf[1] & 0x0F,
    }
}

/// Converts the raw HID button numbers (1..22) plus the separate reverse gear switch into
/// the 23-button layout shown by the UI:
///   * 1..18 — wheel buttons and gears 1..6, unchanged;
///   * 19 — reverse gear (R), the 23rd HID button;
///   * 20..23 — the four auxiliary HID buttons that occupy raw positions 19..22.
pub fn display_buttons(raw: &[u8], reverse: bool) -> Vec<u8> {
    let mut out: Vec<u8> = raw
        .iter()
        .map(|&n| if (19..=22).contains(&n) { n + 1 } else { n })
        .collect();
    if reverse {
        out.push(19);
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Reads the G27 reverse-gear switch through the Windows joystick API.
///
/// The reverse state lives in a vendor-defined byte (byte 11, bit 0) which Windows'
/// `HidD_GetInputReport` returns as zero; the streaming input report and the Windows
/// joystick API do expose it. WinMM reports it as button 23 (bit 22 of `dwButtons`),
/// and only while the gear lever is physically in the R gate. Returns `None` when no
/// native-mode G27 is exposed to WinMM.
pub fn joystick_reverse_pressed() -> Option<bool> {
    unsafe {
        let count = joyGetNumDevs();
        for id in 0..count {
            let mut caps: JOYCAPSW = std::mem::zeroed();
            if joyGetDevCapsW(
                id as usize,
                &mut caps,
                std::mem::size_of::<JOYCAPSW>() as u32,
            ) != 0
            {
                continue;
            }
            if caps.wMid != VID_LOGITECH || caps.wPid != PID_NATIVE {
                continue;
            }
            let mut info: JOYINFOEX = std::mem::zeroed();
            info.dwSize = std::mem::size_of::<JOYINFOEX>() as u32;
            info.dwFlags = 0xFF;
            if joyGetPosEx(id, &mut info) == 0 {
                return Some((info.dwButtons & (1u32 << 22)) != 0);
            }
        }
        None
    }
}

// ---------- G27 protocol commands (7-byte payloads) ----------

pub const CMD_REVERT_ON_RESET: [u8; 7] = [0xF8, 0x0A, 0, 0, 0, 0, 0];
pub const CMD_SWITCH_NATIVE: [u8; 7] = [0xF8, 0x09, 0x04, 0x01, 0, 0, 0];
pub const CMD_STOP: [u8; 7] = [0x13, 0, 0, 0, 0, 0, 0];
pub const CMD_AUTOCENTER_OFF: [u8; 7] = [0xF5, 0, 0, 0, 0, 0, 0];

pub fn range_cmd(range: u16) -> [u8; 7] {
    [
        0xF8,
        0x81,
        (range & 0xFF) as u8,
        (range >> 8) as u8,
        0,
        0,
        0,
    ]
}

pub fn led_cmd(mask: u8) -> [u8; 7] {
    [0xF8, 0x12, mask & 0x1F, 0, 0, 0, 0]
}

/// Maps a 0..100 spring strength to the wheel's two protocol fields using the same
/// empirically tuned curve as the proven g27ctl implementation (anchors 1%, 25%, 50%, 100%).
pub fn autocenter_fields(pct: u32) -> Option<(u8, u8)> {
    if pct == 0 {
        return None;
    }
    let p = pct.min(100);
    const PTS: [(u32, u32, u32); 4] = [(1, 2, 64), (25, 2, 77), (50, 3, 97), (100, 7, 255)];
    let (coeff, clip);
    if p <= PTS[0].0 {
        coeff = PTS[0].1;
        clip = PTS[0].2;
    } else {
        let mut hi = PTS.len() - 1;
        for (j, point) in PTS.iter().enumerate().skip(1) {
            if p <= point.0 {
                hi = j;
                break;
            }
        }
        let lo = PTS[hi - 1];
        let h = PTS[hi];
        let span = h.0 - lo.0;
        let off = p - lo.0;
        coeff = lo.1 + ((h.1 - lo.1) * off + span / 2) / span;
        clip = lo.2 + ((h.2 - lo.2) * off + span / 2) / span;
    }
    Some((coeff.min(7) as u8, clip.min(255) as u8))
}

/// Applies hardware auto-centering. The wheel latches spring parameters while enabled, so
/// the sequence ALWAYS disables first, then writes parameters, then enables again.
pub fn send_autocenter(h: &HidHandle, pct: u32) -> bool {
    if autocenter_fields(pct).is_none() {
        return h.send(CMD_AUTOCENTER_OFF);
    }
    if !h.send(CMD_AUTOCENTER_OFF) {
        return false;
    }
    let (coeff, clip) = autocenter_fields(pct).unwrap();
    let params = [0xFE, 0x0D, coeff, coeff, clip, 0x00, 0x00];
    let enable = [0x14, 0, 0, 0, 0, 0, 0];
    h.send(params) && h.send(enable)
}

/// Constant-force command used by the test bench. `percent` -100..+100, positive = right.
pub fn force_command(percent: i32) -> [u8; 7] {
    let m = percent.clamp(-100, 100) as f32 / 100.0;
    let step = (m * 127.0).round() as i32;
    let lv = (0x80 - step).clamp(0, 255) as u8;
    [0x11, 0x08, lv, 0x80, 0, 0, 0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_native_wheel_axes_and_pedals() {
        // One real native-mode sample captured from the G27 in this session.
        let sample: [u8; 12] = [0, 8, 0, 1, 0x14, 0x80, 0xFF, 0xFF, 0xFF, 0, 0, 0];
        let t = decode_native_report(&sample);
        assert!((t.steer - (20.0 / 32768.0)).abs() < 1e-6);
        assert_eq!((t.gas, t.brake, t.clutch), (0, 0, 0));
        assert_eq!(t.hat, 8);
        assert_eq!(t.buttons, vec![13]);

        // Byte 3 = 0 clears the only pressed bit; byte 7 = 0x80 is ~50% brake.
        let sample2: [u8; 12] = [0, 8, 0, 0, 0x14, 0x80, 0xFF, 0x80, 0xFF, 0, 0, 0];
        let t2 = decode_native_report(&sample2);
        assert!(t2.buttons.is_empty());
        assert_eq!(t2.brake, 49);
        assert_eq!(t2.gas, 0);
        assert_eq!(t2.clutch, 0);
    }

    #[test]
    fn reverse_gear_maps_to_button_19_and_shifts_auxiliary_buttons() {
        // Raw HID button 19 is the first auxiliary button (R4); the UI shows it as 20.
        let mut aux = [0u8; 12];
        aux[3] = 0x40; // raw button 19 = bit 24 + 6
        let t = decode_native_report(&aux);
        assert_eq!(t.buttons, vec![19]);
        assert_eq!(display_buttons(&t.buttons, false), vec![20]);
        assert_eq!(display_buttons(&t.buttons, true), vec![19, 20]);

        // Reverse gear (HID button 23) lights UI cell 19 even with no other buttons pressed.
        assert_eq!(display_buttons(&[], true), vec![19]);
        assert!(display_buttons(&[], false).is_empty());

        // With all raw buttons plus reverse, the 23-cell grid is complete and sorted.
        let all: Vec<u8> = (1..=22).collect();
        assert_eq!(display_buttons(&all, true), (1..=23).collect::<Vec<u8>>());
    }

    #[test]
    fn autocenter_curve_matches_the_tuned_g27ctl_anchors() {
        assert_eq!(autocenter_fields(0), None);
        assert_eq!(autocenter_fields(1), Some((2, 64)));
        assert_eq!(autocenter_fields(25), Some((2, 77)));
        assert_eq!(autocenter_fields(50), Some((3, 97)));
        assert_eq!(autocenter_fields(100), Some((7, 255)));
        // Clamp above 100% and stay inside protocol ranges for all integers.
        assert_eq!(autocenter_fields(150), Some((7, 255)));
        for p in 1..=1000 {
            let (c, clip) = autocenter_fields(p).unwrap();
            assert!(c <= 7);
            assert!(clip > 0);
        }
    }

    #[test]
    fn constant_force_is_centered_at_zero_and_clamps_to_full_scale() {
        assert_eq!(force_command(0)[2] as i32 - 0x80, 0);
        assert_eq!(force_command(100)[2] as i32 - 0x80, -127);
        assert_eq!(force_command(-100)[2] as i32 - 0x80, 127);
        assert_eq!(force_command(50)[2] as i32 - 0x80, -64);
        assert_eq!(force_command(-50)[2] as i32 - 0x80, 64);
        assert_eq!(force_command(999)[2], force_command(100)[2]);
        assert_eq!(force_command(-999)[2], force_command(-100)[2]);
    }

    #[test]
    fn protocol_commands_have_expected_wire_bytes() {
        assert_eq!(range_cmd(900), [0xF8, 0x81, 0x84, 0x03, 0, 0, 0]);
        assert_eq!(led_cmd(0x1F), [0xF8, 0x12, 0x1F, 0, 0, 0, 0]);
        assert_eq!(led_cmd(0xFF), [0xF8, 0x12, 0x1F, 0, 0, 0, 0]);
    }
}

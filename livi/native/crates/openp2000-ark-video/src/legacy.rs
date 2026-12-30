// SPDX-FileCopyrightText: 2026 Yoni Gozman
// SPDX-License-Identifier: GPL-3.0-or-later
// Additional terms: see NOTICE

//! Exact original P2000 userspace ABI, not the incompatible SDK4.19 ABI.
//!
//! Layouts/signatures were recovered from the pinned ARM32 library and existing
//! `tools/carplay-video/reorder_probe.c` execution. Hardware execution remains
//! unqualified. The constructor refuses other architectures and missing
//! ARK character devices. Activating hardware requires exclusive device ownership.

use sha2::{Digest, Sha256};
use std::path::Path;

pub const LIBMFC_SHA256: &str = "2e9bb291d64ca94dc419bbf799f03744d0c195390d3775f2f83811228f80c2d0";
pub const LIBARKCMN_SHA256: &str =
    "94f5db83616bbe5cb71cb39b138a516287b6166934bc702f600bf79fe005a397";
pub const H264_SELECTOR: u32 = 0x68;

#[cfg(not(all(
    target_os = "linux",
    target_arch = "arm",
    target_pointer_width = "32",
    target_env = "gnu"
)))]
fn unavailable() -> LegacyError {
    if cfg!(all(
        target_os = "linux",
        target_arch = "arm",
        target_pointer_width = "32"
    )) {
        // A static musl UI can run in the guest, but cannot dlopen a vendor glibc DSO.
        LegacyError::UnsupportedRuntime
    } else {
        LegacyError::UnsupportedPlatform
    }
}
/// Recovered from original libarkcmn, not the newer SDK's command number.
pub const ORIGINAL_SET_WINDOW_ADDR: libc::c_ulong = 0x4010_4f2a;

#[derive(Debug)]
pub enum LegacyError {
    UnsupportedPlatform,
    UnsupportedRuntime,
    Io(std::io::Error),
    HashMismatch,
    NotArmElf,
    MissingDevice(&'static str),
    AlreadyOwned,
    Library,
    MissingSymbol,
    Allocation,
    PacketTooLarge,
    Decode(i32),
    InvalidOutput,
    FailedEpoch,
}

impl std::fmt::Display for LegacyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for LegacyError {}
impl From<std::io::Error> for LegacyError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub fn verify_original_library(path: &Path, expected: &str) -> Result<(), LegacyError> {
    let bytes = std::fs::read(path)?;
    let digest: String = Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if digest != expected {
        return Err(LegacyError::HashMismatch);
    }
    if bytes.get(..6) != Some(b"\x7fELF\x01\x01") || bytes.get(18..20) != Some(&[40, 0]) {
        return Err(LegacyError::NotArmElf);
    }
    Ok(())
}

#[repr(C)]
#[derive(Default)]
pub struct DwlLinear32 {
    pub virtual_address: u32,
    pub bus_address: u32,
    pub size: u32,
}

#[repr(C)]
#[derive(Default)]
struct LegacyFrame32 {
    y_bus: u32,
    reserved_1: u32,
    reserved_2: u32,
    virtual_address: u32,
    key_picture: u32,
}

#[repr(C)]
#[derive(Default)]
struct LegacyOutput32 {
    count: u32,
    width: u32,
    height: u32,
    frames: [LegacyFrame32; 4],
}

const _: () = assert!(std::mem::size_of::<DwlLinear32>() == 12);
const _: () = assert!(std::mem::size_of::<LegacyFrame32>() == 20);
const _: () = assert!(std::mem::size_of::<LegacyOutput32>() == 92);

// The app-local glibc compatibility shim uses the retained ARM time32 ABI.
#[cfg(all(target_os = "linux", target_arch = "arm", target_env = "gnu"))]
const _: () = {
    assert!(std::mem::size_of::<libc::stat64>() == 104);
    assert!(std::mem::offset_of!(libc::stat64, st_mode) == 16);
    assert!(std::mem::offset_of!(libc::stat64, st_size) == 48);
};

/// A borrowed decoded surface; the vendor decoder owns the underlying memory.
/// Do not retain across another decode without a verified display/reference hold.
#[derive(Clone, Copy, Debug)]
pub struct DecodedSurface {
    pub width: u32,
    pub height: u32,
    pub y_bus: u32,
    pub cbcr_bus: u32,
    pub key_picture: bool,
}

#[repr(C)]
struct WindowAddresses32 {
    y: u32,
    cb: u32,
    cr: u32,
    fourth: u32,
}
const _: () = assert!(std::mem::size_of::<WindowAddresses32>() == 16);

/// Submit decoded plane addresses through the exact original framebuffer ioctl.
///
/// # Safety
/// The caller must own an already configured original ARK video framebuffer,
/// with matching YUV geometry/format. The decoded surface must remain held
/// until scanout has switched away. This call supplies no completion fence and
/// cannot justify releasing a decoder reference or active display buffer.
#[cfg(all(
    target_os = "linux",
    target_arch = "arm",
    target_pointer_width = "32",
    target_env = "gnu"
))]
pub unsafe fn present_preconfigured(
    framebuffer_fd: std::os::fd::RawFd,
    surface: DecodedSurface,
) -> Result<(), LegacyError> {
    use std::os::unix::fs::FileTypeExt;

    validate_geometry(surface.width, surface.height)?;
    if framebuffer_fd < 0 || surface.y_bus == 0 || surface.cbcr_bus == 0 {
        return Err(LegacyError::InvalidOutput);
    }
    let metadata = std::fs::metadata(format!("/proc/self/fd/{framebuffer_fd}"))?;
    if !metadata.file_type().is_char_device() {
        return Err(LegacyError::MissingDevice("configured video framebuffer"));
    }
    let addresses = WindowAddresses32 {
        y: surface.y_bus,
        cb: surface.cbcr_bus,
        cr: 0,
        fourth: 0,
    };
    if unsafe { libc::ioctl(framebuffer_fd, ORIGINAL_SET_WINDOW_ADDR, &addresses) } != 0 {
        return Err(LegacyError::Io(std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(not(all(
    target_os = "linux",
    target_arch = "arm",
    target_pointer_width = "32",
    target_env = "gnu"
)))]
/// # Safety
/// See the ARM32 function. Simulation refuses instead of pretending to present.
pub unsafe fn present_preconfigured(_: i32, _: DecodedSurface) -> Result<(), LegacyError> {
    Err(unavailable())
}

pub fn validate_geometry(width: u32, height: u32) -> Result<u32, LegacyError> {
    if width == 0 || height == 0 || width > 1920 || height > 1088 {
        return Err(LegacyError::InvalidOutput);
    }
    let stride = width.checked_add(15).ok_or(LegacyError::InvalidOutput)? & !15;
    let rows = height.checked_add(15).ok_or(LegacyError::InvalidOutput)? & !15;
    stride.checked_mul(rows).ok_or(LegacyError::InvalidOutput)
}

#[cfg(any(
    test,
    all(
        target_os = "linux",
        target_arch = "arm",
        target_pointer_width = "32",
        target_env = "gnu"
    )
))]
fn allocation_needs_release(input: &DwlLinear32) -> bool {
    // Original allocator can reserve physical memory and then fail mmap. A
    // failed mapping must still release that physical reservation.
    input.bus_address != 0 || input.virtual_address != u32::MAX
}

#[cfg(any(
    test,
    all(
        target_os = "linux",
        target_arch = "arm",
        target_pointer_width = "32",
        target_env = "gnu"
    )
))]
fn decoded_surfaces(output: &LegacyOutput32) -> Result<Vec<DecodedSurface>, LegacyError> {
    if output.count > 4 {
        return Err(LegacyError::InvalidOutput);
    }
    let mut surfaces = Vec::with_capacity(output.count as usize);
    if output.count == 0 {
        return Ok(surfaces);
    }
    let plane_size = validate_geometry(output.width, output.height)?;
    for frame in output.frames.iter().take(output.count as usize) {
        if frame.y_bus == 0 {
            return Err(LegacyError::InvalidOutput);
        }
        surfaces.push(DecodedSurface {
            width: output.width,
            height: output.height,
            y_bus: frame.y_bus,
            cbcr_bus: frame
                .y_bus
                .checked_add(plane_size)
                .ok_or(LegacyError::InvalidOutput)?,
            key_picture: frame.key_picture != 0,
        });
    }
    Ok(surfaces)
}

#[cfg(all(
    target_os = "linux",
    target_arch = "arm",
    target_pointer_width = "32",
    target_env = "gnu"
))]
mod hardware {
    use super::*;
    use std::ffi::CString;
    use std::marker::PhantomData;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::FileTypeExt;
    use std::ptr;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicBool, Ordering};

    static OWNED: AtomicBool = AtomicBool::new(false);
    type Init = unsafe extern "C" fn(*const u32) -> *mut libc::c_void;
    type Allocate = unsafe extern "C" fn(*mut libc::c_void, u32, *mut DwlLinear32) -> i32;
    type Free = unsafe extern "C" fn(*mut libc::c_void, *mut DwlLinear32);
    type ReleaseDwl = unsafe extern "C" fn(*mut libc::c_void) -> i32;
    type Cache = unsafe extern "C" fn();
    type Decode = unsafe extern "C" fn(*mut DwlLinear32, *mut LegacyOutput32, u32, u32) -> i32;
    type ReleaseMfc = unsafe extern "C" fn(u32);

    struct Library(*mut libc::c_void);
    impl Library {
        unsafe fn symbol<T: Copy>(&self, name: &'static [u8]) -> Result<T, LegacyError> {
            let pointer = unsafe { libc::dlsym(self.0, name.as_ptr().cast()) };
            if pointer.is_null() || std::mem::size_of::<T>() != std::mem::size_of_val(&pointer) {
                return Err(LegacyError::MissingSymbol);
            }
            Ok(unsafe { std::mem::transmute_copy(&pointer) })
        }
    }
    impl Drop for Library {
        fn drop(&mut self) {
            unsafe {
                libc::dlclose(self.0);
            }
        }
    }

    /// Sequential legacy bridge. It intentionally does not claim async scanout
    /// lifetime or emit a hardware-success result without actual decoder output.
    pub struct LegacyDecoder {
        context: *mut libc::c_void,
        input: DwlLinear32,
        capacity: u32,
        decode: Decode,
        free: Free,
        release_dwl: ReleaseDwl,
        release_mfc: ReleaseMfc,
        cache: Cache,
        started: bool,
        failed: bool,
        _library: Library,
        _single_thread: PhantomData<Rc<()>>,
    }

    impl LegacyDecoder {
        /// # Safety
        /// The caller must stop other projection users of the ARK decoder and
        /// preserve exclusive ownership until this instance is dropped. This
        /// calls the pinned vendor driver's physical-memory interface.
        pub unsafe fn open_exclusive(path: &Path, capacity: usize) -> Result<Self, LegacyError> {
            verify_original_library(path, LIBMFC_SHA256)?;
            if capacity == 0 || capacity > 16 * 1024 * 1024 {
                return Err(LegacyError::PacketTooLarge);
            }
            if !Path::new("/sys/module/hx170dec").is_dir() {
                return Err(LegacyError::MissingDevice("/sys/module/hx170dec"));
            }
            for device in ["/tmp/dev/hx170", "/tmp/dev/memalloc", "/dev/mem"] {
                if !std::fs::metadata(device).is_ok_and(|m| m.file_type().is_char_device()) {
                    return Err(LegacyError::MissingDevice(device));
                }
            }
            let path =
                CString::new(path.as_os_str().as_bytes()).map_err(|_| LegacyError::Library)?;
            let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if handle.is_null() {
                return Err(LegacyError::Library);
            }
            let library = Library(handle);
            let init: Init = unsafe { library.symbol(b"DWLInit\0")? };
            let allocate: Allocate = unsafe { library.symbol(b"DWLMallocLinear\0")? };
            let free: Free = unsafe { library.symbol(b"DWLFreeLinear\0")? };
            let release_dwl: ReleaseDwl = unsafe { library.symbol(b"DWLRelease\0")? };
            let decode: Decode = unsafe { library.symbol(b"MFCDecode\0")? };
            let release_mfc: ReleaseMfc = unsafe { library.symbol(b"MFCRelease\0")? };
            let cache: Cache = unsafe { library.symbol(b"DWLCleanCache\0")? };
            if OWNED
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return Err(LegacyError::AlreadyOwned);
            }
            let client_type = 1u32;
            let context = unsafe { init(&client_type) };
            if context.is_null() {
                OWNED.store(false, Ordering::Release);
                return Err(LegacyError::Allocation);
            }
            let mut input = DwlLinear32 {
                virtual_address: u32::MAX,
                ..DwlLinear32::default()
            };
            let result = unsafe { allocate(context, capacity as u32, &mut input) };
            if result != 0
                || input.virtual_address == 0
                || input.virtual_address == u32::MAX
                || input.bus_address == 0
                || input.size < capacity as u32
            {
                if allocation_needs_release(&input) {
                    unsafe {
                        free(context, &mut input);
                    }
                }
                unsafe {
                    release_dwl(context);
                }
                OWNED.store(false, Ordering::Release);
                return Err(LegacyError::Allocation);
            }
            Ok(Self {
                context,
                capacity: input.size,
                input,
                decode,
                free,
                release_dwl,
                release_mfc,
                cache,
                started: false,
                failed: false,
                _library: library,
                _single_thread: PhantomData,
            })
        }

        pub fn decode(&mut self, annex_b: &[u8]) -> Result<Vec<DecodedSurface>, LegacyError> {
            if self.failed {
                return Err(LegacyError::FailedEpoch);
            }
            if annex_b.is_empty()
                || annex_b.len() > self.capacity as usize
                || annex_b.len() > 0x00ff_ffff
            {
                return Err(LegacyError::PacketTooLarge);
            }
            crate::inspect_annex_b(annex_b).map_err(|_| LegacyError::InvalidOutput)?;
            // One deliberate compressed-input copy into the vendor's DMA buffer.
            // Decoded pixels are never copied by this bridge.
            unsafe {
                ptr::copy_nonoverlapping(
                    annex_b.as_ptr(),
                    self.input.virtual_address as *mut u8,
                    annex_b.len(),
                );
            }
            unsafe {
                (self.cache)();
            }
            let mut stream = DwlLinear32 {
                virtual_address: self.input.virtual_address,
                bus_address: self.input.bus_address,
                size: annex_b.len() as u32,
            };
            let mut output = LegacyOutput32::default();
            let result = unsafe {
                (self.decode)(
                    &mut stream,
                    &mut output,
                    u32::from(!self.started),
                    H264_SELECTOR,
                )
            };
            self.started = true;
            if result != 1 {
                self.failed = true;
                return Err(LegacyError::Decode(result));
            }
            let surfaces = decoded_surfaces(&output);
            if surfaces.is_err() {
                self.failed = true;
            }
            surfaces
        }
    }

    impl Drop for LegacyDecoder {
        fn drop(&mut self) {
            unsafe {
                if self.started {
                    (self.release_mfc)(H264_SELECTOR);
                }
                (self.free)(self.context, &mut self.input);
                (self.release_dwl)(self.context);
            }
            OWNED.store(false, Ordering::Release);
        }
    }
}

#[cfg(all(
    target_os = "linux",
    target_arch = "arm",
    target_pointer_width = "32",
    target_env = "gnu"
))]
pub use hardware::LegacyDecoder;

#[cfg(not(all(
    target_os = "linux",
    target_arch = "arm",
    target_pointer_width = "32",
    target_env = "gnu"
)))]
pub struct LegacyDecoder;

#[cfg(not(all(
    target_os = "linux",
    target_arch = "arm",
    target_pointer_width = "32",
    target_env = "gnu"
)))]
impl LegacyDecoder {
    /// # Safety
    /// Same exclusive-device requirement as the ARM32 implementation. Host
    /// simulation always refuses rather than reporting emulated ASIC success.
    pub unsafe fn open_exclusive(_: &Path, _: usize) -> Result<Self, LegacyError> {
        Err(unavailable())
    }

    pub fn decode(&mut self, _: &[u8]) -> Result<Vec<DecodedSurface>, LegacyError> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_output_layout_is_not_the_sdk_output_layout() {
        assert_eq!(std::mem::size_of::<LegacyOutput32>(), 92);
        assert_eq!(std::mem::offset_of!(LegacyOutput32, frames), 12);
        assert_eq!(std::mem::offset_of!(LegacyFrame32, virtual_address), 12);
        assert_eq!(std::mem::offset_of!(LegacyFrame32, key_picture), 16);
        assert_eq!(ORIGINAL_SET_WINDOW_ADDR, 0x4010_4f2a);
        assert_eq!(std::mem::size_of::<WindowAddresses32>(), 16);
    }

    #[test]
    fn geometry_is_bounded_and_aligned_like_the_stock_presenter() {
        assert_eq!(validate_geometry(1280, 480).unwrap(), 614400);
        assert_eq!(validate_geometry(801, 481).unwrap(), 816 * 496);
        assert!(validate_geometry(0, 480).is_err());
        assert!(validate_geometry(4096, 4096).is_err());
    }

    #[test]
    fn a_failed_mapping_still_requires_releasing_the_physical_allocation() {
        let failed_mapping = DwlLinear32 {
            virtual_address: u32::MAX,
            bus_address: 0x0b00_0000,
            size: 4096,
        };
        assert!(allocation_needs_release(&failed_mapping));
        let failed_physical_allocation = DwlLinear32 {
            virtual_address: u32::MAX,
            bus_address: 0,
            size: 4096,
        };
        assert!(!allocation_needs_release(&failed_physical_allocation));
        let mapping_at_zero = DwlLinear32 {
            virtual_address: 0,
            bus_address: 0x0b00_0000,
            size: 4096,
        };
        assert!(allocation_needs_release(&mapping_at_zero));
    }

    #[test]
    fn output_cannot_publish_zero_or_overflowing_plane_addresses() {
        let mut output = LegacyOutput32 {
            count: 1,
            width: 1280,
            height: 480,
            ..LegacyOutput32::default()
        };
        assert!(decoded_surfaces(&output).is_err());
        output.frames[0].y_bus = u32::MAX - 1024;
        assert!(decoded_surfaces(&output).is_err());
        output.frames[0].y_bus = 0x0b00_0000;
        let surfaces = decoded_surfaces(&output).unwrap();
        assert_eq!(surfaces[0].cbcr_bus, 0x0b00_0000 + 1280 * 480);
        output.count = 5;
        assert!(decoded_surfaces(&output).is_err());
    }

    #[test]
    #[cfg(not(all(
        target_os = "linux",
        target_arch = "arm",
        target_pointer_width = "32",
        target_env = "gnu"
    )))]
    fn host_never_claims_ark_hardware_is_available() {
        let result = unsafe { LegacyDecoder::open_exclusive(Path::new("/not-used"), 1024) };
        assert!(matches!(
            result,
            Err(LegacyError::UnsupportedPlatform | LegacyError::UnsupportedRuntime)
        ));
    }
}

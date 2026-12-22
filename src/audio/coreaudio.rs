//! Thin, typed helpers over the Core Audio HAL property API.

use objc2_core_audio::{AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectHasProperty, AudioObjectID, AudioObjectIsPropertySettable, AudioObjectPropertyAddress, AudioObjectSetPropertyData};
use objc2_core_foundation::{CFRetained, CFString};
use std::ffi::c_void;
use std::ptr::NonNull;

pub type Status = i32;

const fn fcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

pub const SYSTEM: AudioObjectID = 1;
pub const UNKNOWN: AudioObjectID = 0;

pub const GLOBAL: u32 = fcc(b"glob");
pub const INPUT: u32 = fcc(b"inpt");
pub const OUTPUT: u32 = fcc(b"outp");
pub const MAIN: u32 = 0;

pub const HW_DEVICES: u32 = fcc(b"dev#");
pub const HW_DEFAULT_OUTPUT: u32 = fcc(b"dOut");
pub const HW_PID_TO_PROCESS: u32 = fcc(b"id2p");
pub const HW_PROCESS_LIST: u32 = fcc(b"prs#");
pub const OBJ_NAME: u32 = fcc(b"lnam");
pub const OBJ_CLASS: u32 = fcc(b"clas");
pub const DEV_UID: u32 = fcc(b"uid ");
pub const DEV_ALIVE: u32 = fcc(b"livn");
pub const DEV_HIDDEN: u32 = fcc(b"hidn");
pub const DEV_TRANSPORT: u32 = fcc(b"tran");
pub const DEV_RATE: u32 = fcc(b"nsrt");
pub const DEV_STREAMS: u32 = fcc(b"stm#");
pub const DEV_STREAM_CONFIG: u32 = fcc(b"slay");
pub const DEV_BUFFER_FRAMES: u32 = fcc(b"fsiz");
pub const DEV_VOLUME: u32 = fcc(b"volm");
pub const DEV_IOPROC_USAGE: u32 = fcc(b"suse");
pub const TAP_FORMAT: u32 = fcc(b"tfmt");
pub const PROC_RUNNING_OUTPUT: u32 = fcc(b"piro");
pub const PROC_DEVICES: u32 = fcc(b"pdv#");

pub const CLASS_AGGREGATE: u32 = fcc(b"aagg");
pub const TRANSPORT_AGGREGATE: u32 = fcc(b"grup");
pub const TRANSPORT_VIRTUAL: u32 = fcc(b"virt");
pub const TRANSPORT_BLUETOOTH: u32 = fcc(b"blue");
pub const TRANSPORT_BLUETOOTH_LE: u32 = fcc(b"blea");
pub const TRANSPORT_BUILTIN: u32 = fcc(b"bltn");
pub const TRANSPORT_USB: u32 = fcc(b"usb ");
pub const TRANSPORT_HDMI: u32 = fcc(b"hdmi");
pub const TRANSPORT_DISPLAYPORT: u32 = fcc(b"dprt");
pub const TRANSPORT_AIRPLAY: u32 = fcc(b"airp");

pub fn addr(selector: u32, scope: u32, element: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: scope, mElement: element }
}

pub fn has(obj: AudioObjectID, a: AudioObjectPropertyAddress) -> bool {
    unsafe { AudioObjectHasProperty(obj, NonNull::from(&a)) }
}

pub fn settable(obj: AudioObjectID, a: AudioObjectPropertyAddress) -> bool {
    let mut s: u8 = 0;
    has(obj, a) && unsafe { AudioObjectIsPropertySettable(obj, NonNull::from(&a), NonNull::from(&mut s)) } == 0 && s != 0
}

/// Read a fixed-size (plain data) property.
pub fn get<T: Copy>(obj: AudioObjectID, a: AudioObjectPropertyAddress) -> Result<T, Status> {
    get_q(obj, a, &[0u8; 0])
}

/// Read a fixed-size property with qualifier data.
pub fn get_q<T: Copy, Q>(obj: AudioObjectID, a: AudioObjectPropertyAddress, q: &[Q]) -> Result<T, Status> {
    let mut v = std::mem::MaybeUninit::<T>::zeroed();
    let mut size = std::mem::size_of::<T>() as u32;
    let st = unsafe {
        AudioObjectGetPropertyData(
            obj,
            NonNull::from(&a),
            std::mem::size_of_val(q) as u32,
            if q.is_empty() { std::ptr::null() } else { q.as_ptr().cast() },
            NonNull::from(&mut size),
            NonNull::new_unchecked(v.as_mut_ptr().cast::<c_void>()),
        )
    };
    if st == 0 { Ok(unsafe { v.assume_init() }) } else { Err(st) }
}

/// Read a variable-length array property.
pub fn get_vec<T: Copy + Default>(obj: AudioObjectID, a: AudioObjectPropertyAddress) -> Result<Vec<T>, Status> {
    let mut size = 0u32;
    let st = unsafe { AudioObjectGetPropertyDataSize(obj, NonNull::from(&a), 0, std::ptr::null(), NonNull::from(&mut size)) };
    if st != 0 {
        return Err(st);
    }
    let n = size as usize / std::mem::size_of::<T>().max(1);
    let mut v = vec![T::default(); n];
    if n == 0 {
        return Ok(v);
    }
    let st = unsafe { AudioObjectGetPropertyData(obj, NonNull::from(&a), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::new_unchecked(v.as_mut_ptr().cast())) };
    if st != 0 {
        return Err(st);
    }
    v.truncate(size as usize / std::mem::size_of::<T>().max(1));
    Ok(v)
}

/// Raw bytes of a property (for variable-length structs like AudioBufferList).
pub fn get_bytes(obj: AudioObjectID, a: AudioObjectPropertyAddress) -> Result<Vec<u64>, Status> {
    // u64 storage keeps the struct 8-byte aligned.
    let mut size = 0u32;
    let st = unsafe { AudioObjectGetPropertyDataSize(obj, NonNull::from(&a), 0, std::ptr::null(), NonNull::from(&mut size)) };
    if st != 0 {
        return Err(st);
    }
    let mut v = vec![0u64; (size as usize).div_ceil(8).max(1)];
    let st = unsafe { AudioObjectGetPropertyData(obj, NonNull::from(&a), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::new_unchecked(v.as_mut_ptr().cast())) };
    if st != 0 { Err(st) } else { Ok(v) }
}

pub fn get_string(obj: AudioObjectID, a: AudioObjectPropertyAddress) -> Option<String> {
    let p: *const CFString = get(obj, a).ok()?;
    let s = unsafe { CFRetained::from_raw(NonNull::new(p as *mut CFString)?) };
    Some(s.to_string())
}

pub fn set<T>(obj: AudioObjectID, a: AudioObjectPropertyAddress, v: &T) -> Result<(), Status> {
    let st = unsafe { AudioObjectSetPropertyData(obj, NonNull::from(&a), 0, std::ptr::null(), std::mem::size_of::<T>() as u32, NonNull::from(v).cast()) };
    if st == 0 { Ok(()) } else { Err(st) }
}

/// Human-readable OSStatus (four-char code when printable).
pub fn status_text(st: Status) -> String {
    let b = (st as u32).to_be_bytes();
    if b.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
        format!("'{}' ({st})", String::from_utf8_lossy(&b))
    } else {
        format!("{st}")
    }
}

//! System audio route: a Process Tap on the output device (the mix every
//! process except this one sends to that device, muted while tapped) inside a
//! private aggregate device whose output is that same device. The aggregate's IO proc therefore receives the system
//! mix as input and writes the processed result to the real output, in the
//! same IO cycle and on the same clock.
//!
//! Tapping only what goes to *this* device (not a global tap) means an app that
//! captures our output and re-plays it elsewhere (eqMac, loopback drivers) is
//! never tapped again, so the route cannot feed back into itself.
//!
//! Private aggregate + private tap: invisible to other apps and destroyed by
//! the system if this process dies, so normal audio always comes back.

use super::coreaudio::*;
use super::devices::Device;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_audio::{
    AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap, AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap,
    AudioObjectID, CATapDescription, CATapMuteBehavior, kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceIsStackedKey,
    kAudioAggregateDeviceMainSubDeviceKey, kAudioAggregateDeviceNameKey, kAudioAggregateDeviceSubDeviceListKey, kAudioAggregateDeviceTapAutoStartKey,
    kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey, kAudioSubDeviceUIDKey, kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey,
};
use objc2_core_audio_types::AudioStreamBasicDescription;
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use std::ffi::CStr;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, Ordering};

pub const UID_PREFIX: &str = "app.veyra.audio.route";

pub struct Route {
    pub tap: AudioObjectID,
    pub aggregate: AudioObjectID,
    /// Channels the tap delivers (the tapped stream's format).
    pub tap_channels: u32,
}

fn key(k: &CStr) -> Retained<NSString> {
    NSString::from_str(k.to_str().unwrap_or_default())
}

fn dict(pairs: &[(&CStr, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let keys: Vec<Retained<NSString>> = pairs.iter().map(|(k, _)| key(k)).collect();
    let krefs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let vals: Vec<&AnyObject> = pairs.iter().map(|(_, v)| *v).collect();
    NSDictionary::from_slices(&krefs, &vals)
}

pub fn create(output: &Device, own_process: AudioObjectID) -> Result<Route, String> {
    // 1. The tap: everything but our own output headed for this device's first
    //    stream, muted while we read it.
    let exclude: Vec<Retained<NSNumber>> = if own_process != UNKNOWN { vec![NSNumber::new_u32(own_process)] } else { vec![] };
    let exclude = NSArray::from_retained_slice(&exclude);
    let desc = unsafe {
        CATapDescription::initExcludingProcesses_andDeviceUID_withStream(CATapDescription::alloc(), &exclude, &NSString::from_str(&output.uid), 0)
    };
    let uuid = unsafe {
        desc.setName(&NSString::from_str("Veyra Audio"));
        desc.setPrivate(true);
        desc.setMuteBehavior(CATapMuteBehavior::MutedWhenTapped);
        desc.UUID().UUIDString()
    };
    let mut tap: AudioObjectID = UNKNOWN;
    let st = unsafe { AudioHardwareCreateProcessTap(Some(&desc), &mut tap) };
    if st != 0 || tap == UNKNOWN {
        return Err(format!("Could not create the system audio tap ({})", status_text(st)));
    }
    let tap_channels = get::<AudioStreamBasicDescription>(tap, addr(TAP_FORMAT, GLOBAL, MAIN)).map(|f| f.mChannelsPerFrame).unwrap_or(2).max(1);

    // 2. Private aggregate: physical output + the tap.
    static N: AtomicU32 = AtomicU32::new(0);
    let uid = format!("{UID_PREFIX}.{}.{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    let out_uid = NSString::from_str(&output.uid);
    let sub = dict(&[(kAudioSubDeviceUIDKey, &out_uid)]);
    let tap_entry = dict(&[(kAudioSubTapUIDKey, &uuid), (kAudioSubTapDriftCompensationKey, &NSNumber::new_bool(true))]);
    let subs = NSArray::from_retained_slice(&[sub]);
    let taps = NSArray::from_retained_slice(&[tap_entry]);
    let desc = dict(&[
        (kAudioAggregateDeviceUIDKey, &NSString::from_str(&uid)),
        (kAudioAggregateDeviceNameKey, &NSString::from_str("Veyra Audio")),
        (kAudioAggregateDeviceMainSubDeviceKey, &out_uid),
        (kAudioAggregateDeviceIsPrivateKey, &NSNumber::new_bool(true)),
        (kAudioAggregateDeviceIsStackedKey, &NSNumber::new_bool(false)),
        // Run IO continuously from AudioDeviceStart. With auto-start the HAL only
        // runs IO while tapped apps play, so the first ~0.3 s of a sound after
        // silence would reach the speakers unprocessed.
        (kAudioAggregateDeviceTapAutoStartKey, &NSNumber::new_bool(false)),
        (kAudioAggregateDeviceSubDeviceListKey, &subs),
        (kAudioAggregateDeviceTapListKey, &taps),
    ]);
    let cf: &CFDictionary = unsafe { &*(Retained::as_ptr(&desc) as *const CFDictionary) };
    let mut agg: AudioObjectID = UNKNOWN;
    let st = unsafe { AudioHardwareCreateAggregateDevice(cf, NonNull::from(&mut agg)) };
    if st != 0 || agg == UNKNOWN {
        unsafe { AudioHardwareDestroyProcessTap(tap) };
        return Err(format!("Could not create the audio route ({})", status_text(st)));
    }
    Ok(Route { tap, aggregate: agg, tap_channels })
}

pub fn destroy(r: &Route) {
    unsafe {
        AudioHardwareDestroyAggregateDevice(r.aggregate);
        AudioHardwareDestroyProcessTap(r.tap);
    }
}

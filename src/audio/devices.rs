//! Output device discovery, default-device control and hardware volume.

use super::coreaudio::*;
use objc2_core_audio::AudioObjectID;
use objc2_core_audio_types::AudioBufferList;

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: AudioObjectID,
    pub uid: String,
    pub name: String,
    pub rate: f64,
    pub out_channels: u32,
    pub in_streams: usize,
    pub transport: u32,
}

impl Device {
    pub fn transport_label(&self) -> &'static str {
        match self.transport {
            TRANSPORT_BUILTIN => "Built-in",
            TRANSPORT_BLUETOOTH | TRANSPORT_BLUETOOTH_LE => "Bluetooth",
            TRANSPORT_USB => "USB",
            TRANSPORT_HDMI => "HDMI",
            TRANSPORT_DISPLAYPORT => "DisplayPort",
            TRANSPORT_AIRPLAY => "AirPlay",
            TRANSPORT_VIRTUAL => "Virtual",
            TRANSPORT_AGGREGATE => "Aggregate",
            _ => "Audio device",
        }
    }

    pub fn channel_label(&self) -> String {
        match self.out_channels {
            1 => "Mono".into(),
            2 => "Stereo".into(),
            n => format!("{n} channels"),
        }
    }
}

/// Total channels across a device's streams in one scope.
pub fn channels(id: AudioObjectID, scope: u32) -> u32 {
    let Ok(raw) = get_bytes(id, addr(DEV_STREAM_CONFIG, scope, MAIN)) else { return 0 };
    let list = raw.as_ptr() as *const AudioBufferList;
    unsafe {
        let n = (*list).mNumberBuffers as usize;
        let bufs = std::ptr::addr_of!((*list).mBuffers) as *const objc2_core_audio_types::AudioBuffer;
        (0..n).map(|i| (*bufs.add(i)).mNumberChannels).sum()
    }
}

pub fn info(id: AudioObjectID) -> Option<Device> {
    let uid = get_string(id, addr(DEV_UID, GLOBAL, MAIN))?;
    Some(Device {
        id,
        name: get_string(id, addr(OBJ_NAME, GLOBAL, MAIN)).unwrap_or_else(|| "Unknown device".into()),
        rate: get::<f64>(id, addr(DEV_RATE, GLOBAL, MAIN)).unwrap_or(0.0),
        out_channels: channels(id, OUTPUT),
        in_streams: get_vec::<u32>(id, addr(DEV_STREAMS, INPUT, MAIN)).map(|v| v.len()).unwrap_or(0),
        transport: get::<u32>(id, addr(DEV_TRANSPORT, GLOBAL, MAIN)).unwrap_or(0),
        uid,
    })
}

/// Every visible device that can play sound (aggregates/private devices excluded).
pub fn outputs() -> Vec<Device> {
    get_vec::<u32>(SYSTEM, addr(HW_DEVICES, GLOBAL, MAIN))
        .unwrap_or_default()
        .into_iter()
        .filter(|&id| get::<u32>(id, addr(DEV_HIDDEN, GLOBAL, MAIN)).unwrap_or(0) == 0)
        .filter(|&id| get::<u32>(id, addr(OBJ_CLASS, GLOBAL, MAIN)).map(|c| c != CLASS_AGGREGATE).unwrap_or(true))
        .filter_map(info)
        .filter(|d| d.out_channels > 0 && !d.uid.starts_with(super::routing::UID_PREFIX))
        .collect()
}

pub fn default_output() -> Option<AudioObjectID> {
    get::<u32>(SYSTEM, addr(HW_DEFAULT_OUTPUT, GLOBAL, MAIN)).ok().filter(|&id| id != UNKNOWN)
}

pub fn set_default_output(id: AudioObjectID) -> Result<(), Status> {
    set(SYSTEM, addr(HW_DEFAULT_OUTPUT, GLOBAL, MAIN), &id)
}

pub fn is_alive(id: AudioObjectID) -> bool {
    get::<u32>(id, addr(DEV_ALIVE, GLOBAL, MAIN)).map(|v| v != 0).unwrap_or(false)
}

/// Elements that carry a settable volume: the main element, else channels 1-2.
fn volume_elements(id: AudioObjectID) -> Vec<u32> {
    if settable(id, addr(DEV_VOLUME, OUTPUT, MAIN)) {
        return vec![MAIN];
    }
    [1, 2].into_iter().filter(|&e| settable(id, addr(DEV_VOLUME, OUTPUT, e))).collect()
}

/// Hardware output volume 0..1, None if the device has no volume control.
pub fn volume(id: AudioObjectID) -> Option<f32> {
    let els = volume_elements(id);
    if els.is_empty() {
        return None;
    }
    let vals: Vec<f32> = els.iter().filter_map(|&e| get::<f32>(id, addr(DEV_VOLUME, OUTPUT, e)).ok()).collect();
    (!vals.is_empty()).then(|| vals.iter().sum::<f32>() / vals.len() as f32)
}

pub fn set_volume(id: AudioObjectID, v: f32) -> bool {
    let v = v.clamp(0.0, 1.0);
    let els = volume_elements(id);
    !els.is_empty() && els.iter().all(|&e| set(id, addr(DEV_VOLUME, OUTPUT, e), &v).is_ok())
}

const DEV_MUTE: u32 = u32::from_be_bytes(*b"mute");

pub fn muted(id: AudioObjectID) -> Option<bool> {
    get::<u32>(id, addr(DEV_MUTE, OUTPUT, MAIN)).ok().map(|v| v != 0)
}

pub fn set_muted(id: AudioObjectID, on: bool) -> bool {
    set(id, addr(DEV_MUTE, OUTPUT, MAIN), &(on as u32)).is_ok()
}

/// This process's Core Audio process object (for excluding it from the tap).
pub fn own_process() -> AudioObjectID {
    let pid = std::process::id() as i32;
    get_q::<u32, i32>(SYSTEM, addr(HW_PID_TO_PROCESS, GLOBAL, MAIN), &[pid]).unwrap_or(UNKNOWN)
}

/// Is any other process currently sending audio to `device`?
pub fn others_playing(own: AudioObjectID, device: AudioObjectID) -> bool {
    get_vec::<u32>(SYSTEM, addr(HW_PROCESS_LIST, GLOBAL, MAIN))
        .unwrap_or_default()
        .into_iter()
        .filter(|&p| p != own)
        .filter(|&p| get::<u32>(p, addr(PROC_RUNNING_OUTPUT, GLOBAL, MAIN)).unwrap_or(0) != 0)
        .any(|p| get_vec::<u32>(p, addr(PROC_DEVICES, OUTPUT, MAIN)).unwrap_or_default().contains(&device))
}

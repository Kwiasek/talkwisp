//! H.264 through Media Foundation, which is a part of Windows. The graphics card encodes if it can.

use std::mem::ManuallyDrop;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use windows::core::{Interface, GUID};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::Variant::VARIANT;

use super::picture::to_bgra;
use super::Picture;

/// Has to be called on every thread that uses a codec.
fn start() -> Result<()> {
    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        STARTED
            .get_or_init(|| MFStartup(MF_VERSION, MFSTARTUP_LITE).map_err(|e| e.to_string()))
            .clone()
            .map_err(|e| anyhow!(e))
    }
}

fn pair(a: u32, b: u32) -> u64 {
    ((a as u64) << 32) | b as u64
}

fn sample(data: &[u8], time: i64, duration: i64) -> Result<IMFSample> {
    unsafe {
        let buffer = MFCreateMemoryBuffer(data.len() as u32)?;
        let mut to = std::ptr::null_mut();
        buffer.Lock(&mut to, None, None)?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), to, data.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(data.len() as u32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&buffer)?;
        s.SetSampleTime(time)?;
        s.SetSampleDuration(duration)?;
        Ok(s)
    }
}

fn bytes(s: &IMFSample) -> Result<Vec<u8>> {
    unsafe {
        let buffer = s.ConvertToContiguousBuffer()?;
        let (mut from, mut len) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut from, None, Some(&mut len))?;
        let v = std::slice::from_raw_parts(from, len as usize).to_vec();
        buffer.Unlock()?;
        Ok(v)
    }
}

enum Got {
    Sample(IMFSample),
    More,
    Changed,
}

/// Takes one result out of the codec.
fn take(mft: &IMFTransform) -> Result<Got> {
    unsafe {
        let info = mft.GetOutputStreamInfo(0)?;
        let own = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
        let given = if own {
            None
        } else {
            let s = MFCreateSample()?;
            s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(1))?)?;
            Some(s)
        };
        let mut out = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(given), ..Default::default() }];
        let mut status = 0;
        let result = mft.ProcessOutput(0, &mut out, &mut status);
        let [out] = out;
        let sample = ManuallyDrop::into_inner(out.pSample);
        drop(ManuallyDrop::into_inner(out.pEvents));
        match result {
            Ok(()) => sample.map(Got::Sample).ok_or_else(|| anyhow!("the codec gave no data")),
            Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(Got::More),
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => Ok(Got::Changed),
            Err(e) => Err(e.into()),
        }
    }
}

pub struct Encoded {
    pub data: Vec<u8>,
    pub key: bool,
}

pub struct Encoder {
    mft: IMFTransform,
    api: ICodecAPI,
    /// Codecs in the graphics card say when they want a picture and when they have a result.
    events: Option<IMFMediaEventGenerator>,
    wanted: u32,
    ready: u32,
    header: Vec<u8>,
    step: i64,
    pub name: String,
}

// Used by one thread at a time.
unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new(w: u32, h: u32, fps: u32, bitrate: u32) -> Result<Self> {
        start()?;
        let input = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_NV12 };
        let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_H264 };
        let mut last = anyhow!("no H.264 encoder in the system");
        for (flags, hardware) in [(MFT_ENUM_FLAG_HARDWARE, true), (MFT_ENUM_FLAG_SYNCMFT, false)] {
            let (mut list, mut count) = (std::ptr::null_mut(), 0);
            let found: Vec<IMFActivate> = unsafe {
                MFTEnumEx(
                    MFT_CATEGORY_VIDEO_ENCODER,
                    flags | MFT_ENUM_FLAG_SORTANDFILTER,
                    Some(&input),
                    Some(&output),
                    &mut list,
                    &mut count,
                )?;
                let found = (0..count as usize).filter_map(|i| std::ptr::read(list.add(i))).collect();
                CoTaskMemFree(Some(list as _));
                found
            };
            for a in found {
                match Self::open(&a, hardware, w, h, fps, bitrate) {
                    Ok(e) => return Ok(e),
                    Err(e) => {
                        tracing::info!(error = %e, "Encoder skipped");
                        last = e;
                    }
                }
            }
        }
        Err(last)
    }

    fn open(a: &IMFActivate, hardware: bool, w: u32, h: u32, fps: u32, bitrate: u32) -> Result<Self> {
        unsafe {
            let mut name = [0u16; 128];
            let mut len = 0;
            let _ = a.GetString(&MFT_FRIENDLY_NAME_Attribute, &mut name, Some(&mut len));
            let name = String::from_utf16_lossy(&name[..len as usize]);
            let mft: IMFTransform = a.ActivateObject()?;
            if let Ok(attributes) = mft.GetAttributes() {
                if hardware {
                    attributes.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
                }
                let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
            }
            let kind = |sub: &GUID| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, sub)?;
                t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
                t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                Ok(t)
            };
            let api: ICodecAPI = mft.cast()?;
            let set = |id: &GUID, v: VARIANT| {
                if let Err(error) = api.SetValue(id, &v) {
                    tracing::debug!(?id, %error, "Encoder setting not accepted");
                }
            };
            set(&CODECAPI_AVEncCommonRateControlMode, VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32));
            set(&CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(bitrate));
            set(&CODECAPI_AVLowLatencyMode, VARIANT::from(true));
            set(&CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
            // A full picture is sent on request, so it is rarely needed on its own.
            set(&CODECAPI_AVEncMPVGOPSize, VARIANT::from(fps * 10));
            let out = kind(&MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            mft.SetOutputType(0, &out, 0)?;
            mft.SetInputType(0, &kind(&MFVideoFormat_NV12)?, 0)?;
            let events = if hardware { Some(mft.cast::<IMFMediaEventGenerator>()?) } else { None };
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            let step = 10_000_000 / fps as i64;
            let mut e = Self { mft, api, events, wanted: 0, ready: 0, header: Vec::new(), step, name };
            // Some codecs accept everything and fail only now, for example without a monitor.
            e.wait(Duration::from_millis(1500), |e| e.wanted > 0)?;
            Ok(e)
        }
    }

    /// Reads events until the condition holds. Codecs without events are always ready.
    fn wait(&mut self, limit: Duration, done: impl Fn(&Self) -> bool) -> Result<bool> {
        let Some(events) = self.events.clone() else {
            self.wanted = 1;
            return Ok(true);
        };
        let until = Instant::now() + limit;
        loop {
            loop {
                match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                    Ok(e) => unsafe {
                        e.GetStatus()?.ok()?;
                        let kind = MF_EVENT_TYPE(e.GetType()? as i32);
                        self.wanted += (kind == METransformNeedInput) as u32;
                        self.ready += (kind == METransformHaveOutput) as u32;
                    },
                    Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                    Err(e) => return Err(e.into()),
                }
            }
            if done(self) {
                return Ok(true);
            }
            if Instant::now() > until {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    }

    pub fn set_bitrate(&self, bitrate: u32) {
        let _ = unsafe { self.api.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bitrate)) };
    }

    /// `time` in units of 100 ns. Usually gives back the same picture, sometimes the previous one.
    pub fn encode(&mut self, nv12: &[u8], time: i64, key: bool) -> Result<Vec<Encoded>> {
        if !self.wait(Duration::from_millis(500), |e| e.wanted > 0)? {
            bail!("the encoder stopped");
        }
        if key {
            unsafe { self.api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32))? };
        }
        unsafe { self.mft.ProcessInput(0, &sample(nv12, time, self.step)?, 0)? };
        self.wanted = self.wanted.saturating_sub(1);
        let mut out = Vec::new();
        self.wait(Duration::from_millis(25), |e| e.ready > 0)?;
        while self.events.is_none() || self.ready > 0 {
            self.ready = self.ready.saturating_sub(1);
            match take(&self.mft)? {
                Got::Sample(s) => out.push(self.finish(&s)?),
                Got::More => break,
                Got::Changed => unsafe {
                    let t = self.mft.GetOutputAvailableType(0, 0)?;
                    self.mft.SetOutputType(0, &t, 0)?;
                },
            }
        }
        Ok(out)
    }

    fn finish(&mut self, s: &IMFSample) -> Result<Encoded> {
        let mut data = bytes(s)?;
        let key = units(&data).any(|t| t == 5);
        // A viewer who joins now needs the description of the stream together with the picture.
        if key && !units(&data).any(|t| t == 7) {
            if self.header.is_empty() {
                unsafe {
                    let t = self.mft.GetOutputCurrentType(0)?;
                    let mut buf = vec![0u8; t.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER)? as usize];
                    t.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut buf, None)?;
                    self.header = buf;
                }
            }
            data.splice(0..0, self.header.iter().copied());
        }
        Ok(Encoded { data, key })
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            if let Ok(s) = self.mft.cast::<IMFShutdown>() {
                let _ = s.Shutdown();
            }
        }
    }
}

/// Kinds of the parts a stream consists of: 5 is a full picture, 7 the description.
fn units(data: &[u8]) -> impl Iterator<Item = u8> + '_ {
    data.windows(4).filter(|w| w[..3] == [0, 0, 1]).map(|w| w[3] & 31)
}

pub struct Decoder {
    mft: IMFTransform,
    /// Visible size, and the length and number of lines in memory.
    shape: Option<(u32, u32, usize, usize)>,
    time: i64,
}

unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Result<Self> {
        start()?;
        unsafe {
            let mft: IMFTransform = CoCreateInstance(&CMSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            if let Ok(a) = mft.GetAttributes() {
                let _ = a.SetUINT32(&CODECAPI_AVLowLatencyMode, 1);
            }
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            mft.SetInputType(0, &t, 0)?;
            let mut d = Self { mft, shape: None, time: 0 };
            d.choose_output()?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            d.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(d)
        }
    }

    fn choose_output(&mut self) -> Result<()> {
        unsafe {
            for i in 0.. {
                let t = self.mft.GetOutputAvailableType(0, i)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                    continue;
                }
                self.mft.SetOutputType(0, &t, 0)?;
                let size = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                let (w, h) = ((size >> 32) as u32, size as u32);
                let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(w, |s| (s as i32).unsigned_abs());
                // Pictures are stored in blocks of 16 lines, so 1080 lines take 1088.
                let mut area = MFVideoArea::default();
                let raw = std::slice::from_raw_parts_mut((&raw mut area).cast::<u8>(), size_of::<MFVideoArea>());
                let (vw, vh) = match t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, raw, None) {
                    Ok(()) => (area.Area.cx as u32, area.Area.cy as u32),
                    Err(_) => (w, h),
                };
                self.shape = Some((vw.min(w) & !1, vh.min(h) & !1, stride as usize, h as usize));
                return Ok(());
            }
        }
        bail!("the decoder has no suitable format")
    }

    /// Gives the newest picture, if the data completed one.
    pub fn decode(&mut self, data: &[u8]) -> Result<Option<Picture>> {
        self.time += 1;
        unsafe { self.mft.ProcessInput(0, &sample(data, self.time * 100_000, 100_000)?, 0)? };
        let mut last = None;
        loop {
            match take(&self.mft)? {
                Got::Sample(s) => last = Some(s),
                Got::Changed => self.choose_output()?,
                Got::More => break,
            }
        }
        let (Some(s), Some((w, h, stride, lines))) = (last, self.shape) else { return Ok(None) };
        let raw = bytes(&s)?;
        if raw.len() < stride * lines * 3 / 2 || w == 0 {
            bail!("the picture is incomplete");
        }
        Ok(Some(Picture { width: w, height: h, data: to_bgra(&raw, stride, lines, w as usize, h as usize) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::share::picture::to_nv12;

    /// Uses the encoder of this computer, so it does not run by itself on GitHub.
    #[test]
    #[ignore]
    fn real_codec_round_trip() {
        for (w, h) in [(1920u32, 1080u32), (1000, 700)] {
            let mut enc = Encoder::new(w, h, 30, 6_000_000).unwrap();
            let mut dec = Decoder::new().unwrap();
            let mut soft = crate::share::codec_soft::Decoder::new().unwrap();
            let (mut soft_shown, mut soft_time) = (0, Duration::ZERO);
            let (mut shown, mut nv12) = (0, Vec::new());
            let (mut enc_time, mut dec_time, mut size) = (Duration::ZERO, Duration::ZERO, 0);
            for i in 0..60u32 {
                // A gradient with a bright square moving over it.
                let at = i * 8;
                let bgra: Vec<u8> = (0..h)
                    .flat_map(|y| {
                        (0..w).flat_map(move |x| {
                            let hit = x >= at && x < at + 200 && (200..400).contains(&y);
                            if hit { [20, 220, 240, 255] } else { [(x * 255 / w) as u8, 60, (y * 255 / h) as u8, 255] }
                        })
                    })
                    .collect();
                to_nv12(&bgra, w as usize, h as usize, &mut nv12);
                let t = Instant::now();
                let out = enc.encode(&nv12, i as i64 * 333_333, i == 40).unwrap();
                enc_time += t.elapsed();
                for e in out {
                    size += e.data.len();
                    assert_eq!(e.key, units(&e.data).any(|t| t == 7), "description only with full pictures");
                    let t = Instant::now();
                    if let Some(p) = dec.decode(&e.data).unwrap() {
                        shown += 1;
                        assert_eq!((p.width, p.height), (w, h));
                        if shown == 30 {
                            let far = p.data.chunks_exact(4).zip(bgra.chunks_exact(4));
                            let wrong = far.filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 30)).count();
                            assert!(wrong < (w * h / 50) as usize, "{wrong} wrong pixels");
                        }
                    }
                    dec_time += t.elapsed();
                    let t = Instant::now();
                    if let Some(p) = soft.decode(&e.data).unwrap() {
                        soft_shown += 1;
                        assert_eq!((p.width, p.height), (w, h));
                        if soft_shown == 30 {
                            let far = p.data.chunks_exact(4).zip(bgra.chunks_exact(4));
                            let wrong = far.filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 30)).count();
                            assert!(wrong < (w * h / 50) as usize, "{wrong} wrong pixels in the portable decoder");
                        }
                    }
                    soft_time += t.elapsed();
                }
            }
            println!("{} {w}x{h}: shown {shown}/60, encoding {:?}, decoding {:?}, {} kB", enc.name, enc_time / 60, dec_time / 60, size / 1000);
            println!("  portable decoder: shown {soft_shown}/60, {:?} each", soft_time / 60);
            assert!(soft_shown >= 55);
            assert!(shown >= 55, "only {shown} pictures came out");
        }
    }
}

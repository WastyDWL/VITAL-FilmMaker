//! Original WMV9 Main/Simple bitstream through the Windows codec, not a renamed
//! H.264 file. Encoding runs on the movie worker thread; ASF is remuxed to AVI.
use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows::{
    core::{GUID, PCWSTR},
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
    },
};

fn ff(e: windows::core::Error) -> io::Error {
    io::Error::other(format!("Windows WMV3: {e}"))
}
struct MediaSession;
impl MediaSession {
    unsafe fn start() -> io::Result<Self> {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(ff)?;
        if let Err(e) = MFStartup(0x00020070, MFSTARTUP_FULL) {
            CoUninitialize();
            return Err(ff(e));
        }
        Ok(Self)
    }
}
impl Drop for MediaSession {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}
pub struct Wmv3Encoder {
    // Drop writer before shutting down MF (fields drop in declaration order).
    writer: IMFSinkWriter,
    _session: MediaSession,
    stream: u32,
    width: usize,
    height: usize,
    fps: u32,
    frames: u32,
    planar: Vec<u8>,
}
fn pair(a: u32, b: u32) -> u64 {
    (u64::from(a) << 32) | u64::from(b)
}
unsafe fn video_type(
    subtype: &GUID,
    width: u32,
    height: u32,
    fps: u32,
) -> windows::core::Result<IMFMediaType> {
    let m = MFCreateMediaType()?;
    m.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    m.SetGUID(&MF_MT_SUBTYPE, subtype)?;
    m.SetUINT64(&MF_MT_FRAME_SIZE, pair(width, height))?;
    m.SetUINT64(&MF_MT_FRAME_RATE, pair(fps, 1))?;
    m.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
    m.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    Ok(m)
}
impl Wmv3Encoder {
    pub fn new(path: &Path, width: u32, height: u32, fps: u32, bitrate: u32) -> io::Result<Self> {
        if width < 2
            || height < 2
            || width > 1920
            || height > 1080
            || width % 2 != 0
            || height % 2 != 0
            || !(1..=60).contains(&fps)
            || path.exists()
        {
            return Err(io::Error::other(
                "Invalid WMV3 dimensions, rate or occupied destination",
            ));
        }
        unsafe {
            let session = MediaSession::start()?;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1).map_err(ff)?;
            let attrs = attrs.ok_or_else(|| io::Error::other("MF attributes failed"))?;
            attrs
                .SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)
                .map_err(ff)?;
            let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            let writer =
                MFCreateSinkWriterFromURL(PCWSTR(wide.as_ptr()), None::<&IMFByteStream>, &attrs)
                    .map_err(ff)?;
            let out = video_type(&MFVideoFormat_WMV3, width, height, fps).map_err(ff)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate).map_err(ff)?;
            let stream = writer.AddStream(&out).map_err(ff)?;
            let input = video_type(&MFVideoFormat_I420, width, height, fps).map_err(ff)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, width).map_err(ff)?;
            input
                .SetUINT32(&MF_MT_SAMPLE_SIZE, width * height * 3 / 2)
                .map_err(ff)?;
            input
                .SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT601.0 as u32)
                .map_err(ff)?;
            input
                .SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)
                .map_err(ff)?;
            writer
                .SetInputMediaType(stream, &input, None::<&IMFAttributes>)
                .map_err(ff)?;
            writer.BeginWriting().map_err(ff)?;
            Ok(Self {
                writer,
                _session: session,
                stream,
                width: width as usize,
                height: height as usize,
                fps,
                frames: 0,
                planar: vec![0; (width * height * 3 / 2) as usize],
            })
        }
    }
    pub fn write_bgra(&mut self, data: &[u8]) -> io::Result<()> {
        if data.len() != self.width * self.height * 4 {
            return Err(io::Error::other("Wrong WMV3 frame size"));
        }
        bgra_i420(data, self.width, self.height, &mut self.planar);
        unsafe {
            let sample = MFCreateSample().map_err(ff)?;
            let buffer = MFCreateMemoryBuffer(self.planar.len() as u32).map_err(ff)?;
            let mut p = std::ptr::null_mut();
            buffer.Lock(&mut p, None, None).map_err(ff)?;
            std::ptr::copy_nonoverlapping(self.planar.as_ptr(), p, self.planar.len());
            buffer.Unlock().map_err(ff)?;
            buffer
                .SetCurrentLength(self.planar.len() as u32)
                .map_err(ff)?;
            sample.AddBuffer(&buffer).map_err(ff)?;
            let start = i64::from(self.frames) * 10_000_000 / i64::from(self.fps);
            let end = (i64::from(self.frames) + 1) * 10_000_000 / i64::from(self.fps);
            sample.SetSampleTime(start).map_err(ff)?;
            sample.SetSampleDuration(end - start).map_err(ff)?;
            self.writer.WriteSample(self.stream, &sample).map_err(ff)?;
        }
        self.frames += 1;
        Ok(())
    }
    pub fn finish(self) -> io::Result<()> {
        if self.frames == 0 {
            return Err(io::Error::other("No frames"));
        }
        unsafe { self.writer.Finalize().map_err(ff) }
    }
}
// BT.601 limited-range, top-down I420. 2x2 chroma is averaged instead of
// decimating one corner. Alpha ignored, exactly like original video codecs.
fn bgra_i420(data: &[u8], w: usize, h: usize, out: &mut [u8]) {
    let (y, uv) = out.split_at_mut(w * h);
    let (u, v) = uv.split_at_mut(w * h / 4);
    for row in (0..h).step_by(2) {
        for col in (0..w).step_by(2) {
            let (mut rs, mut gs, mut bs) = (0i32, 0i32, 0i32);
            for dy in 0..2 {
                for dx in 0..2 {
                    let i = (row + dy) * w + col + dx;
                    let b = i32::from(data[i * 4]);
                    let g = i32::from(data[i * 4 + 1]);
                    let r = i32::from(data[i * 4 + 2]);
                    y[i] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(16, 235) as u8;
                    rs += r;
                    gs += g;
                    bs += b;
                }
            }
            let k = (row / 2) * (w / 2) + col / 2;
            u[k] = (((-38 * rs - 74 * gs + 112 * bs + 512) >> 10) + 128).clamp(16, 240) as u8;
            v[k] = (((112 * rs - 94 * gs - 18 * bs + 512) >> 10) + 128).clamp(16, 240) as u8;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limited_range_chroma() {
        let mut out = [0; 6];
        bgra_i420(&[0, 0, 0, 255].repeat(4), 2, 2, &mut out);
        assert_eq!(out, [16, 16, 16, 16, 128, 128]);
        bgra_i420(&[255, 255, 255, 255].repeat(4), 2, 2, &mut out);
        assert_eq!(out, [235, 235, 235, 235, 128, 128]);
        bgra_i420(&[0, 0, 255, 255].repeat(4), 2, 2, &mut out);
        assert_eq!(out, [82, 82, 82, 82, 90, 240]);
    }
}

// Inspect the actual RIFF stream header and bitmap format, not a filename.
// Bounded read: the header lists occur before the movie data.
pub fn verify_avi(
    path: &Path,
    width: u32,
    height: u32,
    fps: u32,
    frames: u32,
    audio: bool,
) -> io::Result<()> {
    use std::io::Read;
    let mut d = Vec::new();
    std::fs::File::open(path)?
        .take(1024 * 1024)
        .read_to_end(&mut d)?;
    fn u32at(d: &[u8], i: usize) -> Option<u32> {
        Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?))
    }
    fn u16at(d: &[u8], i: usize) -> Option<u16> {
        Some(u16::from_le_bytes(d.get(i..i + 2)?.try_into().ok()?))
    }
    fn chunks(d: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
        let mut at = 0usize;
        std::iter::from_fn(move || {
            let tag = d.get(at..at + 4)?;
            let n = u32at(d, at + 4)? as usize;
            let start = at.checked_add(8)?;
            let end = start.checked_add(n)?;
            let payload = d.get(start..end)?;
            at = end.checked_add(n & 1)?;
            Some((tag, payload))
        })
    }
    let invalid = || io::Error::other("AVI header does not match verified Xenus WMV3 profile");
    if d.get(..4) != Some(b"RIFF") || d.get(8..12) != Some(b"AVI ") {
        return Err(invalid());
    }
    let hdrl = chunks(d.get(12..).ok_or_else(invalid)?)
        .find_map(|(tag, p)| (tag == b"LIST" && p.starts_with(b"hdrl")).then(|| &p[4..]))
        .ok_or_else(invalid)?;
    let (mut vid, mut aud) = (false, false);
    for (tag, p) in chunks(hdrl) {
        if tag != b"LIST" || !p.starts_with(b"strl") {
            continue;
        }
        let mut hdr = None;
        let mut fmt = None;
        for (t, v) in chunks(&p[4..]) {
            if t == b"strh" {
                hdr = Some(v)
            } else if t == b"strf" {
                fmt = Some(v)
            }
        }
        let (Some(h), Some(f)) = (hdr, fmt) else {
            continue;
        };
        if h.starts_with(b"vids") {
            if vid
                || h.get(4..8) != Some(b"WMV3")
                || u32at(h, 20) != Some(1)
                || u32at(h, 24) != Some(fps)
                || u32at(h, 32) != Some(frames)
                || u32at(f, 4) != Some(width)
                || u32at(f, 8) != Some(height)
                || f.get(16..20) != Some(b"WMV3")
            {
                return Err(invalid());
            }
            vid = true;
        } else if h.starts_with(b"auds") {
            if aud
                || u16at(f, 0) != Some(1)
                || u16at(f, 2) != Some(2)
                || u32at(f, 4) != Some(44100)
                || u16at(f, 14) != Some(16)
            {
                return Err(invalid());
            }
            aud = true;
        }
    }
    if !vid || aud != audio {
        return Err(invalid());
    }
    Ok(())
}

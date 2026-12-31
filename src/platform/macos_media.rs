//! macOS decoders: ImageIO for stills/GIFs (incl. HEIC + EXIF rotation), AVFoundation for video.
#![allow(unsafe_code)]

use crate::media::{Frame, retry_wait};
use objc2_core_media::CMSampleBuffer;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVMediaTypeVideo, AVURLAsset,
};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFNumber, CFString, CFType, CFURL, CGAffineTransform, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelBufferWidthKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_image_io::{
    CGImageSource, kCGImagePropertyGIFDelayTime, kCGImagePropertyGIFDictionary,
    kCGImagePropertyGIFUnclampedDelayTime, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, sync_channel};

/// Every GIF frame stays decoded in memory, so together they get at most this much.
const GIF_BUDGET: usize = 256 << 20;

/// All frames, longest side <= `max_side`, EXIF-rotated; GIF delays go in `time`.
pub fn decode_image(path: &Path, max_side: u32) -> Result<Vec<Frame>, String> {
    let name = path.display();
    let url = CFURL::from_file_path(path).ok_or_else(|| format!("bad path {name}"))?;
    // SAFETY: `url` is a valid CFURL; no options.
    let source = unsafe { CGImageSource::with_url(&url, None) }
        .ok_or_else(|| format!("couldn't open {name}"))?;
    // SAFETY: `source` is a valid image source for the rest of this function.
    let count = unsafe { source.count() };
    if count == 0 {
        return Err(format!("couldn't read {name}"));
    }
    // Only GIFs animate. Other formats hold extra images for other reasons (a HEIC's
    // light/dark variants, TIFF pages), and cycling through those would flash.
    // SAFETY: `source` is valid; the type is a read-only CFString.
    let gif = unsafe { source.r#type() }.is_some_and(|t| t.to_string() == "com.compuserve.gif");
    let count = if gif { count } else { 1 };
    // Each frame is at most side² × 4 bytes; keep all of them within the budget.
    let max_side = max_side.min(((GIF_BUDGET / count / 4) as f64).sqrt() as u32);
    let max = CFNumber::new_i32(max_side as i32);
    let thumb_opts = CFDictionary::<CFString, CFType>::from_slices(
        &[
            unsafe { kCGImageSourceCreateThumbnailFromImageAlways },
            unsafe { kCGImageSourceCreateThumbnailWithTransform },
            unsafe { kCGImageSourceThumbnailMaxPixelSize },
        ],
        &[CFBoolean::new(true).as_ref(), CFBoolean::new(true).as_ref(), max.as_ref()],
    );
    let mut frames = Vec::with_capacity(count);
    for index in 0..count {
        // SAFETY: index < count; options dictionary holds valid ImageIO keys.
        let image = unsafe { source.thumbnail_at_index(index, Some(thumb_opts.as_opaque())) }
            .ok_or_else(|| format!("couldn't decode {name}"))?;
        let mut frame = draw_rgba(&image).ok_or_else(|| format!("couldn't draw {name}"))?;
        frame.time = if gif { gif_delay(&source, index) } else { 0.0 };
        frames.push(frame);
    }
    Ok(frames)
}

fn gif_delay(source: &CGImageSource, index: usize) -> f64 {
    // SAFETY: valid source and index; dictionaries are read-only lookups of CF types.
    let delay = unsafe {
        source.properties_at_index(index, None).and_then(|props| {
            let props = props.cast_unchecked::<CFString, CFType>();
            let gif = props.get(kCGImagePropertyGIFDictionary)?.downcast::<CFDictionary>().ok()?;
            let gif = gif.cast_unchecked::<CFString, CFType>();
            let value = gif
                .get(kCGImagePropertyGIFUnclampedDelayTime)
                .or_else(|| gif.get(kCGImagePropertyGIFDelayTime))?;
            value.downcast::<CFNumber>().ok()?.as_f64()
        })
    };
    // Browsers treat tiny delays as 100 ms; do the same.
    match delay {
        Some(d) if d >= 0.02 => d,
        _ => 0.1,
    }
}

/// Render a CGImage into a tightly packed sRGB RGBA8 buffer.
fn draw_rgba(image: &CGImage) -> Option<Frame> {
    let (w, h) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
    if w == 0 || h == 0 {
        return None;
    }
    let mut data = vec![0u8; w * h * 4];
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    let info = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;
    // SAFETY: `data` is w*h*4 bytes, matches bytes_per_row = w*4, and outlives `ctx`
    // (ctx is dropped at the end of this function, before `data` is moved out).
    let ctx = unsafe {
        CGBitmapContextCreate(data.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&space), info)
    }?;
    let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64));
    CGContext::draw_image(Some(&ctx), rect, Some(image));
    drop(ctx);
    Some(Frame { width: w as u32, height: h as u32, bgra: false, turns: 0, data, time: 0.0 })
}

/// Decodes on its own thread, looping forever with ever-increasing `time`; stops when `rx` drops.
/// Frames are scaled down to fit `max_side`. A video that has played is tried again when reading
/// it fails; one that never did ends at once.
pub fn spawn_video(path: &Path, max_side: u32) -> Receiver<Frame> {
    let (tx, rx) = sync_channel(3);
    let path: PathBuf = path.to_owned();
    std::thread::Builder::new()
        .name("glyphpaper-video".into())
        .spawn(move || {
            let (mut offset, mut played, mut tries) = (0.0, false, 0);
            loop {
                let mut got = false;
                // Each pass allocates a fresh asset + reader; drain them before the next loop.
                let mut send = |f: Frame| {
                    got = true;
                    tx.send(f).is_ok()
                };
                let pass = objc2::rc::autoreleasepool(|_| decode_pass(&path, offset, max_side, &mut send));
                if got {
                    (played, tries) = (true, 0);
                }
                match pass {
                    Ok(Some(duration)) if duration > 0.0 => offset += duration,
                    Ok(_) => return, // receiver gone, or a zero-length file
                    Err(e) => {
                        eprintln!("glyphpaper: video {}: {e}", path.display());
                        let Some(wait) = retry_wait(tries).filter(|_| played) else { return };
                        tries += 1;
                        std::thread::sleep(wait);
                    }
                }
            }
        })
        .expect("spawn video thread");
    rx
}

/// Decode the whole file once, small, on this thread, handing each frame to `each` until it
/// returns false. For reading a video's content, not for playback.
pub fn scan_video(path: &Path, max_side: u32, each: &mut dyn FnMut(Frame) -> bool) -> Result<(), String> {
    objc2::rc::autoreleasepool(|_| decode_pass(path, 0.0, max_side, each)).map(|_| ())
}

/// Decode the whole file once. Returns its duration, or `None` once `each` says stop.
fn decode_pass(path: &Path, offset: f64, max_side: u32, each: &mut dyn FnMut(Frame) -> bool) -> Result<Option<f64>, String> {
    let url = NSURL::from_file_path(path).ok_or("bad path")?;
    // SAFETY: every object below is created and used on this thread only, and each call gets
    // valid, correctly typed arguments. We check `canAddOutput` so AVFoundation never throws.
    unsafe {
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let video = AVMediaTypeVideo.ok_or("no video media type")?;
        #[allow(deprecated)] // sync API is fine on a background thread
        let track = asset.tracksWithMediaType(video).firstObject().ok_or("no video track")?;
        let reader = AVAssetReader::assetReaderWithAsset_error(&asset)
            .map_err(|e| e.localizedDescription().to_string())?;
        // CFString keys are toll-free bridged to NSString.
        let key = |k: &'static CFString| -> &'static NSString { &*(k as *const CFString).cast::<NSString>() };
        let mut keys = vec![key(kCVPixelBufferPixelFormatTypeKey)];
        let mut values: Vec<Retained<NSNumber>> = vec![NSNumber::new_u32(kCVPixelFormatType_32BGRA)];
        let size = track.naturalSize();
        let longest = size.width.max(size.height);
        if longest > max_side as f64 {
            // The hardware decoder scales for free; the ASCII grid never needs more pixels.
            let s = max_side as f64 / longest;
            let even = |v: f64| NSNumber::new_u32(((v * s / 2.0).round() * 2.0).max(2.0) as u32);
            keys.extend([key(kCVPixelBufferWidthKey), key(kCVPixelBufferHeightKey)]);
            values.extend([even(size.width), even(size.height)]);
        }
        let values: Vec<&AnyObject> = values.iter().map(|v| v.as_ref()).collect();
        let settings = NSDictionary::from_slices(&keys, &values);
        let turns = quarter_turns(track.preferredTransform());
        let output =
            AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(&track, Some(&settings));
        output.setAlwaysCopiesSampleData(false);
        if !reader.canAddOutput(&output) {
            return Err("can't read this video's frames".into());
        }
        reader.addOutput(&output);
        if !reader.startReading() {
            return Err("couldn't start reading".into());
        }
        let mut frames = 0;
        loop {
            // AVAssetReader autoreleases per sample; without a pool per frame the decoded
            // frames (IOSurface-backed, ~8 MB each at 1080p) are never freed on this thread.
            let step = objc2::rc::autoreleasepool(|_| {
                let sample = output.copyNextSampleBuffer()?;
                Some(copy_frame(&sample, offset, turns))
            });
            match step {
                None => break,
                Some(None) => continue,
                Some(Some(frame)) => {
                    frames += 1;
                    if !each(frame) {
                        return Ok(None);
                    }
                }
            }
        }
        if reader.status() == AVAssetReaderStatus::Failed {
            return Err(reader.error().map(|e| e.localizedDescription().to_string()).unwrap_or_default());
        }
        if frames == 0 {
            return Err("no frames decoded".into());
        }
        Ok(Some(asset.duration().seconds()))
    }
}

/// Clockwise quarter turns that show a video upright. Phones store portrait video sideways
/// plus this display transform, and the track reader doesn't apply it.
fn quarter_turns(t: CGAffineTransform) -> u8 {
    (t.b.atan2(t.a).to_degrees() / 90.0).round().rem_euclid(4.0) as u8
}

/// Copy one decoded BGRA sample out of its pixel buffer.
///
/// # Safety
/// `sample` must come from an AVAssetReader output configured for 32BGRA.
unsafe fn copy_frame(sample: &CMSampleBuffer, offset: f64, turns: u8) -> Option<Frame> {
    // SAFETY: the base address is read only between lock and unlock, row by row within
    // `bytesPerRow`, and the buffer is BGRA so each row holds at least `w * 4` bytes.
    unsafe {
        let buffer = sample.image_buffer()?;
        let pts = sample.presentation_time_stamp().seconds();
        let (w, h) = (CVPixelBufferGetWidth(&buffer), CVPixelBufferGetHeight(&buffer));
        if CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return None;
        }
        let base = CVPixelBufferGetBaseAddress(&buffer) as *const u8;
        let stride = CVPixelBufferGetBytesPerRow(&buffer);
        let mut data = Vec::with_capacity(w * h * 4);
        if !base.is_null() {
            for row in 0..h {
                // Rows may be padded: copy exactly w*4 bytes from each `stride`.
                data.extend_from_slice(std::slice::from_raw_parts(base.add(row * stride), w * 4));
            }
        }
        CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly);
        let (width, height) = (w as u32, h as u32);
        (data.len() == w * h * 4).then_some(Frame { width, height, bgra: true, turns, data, time: offset + pts })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_gifs_animate() {
        // macOS's own light/dark wallpaper holds two images; showing both in turn would flash.
        let frames = decode_image(Path::new("/System/Library/Desktop Pictures/Sonoma.heic"), 256).unwrap();
        assert_eq!(frames.len(), 1);
    }

    #[test]
    fn a_video_plays_on_after_a_brief_read_failure() {
        let clip = std::env::temp_dir().join(format!("glyphpaper-retry-{}.mp4", std::process::id()));
        let away = clip.with_extension("away");
        std::fs::write(&clip, include_bytes!("test-clip.mp4")).unwrap();
        let rx = spawn_video(&clip, 64);
        let mut last = rx.recv().unwrap().time;
        // Gone when the loop reopens it; the frames already read still arrive.
        std::fs::rename(&clip, &away).unwrap();
        while let Ok(f) = rx.recv_timeout(std::time::Duration::from_millis(500)) {
            last = f.time;
        }
        std::fs::rename(&away, &clip).unwrap();
        let next = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("plays again").time;
        assert!(next > last, "time goes on: {next} after {last}");
        drop(rx);
        // One that never played ends at once, so setting a broken file says so.
        std::fs::write(&clip, b"not a video").unwrap();
        assert!(spawn_video(&clip, 64).recv_timeout(std::time::Duration::from_millis(900)).is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Disconnected));
        std::fs::remove_file(clip).unwrap();
    }

    #[test]
    fn rotation_tag_becomes_clockwise_quarter_turns() {
        let t = |a: f64, b: f64| CGAffineTransform { a, b, c: -b, d: a, tx: 0.0, ty: 0.0 };
        assert_eq!(quarter_turns(t(1.0, 0.0)), 0);
        assert_eq!(quarter_turns(t(0.0, 1.0)), 1); // iPhone held upright
        assert_eq!(quarter_turns(t(-1.0, 0.0)), 2);
        assert_eq!(quarter_turns(t(0.0, -1.0)), 3);
    }
}

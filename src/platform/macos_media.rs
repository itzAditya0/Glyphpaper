//! macOS decoders: ImageIO for stills/GIFs (incl. HEIC + EXIF rotation), AVFoundation for video.
#![allow(unsafe_code)]

use crate::media::Frame;
use objc2_core_media::CMSampleBuffer;
use objc2_av_foundation::{
    AVAssetReader, AVAssetReaderStatus, AVAssetReaderTrackOutput, AVMediaTypeVideo, AVURLAsset,
};
use objc2_core_foundation::{
    CFBoolean, CFDictionary, CFNumber, CFString, CFType, CFURL, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo, kCGColorSpaceSRGB,
};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight,
    CVPixelBufferGetWidth, CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags,
    CVPixelBufferUnlockBaseAddress, kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_image_io::{
    CGImageSource, kCGImagePropertyGIFDelayTime, kCGImagePropertyGIFDictionary,
    kCGImagePropertyGIFUnclampedDelayTime, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize,
};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, sync_channel};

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
        frame.time = if count > 1 { gif_delay(&source, index) } else { 0.0 };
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
    Some(Frame { width: w as u32, height: h as u32, bgra: false, data, time: 0.0 })
}

/// Decodes on its own thread, looping forever with ever-increasing `time`; stops when `rx` drops.
pub fn spawn_video(path: &Path) -> Receiver<Frame> {
    let (tx, rx) = sync_channel(3);
    let path: PathBuf = path.to_owned();
    std::thread::Builder::new()
        .name("glyphpaper-video".into())
        .spawn(move || {
            let mut offset = 0.0;
            loop {
                // Each pass allocates a fresh asset + reader; drain them before the next loop.
                match objc2::rc::autoreleasepool(|_| decode_pass(&path, offset, &tx)) {
                    Ok(Some(duration)) if duration > 0.0 => offset += duration,
                    Ok(_) => return, // receiver gone, or a zero-length file
                    Err(e) => {
                        eprintln!("glyphpaper: video {}: {e}", path.display());
                        return;
                    }
                }
            }
        })
        .expect("spawn video thread");
    rx
}

/// Decode the whole file once. Returns its duration, or `None` once the receiver is dropped.
fn decode_pass(
    path: &Path,
    offset: f64,
    tx: &std::sync::mpsc::SyncSender<Frame>,
) -> Result<Option<f64>, String> {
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
        // The CFString key is toll-free bridged to NSString.
        let key: &NSString = &*(kCVPixelBufferPixelFormatTypeKey as *const CFString).cast::<NSString>();
        let bgra = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
        let settings = NSDictionary::from_slices(&[key], &[bgra.as_ref()]);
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
                Some(copy_frame(&sample, offset))
            });
            match step {
                None => break,
                Some(None) => continue,
                Some(Some(frame)) => {
                    frames += 1;
                    if tx.send(frame).is_err() {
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


/// Copy one decoded BGRA sample out of its pixel buffer.
///
/// # Safety
/// `sample` must come from an AVAssetReader output configured for 32BGRA.
unsafe fn copy_frame(sample: &CMSampleBuffer, offset: f64) -> Option<Frame> {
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
        (data.len() == w * h * 4).then_some(Frame { width: w as u32, height: h as u32, bgra: true, data, time: offset + pts })
    }
}

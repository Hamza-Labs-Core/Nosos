// SPDX-License-Identifier: MPL-2.0
//! Pictures made ready for a document: read, turned the right way up and, when
//! they are far larger than any page needs, made smaller.
use image::{
    codecs::jpeg::JpegEncoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage,
};
use nosos_core::{edit::NOT_A_PICTURE, Result};
use std::{io::Cursor, path::Path, sync::Arc};

/// The longer side of the largest picture put in a document: a full page at
/// 220 pixels an inch, as Word keeps them.
const LONGEST: u32 = 2400;
/// The largest file read. A photo of a good camera is a fifth of it.
const LARGEST: u64 = 128 << 20;
/// The most memory a picture may take while it is made ready.
const DECODED: u64 = 512 << 20;
/// Reading a file up to this size holds the window up for no time worth
/// mentioning.
const SMALL: u64 = 4 << 20;

/// The endings of the files that can be put in.
pub(crate) const ENDINGS: [&str; 7] = ["png", "jpg", "jpeg", "jpe", "jfif", "gif", "bmp"];

/// Where a picture comes from.
pub(crate) enum Source {
    File(std::path::PathBuf),
    /// Red, green, blue and alpha of each pixel, as the clipboard gives them.
    Pixels(u32, u32, Vec<u8>),
}

/// A picture as it goes in the document.
#[derive(Clone, Debug)]
pub(crate) struct Photo {
    pub data: Arc<[u8]>,
    /// Its size in pixels as it was, before it was made smaller.
    pub width: u32,
    pub height: u32,
}

impl Source {
    /// Whether it takes long enough that the window should not wait for it.
    pub(crate) fn slow(&self) -> bool {
        match self {
            Self::File(path) => {
                let size = std::fs::metadata(path).map_or(0, |m| m.len());
                size > SMALL
                    || ImageReader::open(path)
                        .ok()
                        .and_then(|r| r.with_guessed_format().ok()?.into_dimensions().ok())
                        .is_some_and(|(w, h)| w.max(h) > LONGEST)
            }
            Self::Pixels(w, h, _) => u64::from(*w) * u64::from(*h) > 1 << 20,
        }
    }

    pub(crate) fn prepare(self) -> Result<Photo> {
        match self {
            Self::File(path) => prepare(read(&path)?),
            Self::Pixels(w, h, pixels) => {
                let image = RgbaImage::from_raw(w, h, pixels).ok_or(NOT_A_PICTURE)?;
                written(DynamicImage::ImageRgba8(image), ImageFormat::Png)
            }
        }
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(|_| super::editor::FILE_UNREADABLE)?;
    if file.metadata().map_or(0, |m| m.len()) > LARGEST {
        return Err(TOO_LARGE);
    }
    let mut bytes = vec![];
    file.take(LARGEST)
        .read_to_end(&mut bytes)
        .map_err(|_| super::editor::FILE_UNREADABLE)?;
    Ok(bytes)
}

pub(crate) const TOO_LARGE: &str = "the pictures exceed the size limit of a document";

fn failed(error: image::ImageError) -> &'static str {
    match error {
        image::ImageError::Limits(_) => TOO_LARGE,
        _ => NOT_A_PICTURE,
    }
}

pub(crate) fn prepare(bytes: Vec<u8>) -> Result<Photo> {
    use image::metadata::Orientation;
    let reader = ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| NOT_A_PICTURE)?;
    let format = reader.format().ok_or(NOT_A_PICTURE)?;
    use ImageFormat::{Bmp, Gif, Jpeg, Png};
    if !matches!(format, Png | Jpeg | Gif | Bmp) {
        return Err(NOT_A_PICTURE);
    }
    let mut decoder = reader.into_decoder().map_err(failed)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(NOT_A_PICTURE);
    }
    if decoder.total_bytes() > DECODED {
        return Err(TOO_LARGE);
    }
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let plain = turn == Orientation::NoTransforms
        && width.max(height) <= LONGEST
        // This kind has no compression.
        && (format != Bmp || bytes.len() < 1 << 20);
    // All of it is decoded in any case: a damaged picture is refused here and
    // not found out on the page.
    let mut image = DynamicImage::from_decoder(decoder).map_err(failed)?;
    if plain {
        return Ok(Photo {
            data: bytes.into(),
            width,
            height,
        });
    }
    image.apply_orientation(turn);
    written(image, if format == Jpeg { Jpeg } else { Png })
}

/// The picture written as a file, no larger than a page needs.
fn written(image: DynamicImage, format: ImageFormat) -> Result<Photo> {
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return Err(NOT_A_PICTURE);
    }
    let image = if width.max(height) > LONGEST {
        image.resize(LONGEST, LONGEST, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let mut out = Cursor::new(vec![]);
    if format == ImageFormat::Jpeg {
        let encoder = JpegEncoder::new_with_quality(&mut out, 90);
        let image = DynamicImage::ImageRgb8(image.into_rgb8());
        image.write_with_encoder(encoder)
    } else {
        image.write_to(&mut out, ImageFormat::Png)
    }
    .map_err(failed)?;
    Ok(Photo {
        data: out.into_inner().into(),
        width,
        height,
    })
}

/// Preserve aspect ratio inside the square watermark frame. Bake the wash
/// into the alpha channel so printing and export see the same image.
pub(crate) fn watermark(path: &str) -> Result<Arc<[u8]>> {
    let photo = Source::File(path.into()).prepare()?;
    let mut image = pixels(&photo.data).ok_or(NOT_A_PICTURE)?;
    for pixel in image.pixels_mut() {
        pixel.0[3] /= 4;
    }
    let side = image.width().max(image.height());
    let mut square = RgbaImage::new(side, side);
    image::imageops::replace(
        &mut square,
        &image,
        i64::from((side - image.width()) / 2),
        i64::from((side - image.height()) / 2),
    );
    Ok(written(DynamicImage::ImageRgba8(square), ImageFormat::Png)?.data)
}

/// The pixels of a picture of a document, for the clipboard.
pub(crate) fn pixels(data: &[u8]) -> Option<RgbaImage> {
    let image = image::load_from_memory(data).ok()?;
    Some(image.into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(vec![]);
        RgbaImage::from_fn(w, h, |x, y| image::Rgba([x as u8, y as u8, 9, 255]))
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn a_small_picture_goes_in_as_it_is() {
        let bytes = png(30, 20);
        let photo = prepare(bytes.clone()).unwrap();
        assert_eq!(*photo.data, *bytes);
        assert_eq!((photo.width, photo.height), (30, 20));
    }

    #[test]
    fn a_large_one_is_made_smaller_and_keeps_its_shape() {
        let photo = prepare(png(4800, 1200)).unwrap();
        assert_eq!((photo.width, photo.height), (4800, 1200));
        let now = image::load_from_memory(&photo.data).unwrap();
        assert_eq!((now.width(), now.height()), (2400, 600));
    }

    #[test]
    fn a_photo_taken_sideways_is_turned() {
        let mut out = Cursor::new(vec![]);
        let image = DynamicImage::new_rgb8(40, 20);
        image.write_to(&mut out, ImageFormat::Jpeg).unwrap();
        let mut bytes = out.into_inner();
        // Exif with one tag: orientation 6, a quarter turn to the right.
        let exif = b"\xff\xe1\x00\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        bytes.splice(2..2, exif.iter().copied());
        let photo = prepare(bytes).unwrap();
        assert_eq!((photo.width, photo.height), (20, 40));
        assert!(photo.data.starts_with(&[0xff, 0xd8, 0xff]));
    }

    #[test]
    fn what_is_no_picture_or_is_damaged_is_refused() {
        assert_eq!(prepare(b"<svg/>".to_vec()).err(), Some(NOT_A_PICTURE));
        let mut half = png(200, 200);
        half.truncate(half.len() / 2);
        assert_eq!(prepare(half).err(), Some(NOT_A_PICTURE));
        let odd = Source::Pixels(3, 3, vec![0; 5]);
        assert_eq!(odd.prepare().err(), Some(NOT_A_PICTURE));
    }

    #[test]
    fn pixels_become_a_png() {
        let photo = Source::Pixels(2, 1, vec![255; 8]).prepare().unwrap();
        assert_eq!(pixels(&photo.data).unwrap().as_raw(), &[255; 8]);
    }
}

//! Cover aus der Windows-Mediensteuerung.

use std::io::Cursor;

use image::{ImageFormat, imageops::FilterType};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cover {
    pub mime: &'static str,
    pub data: Vec<u8>,
}

impl Cover {
    /// Übernimmt JPEG und PNG unverändert. Andere Formate werden zu PNG, weil
    /// viele Player sonst kein Cover anzeigen. Unlesbares ergibt `None`.
    pub fn new(data: Vec<u8>) -> Option<Self> {
        match image::guess_format(&data).ok()? {
            ImageFormat::Jpeg => Some(Self {
                mime: "image/jpeg",
                data,
            }),
            ImageFormat::Png => Some(Self {
                mime: "image/png",
                data,
            }),
            format => {
                let image = image::load_from_memory_with_format(&data, format).ok()?;
                let mut png = Cursor::new(Vec::new());
                image.write_to(&mut png, ImageFormat::Png).ok()?;
                Some(Self {
                    mime: "image/png",
                    data: png.into_inner(),
                })
            }
        }
    }

    /// Verkleinertes Bild für die Anzeige: Breite, Höhe und RGBA-Pixel.
    pub fn preview(&self, max_size: u32) -> Option<([usize; 2], Vec<u8>)> {
        let image = image::load_from_memory(&self.data).ok()?;
        let image = image
            .resize(max_size, max_size, FilterType::Triangle)
            .into_rgba8();
        let size = [image.width() as usize, image.height() as usize];
        Some((size, image.into_raw()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use image::{DynamicImage, Rgb, RgbImage};

    use super::*;

    /// Einfarbiges Bild im gewünschten Format.
    pub fn encoded(color: [u8; 3], format: ImageFormat) -> Vec<u8> {
        let image = DynamicImage::from(RgbImage::from_pixel(40, 20, Rgb(color)));
        let mut data = Cursor::new(Vec::new());
        image.write_to(&mut data, format).unwrap();
        data.into_inner()
    }

    pub fn cover(color: [u8; 3]) -> Cover {
        Cover::new(encoded(color, ImageFormat::Png)).unwrap()
    }

    #[test]
    fn common_formats_stay_untouched() {
        for (format, mime) in [
            (ImageFormat::Jpeg, "image/jpeg"),
            (ImageFormat::Png, "image/png"),
        ] {
            let data = encoded([200, 0, 0], format);
            let cover = Cover::new(data.clone()).unwrap();
            assert_eq!((cover.mime, cover.data), (mime, data));
        }
    }

    #[test]
    fn other_formats_become_png() {
        for format in [ImageFormat::Bmp, ImageFormat::WebP, ImageFormat::Gif] {
            let cover = Cover::new(encoded([0, 200, 0], format)).unwrap();
            assert_eq!(cover.mime, "image/png");
            assert_eq!(image::guess_format(&cover.data).unwrap(), ImageFormat::Png);
        }
    }

    #[test]
    fn garbage_is_rejected() {
        assert_eq!(Cover::new(b"kein Bild".to_vec()), None);
        assert_eq!(Cover::new(Vec::new()), None);
    }

    #[test]
    fn preview_keeps_the_aspect_ratio() {
        let (size, pixels) = cover([1, 2, 3]).preview(10).unwrap();
        assert_eq!(size, [10, 5]);
        assert_eq!(pixels[..4], [1, 2, 3, 255]);
    }
}

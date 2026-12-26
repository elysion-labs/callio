//! Turns a picked picture into an avatar.

use std::io::Cursor;

use base64::{Engine, prelude::BASE64_STANDARD};
use callio_client::{MAX_AVATAR, Picture};
use image::{
    ImageError, ImageFormat, ImageReader, RgbaImage, codecs::jpeg::JpegEncoder,
    imageops::FilterType,
};
use nsh_core::element::ImageSrc;

/// Sharp at the largest size the app shows, even on dense screens.
const SIDE: u32 = 256;

/// Cuts out the middle square, scales it down and encodes it as a JPEG.
pub(crate) fn avatar(picked: &[u8]) -> Result<Vec<u8>, ImageError> {
    let picture = ImageReader::new(Cursor::new(picked))
        .with_guessed_format()?
        .decode()?;
    let side = picture.width().min(picture.height());
    let (x, y) = ((picture.width() - side) / 2, (picture.height() - side) / 2);
    let square = picture
        .crop_imm(x, y, side, side)
        .resize_exact(SIDE, SIDE, FilterType::Triangle)
        .to_rgb8();
    let mut encoded = Vec::new();
    for quality in [88, 75, 50] {
        encoded.clear();
        JpegEncoder::new_with_quality(&mut encoded, quality).encode_image(&square)?;
        if encoded.len() <= MAX_AVATAR {
            break;
        }
    }
    Ok(encoded)
}

/// What an image element shows for a JPEG.
pub(crate) fn source(jpeg: &[u8]) -> ImageSrc {
    let data = BASE64_STANDARD.encode(jpeg);
    format!("data:image/jpeg;base64,{data}").into()
}

/// What an image element shows for the icon of a program, as a link that holds it.
pub(crate) fn program_icon(picture: Picture) -> Option<String> {
    let image = RgbaImage::from_raw(picture.side, picture.side, picture.rgba)?;
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).ok()?;
    let data = BASE64_STANDARD.encode(png.get_ref());
    Some(format!("data:image/png;base64,{data}"))
}

#[cfg(test)]
mod tests {
    use image::{DynamicImage, GenericImageView, ImageFormat, Rgb, RgbImage};

    use super::*;

    #[test]
    fn wide_pictures_keep_their_middle() {
        // Red at both ends, blue in the middle.
        let wide = RgbImage::from_fn(900, 300, |x, _| {
            if (300..600).contains(&x) {
                Rgb([0, 0, 255])
            } else {
                Rgb([255, 0, 0])
            }
        });
        let mut png = Cursor::new(Vec::new());
        DynamicImage::from(wide)
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let avatar = avatar(png.get_ref()).unwrap();
        assert!(avatar.len() <= MAX_AVATAR);
        let avatar = image::load_from_memory(&avatar).unwrap();
        assert_eq!(avatar.dimensions(), (SIDE, SIDE));
        for x in [2, SIDE / 2, SIDE - 3] {
            let [red, _, blue, _] = avatar.get_pixel(x, SIDE / 2).0;
            assert!(blue > 200 && red < 60, "{red} {blue} at {x}");
        }
    }

    #[test]
    fn other_files_are_refused() {
        assert!(avatar(b"not a picture").is_err());
    }
}

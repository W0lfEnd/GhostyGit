use gpui::RenderImage;
use image::{DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use resvg::{tiny_skia, usvg};
use rustgit_client::git::Repository;
use std::{io::Cursor, path::Path, sync::Arc};

pub(crate) const MAX_FILE: usize = 8 * 1024 * 1024;
const MAX_PIXELS: u64 = 8_000_000;
pub(crate) const MAX_DISPLAY_SIZE: u32 = 1200;

pub(crate) fn load(repo: &Repository, path: &Path) -> Option<Arc<RenderImage>> {
    let data = repo.read_project_asset(path, MAX_FILE).ok()?;
    let svg = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
    decode(&data, svg, [MAX_DISPLAY_SIZE; 2])
}

pub(crate) fn decode(data: &[u8], svg: bool, bounds: [u32; 2]) -> Option<Arc<RenderImage>> {
    let cancellation = rustgit_client::cancellation::Cancellation::current();
    if cancellation
        .as_ref()
        .is_some_and(|token| token.is_cancelled())
    {
        return None;
    }
    let mut pixels = if svg {
        svg_pixels(data, bounds)?
    } else {
        raster_pixels(data, bounds)?
    };
    for rgba in pixels.as_chunks_mut::<4>().0 {
        rgba.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([Frame::new(pixels)])))
}

fn fit_scale(width: f64, height: f64, [max_width, max_height]: [u32; 2]) -> f64 {
    (f64::from(max_width.clamp(1, MAX_DISPLAY_SIZE)) / width)
        .min(f64::from(max_height.clamp(1, MAX_DISPLAY_SIZE)) / height)
        .min(1.)
}

fn raster_pixels(data: &[u8], bounds: [u32; 2]) -> Option<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format(),
        Some(
            ImageFormat::Png
                | ImageFormat::Jpeg
                | ImageFormat::Gif
                | ImageFormat::WebP
                | ImageFormat::Bmp
                | ImageFormat::Ico
        )
    ) {
        return None;
    }
    let png = reader.format() == Some(ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(48 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return None;
    }
    let scale = fit_scale(width.into(), height.into(), bounds);
    let output =
        [width, height].map(|dimension| (f64::from(dimension) * scale).round().max(1.) as u32);
    if png
        && output != [width, height]
        && let Some(thumbnail) = png_thumbnail(data, [width, height], output)
    {
        return thumbnail;
    }
    let image = DynamicImage::from_decoder(decoder).ok()?;
    if rustgit_client::cancellation::Cancellation::current()
        .is_some_and(|token| token.is_cancelled())
    {
        return None;
    }
    let image = if output != [width, height] {
        image.thumbnail_exact(output[0], output[1])
    } else {
        image
    };
    Some(image.into_rgba8())
}

// None selects the general decoder. Some(None) means the streamed read stopped.
fn png_thumbnail(
    data: &[u8],
    [width, height]: [u32; 2],
    [out_width, out_height]: [u32; 2],
) -> Option<Option<RgbaImage>> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(data),
        png::Limits {
            bytes: 48 * 1024 * 1024,
        },
    );
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    if reader.info().interlaced || reader.info().animation_control.is_some() {
        return None;
    }
    let channels = match reader.output_color_type() {
        (png::ColorType::Grayscale, png::BitDepth::Eight) => 1,
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => 2,
        (png::ColorType::Rgb, png::BitDepth::Eight) => 3,
        (png::ColorType::Rgba, png::BitDepth::Eight) => 4,
        _ => return None,
    };
    let cancellation = rustgit_client::cancellation::Cancellation::current();
    let mut thumbnail = RgbaImage::new(out_width, out_height);
    let mut sum = vec![[0u32; 4]; out_width as usize];
    let x_end: Vec<_> = (0..=out_width)
        .map(|x| (x * width).div_ceil(out_width) as usize)
        .collect();
    for (y, pixels) in thumbnail.rows_mut().enumerate() {
        let top = (y as u32 * height).div_ceil(out_height);
        let bottom = ((y as u32 + 1) * height).div_ceil(out_height);
        sum.fill([0; 4]);
        for _ in top..bottom {
            if cancellation
                .as_ref()
                .is_some_and(|token| token.is_cancelled())
            {
                return Some(None);
            }
            let Ok(Some(row)) = reader.next_row() else {
                return Some(None);
            };
            let source = row.data();
            if source.len() != width as usize * channels {
                return Some(None);
            }
            for (total, x) in sum.iter_mut().zip(x_end.windows(2)) {
                for pixel in source[x[0] * channels..x[1] * channels].chunks_exact(channels) {
                    total[0] += u32::from(pixel[0]);
                    total[1] += u32::from(if channels < 3 { pixel[0] } else { pixel[1] });
                    total[2] += u32::from(if channels < 3 { pixel[0] } else { pixel[2] });
                    total[3] += u32::from(match channels {
                        2 => pixel[1],
                        4 => pixel[3],
                        _ => 255,
                    });
                }
            }
        }
        for ((pixel, sum), x) in pixels.zip(&sum).zip(x_end.windows(2)) {
            let count = (x[1] - x[0]) as u32 * (bottom - top);
            *pixel = image::Rgba(sum.map(|channel| ((channel + count / 2) / count) as u8));
        }
    }
    Some(reader.finish().is_ok().then_some(thumbnail))
}

fn svg_pixels(data: &[u8], bounds: [u32; 2]) -> Option<RgbaImage> {
    // Use only pixels in this image. Opening a document must not resolve SVG references.
    if data.len() > 1024 * 1024 || data.starts_with(&[0x1f, 0x8b]) {
        return None;
    }
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..Default::default()
    };
    let tree = usvg::Tree::from_data(data, &options).ok()?;
    let size = tree.size();
    let scale = fit_scale(size.width().into(), size.height().into(), bounds) as f32;
    let width = (size.width() * scale).ceil().max(1.) as u32;
    let height = (size.height() * scale).ceil().max(1.) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    // tiny-skia returns premultiplied RGBA. GPUI expects straight BGRA.
    let mut data = pixmap.take();
    for px in data.as_chunks_mut::<4>().0 {
        let alpha = u32::from(px[3]);
        if alpha > 0 && alpha < 255 {
            for component in &mut px[..3] {
                *component = ((u32::from(*component) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    RgbaImage::from_raw(width, height, data)
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn large_png_preview_scales_color_and_alpha_from_scanlines() {
        let mut data = Vec::new();
        let mut encoder = png::Encoder::new(&mut data, 1600, 800);
        encoder.set_color(png::ColorType::Rgba);
        let mut pixels = vec![0; 1600 * 800 * 4];
        for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let fill = if i % 1600 < 800 {
                [20, 40, 60, 80]
            } else {
                [90, 120, 150, 180]
            };
            pixel.copy_from_slice(&fill);
        }
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
        let preview = decode(&data, false, [840, 327]).unwrap();
        assert_eq!(preview.size(0).width.0, 654);
        assert_eq!(preview.size(0).height.0, 327);
        let preview = preview.as_bytes(0).unwrap();
        assert_eq!(&preview[..4], &[60, 40, 20, 80]);
        assert_eq!(&preview[preview.len() - 4..], &[150, 120, 90, 180]);
    }

    #[test]
    fn svg_preview_scales_dimensions_and_keeps_native_color_order() {
        let data = br##"<svg xmlns="http://www.w3.org/2000/svg" width="2400" height="1200"><rect width="2400" height="1200" fill="#ed8420"/></svg>"##;
        let preview = decode(data, true, [1200; 2]).unwrap();
        assert_eq!(preview.size(0).width.0, 1200);
        assert_eq!(preview.size(0).height.0, 600);
        assert_eq!(&preview.as_bytes(0).unwrap()[..4], &[0x20, 0x84, 0xed, 255]);
        assert!(decode(b"Not an image", false, [1200; 2]).is_none());
    }

    #[test]
    fn scaled_indexed_png_preserves_palette_and_transparency() {
        let mut data = Vec::new();
        let mut encoder = png::Encoder::new(&mut data, 4, 2);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_palette(vec![10, 20, 30, 40, 50, 60]);
        encoder.set_trns(vec![255, 17]);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[0, 0, 1, 1, 0, 0, 1, 1])
            .unwrap();
        let preview = decode(&data, false, [2, 1]).unwrap();
        assert_eq!(
            preview.as_bytes(0).unwrap(),
            &[30, 20, 10, 255, 60, 50, 40, 17]
        );
    }
}

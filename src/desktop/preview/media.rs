//! Decode only the bounded in-memory snapshot. No file names go to a codec or shell extension.
use super::{Content, Picture};
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
    ExifOrientationMode,
};
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize};
use windows::core::Result;

const EDGE: u32 = 1600;
const MAX_PIXELS: u64 = 32_000_000;

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn scaled(width: u32, height: u32) -> (u32, u32) {
    let scale = (EDGE as f64 / width.max(height) as f64).min(1.0);
    let resize = |n| ((n as f64 * scale).round() as u32).max(1);
    (resize(width), resize(height))
}

pub(super) fn decode(bytes: &[u8], pdf_page: Option<u32>) -> Result<Content> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::new()?;
    writer.WriteBytes(bytes)?;
    let written = stream.WriteAsync(&writer.DetachBuffer()?)?.join()?;
    if written as usize != bytes.len() {
        return Ok(Content::notice(
            "The preview could not read the entire file.",
        ));
    }
    stream.Seek(0)?;
    match pdf_page {
        None => decode_image(&stream, None),
        Some(index) => {
            let doc = PdfDocument::LoadFromStreamAsync(&stream)?.join()?;
            let count = doc.PageCount()?;
            if index >= count {
                return Ok(Content::notice("This PDF page is unavailable."));
            }
            let page = doc.GetPage(index)?;
            let size = page.Size()?;
            let ratio = EDGE as f32 / size.Width.max(size.Height);
            if !ratio.is_finite() || ratio <= 0.0 || !(size.Width > 0.0 && size.Height > 0.0) {
                return Ok(Content::notice("Invalid PDF page size."));
            }
            let opts = PdfPageRenderOptions::new()?;
            let dimension = |n: f32| ((n * ratio).round() as u32).clamp(1, EDGE);
            opts.SetDestinationWidth(dimension(size.Width))?;
            opts.SetDestinationHeight(dimension(size.Height))?;
            let page_stream = InMemoryRandomAccessStream::new()?;
            page.RenderWithOptionsToStreamAsync(&page_stream, &opts)?
                .join()?;
            page.Close()?;
            page_stream.Seek(0)?;
            decode_image(&page_stream, Some((index, count)))
        }
    }
}

fn decode_image(stream: &InMemoryRandomAccessStream, page: Option<(u32, u32)>) -> Result<Content> {
    let decoder = BitmapDecoder::CreateAsync(stream)?.join()?;
    let original = (decoder.PixelWidth()?, decoder.PixelHeight()?);
    if !(1..=MAX_PIXELS).contains(&(original.0 as u64 * original.1 as u64)) {
        return Ok(Content::notice(
            "Image exceeds the 32 megapixel preview limit.",
        ));
    }
    let oriented = (
        decoder.OrientedPixelWidth()?,
        decoder.OrientedPixelHeight()?,
    );
    // BitmapTransform scales in source coordinates, before EXIF rotation.
    let transform = BitmapTransform::new()?;
    let (w, h) = scaled(original.0, original.1);
    transform.SetScaledWidth(w)?;
    transform.SetScaledHeight(h)?;
    let provider = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Straight,
            &transform,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )?
        .join()?;
    let pixels = provider.DetachPixelData()?;
    let (width, height) = scaled(oriented.0, oriented.1);
    if pixels.len() != (width * height * 4) as usize {
        return Ok(Content::notice("Unsupported pixel format."));
    }
    // GDI's BI_RGB ignores alpha. Composite transparent pixels over a neutral surface.
    let mut bgra = pixels.to_vec();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        let alpha = pixel[3] as u16;
        if alpha != 255 {
            for c in &mut pixel[..3] {
                *c = ((*c as u16 * alpha + 245 * (255 - alpha)) / 255) as u8;
            }
        }
    }
    Ok(Content::Picture(Picture {
        width,
        height,
        bgra,
        oriented,
        page,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsample_never_stretches_thumbnails_or_loses_a_dimension() {
        assert_eq!(scaled(4000, 3000), (1600, 1200));
        assert_eq!(scaled(10, 8), (10, 8));
        assert_eq!(scaled(1, 100_000), (1, 1600));
    }

    #[test]
    fn native_decoder_renders_a_red_pixel_and_rejects_bad_data() {
        let bmp = [
            66, 77, 58, 0, 0, 0, 0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1,
            0, 24, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            255, 0,
        ];
        let Content::Picture(bitmap) = decode(&bmp, None).unwrap() else {
            panic!("no thumbnail")
        };
        assert_eq!(bitmap.oriented, (1, 1));
        assert_eq!(&bitmap.bgra[..3], &[0, 0, 255]);
        assert!(decode(b"Not an image", None).is_err());
    }

    #[test]
    fn pdf_preview_renders_the_requested_page() {
        use std::fmt::Write;
        let mut pdf = String::from("%PDF-1.4\n");
        let mut entries = String::from("0000000000 65535 f \n");
        for (i, obj) in [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Count 2 /Kids [3 0 R 4 0 R] >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /Resources << >> >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 300] /Resources << >> >>",
        ]
        .iter()
        .enumerate()
        {
            writeln!(entries, "{:010} 00000 n ", pdf.len()).unwrap();
            writeln!(pdf, "{} 0 obj\n{obj}\nendobj", i + 1).unwrap();
        }
        let xref = pdf.len();
        writeln!(
            pdf,
            "xref\n0 5\n{entries}trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
        )
        .unwrap();
        let Content::Picture(page) = decode(pdf.as_bytes(), Some(1)).unwrap() else {
            panic!("no PDF")
        };
        assert_eq!(page.page, Some((1, 2)));
        assert!(page.width > page.height);
    }
}

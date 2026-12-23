//! Group icons and avatars downloaded from the server.

use std::io::Cursor;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Limits, RgbaImage};
use md5::{Digest, Md5};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Pic {
    Icon(u32),
    /// Hash of the avatar's content given by the server.
    Avatar(String),
}

impl Pic {
    fn max_bytes(&self) -> u64 {
        match self {
            Pic::Icon(_) => 512 * 1024,
            Pic::Avatar(_) => 4 * 1024 * 1024,
        }
    }
}

/// Numbers below 1000 are icons built into the client; the server does not have them.
pub fn builtin(icon: u32) -> bool {
    icon < 1000
}

/// Strangers upload these pictures, so the unpacked size is limited too.
fn open(bytes: &[u8]) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}

/// Shrinks a picture to its display size; the result is in BGRA order.
pub fn decode(pic: &Pic, bytes: &[u8]) -> Result<RgbaImage> {
    let img = open(bytes)?;
    let mut out = match pic {
        Pic::Icon(_) if img.width() > 32 || img.height() > 32 => img.thumbnail(32, 32),
        Pic::Icon(_) => img,
        Pic::Avatar(_) => img.resize_to_fill(144, 144, FilterType::Triangle),
    }
    .into_rgba8();
    for p in out.pixels_mut() {
        p.0.swap(0, 2);
    }
    Ok(out)
}

pub async fn download(pic: Pic, size: u64, mut stream: TcpStream) -> Result<RgbaImage> {
    if size == 0 || size > pic.max_bytes() {
        bail!("invalid file size: {size}");
    }
    let mut bytes = vec![0; size as usize];
    tokio::time::timeout(Duration::from_secs(20), stream.read_exact(&mut bytes)).await??;
    tokio::task::spawn_blocking(move || decode(&pic, &bytes)).await?
}

pub async fn upload(bytes: &[u8], mut stream: TcpStream) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), async {
        stream.write_all(bytes).await?;
        stream.flush().await?;
        // The server closes the connection once it has the whole file.
        let _ = stream.read(&mut [0; 16]).await;
        Ok(())
    })
    .await?
}

/// Prepares the user's own avatar: small and without photo metadata.
pub fn prepare_avatar(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut img = open(bytes).context(tr!("The picture cannot be read"))?;
    if img.width() > 256 || img.height() > 256 {
        img = img.resize(256, 256, FilterType::Lanczos3);
    }
    let mut out = Vec::new();
    DynamicImage::from(img.to_rgba8()).write_to(&mut Cursor::new(&mut out), ImageFormat::Png)?;
    // The server's default limit is 200 kB.
    if out.len() > 150_000 {
        out.clear();
        img.to_rgb8().write_with_encoder(JpegEncoder::new_with_quality(&mut out, 85))?;
    }
    Ok(out)
}

pub fn hash(bytes: &[u8]) -> String {
    Md5::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x * 7) as u8, (y * 5) as u8, 9, 255]));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn pictures_shrink_and_swap_channels() {
        let a = decode(&Pic::Avatar("x".into()), &png(400, 200)).unwrap();
        assert_eq!(a.dimensions(), (144, 144));
        let i = decode(&Pic::Icon(5000), &png(16, 16)).unwrap();
        assert_eq!((i.dimensions(), i.get_pixel(1, 0).0), ((16, 16), [9, 0, 7, 255]));
        assert!(decode(&Pic::Icon(5000), b"to nie obrazek").is_err());
    }

    #[test]
    fn huge_pictures_are_refused() {
        assert!(open(&png(9000, 1)).is_err());
    }

    #[test]
    fn own_avatar_fits_the_server_limit() {
        // Noise compresses worst.
        let mut n = 1u32;
        let noisy = RgbaImage::from_fn(900, 900, |_, _| {
            n = n.wrapping_mul(1664525).wrapping_add(1013904223);
            image::Rgba([(n >> 24) as u8, (n >> 16) as u8, (n >> 8) as u8, 255])
        });
        let mut file = Vec::new();
        noisy.write_to(&mut Cursor::new(&mut file), ImageFormat::Png).unwrap();
        let out = prepare_avatar(&file).unwrap();
        assert!(out.len() < 200_000, "{}", out.len());
        assert_eq!(open(&out).unwrap().width(), 256);
    }

    #[test]
    fn md5() {
        assert_eq!(hash(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[tokio::test]
    async fn file_travels_over_a_socket() {
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let to = server.local_addr().unwrap();
        let data = png(40, 40);
        let sent = data.clone();
        let send = tokio::spawn(async move {
            upload(&sent, TcpStream::connect(to).await.unwrap()).await.unwrap();
        });
        let (stream, _) = server.accept().await.unwrap();
        let got = download(Pic::Avatar("x".into()), data.len() as u64, stream).await.unwrap();
        assert_eq!(got.dimensions(), (144, 144));
        send.await.unwrap();
    }
}

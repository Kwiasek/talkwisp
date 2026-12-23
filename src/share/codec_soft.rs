//! Reading H.264 without help from the system or the graphics card.

use anyhow::Result;
use openh264::decoder::Decoder as Open;
use openh264::formats::YUVSource;

use super::picture::to_bgra;
use super::Picture;

pub struct Decoder(Open);

impl Decoder {
    pub fn new() -> Result<Self> {
        Ok(Self(Open::new()?))
    }

    /// Takes one compressed picture; the first one has to be full.
    pub fn decode(&mut self, data: &[u8]) -> Result<Option<Picture>> {
        let Some(yuv) = self.0.decode(data)? else { return Ok(None) };
        let ((w, h), (sy, su, sv)) = (yuv.dimensions(), yuv.strides());
        // Our own conversion, so colours are the same on every system.
        let mut nv12 = Vec::with_capacity(w * h * 3 / 2);
        yuv.y().chunks(sy).take(h).for_each(|line| nv12.extend_from_slice(&line[..w]));
        for (u, v) in yuv.u().chunks(su).zip(yuv.v().chunks(sv)).take(h / 2) {
            nv12.extend(u[..w / 2].iter().zip(&v[..w / 2]).flat_map(|(u, v)| [*u, *v]));
        }
        Ok(Some(Picture { width: w as u32, height: h as u32, data: to_bgra(&nv12, w, h, w, h) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::share::picture::to_nv12;
    use openh264::encoder::Encoder;
    use openh264::formats::YUVBuffer;

    #[test]
    fn pictures_keep_their_size_and_colours() {
        let (w, h) = (640usize, 360usize);
        let bgra: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [(x * 255 / w) as u8, 60, (y * 255 / h) as u8, 255])).collect();
        let mut nv12 = Vec::new();
        to_nv12(&bgra, w, h, &mut nv12);
        let (luma, chroma) = nv12.split_at(w * h);
        let planes = luma.iter().chain(chroma.iter().step_by(2)).chain(chroma.iter().skip(1).step_by(2)).copied().collect();
        let (mut enc, mut dec) = (Encoder::new().unwrap(), Decoder::new().unwrap());
        let source = YUVBuffer::from_vec(planes, w, h);
        let last = (0..5).filter_map(|_| dec.decode(&enc.encode(&source).unwrap().to_vec()).unwrap()).last().expect("a picture");
        assert_eq!((last.width, last.height), (w as u32, h as u32));
        let wrong = last.data.chunks_exact(4).zip(bgra.chunks_exact(4)).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 24)).count();
        assert!(wrong < w * h / 50, "{wrong} wrong pixels");
        assert!(dec.decode(&[0, 0, 0, 1, 0x65, 9, 9, 9]).is_err() || dec.decode(&[1, 2, 3]).is_ok_and(|p| p.is_none()), "damaged data is not the end");
    }
}

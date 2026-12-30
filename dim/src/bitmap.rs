//! A bitmap item of the library as RGBA, the colour as the item stores it (the scene's blend factors say what it means). Layout: read from the bytes.
use crate::assetlib::Res;

pub struct Image {
    pub w: usize,
    pub h: usize,
    /// r, g, b, a in 0..1; a bitmap's colour as stored, a render target's as the blending left it
    pub px: Vec<[f32; 4]>,
}

impl Image {
    pub fn new(w: usize, h: usize) -> Image {
        Image {
            w,
            h,
            px: vec![[0.0; 4]; w * h],
        }
    }
}

fn u32at(d: &[u8], o: usize) -> Res<usize> {
    d.get(o..o + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        .ok_or("a bitmap is cut short".to_string())
}

/// the run-length form of the start-up pictures: TGA's, one byte a pixel, the stream's bytes reversed in 32-bit words
fn rle8(px: &[u8], n: usize) -> Res<Vec<u8>> {
    let bits = u32at(px, 4)?;
    let nb = bits.div_ceil(8);
    let body = px
        .get(8..8 + nb.div_ceil(4) * 4)
        .ok_or("run-length data is cut short")?;
    let s: Vec<u8> = body
        .chunks(4)
        .flat_map(|c| c.iter().rev().copied().collect::<Vec<_>>())
        .collect();
    let (mut out, mut i) = (Vec::with_capacity(n), 0);
    while out.len() < n && i < nb {
        let b = s[i] as usize;
        i += 1;
        if b & 0x80 != 0 {
            let v = *s.get(i).ok_or("run-length data ends in a run")?;
            out.extend(std::iter::repeat_n(v, (b & 0x7f) + 1));
            i += 1;
        } else {
            out.extend(
                s.get(i..i + b + 1)
                    .ok_or("run-length data ends in plain bytes")?,
            );
            i += b + 1;
        }
    }
    if out.len() != n {
        return Err(format!("run-length data gives {} of {n} pixels", out.len()));
    }
    Ok(out)
}

pub fn decode(item: &[u8]) -> Res<Image> {
    let (w, h, fmt, flag, nbytes) = (
        u32at(item, 16)?,
        u32at(item, 20)?,
        u32at(item, 24)?,
        u32at(item, 40)?,
        u32at(item, 44)?,
    );
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return Err(format!("a bitmap of {w}x{h}"));
    }
    let px = item.get(48..48 + nbytes).ok_or("a bitmap is cut short")?;
    let mut im = Image::new(w, h);
    let c = |b: u8| b as f32 / 255.0;
    match fmt {
        1 if px.len() == w * h * 4 => {
            for (p, s) in im.px.iter_mut().zip(px.chunks(4)) {
                *p = [c(s[0]), c(s[1]), c(s[2]), c(s[3])];
            }
        }
        0 if px.len() == w * h * 3 => {
            for (p, s) in im.px.iter_mut().zip(px.chunks(3)) {
                *p = [c(s[0]), c(s[1]), c(s[2]), 1.0];
            }
        }
        0x010e_0008 => {
            // whether the byte is coverage or brightness is not known: taken as white with this coverage
            for (p, s) in im.px.iter_mut().zip(rle8(px, w * h)?) {
                *p = [c(s); 4];
            }
        }
        _ => {
            return Err(format!(
                "bitmap format {fmt:#x} with {} bytes for {w}x{h}",
                px.len()
            ))
        }
    }
    if flag == 1 {
        // stored bottom to top
        let rows: Vec<Vec<[f32; 4]>> = im.px.chunks(w).rev().map(|r| r.to_vec()).collect();
        im.px = rows.concat();
    }
    Ok(im)
}

pub fn write_png(path: &std::path::Path, im: &Image) -> Res<()> {
    let f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), im.w as u32, im.h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut out = Vec::with_capacity(im.w * im.h * 4);
    for p in &im.px {
        for v in p.iter().take(4) {
            out.push((v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        }
    }
    let mut w = enc.write_header().map_err(|e| e.to_string())?;
    w.write_image_data(&out).map_err(|e| e.to_string())
}

/// A binary PPM (P6, 8 bits), as the emulator writes the unit's picture for the driver display.
pub fn read_ppm(path: &std::path::Path) -> Res<Image> {
    let d = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut at = 0;
    let mut word = || -> Option<String> {
        while d.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        let from = at;
        while !d.get(at)?.is_ascii_whitespace() {
            at += 1;
        }
        Some(String::from_utf8_lossy(&d[from..at]).into_owned())
    };
    let head = (
        word(),
        word().and_then(|v| v.parse::<usize>().ok()),
        word().and_then(|v| v.parse::<usize>().ok()),
        word(),
    );
    let (Some(kind), Some(w), Some(h), Some(max)) = head else {
        return Err("not a PPM picture".into());
    };
    let body = d.get(at + 1..).unwrap_or(&[]);
    if kind != "P6"
        || max != "255"
        || w == 0
        || h == 0
        || w > 4096
        || h > 4096
        || body.len() < w * h * 3
    {
        return Err("not a PPM picture of 8 bits a colour".into());
    }
    let mut im = Image::new(w, h);
    for (p, c) in im.px.iter_mut().zip(body.chunks_exact(3)) {
        *p = [
            f32::from(c[0]) / 255.0,
            f32::from(c[1]) / 255.0,
            f32::from(c[2]) / 255.0,
            1.0,
        ];
    }
    Ok(im)
}

/// A PNG picture of 8 bits a channel (what the unit sends for covers, arrows and icons).
pub fn read_png(path: &std::path::Path) -> Res<Image> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut dec = png::Decoder::new(std::io::BufReader::new(f));
    dec.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return Err("a picture of no use".into());
    }
    let n = info.color_type.samples();
    let mut im = Image::new(w, h);
    for (p, c) in im.px.iter_mut().zip(buf.chunks_exact(n)) {
        let v = |i: usize| f32::from(c[i]) / 255.0;
        *p = match n {
            1 => [v(0), v(0), v(0), 1.0],
            2 => [v(0), v(0), v(0), v(1)],
            3 => [v(0), v(1), v(2), 1.0],
            _ => [v(0), v(1), v(2), v(3)],
        };
    }
    Ok(im)
}

//! 截图切分。
//!
//! CDP 截图拿到的 PNG 在这里切分：
//!
//! - `viewport`：CDP 直接按视口截图，这里只保留第一屏；
//! - `full`：CDP 用 `captureBeyondViewport` 拿整页，这里原样输出；
//! - `scroll`：整页图按 `height` 逐屏切，最多 `max_screens` 张。
//!
//! 布局宽度由 CDP 的 `Emulation.setDeviceMetricsOverride` 设置成请求的
//! `width`，因此和最终输出宽度一致。

use std::io::Cursor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Viewport,
    Full,
    Scroll,
}

impl Mode {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "" | "viewport" => Ok(Self::Viewport),
            "full" => Ok(Self::Full),
            "scroll" => Ok(Self::Scroll),
            other => Err(format!(
                "截图 mode 只能是 viewport / full / scroll，当前 {other:?}"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewport => "viewport",
            Self::Full => "full",
            Self::Scroll => "scroll",
        }
    }

    /// full / scroll 需要整页 PNG；viewport 只截视口。
    pub fn needs_full_page(self) -> bool {
        !matches!(self, Self::Viewport)
    }
}

pub struct Slice {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub top: u32,
}

/// 解码后的像素上限，避免异常长页把插件进程内存吃满（约 128 MiB RGBA）。
const MAX_PIXELS: u64 = 32 * 1024 * 1024;

fn rgba_from_png(bytes: &[u8]) -> Result<(Vec<u8>, u32, u32), String> {
    let decoder = png::Decoder::new(Cursor::new(bytes));
    let mut reader = decoder
        .read_info()
        .map_err(|error| format!("解析截图 PNG: {error}"))?;
    {
        let info = reader.info();
        let pixels = u64::from(info.width) * u64::from(info.height);
        if pixels > MAX_PIXELS {
            return Err(format!("整页截图过大: {}x{}", info.width, info.height));
        }
    }
    let mut buffer = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| format!("读取截图 PNG: {error}"))?;
    if info.bit_depth != png::BitDepth::Eight {
        return Err(format!("截图 PNG 位深不是 8: {:?}", info.bit_depth));
    }
    let width = info.width as usize;
    let height = info.height as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => {
            if buffer.len() < width * height * 4 {
                return Err("截图 PNG 数据不完整".to_string());
            }
            buffer
        }
        png::ColorType::Rgb => {
            let mut rgba = Vec::with_capacity(width * height * 4);
            for pixel in buffer.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 0xff]);
            }
            rgba
        }
        png::ColorType::Grayscale => {
            let mut rgba = Vec::with_capacity(width * height * 4);
            for value in buffer.iter().take(width * height) {
                rgba.extend_from_slice(&[*value, *value, *value, 0xff]);
            }
            rgba
        }
        png::ColorType::GrayscaleAlpha => {
            let mut rgba = Vec::with_capacity(width * height * 4);
            for pixel in buffer.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
            rgba
        }
        other => return Err(format!("截图 PNG 颜色类型不支持: {other:?}")),
    };
    Ok((rgba, info.width, info.height))
}

fn crop(
    rgba: &[u8],
    full_width: u32,
    full_height: u32,
    width: u32,
    top: u32,
    height: u32,
) -> Vec<u8> {
    let stride = full_width as usize * 4;
    let row_bytes = width as usize * 4;
    let mut out = Vec::with_capacity(row_bytes * height as usize);
    for row in top..top + height {
        let start = row as usize * stride;
        out.extend_from_slice(&rgba[start..start + row_bytes]);
    }
    debug_assert!(out.len() == row_bytes * height as usize);
    debug_assert!(top + height <= full_height);
    out
}

fn encode(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|error| format!("写截图 PNG 头: {error}"))?;
        writer
            .write_image_data(rgba)
            .map_err(|error| format!("写截图 PNG 数据: {error}"))?;
    }
    Ok(out)
}

/// 把整页 PNG 切成若干张。`width` 只做裁剪，`height` 是单屏高度；
/// `max_screens` 只在 `scroll` 模式使用。
pub fn slice_png(
    full: &[u8],
    mode: Mode,
    width: u32,
    height: u32,
    max_screens: u32,
) -> Result<Vec<Slice>, String> {
    let (rgba, full_width, full_height) = rgba_from_png(full)?;
    let width = width.min(full_width).max(1);
    let height = height.min(full_height).max(1);
    let (count, slice_height) = match mode {
        Mode::Full => (1, full_height),
        Mode::Viewport => (1, height.min(full_height)),
        Mode::Scroll => {
            let screens = full_height.div_ceil(height).max(1);
            (screens.min(max_screens.max(1)), height)
        }
    };
    let mut slices = Vec::with_capacity(count as usize);
    for index in 0..count {
        let top = index * slice_height;
        if top >= full_height {
            break;
        }
        let actual_height = slice_height.min(full_height - top);
        let pixels = crop(&rgba, full_width, full_height, width, top, actual_height);
        slices.push(Slice {
            bytes: encode(width, actual_height, &pixels)?,
            width,
            height: actual_height,
            top,
        });
    }
    Ok(slices)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png(width: u32, height: u32) -> Vec<u8> {
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                pixels.extend_from_slice(&[(x * 20) as u8, (y * 20) as u8, 0x40, 0xff]);
            }
        }
        encode(width, height, &pixels).expect("encode")
    }

    fn dimensions(bytes: &[u8]) -> (u32, u32) {
        let decoder = png::Decoder::new(Cursor::new(bytes));
        let reader = decoder.read_info().expect("read");
        let info = reader.info();
        (info.width, info.height)
    }

    #[test]
    fn viewport_keeps_only_the_first_screen() {
        let full = sample_png(10, 30);
        let slices = slice_png(&full, Mode::Viewport, 8, 10, 3).expect("slice");
        assert_eq!(slices.len(), 1);
        assert_eq!(dimensions(&slices[0].bytes), (8, 10));
        assert_eq!(slices[0].top, 0);
    }

    #[test]
    fn full_keeps_the_whole_page() {
        let full = sample_png(10, 30);
        let slices = slice_png(&full, Mode::Full, 10, 10, 3).expect("slice");
        assert_eq!(slices.len(), 1);
        assert_eq!(dimensions(&slices[0].bytes), (10, 30));
    }

    #[test]
    fn scroll_caps_at_max_screens_and_the_last_slice_may_be_short() {
        let full = sample_png(10, 25);
        let slices = slice_png(&full, Mode::Scroll, 10, 10, 2).expect("slice");
        assert_eq!(slices.len(), 2);
        assert_eq!(dimensions(&slices[0].bytes), (10, 10));
        assert_eq!(dimensions(&slices[1].bytes), (10, 10));
        assert_eq!(slices[1].top, 10);

        let slices = slice_png(&full, Mode::Scroll, 10, 10, 10).expect("slice");
        assert_eq!(slices.len(), 3);
        assert_eq!(dimensions(&slices[2].bytes), (10, 5));
        assert_eq!(slices[2].top, 20);
    }

    #[test]
    fn invalid_mode_is_rejected() {
        assert!(Mode::parse("pages").is_err());
        assert_eq!(Mode::parse("scroll").unwrap(), Mode::Scroll);
    }
}

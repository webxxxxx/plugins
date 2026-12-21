//! 字形度量：给一段文字算宽度（pt），供「行内重排」断行用。
//!
//! `metrics_for` 按优先级找一个字体的度量来源：
//! 1. 字体字典自带 `/Widths`（配 `/FirstChar`）——简单字体够用；
//! 2. 嵌入的字体程序（`/FontDescriptor` → `/FontFile2` | `/FontFile3`）——ttf-parser 读 cmap + advance；
//! 3. `/BaseFont` 是标准 14 —— 内置 AFM 宽度表（ASCII 32..126）；
//! 4. 都没有 → `None`（调用方报错；票 06 会把它改成「降级只改内容 + warnings」）。

use lopdf::Object;

/// 表里查不到某个码位时的兜底宽度（1/1000 em）。
const FALLBACK_WIDTH: f64 = 500.0;

pub(crate) struct Metrics {
    source: Source,
}

enum Source {
    /// 字体自带字宽表：码位 `first..first + widths.len()`；值单位 1/1000 em。
    Table { first: u32, widths: Vec<f64> },
    /// 嵌入字体程序（sfnt 字节）；度量由 ttf-parser 现算。
    Embedded(Vec<u8>),
    /// 标准 14 的内置宽度表。
    Standard14(Std14),
}

impl Metrics {
    /// 一个字符的 advance（1/1000 em）；查不到 → None（调用方兜底 500）。
    fn advance(&self, ch: char) -> Option<f64> {
        match &self.source {
            Source::Table { first, widths } => {
                let idx = (ch as u32).checked_sub(*first)? as usize;
                widths.get(idx).copied()
            }
            Source::Standard14(std14) => std14.advance(ch),
            // 嵌入字体要走 ttf-parser，见 `width`。
            Source::Embedded(_) => None,
        }
    }

    /// 一段文字的宽度（pt）= Σ advance / 1000 × 字号。
    pub(crate) fn width(&self, text: &str, font_size: f64) -> f64 {
        if let Source::Embedded(data) = &self.source {
            let units = match ttf_parser::Face::parse(data, 0) {
                Ok(face) => {
                    let upem = face.units_per_em() as f64;
                    text.chars()
                        .map(|ch| {
                            face.glyph_index(ch)
                                .and_then(|gid| face.glyph_hor_advance(gid))
                                .map(|adv| adv as f64 * 1000.0 / upem)
                                .unwrap_or(FALLBACK_WIDTH)
                        })
                        .sum()
                }
                // 解析不了就按兜底宽度平摊，不静默当作 0。
                Err(_) => text.chars().count() as f64 * FALLBACK_WIDTH,
            };
            return units * font_size / 1000.0;
        }
        let units: f64 = text
            .chars()
            .map(|ch| self.advance(ch).unwrap_or(FALLBACK_WIDTH))
            .sum();
        units * font_size / 1000.0
    }
}

/// 取页面上名为 `font_name` 的字体的度量；四级来源都取不到 → None。
pub(crate) fn metrics_for(
    doc: &lopdf::Document,
    page_id: lopdf::ObjectId,
    font_name: &[u8],
) -> Option<Metrics> {
    let fonts = doc.get_page_fonts(page_id).ok()?;
    let font = fonts.get(font_name)?;
    if let Some(source) = from_widths(doc, font) {
        return Some(Metrics { source });
    }
    if let Some(source) = from_embedded(doc, font) {
        return Some(Metrics { source });
    }
    let base = font.get(b"BaseFont").ok()?.as_name().ok()?;
    let base = String::from_utf8_lossy(base).to_string();
    Std14::from_basefont(&base).map(|std14| Metrics { source: Source::Standard14(std14) })
}

/// 第 1 级：字体字典的 `/Widths`（配 `/FirstChar`）。
fn from_widths(doc: &lopdf::Document, font: &lopdf::Dictionary) -> Option<Source> {
    let widths_obj = font.get(b"Widths").ok()?;
    let widths_arr = match widths_obj {
        Object::Array(items) => items,
        Object::Reference(id) => doc.get_object(*id).ok()?.as_array().ok()?,
        _ => return None,
    };
    let mut widths = Vec::with_capacity(widths_arr.len());
    for item in widths_arr {
        let w = item.as_float_f64().ok()?;
        widths.push(w);
    }
    if widths.is_empty() {
        return None;
    }
    let first = font
        .get(b"FirstChar")
        .ok()
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0)
        .max(0) as u32;
    Some(Source::Table { first, widths })
}

/// 第 2 级：嵌入字体程序（`/FontFile2` | `/FontFile3`，ttf-parser 解析得动才算）。
fn from_embedded(doc: &lopdf::Document, font: &lopdf::Dictionary) -> Option<Source> {
    let descriptor = crate::resolve_dict(doc, font.get(b"FontDescriptor").ok()?)?;
    for key in [b"FontFile2".as_slice(), b"FontFile3".as_slice()] {
        let Ok(obj) = descriptor.get(key) else { continue };
        let stream_obj = match obj {
            Object::Reference(id) => match doc.get_object(*id) {
                Ok(o) => o,
                Err(_) => continue,
            },
            other => other,
        };
        let Ok(stream) = stream_obj.as_stream() else { continue };
        let Ok(bytes) = stream.get_plain_content() else { continue };
        if !bytes.is_empty() && ttf_parser::Face::parse(&bytes, 0).is_ok() {
            return Some(Source::Embedded(bytes));
        }
    }
    None
}

// ---------- 标准 14 的内置宽度表 ----------

#[derive(Clone, Copy)]
enum Std14 {
    Helvetica,
    HelveticaBold,
    Times,
    TimesBold,
    Courier,
}

impl Std14 {
    /// `/BaseFont` → 标准 14 里的哪一张表（斜体按正体宽度取、Courier 一律 600）。
    fn from_basefont(base: &str) -> Option<Self> {
        // 去掉子集前缀（`AAAAAA+`）。
        let base = base.split_once('+').map(|(_, rest)| rest).unwrap_or(base);
        match base {
            "Helvetica" | "Helvetica-Oblique" => Some(Self::Helvetica),
            "Helvetica-Bold" | "Helvetica-BoldOblique" => Some(Self::HelveticaBold),
            "Times-Roman" | "Times-Italic" => Some(Self::Times),
            "Times-Bold" | "Times-BoldItalic" => Some(Self::TimesBold),
            "Courier" | "Courier-Oblique" | "Courier-Bold" | "Courier-BoldOblique" => {
                Some(Self::Courier)
            }
            _ => None,
        }
    }

    /// 一个字符的宽度（1/1000 em）；ASCII 32..126 之外 → None。
    fn advance(&self, ch: char) -> Option<f64> {
        if matches!(self, Self::Courier) {
            return Some(600.0);
        }
        let idx = (ch as u32).checked_sub(32)? as usize;
        let table: &[u16; 95] = match self {
            Self::Helvetica => &HELVETICA,
            Self::HelveticaBold => &HELVETICA_BOLD,
            Self::Times => &TIMES_ROMAN,
            Self::TimesBold => &TIMES_BOLD,
            Self::Courier => unreachable!("Courier 已提前返回"),
        };
        table.get(idx).map(|w| *w as f64)
    }
}

/// Adobe AFM 的 ASCII 32..126 宽度（1/1000 em）。
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 222, 333, 333, 389, 584, 278, 333, 278, 278, // 32..47
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // 48..57
    278, 278, 584, 584, 584, 556, 1015, // 58..64
    667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667,
    611, 722, 667, 944, 667, 667, 611, // 65..90
    278, 278, 278, 469, 556, 222, // 91..96
    556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500,
    278, 556, 500, 722, 500, 500, 500, // 97..122
    334, 260, 334, 584, // 123..126
];

const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 278, 333, 333, 389, 584, 278, 333, 278, 278, // 32..47
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // 48..57
    333, 333, 584, 584, 584, 611, 975, // 58..64
    722, 722, 722, 722, 667, 611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667,
    611, 722, 667, 944, 667, 667, 611, // 65..90
    333, 278, 333, 584, 556, 278, // 91..96
    556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556, 278, 889, 611, 611, 611, 611, 389, 556,
    333, 611, 556, 778, 556, 556, 500, // 97..122
    389, 280, 389, 584, // 123..126
];

const TIMES_ROMAN: [u16; 95] = [
    250, 333, 408, 500, 500, 833, 778, 333, 333, 333, 500, 564, 250, 333, 250, 278, // 32..47
    500, 500, 500, 500, 500, 500, 500, 500, 500, 500, // 48..57
    278, 278, 564, 564, 564, 444, 921, // 58..64
    722, 667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556,
    611, 722, 722, 944, 722, 722, 611, // 65..90
    333, 278, 333, 469, 500, 333, // 91..96
    444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500, 500, 500, 333, 389,
    278, 500, 500, 722, 500, 500, 444, // 97..122
    480, 200, 480, 541, // 123..126
];

const TIMES_BOLD: [u16; 95] = [
    250, 333, 555, 500, 500, 1000, 833, 333, 333, 333, 500, 570, 250, 333, 250, 278, // 32..47
    500, 500, 500, 500, 500, 500, 500, 500, 500, 500, // 48..57
    333, 333, 570, 570, 570, 500, 930, // 58..64
    722, 667, 722, 722, 667, 611, 778, 778, 389, 500, 778, 667, 944, 722, 778, 611, 778, 722, 556,
    667, 722, 722, 1000, 722, 722, 667, // 65..90
    333, 278, 333, 581, 500, 333, // 91..96
    500, 556, 444, 556, 444, 333, 500, 556, 278, 333, 556, 278, 833, 556, 500, 556, 556, 444, 389,
    333, 556, 500, 722, 500, 500, 444, // 97..122
    394, 220, 394, 520, // 123..126
];

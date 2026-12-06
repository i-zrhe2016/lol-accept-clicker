//! 基于 Windows 内置 OCR（Windows.Media.Ocr）的文字识别。
//!
//! 不依赖外部模型或 DLL，中文识别使用系统的 zh-Hans-CN 语言包。

use crate::{capture, Region};
use anyhow::{anyhow, bail, Result};
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    /// 点击坐标（屏幕坐标，已经过边界裁剪）。
    pub x: i32,
    pub y: i32,
    /// 命中文字在屏幕上的包围盒。
    pub rect: Region,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MatchMode {
    /// 宽松匹配：包含「接受」「接」或 accept。适用于已锁定的按钮区域。
    Loose,
    /// 严格匹配：整行文字必须基本等于「接受」或 accept。用于自动全屏查找，避免误判。
    Strict,
}

pub struct Scan {
    pub hit: Option<Hit>,
    pub lines: Vec<String>,
}

struct RawWord {
    text: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

struct RawLine {
    text: String,
    words: Vec<RawWord>,
}

pub struct Ocr {
    engine: OcrEngine,
}

impl Ocr {
    pub fn new() -> Result<Self> {
        Ok(Self {
            engine: create_engine()?,
        })
    }

    pub fn language_tag(&self) -> String {
        match self.engine.RecognizerLanguage() {
            Ok(language) => match language.LanguageTag() {
                Ok(tag) => tag.to_string(),
                Err(_) => "未知".to_string(),
            },
            Err(_) => "未知".to_string(),
        }
    }

    pub fn scan(
        &self,
        region: Region,
        scale: i32,
        mode: MatchMode,
        _debug: bool,
    ) -> Result<Scan> {
        let shot = capture::grab(&region, scale)?;
        let raw_lines = self.recognize_raw(&shot.pixels, shot.width, shot.height)?;

        let mut recognized = Vec::new();
        let mut best: Option<(Hit, f32)> = None;
        let scale = shot.scale as f32;
        let max_x = region.right().saturating_sub(1);
        let max_y = region.bottom().saturating_sub(1);

        for line in &raw_lines {
            let mut union: Option<(f32, f32, f32, f32)> = None;
            let mut matched_word: Option<(f32, f32, f32, f32)> = None;

            for word in &line.words {
                union = Some(union_rect(union, word.x, word.y, word.w, word.h));
                if mode == MatchMode::Loose
                    && matched_word.is_none()
                    && is_accept(&word.text)
                {
                    matched_word = Some((word.x, word.y, word.w, word.h));
                }
            }

            let matches = match mode {
                MatchMode::Strict => is_accept_strict(&line.text),
                MatchMode::Loose => is_accept(&line.text),
            };
            if !line.text.is_empty() || union.is_some() {
                recognized.push(line.text.clone());
            }

            if !matches {
                continue;
            }

            let target = match mode {
                MatchMode::Strict => union,
                MatchMode::Loose => matched_word.or(union),
            };
            let Some((x, y, w, h)) = target else {
                continue;
            };
            if w < 1.0 || h < 1.0 {
                continue;
            }

            let screen_rect = Region {
                x: region.x + (x / scale).floor() as i32,
                y: region.y + (y / scale).floor() as i32,
                w: (w / scale).ceil() as i32,
                h: (h / scale).ceil() as i32,
            }
            .clamp_to(region);

            // 自动查找时过滤过小的文字，减少聊天/网页文字的误判。
            if mode == MatchMode::Strict && (screen_rect.w < 24 || screen_rect.h < 12) {
                continue;
            }

            let cx = screen_rect.x + screen_rect.w / 2;
            let cy = screen_rect.y + screen_rect.h / 2;
            let hit = Hit {
                x: cx.clamp(region.x, max_x),
                y: cy.clamp(region.y, max_y),
                rect: screen_rect,
            };
            let area = (screen_rect.w * screen_rect.h) as f32;
            if best.as_ref().map(|(_, best_area)| area > *best_area).unwrap_or(true) {
                best = Some((hit, area));
            }
        }

        Ok(Scan {
            hit: best.map(|(hit, _)| hit),
            lines: recognized,
        })
    }

    /// 对内存中的 BGRA 图像执行 OCR（供自检使用）。
    pub fn recognize_texts(&self, pixels: &[u8], width: i32, height: i32) -> Result<Vec<String>> {
        Ok(self
            .recognize_raw(pixels, width, height)?
            .into_iter()
            .map(|line| line.text)
            .collect())
    }

    fn recognize_raw(&self, pixels: &[u8], width: i32, height: i32) -> Result<Vec<RawLine>> {
        let writer = DataWriter::new()?;
        writer.WriteBytes(pixels)?;
        let buffer = writer.DetachBuffer()?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &buffer,
            BitmapPixelFormat::Bgra8,
            width,
            height,
        )?;

        let operation = self.engine.RecognizeAsync(&bitmap)?;
        let result = operation.join()?;
        let lines = result.Lines()?;

        let mut raw_lines = Vec::new();
        for line in &lines {
            let mut words = Vec::new();
            for word in &line.Words()? {
                let rect = word.BoundingRect()?;
                words.push(RawWord {
                    text: word.Text()?.to_string(),
                    x: rect.X,
                    y: rect.Y,
                    w: rect.Width,
                    h: rect.Height,
                });
            }
            raw_lines.push(RawLine {
                text: line.Text()?.to_string(),
                words,
            });
        }
        Ok(raw_lines)
    }
}

impl Region {
    fn clamp_to(self, bounds: Region) -> Region {
        let left = self.x.max(bounds.x);
        let top = self.y.max(bounds.y);
        let right = (self.x + self.w).min(bounds.right());
        let bottom = (self.y + self.h).min(bounds.bottom());
        Region {
            x: left,
            y: top,
            w: (right - left).max(1),
            h: (bottom - top).max(1),
        }
    }
}

fn create_engine() -> Result<OcrEngine> {
    // 优先中文简体，其次任何中文 OCR 语言，最后回退到系统首选语言。
    let chinese = HSTRING::from("zh-Hans-CN");
    if let Ok(language) = Language::CreateLanguage(&chinese) {
        if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&language) {
            return Ok(engine);
        }
    }

    if let Ok(languages) = OcrEngine::AvailableRecognizerLanguages() {
        for language in &languages {
            let Ok(tag) = language.LanguageTag() else {
                continue;
            };
            if tag.to_string().starts_with("zh") {
                if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&language) {
                    return Ok(engine);
                }
            }
        }
        if languages.Size().unwrap_or(0) == 0 {
            bail!("系统没有安装任何 OCR 语言包");
        }
    }

    OcrEngine::TryCreateFromUserProfileLanguages().map_err(|err| {
        anyhow!(
            "初始化 OCR 引擎失败（{err}）。请在 Windows 设置 → 时间和语言 → 语言中安装「中文(简体)」的 OCR 组件"
        )
    })
}

fn is_accept(text: &str) -> bool {
    let compact = compact_text(text);
    compact.contains("接受")
        || compact.contains('接')
        || compact.to_ascii_lowercase().contains("accept")
}

fn is_accept_strict(text: &str) -> bool {
    let compact = compact_text(text);
    compact == "接受"
        || compact.eq_ignore_ascii_case("accept")
        || (compact.starts_with("接受") && compact.chars().count() <= 4)
}

fn compact_text(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn union_rect(
    current: Option<(f32, f32, f32, f32)>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> (f32, f32, f32, f32) {
    match current {
        None => (x, y, w, h),
        Some((cx, cy, cw, ch)) => {
            let left = cx.min(x);
            let top = cy.min(y);
            let right = (cx + cw).max(x + w);
            let bottom = (cy + ch).max(y + h);
            (left, top, right - left, bottom - top)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_accept_variants() {
        assert!(is_accept("接受"));
        assert!(is_accept("接 受"));
        assert!(is_accept("按接受"));
        assert!(is_accept("接"));
        assert!(is_accept("ACCEPT"));
        assert!(!is_accept("拒绝"));
        assert!(!is_accept("取消"));
        assert!(!is_accept(""));
    }

    #[test]
    fn strict_match_rejects_sentences() {
        assert!(is_accept_strict("接受"));
        assert!(is_accept_strict("接 受"));
        assert!(is_accept_strict("接受。"));
        assert!(is_accept_strict("Accept"));
        assert!(!is_accept_strict("请点击接受按钮"));
        assert!(!is_accept_strict("接受好友请求"));
        assert!(!is_accept_strict("接"));
    }

    #[test]
    fn unions_word_rectangles() {
        let rect = union_rect(None, 10.0, 20.0, 30.0, 40.0);
        assert_eq!(rect, (10.0, 20.0, 30.0, 40.0));
        let rect = union_rect(Some(rect), 5.0, 25.0, 50.0, 10.0);
        assert_eq!(rect, (5.0, 20.0, 50.0, 40.0));
    }
}
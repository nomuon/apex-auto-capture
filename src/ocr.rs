//! Windows 標準 OCR の薄いラッパー。
use anyhow::{anyhow, Result};
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;

pub struct Ocr(OcrEngine);

impl Ocr {
    pub fn new(lang: &str) -> Result<Self> {
        let l = Language::CreateLanguage(&HSTRING::from(lang))?;
        if !OcrEngine::IsLanguageSupported(&l)? {
            return Err(anyhow!("OCR language {lang} is not installed"));
        }
        Ok(Self(OcrEngine::TryCreateFromLanguage(&l)?))
    }

    /// 8bit グレースケール画像を認識する。空白は除き、座標は画像内の画素。
    pub fn read_gray(&self, gray: &[u8], w: u32, h: u32) -> Result<Vec<Line>> {
        let buf = CryptographicBuffer::CreateFromByteArray(gray)?;
        let bmp = SoftwareBitmap::CreateCopyFromBuffer(&buf, BitmapPixelFormat::Gray8, w as i32, h as i32)?;
        let res = self.0.RecognizeAsync(&bmp)?.join()?;
        let mut out = vec![];
        for l in res.Lines()? {
            let text: String = l.Text()?.to_string_lossy().chars().filter(|c| !c.is_whitespace()).collect();
            if text.is_empty() {
                continue;
            }
            let r = l.Words()?.GetAt(0)?.BoundingRect()?;
            out.push(Line { text, x: r.X, y: r.Y });
        }
        Ok(out)
    }
}

#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    pub x: f32,
    pub y: f32,
}

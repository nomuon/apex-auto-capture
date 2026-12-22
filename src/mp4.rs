//! 再エンコードなしの MP4 書き込み (H.264 + AAC)。
//!
//! 録画中は 1 秒ごとの断片 (fragmented MP4) として書くので、途中で落ちても再生できる。
//! 完了時に末尾へ通常の moov を足し、先頭の free を「全体を覆う mdat」に書き換えて
//! 編集ソフトでも扱える普通の MP4 にする。
use crate::library::{Meta, META_UUID};
use anyhow::Result;
use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

/// 100ns 単位の時刻
pub type Ticks = i64;
pub const TICKS: i64 = 10_000_000;
const VTS: i64 = 90_000;
const ATS: i64 = 48_000;
pub const AAC_FRAME: i64 = 1024;
const META_BOX: usize = 1024;

#[derive(Clone)]
pub struct Packet {
    pub video: bool,
    pub key: bool,
    pub pts: Ticks,
    pub data: Arc<[u8]>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct VideoFormat {
    pub width: u32,
    pub height: u32,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
}

fn bx(t: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(body.len() + 8);
    v.extend(((body.len() + 8) as u32).to_be_bytes());
    v.extend(t);
    v.extend(body);
    v
}
fn full(t: &[u8; 4], ver: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut b = (((ver as u32) << 24) | flags).to_be_bytes().to_vec();
    b.extend(body);
    bx(t, &b)
}
fn cat(p: &[&[u8]]) -> Vec<u8> {
    p.concat()
}
fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_be_bytes()).collect()
}

#[derive(Default)]
struct Track {
    /// (サイズ, 長さ)
    samples: Vec<(u32, u32)>,
    keys: Vec<u32>,
    /// (ファイル内位置, サンプル数)
    chunks: Vec<(u64, u32)>,
    /// 映像先頭からの遅れ (track timescale)
    offset: i64,
}
impl Track {
    fn duration(&self) -> u64 {
        self.samples.iter().map(|s| s.1 as u64).sum()
    }
}

pub struct Writer {
    f: BufWriter<File>,
    pos: u64,
    fmt: VideoFormat,
    t0: Ticks,
    seq: u32,
    v: Track,
    a: Track,
    /// 書き込み待ちの断片
    vq: Vec<Packet>,
    aq: Vec<Packet>,
    last_v: Ticks,
}

const HEAD: usize = 24;
/// Meta ボックスの位置
pub const META_AT: u64 = HEAD as u64;

pub fn meta_box(m: &Meta) -> Vec<u8> {
    let mut b = META_UUID.to_vec();
    b.extend(serde_json::to_vec(m).unwrap_or_default());
    b.resize(META_BOX - 8, b' ');
    bx(b"uuid", &b)
}

impl Writer {
    /// t0 は最初の映像 (キーフレーム) の時刻。
    pub fn create(path: &Path, fmt: VideoFormat, t0: Ticks, meta: &Meta) -> Result<Self> {
        let mut w = Self {
            f: BufWriter::with_capacity(1 << 20, File::create(path)?),
            pos: 0,
            fmt,
            t0,
            seq: 0,
            v: Track::default(),
            a: Track::default(),
            vq: vec![],
            aq: vec![],
            last_v: t0,
        };
        w.put(&bx(b"ftyp", b"isom\0\0\x02\0isomiso6"))?;
        debug_assert_eq!(w.pos as usize, HEAD);
        w.put(&meta_box(meta))?;
        w.put(&bx(b"free", &[0; 8]))?;
        let init = w.moov(false);
        w.put(&init)?;
        Ok(w)
    }
    fn put(&mut self, b: &[u8]) -> Result<()> {
        self.f.write_all(b)?;
        self.pos += b.len() as u64;
        Ok(())
    }
    pub fn duration_s(&self) -> f32 {
        (self.last_v - self.t0) as f32 / TICKS as f32
    }

    pub fn push(&mut self, p: &Packet) -> Result<()> {
        if p.pts < self.t0 {
            return Ok(());
        }
        if p.video {
            if p.key && !self.vq.is_empty() {
                self.flush(Some(p.pts))?;
            }
            self.last_v = p.pts;
            self.vq.push(p.clone());
        } else {
            self.aq.push(p.clone());
            // 映像が止まっていても音声を溜め込まない
            if self.aq.len() > 500 {
                self.flush(None)?;
            }
        }
        Ok(())
    }

    fn vt(&self, t: Ticks) -> i64 {
        (t - self.t0) * VTS / TICKS
    }

    /// next は次のキーフレームの時刻。ないときは音声だけを書き、映像は次が決まるまで持つ。
    fn flush(&mut self, next: Option<Ticks>) -> Result<()> {
        let vq = if next.is_some() { std::mem::take(&mut self.vq) } else { vec![] };
        let aq = std::mem::take(&mut self.aq);
        if vq.is_empty() && aq.is_empty() {
            return Ok(());
        }
        let vstart = self.v.duration();
        let mut vs = vec![];
        for (i, p) in vq.iter().enumerate() {
            let end = match vq.get(i + 1).map(|p| p.pts).or(next) {
                Some(t) => self.vt(t),
                None => self.vt(p.pts),
            };
            vs.push((p.data.len() as u32, (end - self.vt(p.pts)).max(1) as u32));
        }
        if self.a.samples.is_empty() {
            if let Some(p) = aq.first() {
                self.a.offset = (p.pts - self.t0) * ATS / TICKS;
            }
        }
        // 音声は 1024 サンプルの連続。欠落があれば直前を伸ばして同期を保つ
        let mut a_t = self.a.offset + self.a.duration() as i64;
        let mut a_s: Vec<(u32, u32)> = vec![];
        for p in &aq {
            let want = (p.pts - self.t0) * ATS / TICKS;
            if want - a_t > AAC_FRAME {
                let gap = (want - a_t) as u32;
                if let Some(l) = a_s.last_mut() {
                    l.1 += gap;
                    a_t += gap as i64;
                }
            }
            a_s.push((p.data.len() as u32, AAC_FRAME as u32));
            a_t += AAC_FRAME;
        }
        let astart = self.a.offset as u64 + self.a.duration();

        self.seq += 1;
        let vbytes: u32 = vs.iter().map(|s| s.0).sum();
        let build = |base: u32| {
            let mut m = full(b"mfhd", 0, 0, &self.seq.to_be_bytes());
            if !vs.is_empty() {
                let mut run = u32s(&[vs.len() as u32, base]);
                for (s, p) in vs.iter().zip(&vq) {
                    run.extend(u32s(&[s.1, s.0, if p.key { 0x0200_0000 } else { 0x0101_0000 }]));
                }
                m.extend(bx(b"traf", &cat(&[
                    &full(b"tfhd", 0, 0x020000, &u32s(&[1])),
                    &full(b"tfdt", 1, 0, &vstart.to_be_bytes()),
                    &full(b"trun", 0, 0x701, &run),
                ])));
            }
            if !a_s.is_empty() {
                let mut run = u32s(&[a_s.len() as u32, base + vbytes]);
                for s in &a_s {
                    run.extend(u32s(&[s.1, s.0]));
                }
                m.extend(bx(b"traf", &cat(&[
                    &full(b"tfhd", 0, 0x020000, &u32s(&[2])),
                    &full(b"tfdt", 1, 0, &astart.to_be_bytes()),
                    &full(b"trun", 0, 0x301, &run),
                ])));
            }
            bx(b"moof", &m)
        };
        let n = build(0).len() as u32;
        let moof = build(n + 8);
        self.put(&moof)?;
        let total: usize = vq.iter().chain(&aq).map(|p| p.data.len()).sum();
        self.put(&((total + 8) as u32).to_be_bytes())?;
        self.put(b"mdat")?;
        if !vs.is_empty() {
            self.v.chunks.push((self.pos, vs.len() as u32));
            for (i, p) in vq.iter().enumerate() {
                if p.key {
                    self.v.keys.push((self.v.samples.len() + i + 1) as u32);
                }
                self.put(&p.data)?;
            }
            self.v.samples.extend(vs);
        }
        if !a_s.is_empty() {
            self.a.chunks.push((self.pos, a_s.len() as u32));
            for p in &aq {
                self.put(&p.data)?;
            }
            self.a.samples.extend(a_s);
        }
        self.f.flush()?;
        Ok(())
    }

    pub fn finish(mut self, meta: &Meta) -> Result<()> {
        self.flush(Some(self.last_v + TICKS / 60))?;
        let end = self.pos;
        let moov = self.moov(true);
        self.put(&moov)?;
        self.f.seek(SeekFrom::Start(HEAD as u64))?;
        self.f.write_all(&meta_box(meta))?;
        let at = (HEAD + META_BOX) as u64;
        let mut h = 1u32.to_be_bytes().to_vec();
        h.extend(b"mdat");
        h.extend((end - at).to_be_bytes());
        self.f.write_all(&h)?;
        self.f.flush()?;
        Ok(())
    }

    fn moov(&self, last: bool) -> Vec<u8> {
        const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000];
        let vd = self.v.duration();
        let ad = self.a.duration();
        // movie timescale は 90000
        let a_in_v = ad * VTS as u64 / ATS as u64;
        let off = (self.a.offset * VTS / ATS) as u32;
        let dur = vd.max(a_in_v + off as u64) as u32;
        let mvhd = full(b"mvhd", 0, 0, &cat(&[
            &u32s(&[0, 0, VTS as u32, dur, 0x10000]), &[1, 0], &[0; 10], &u32s(&MATRIX), &[0; 24], &u32s(&[3]),
        ]));
        let trak = |id: u32, t: &Track, d: u64| {
            let video = id == 1;
            let (w, h) = if video { (self.fmt.width << 16, self.fmt.height << 16) } else { (0, 0) };
            let tk_d = if video { d as u32 } else { (a_in_v as u32) + off };
            let tkhd = full(b"tkhd", 0, 3, &cat(&[
                &u32s(&[0, 0, id, 0, tk_d, 0, 0]), &[0, 0, 0, 0], &if video { [0, 0] } else { [1, 0] }, &[0, 0],
                &u32s(&MATRIX), &u32s(&[w, h]),
            ]));
            let edts = if !video && last && off > 0 {
                bx(b"edts", &full(b"elst", 0, 0, &u32s(&[2, off, u32::MAX, 0x10000, a_in_v as u32, 0, 0x10000])))
            } else {
                vec![]
            };
            let ts = if video { VTS } else { ATS } as u32;
            let mdhd = full(b"mdhd", 0, 0, &cat(&[&u32s(&[0, 0, ts, d as u32]), &[0x55, 0xc4, 0, 0]]));
            let hdlr = full(b"hdlr", 0, 0, &cat(&[&[0; 4], if video { b"vide" } else { b"soun" }, &[0; 12], b"ApexClip\0"]));
            let xmhd = if video { full(b"vmhd", 0, 1, &[0; 8]) } else { full(b"smhd", 0, 0, &[0; 4]) };
            let dinf = bx(b"dinf", &full(b"dref", 0, 0, &cat(&[&u32s(&[1]), &full(b"url ", 0, 1, &[])])));
            let entry = if video { self.avc1() } else { mp4a() };
            let stsd = full(b"stsd", 0, 0, &cat(&[&u32s(&[1]), &entry]));
            let mut stts: Vec<u32> = vec![];
            for s in &t.samples {
                match stts.len() {
                    n if n > 0 && stts[n - 1] == s.1 => stts[n - 2] += 1,
                    _ => stts.extend([1, s.1]),
                }
            }
            let mut stsc: Vec<u32> = vec![];
            for (i, c) in t.chunks.iter().enumerate() {
                if stsc.is_empty() || stsc[stsc.len() - 2] != c.1 {
                    stsc.extend([i as u32 + 1, c.1, 1]);
                }
            }
            let sizes: Vec<u32> = t.samples.iter().map(|s| s.0).collect();
            let mut stbl = cat(&[
                &stsd,
                &full(b"stts", 0, 0, &cat(&[&u32s(&[stts.len() as u32 / 2]), &u32s(&stts)])),
                &full(b"stsc", 0, 0, &cat(&[&u32s(&[stsc.len() as u32 / 3]), &u32s(&stsc)])),
                &full(b"stsz", 0, 0, &cat(&[&u32s(&[0, sizes.len() as u32]), &u32s(&sizes)])),
                &full(b"co64", 0, 0, &cat(&[
                    &u32s(&[t.chunks.len() as u32]),
                    &t.chunks.iter().flat_map(|c| c.0.to_be_bytes()).collect::<Vec<_>>(),
                ])),
            ]);
            if video && last {
                stbl.extend(full(b"stss", 0, 0, &cat(&[&u32s(&[t.keys.len() as u32]), &u32s(&t.keys)])));
            }
            let minf = bx(b"minf", &cat(&[&xmhd, &dinf, &bx(b"stbl", &stbl)]));
            bx(b"trak", &cat(&[&tkhd, &edts, &bx(b"mdia", &cat(&[&mdhd, &hdlr, &minf]))]))
        };
        let mut m = cat(&[&mvhd, &trak(1, &self.v, vd)]);
        if !last || !self.a.samples.is_empty() {
            m.extend(trak(2, &self.a, ad));
        }
        if !last {
            let trex = |id| full(b"trex", 0, 0, &u32s(&[id, 1, 0, 0, 0]));
            m.extend(bx(b"mvex", &cat(&[&trex(1), &trex(2)])));
        }
        bx(b"moov", &m)
    }

    fn avc1(&self) -> Vec<u8> {
        let (s, p) = (&self.fmt.sps, &self.fmt.pps);
        let mut c = vec![1, s[1], s[2], s[3], 0xff, 0xe1];
        c.extend((s.len() as u16).to_be_bytes());
        c.extend(s);
        c.push(1);
        c.extend((p.len() as u16).to_be_bytes());
        c.extend(p);
        if matches!(s[1], 100 | 110 | 122 | 144) {
            c.extend([0xfd, 0xf8, 0xf8, 0]);
        }
        let mut b = vec![0, 0, 0, 0, 0, 0, 0, 1];
        b.extend([0; 16]);
        b.extend((self.fmt.width as u16).to_be_bytes());
        b.extend((self.fmt.height as u16).to_be_bytes());
        b.extend(u32s(&[0x480000, 0x480000, 0]));
        b.extend([0, 1]);
        b.extend([0; 32]);
        b.extend([0, 0x18, 0xff, 0xff]);
        b.extend(bx(b"avcC", &c));
        // BT.709 / limited range
        b.extend(bx(b"colr", b"nclx\0\x01\0\x01\0\x01\0"));
        bx(b"avc1", &b)
    }
}

fn mp4a() -> Vec<u8> {
    let asc = [0x11, 0x90]; // AAC-LC 48kHz stereo
    let mut dec = vec![0x40, 0x15, 0, 0, 0];
    dec.extend(u32s(&[192_000, 192_000]));
    dec.extend([5, asc.len() as u8]);
    dec.extend(asc);
    let mut es = vec![0, 2, 0, 4, dec.len() as u8];
    es.extend(dec);
    es.extend([6, 1, 2]);
    let mut d = vec![3, es.len() as u8];
    d.extend(es);
    let mut b = vec![0, 0, 0, 0, 0, 0, 0, 1];
    b.extend([0; 8]);
    b.extend([0, 2, 0, 16, 0, 0, 0, 0]);
    b.extend((48_000u32 << 16).to_be_bytes());
    b.extend(full(b"esds", 0, 0, &d));
    bx(b"mp4a", &b)
}

/// Annex B の NAL 列を分割する。
pub fn nals(b: &[u8]) -> Vec<&[u8]> {
    let mut starts = vec![];
    let mut i = 0;
    while i + 3 <= b.len() {
        if b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1 {
            starts.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut v = vec![];
    for (n, &s) in starts.iter().enumerate() {
        let mut e = starts.get(n + 1).copied().unwrap_or(b.len());
        while e > s + 3 && b[e - 1] == 0 {
            e -= 1;
        }
        if e > s + 3 {
            v.push(&b[s + 3..e]);
        }
    }
    v
}

/// SPS/PPS/AUD を除き、長さ付き NAL に変換する。
pub fn to_avcc(annexb: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(annexb.len() + 16);
    for n in nals(annexb) {
        if !matches!(n[0] & 31, 7..=9) {
            o.extend((n.len() as u32).to_be_bytes());
            o.extend(n);
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_annexb() {
        let b = [0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 0, 1, 0x65, 3, 4];
        assert_eq!(nals(&b), [&[0x67, 1][..], &[0x68, 2], &[0x65, 3, 4]]);
        assert_eq!(to_avcc(&b), [0, 0, 0, 3, 0x65, 3, 4]);
    }
}

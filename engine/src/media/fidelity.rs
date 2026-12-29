//! Classification for a proposed conversion. This describes the encoded
//! stream, never the history of the recording or the filename extension.
use super::ProbeInfo;
use crate::tools::Cancel;
use anyhow::Result;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fidelity {
    Lossless,
    Float,
    Lossy,
    Unknown,
}

impl Fidelity {
    pub fn allows_lossless(self) -> bool {
        matches!(self, Self::Lossless | Self::Float)
    }
}

impl ProbeInfo {
    /// Use the same stream as the converter. Never classify a container
    /// (particularly M4A, WAV and AIFF) by name.
    pub fn fidelity(&self, path: &Path, cancel: &Cancel) -> Result<Fidelity> {
        cancel.check()?;
        let audio = self.audio();
        let kind = match audio.codec_name.as_str() {
            "mp3" | "mp2" | "mp1" | "aac" | "aac_latm" | "opus" | "vorbis" | "pcm_alaw"
            | "pcm_mulaw" => Fidelity::Lossy,
            "flac" | "alac" | "ape" => Fidelity::Lossless,
            "pcm_s8" | "pcm_u8" | "pcm_s16le" | "pcm_s16be" | "pcm_s24le" | "pcm_s24be"
            | "pcm_s32le" | "pcm_s32be" => Fidelity::Lossless,
            "pcm_f32le" | "pcm_f32be" | "pcm_f64le" | "pcm_f64be" => Fidelity::Float,
            "wavpack" => {
                let mut file = std::fs::File::open(path)?;
                let len = file.metadata()?.len();
                match wavpack(&mut file, len, cancel)? {
                    Fidelity::Lossless if audio.sample_fmt.starts_with("flt") => Fidelity::Float,
                    other => other,
                }
            }
            _ => Fidelity::Unknown,
        };
        Ok(kind)
    }
}

// WavPack 4/5 block header, https://www.wavpack.com/WavPack5FileFormat.pdf
// A correction file is never assumed to exist. Check every block, as mode
// can change. Only conventional tags may follow the stream.
fn wavpack(file: &mut (impl Read + Seek), len: u64, cancel: &Cancel) -> Result<Fidelity> {
    let mut pos = 0;
    let mut audio = false;
    while pos < len {
        cancel.check()?;
        if len - pos < 32 {
            return Ok(Fidelity::Unknown);
        }
        let mut h = [0; 32];
        file.seek(SeekFrom::Start(pos))?;
        file.read_exact(&mut h)?;
        if (&h[..3] == b"TAG" && len - pos == 128) || &h[..8] == b"APETAGEX" {
            break;
        }
        let size = u64::from(u32::from_le_bytes(h[4..8].try_into().unwrap())) + 8;
        if &h[..4] != b"wvpk" || !(32..=len - pos).contains(&size) {
            return Ok(Fidelity::Unknown);
        }
        if h[20..24] != [0; 4] {
            audio = true;
            if h[24] & 8 != 0 {
                return Ok(Fidelity::Lossy);
            }
        }
        pos += size;
    }
    Ok(if audio {
        Fidelity::Lossless
    } else {
        Fidelity::Unknown
    })
}

#[test]
fn wavpack_hybrid_is_checked_past_the_first_block() {
    let classify = |data: &[u8]| {
        wavpack(
            &mut std::io::Cursor::new(data),
            data.len() as u64,
            &Cancel::default(),
        )
        .unwrap()
    };
    let mut block = [0; 32];
    block[..4].copy_from_slice(b"wvpk");
    block[4] = 24;
    block[20] = 16;
    assert_eq!(classify(&block), Fidelity::Lossless);
    assert_eq!(classify(&block[..30]), Fidelity::Unknown);
    let mut hybrid = block;
    hybrid[24] = 8;
    assert_eq!(classify(&[block, hybrid].concat()), Fidelity::Lossy);
}

//! Audio decoders: Sony PS-ADPCM (.vb raw, .hd/.bd banks) and interleaved PCM16 music (.int).

use anyhow::{bail, Result};
use std::path::Path;

const FILTERS: [(i32, i32); 5] = [(0, 0), (60, 0), (115, -52), (98, -55), (122, -60)];

/// Decode PS-ADPCM frames (16 bytes -> 28 samples). Stops at a frame with the end flag
/// (bit 0 of flags) when `stop_at_end` is set.
pub fn decode_psadpcm(data: &[u8], stop_at_end: bool) -> Vec<i16> {
    let mut out = Vec::with_capacity(data.len() / 16 * 28);
    let (mut h1, mut h2) = (0i32, 0i32);
    for frame in data.chunks_exact(16) {
        let shift = (frame[0] & 0x0f) as i32;
        let filt = ((frame[0] >> 4) as usize).min(4);
        let flags = frame[1];
        let (f0, f1) = FILTERS[filt];
        for &b in &frame[2..16] {
            for nib in [b & 0x0f, b >> 4] {
                let s = ((nib as i32) << 28) >> 28; // sign-extend 4 bits
                let shift = if shift > 12 { 9 } else { shift };
                let mut v = (s << 12) >> shift;
                v += (h1 * f0 + h2 * f1 + 32) >> 6;
                let v = v.clamp(-32768, 32767);
                h2 = h1;
                h1 = v;
                out.push(v as i16);
            }
        }
        if stop_at_end && flags & 1 != 0 && flags != 7 {
            break;
        }
        if flags == 7 && stop_at_end {
            break;
        }
    }
    out
}

pub fn write_wav(path: &Path, samples: &[i16], rate: u32, channels: u16) -> Result<()> {
    write_wav_from(&crate::storage::Storage::Gallery, path,samples,rate,channels)
}

pub(crate) fn write_wav_from(store:&crate::storage::Storage<'_>,path: &Path, samples: &[i16], rate: u32, channels: u16) -> Result<()> {
    let spec = hound::WavSpec { channels, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut bytes = Vec::new();
    let mut w = hound::WavWriter::new(std::io::Cursor::new(&mut bytes), spec)?;
    for &s in samples {
        w.write_sample(s)?;
    }
    w.finalize()?;
    store.write(path, bytes)?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct BankEntry {
    pub offset: usize,
    pub rate: u32,
}

/// Parse the "IECSigaV" (VAG info) chunk of a Sony .hd bank header.
pub fn parse_hd(hd: &[u8]) -> Result<Vec<BankEntry>> {
    let Some(i) = hd.windows(8).position(|w| w == b"IECSigaV") else { bail!("no Vagi chunk") };
    let rd = |o: usize| u32::from_le_bytes(hd[o..o + 4].try_into().unwrap());
    let max = rd(i + 12) as usize;
    let mut v = Vec::new();
    for k in 0..=max {
        let e = i + rd(i + 16 + k * 4) as usize;
        if e + 6 > hd.len() {
            break;
        }
        v.push(BankEntry { offset: rd(e) as usize, rate: u16::from_le_bytes([hd[e + 4], hd[e + 5]]) as u32 });
    }
    Ok(v)
}

/// Split a .bd body into individual sounds using the .hd table.
pub fn decode_bank(hd: &[u8], bd: &[u8]) -> Result<Vec<(u32, Vec<i16>)>> {
    let ents = parse_hd(hd)?;
    let mut out = Vec::new();
    for (k, e) in ents.iter().enumerate() {
        let end = ents.get(k + 1).map(|n| n.offset).unwrap_or(bd.len()).min(bd.len());
        if e.offset >= end {
            continue;
        }
        out.push((e.rate.max(1000), decode_psadpcm(&bd[e.offset..end], true)));
    }
    Ok(out)
}

/// The sample a PS-ADPCM sound that loops goes back to at its end (`decode_psadpcm`'s, `stop_at_end`): its last block
/// marked 4 up to the end's, whose flags are 3. None: it stops (1, or the 7 that marks silence).
pub fn loop_start(data: &[u8]) -> Option<usize> {
    let flags = || data.chunks_exact(16).map(|b| b[1]);
    let end = flags().position(|f| f & 1 != 0)?;
    let last = flags().nth(end)?;
    let start = flags().take(end + 1).enumerate().filter(|(_, f)| f & 4 != 0).last()?.0;
    (last & 2 != 0 && last != 7).then_some(start * 28)
}

/// .int music: stereo PCM16, channels interleaved in 0x200-byte blocks.
pub fn decode_int(data: &[u8], block: usize) -> Vec<i16> {
    let pair = block * 2;
    let n = data.len() / pair;
    let mut out = Vec::with_capacity(n * block);
    for p in 0..n {
        let l = &data[p * pair..p * pair + block];
        let r = &data[p * pair + block..p * pair + pair];
        for (a, b) in l.chunks_exact(2).zip(r.chunks_exact(2)) {
            out.push(i16::from_le_bytes([a[0], a[1]]));
            out.push(i16::from_le_bytes([b[0], b[1]]));
        }
    }
    // Trim leading/trailing digital silence.
    let first = out.iter().position(|&s| s != 0).unwrap_or(0) & !1;
    let last = out.iter().rposition(|&s| s != 0).map(|x| (x | 1) + 1).unwrap_or(out.len());
    out[first..last.max(first)].to_vec()
}

/// Transcode a WAV to a web-friendly Ogg/Opus file with ffmpeg (if present).
pub fn to_ogg(wav: &Path, ogg: &Path) -> bool {
    std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(wav)
        .args(["-c:a", "libopus", "-b:a", "128k"])
        .arg(ogg)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod loops {
    #[test]
    fn a_sound_loops_by_its_last_blocks_flags() {
        let sound = |flags: &[u8]| flags.iter().flat_map(|&f| [&[0, f][..], &[0; 14]].concat()).collect::<Vec<u8>>();
        assert_eq!(super::loop_start(&sound(&[0, 2, 6, 2, 3, 7])), Some(56));
        // (most one-shots: a start marked, an end that does not repeat, a silent block that does)
        assert_eq!(super::loop_start(&sound(&[0, 6, 2, 1, 7])), None);
        assert_eq!(super::loop_start(&sound(&[4, 0, 7])), None);
        assert_eq!(super::loop_start(&sound(&[0, 0])), None);
    }
}

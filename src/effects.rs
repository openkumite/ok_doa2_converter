//! The fight's effect pictures (`dat/efc/efc0/efc0.tgs`) as strips of their frames. The .psp's chunks 38..53 are the
//! dust's (one metre wide) and 54..70 the puff's (1.5 metres), listed by name: 1, 10, 11, .. 2, 3; the pictures
//! themselves are in the frames' order.
use anyhow::{Context, Result, ensure};
use std::{ops::Range, path::Path};

/// The file, its pictures and how many cells each has a side.
const STRIPS: [(&str, Range<usize>, u32); 2] = [("dust.png", 35..39, 2), ("puff.png", 39..56, 1)];
/// Every picture's side.
const SIDE: u32 = 64;

pub(crate) fn write_from(store: &crate::storage::Storage<'_>, files: &Path, assets: &Path) -> Result<()> {
    for (name, png) in strips(&store.read(files.join("dat/efc/efc0/efc0.tgs"))?)? {
        store.write(assets.join("effects").join(name), png)?;
    }
    Ok(())
}

pub fn strips(tgs: &[u8]) -> Result<Vec<(&'static str, Vec<u8>)>> {
    let images = crate::tex::parse(tgs)?.images();
    let strip = |(name, pictures, split): (&'static str, Range<usize>, u32)| {
        let cell = SIDE / split;
        let mut cells = vec![];
        for n in pictures {
            let image = images.get(n).and_then(Option::as_ref).with_context(|| format!("no effect picture {n}"))?;
            ensure!((image.w, image.h) == (SIDE, SIDE), "effect picture {n} is {}x{}", image.w, image.h);
            cells.extend((0..split * split).map(|k| (image, k % split * cell, k / split * cell)));
        }
        let mut rgba = vec![];
        for y in 0..cell {
            for (image, left, top) in &cells {
                let from = (((top + y) * SIDE + left) * 4) as usize;
                rgba.extend(image.rgba.get(from..from + (cell * 4) as usize).context("a short effect picture")?);
            }
        }
        let strip = crate::tex::Image { w: cell * cells.len() as u32, h: cell, rgba, tbp: 0, psm: 0 };
        Ok((name, crate::tex::png_bytes(&strip)?))
    };
    STRIPS.into_iter().map(strip).collect()
}

#[test]
#[ignore = "requires efc0.tgs of the disc in T_DOA2_EFC"]
#[allow(clippy::indexing_slicing)]
fn the_strips_hold_every_frame() -> Result<()> {
    let tgs = std::fs::read(std::env::var("T_DOA2_EFC")?)?;
    let made = strips(&tgs)?;
    let size = |png: &[u8]| [16, 20].map(|o| u32::from_be_bytes([png[o], png[o + 1], png[o + 2], png[o + 3]]));
    assert_eq!(
        made.iter().map(|(n, p)| (*n, size(p))).collect::<Vec<_>>(),
        [("dust.png", [16 * 32, 32]), ("puff.png", [17 * 64, 64])]
    );
    if let Ok(out) = std::env::var("T_DOA2_OUT") {
        std::fs::create_dir_all(&out)?;
        for (name, png) in made {
            std::fs::write(Path::new(&out).join(name), png)?;
        }
    }
    Ok(())
}

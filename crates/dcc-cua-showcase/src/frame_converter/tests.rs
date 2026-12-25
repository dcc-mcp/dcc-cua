use rstest::rstest;

use super::*;

#[rstest]
fn parallel_unscaled_conversion_matches_single_band_byte_for_byte() {
    // Odd number of chroma row-pairs (735 pairs = 1470 rows) ensures
    // uneven band division across 4 workers stays exact.
    let (w, h) = (1024, 514);
    let mut bgra = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            bgra.push(((x * 3 + y * 5) & 0xff) as u8);
            bgra.push(((x * 7 + y * 11) & 0xff) as u8);
            bgra.push(((x * 13 + y * 17) & 0xff) as u8);
            bgra.push(255);
        }
    }
    let (pixels, tail) = bgra.as_chunks::<4>();
    assert!(tail.is_empty());

    let mut seq_luma = vec![0u8; w * h];
    let mut seq_u = vec![0u8; w * h / 4];
    let mut seq_v = vec![0u8; w * h / 4];
    convert_unscaled_band(pixels, &mut seq_luma, &mut seq_u, &mut seq_v, w, h / 2);

    let mut par_luma = vec![0u8; w * h];
    let mut par_u = vec![0u8; w * h / 4];
    let mut par_v = vec![0u8; w * h / 4];
    convert_unscaled_parallel(pixels, &mut par_luma, &mut par_u, &mut par_v, w, h, 4);

    assert_eq!(par_luma, seq_luma);
    assert_eq!(par_u, seq_u);
    assert_eq!(par_v, seq_v);
}

//! Compression par l'API de Windows (cabinet.dll, Windows 8 et plus) : rien à embarquer.

use windows_sys::Win32::Storage::Compression::{
    COMPRESS_ALGORITHM, COMPRESS_ALGORITHM_XPRESS_HUFF, CloseCompressor, CloseDecompressor,
    Compress, CreateCompressor, CreateDecompressor, Decompress,
};

/// Rapide dans les deux sens ; LZMS compresse un peu mieux mais bien plus lentement.
pub const FAST: COMPRESS_ALGORITHM = COMPRESS_ALGORITHM_XPRESS_HUFF;

/// Compresse `data` (format « tampon » : la taille d'origine est dans l'en-tête).
pub fn compress(algo: COMPRESS_ALGORITHM, data: &[u8]) -> Option<Vec<u8>> {
    let mut h = std::ptr::null_mut();
    // SAFETY: `h` est une variable locale où Windows écrit le handle ; pas de routines d'allocation (null).
    if unsafe { CreateCompressor(algo, std::ptr::null(), &mut h) } == 0 {
        return None;
    }
    let mut need = 0usize;
    // Premier appel sans tampon : donne la taille maximale du résultat.
    // SAFETY: `h` vient de CreateCompressor réussi ; `data` est lu sur `data.len()` octets ;
    // sortie nulle de taille 0 autorisée, `need` est une variable locale.
    unsafe {
        Compress(
            h,
            data.as_ptr().cast(),
            data.len(),
            std::ptr::null_mut(),
            0,
            &mut need,
        );
    }
    let mut out = vec![0u8; need.max(64)];
    let mut got = 0usize;
    // SAFETY: `h` est valide ; `out` fait `out.len()` octets inscriptibles et vit pendant l'appel.
    let ok = unsafe {
        Compress(
            h,
            data.as_ptr().cast(),
            data.len(),
            out.as_mut_ptr().cast(),
            out.len(),
            &mut got,
        )
    };
    // SAFETY: `h` vient de CreateCompressor et n'est plus utilisé ensuite.
    unsafe { CloseCompressor(h) };
    if ok == 0 {
        return None;
    }
    out.truncate(got);
    out.shrink_to_fit();
    Some(out)
}

/// Décompresse un résultat de `compress` (même algorithme).
pub fn decompress(algo: COMPRESS_ALGORITHM, data: &[u8]) -> Option<Vec<u8>> {
    let mut h = std::ptr::null_mut();
    // SAFETY: `h` est une variable locale où Windows écrit le handle ; pas de routines d'allocation (null).
    if unsafe { CreateDecompressor(algo, std::ptr::null(), &mut h) } == 0 {
        return None;
    }
    let mut need = 0usize;
    // SAFETY: `h` vient de CreateDecompressor réussi ; `data` est lu sur `data.len()` octets ;
    // sortie nulle de taille 0 autorisée, `need` est une variable locale.
    unsafe {
        Decompress(
            h,
            data.as_ptr().cast(),
            data.len(),
            std::ptr::null_mut(),
            0,
            &mut need,
        );
    }
    // Taille annoncée par l'en-tête : bornée, un fichier abîmé ne doit pas tout réserver.
    if need > data.len().saturating_mul(256).max(1 << 20) {
        // SAFETY: `h` vient de CreateDecompressor et n'est plus utilisé ensuite.
        unsafe { CloseDecompressor(h) };
        return None;
    }
    let mut out = vec![0u8; need];
    let mut got = 0usize;
    // SAFETY: `h` est valide ; `out` fait `out.len()` octets inscriptibles et vit pendant l'appel.
    let ok = unsafe {
        Decompress(
            h,
            data.as_ptr().cast(),
            data.len(),
            out.as_mut_ptr().cast(),
            out.len(),
            &mut got,
        )
    };
    // SAFETY: `h` vient de CreateDecompressor et n'est plus utilisé ensuite.
    unsafe { CloseDecompressor(h) };
    if ok == 0 || got != out.len() {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let data: Vec<u8> = (0..200_000u32)
            .flat_map(|i| (i % 977).to_le_bytes())
            .collect();
        let c = compress(FAST, &data).unwrap();
        assert!(c.len() < data.len() / 2);
        assert_eq!(decompress(FAST, &c).unwrap(), data);
        assert!(decompress(FAST, &c[..c.len() / 2]).is_none());
    }
}

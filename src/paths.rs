//! Chemins tapés par l'utilisateur : lecteurs, guillemets, barres.

/// « c: », « "C:\tmp\" », « C:/tmp » → « C:\ », « C:\tmp ».
pub fn normalize(p: &str) -> String {
    let p = p.trim().trim_matches('"').replace('/', "\\");
    match drive_letter(&p) {
        Some(l) => format!("{l}:\\"),
        None => p.trim_end_matches('\\').to_string(),
    }
}

/// Lettre (en majuscule) si `p` désigne un lecteur entier : « c: » ou « C:\ ».
pub fn drive_letter(p: &str) -> Option<char> {
    match p.trim_end_matches('\\').as_bytes() {
        &[l, b':'] if l.is_ascii_alphabetic() => Some(l.to_ascii_uppercase() as char),
        _ => None,
    }
}

/// Lecteur (en majuscule) d'un chemin local : « C:\tmp » → C. None pour un partage réseau.
pub fn drive_of(p: &str) -> Option<char> {
    match p.as_bytes() {
        &[l, b':', ..] if l.is_ascii_alphabetic() => Some(l.to_ascii_uppercase() as char),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drives_and_folders() {
        assert_eq!(normalize(" \"c:\" "), "C:\\");
        assert_eq!(normalize("D:\\"), "D:\\");
        assert_eq!(normalize("C:/tmp/"), "C:\\tmp");
        assert_eq!(
            normalize(r"\\wsl.localhost\Ubuntu\"),
            r"\\wsl.localhost\Ubuntu"
        );
        assert_eq!(drive_letter("e:\\"), Some('E'));
        assert_eq!(drive_letter("C:\\tmp"), None);
        assert_eq!(drive_letter("1:"), None);
        assert_eq!(drive_of("c:\\tmp\\x"), Some('C'));
        assert_eq!(drive_of(r"\\srv\share"), None);
    }
}

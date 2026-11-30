use crate::model::ChangeKind;

/// Parse the leading numeric components of a version ("v1.2.3-beta" -> [1,2,3]).
fn components(v: &str) -> Vec<u64> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let mut out = Vec::new();
    for part in v.split(['.', '-', '+', '_']) {
        match part.parse::<u64>() {
            Ok(n) => out.push(n),
            Err(_) => break,
        }
    }
    out
}

pub fn classify(current: &str, available: &str) -> ChangeKind {
    let (a, b) = (components(current), components(available));
    if a.is_empty() || b.is_empty() {
        return ChangeKind::Unknown;
    }
    let get = |v: &Vec<u64>, i: usize| v.get(i).copied().unwrap_or(0);
    if get(&a, 0) != get(&b, 0) {
        return ChangeKind::Major;
    }
    if get(&a, 1) != get(&b, 1) {
        return ChangeKind::Minor;
    }
    if a.iter().zip(b.iter()).all(|(x, y)| x == y) && a.len() == b.len() {
        // Same numeric version, differing only in suffix (e.g. beta -> release).
        return ChangeKind::Unknown;
    }
    ChangeKind::Patch
}

/// True when `available` is numerically newer than `current`. Used where a tool may
/// propose a downgrade or where the remote may only know stable releases.
pub fn is_newer(current: &str, available: &str) -> bool {
    let (a, b) = (components(current), components(available));
    if a.is_empty() || b.is_empty() {
        return current != available;
    }
    let n = a.len().max(b.len());
    for i in 0..n {
        let (x, y) = (a.get(i).copied().unwrap_or(0), b.get(i).copied().unwrap_or(0));
        if x != y {
            return y > x;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    #[test]
    fn newer() {
        use super::is_newer;
        assert!(is_newer("1.2.3", "1.2.4"));
        assert!(is_newer("1.9", "1.10"));
        assert!(!is_newer("2.0.0", "1.9.9"));
        assert!(!is_newer("1.0", "1.0.0"));
        assert!(!is_newer("2.0.0-beta1", "1.9.0"));
    }

    use super::*;
    #[test]
    fn classifies() {
        assert_eq!(classify("1.2.3", "1.2.4"), ChangeKind::Patch);
        assert_eq!(classify("1.2.3", "1.3.0"), ChangeKind::Minor);
        assert_eq!(classify("1.9.9", "2.0.0"), ChangeKind::Major);
        assert_eq!(classify("v1.2", "v1.2.1"), ChangeKind::Patch);
        assert_eq!(classify("2024.1", "2025.1"), ChangeKind::Major);
        assert_eq!(classify("abc", "1.0"), ChangeKind::Unknown);
        assert_eq!(classify("1.0.0-beta", "1.0.0"), ChangeKind::Unknown);
        assert_eq!(classify("1.0.0", "1.0.0"), ChangeKind::Unknown);
    }
}

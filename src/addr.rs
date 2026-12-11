use anyhow::{bail, Result};

/// The test networks of the main branch of the node use the upstream prefixes (tb, bcrt), the post-quantum branch tbe and rbe: both are accepted.
fn same_hrp(got: &str, want: &str) -> bool {
    got == want || matches!((got, want), ("tb", "tbe") | ("tbe", "tb") | ("bcrt", "rbe") | ("rbe", "bcrt"))
}

pub fn script_for_address(addr: &str, hrp: &str) -> Result<Vec<u8>> {
    let (got, version, program) = bech32::segwit::decode(addr)?;
    if !same_hrp(got.as_str(), hrp) {
        bail!("address {addr} has prefix {}, expected {hrp}", got.as_str());
    }
    let v = version.to_u8();
    let mut script = vec![if v == 0 { 0x00 } else { 0x50 + v }, program.len() as u8];
    script.extend_from_slice(&program);
    Ok(script)
}

/// A legacy Base58Check address (P2PKH or P2SH): 25 bytes with a double SHA-256 checksum. Case matters, so it is never lowercased.
pub fn is_legacy(addr: &str) -> bool {
    use sha2::{Digest, Sha256};
    const A: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    if addr.len() < 26 || addr.len() > 35 {
        return false;
    }
    let mut bytes: Vec<u8> = Vec::new();
    for c in addr.bytes() {
        let Some(mut carry) = A.iter().position(|a| *a == c) else { return false };
        for b in bytes.iter_mut() {
            carry += *b as usize * 58;
            *b = (carry & 0xff) as u8;
            carry >>= 8;
        }
        while carry > 0 {
            bytes.push((carry & 0xff) as u8);
            carry >>= 8;
        }
    }
    bytes.extend(std::iter::repeat(0).take(addr.bytes().take_while(|c| *c == b'1').count()));
    bytes.reverse();
    if bytes.len() != 25 {
        return false;
    }
    let sum = Sha256::digest(Sha256::digest(&bytes[..21]));
    sum[..4] == bytes[21..]
}

#[cfg(test)]
mod tests {
    use super::{is_legacy, script_for_address};

    #[test]
    fn legacy_addresses_are_checked_by_checksum() {
        assert!(is_legacy("1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN2"));
        assert!(is_legacy("3J98t1WpEZ73CNmQviecrnyiWrnqRhWNLy"));
        assert!(!is_legacy("1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN3"));
        assert!(!is_legacy("be1qxy2kgdygjrsqtzq2n0yrf2493p83kkfjhx0wlh"));
        assert!(!is_legacy("1BvBMSEYstWetqTFn5Au4m4GFg7xJaNVN2".to_lowercase().as_str()));
    }

    #[test]
    fn test_network_prefixes_of_both_node_branches_are_accepted() {
        let a = "tb1q004qdhkzcwv7xdg3uk8m4g207xe0nzdjw54xrk";
        assert!(script_for_address(a, "tb").is_ok());
        assert!(script_for_address(a, "tbe").is_ok());
        assert!(script_for_address(a, "be").is_err());
    }
}

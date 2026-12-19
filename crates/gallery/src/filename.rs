/// Encode digit runs by their significant length and then their digits. The
/// byte ordering also works for numbers larger than any machine integer.
pub fn sort_key(name: &str) -> Vec<u8> {
    let lowercase = name.to_lowercase();
    let mut remaining = lowercase.as_bytes();
    let mut key = Vec::new();
    while let Some(&first) = remaining.first() {
        let digits = first.is_ascii_digit();
        let boundary = remaining
            .iter()
            .position(|byte| byte.is_ascii_digit() != digits)
            .unwrap_or(remaining.len());
        let (part, rest) = remaining.split_at(boundary);
        if digits {
            let start = part
                .iter()
                .position(|byte| *byte != b'0')
                .unwrap_or(part.len());
            let significant = &part[start..];
            key.push(1);
            key.extend_from_slice(&(significant.len() as u32).to_be_bytes());
            key.extend_from_slice(significant);
        } else {
            key.push(2);
            key.extend_from_slice(part);
            key.push(0);
        }
        remaining = rest;
    }
    key
}

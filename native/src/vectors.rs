//! Official RandomX v1.2.1 test vectors (tevador/RandomX src/tests/tests.cpp).
pub struct HashVec {
    pub name: &'static str,
    pub key: &'static str,
    pub input: &'static [u8],
    pub hash: &'static str,
}
pub const HASH_VECTORS: [HashVec; 5] = [
    HashVec { name: "a", key: "test key 000", input: b"This is a test", hash: "639183aae1bf4c9a35884cb46b09cad9175f04efd7684e7262a0ac1c2f0b4e3f" },
    HashVec { name: "b", key: "test key 000", input: b"Lorem ipsum dolor sit amet", hash: "300a0adb47603dedb42228ccb2b211104f4da45af709cd7547cd049e9489c969" },
    HashVec { name: "c", key: "test key 000", input: b"sed do eiusmod tempor incididunt ut labore et dolore magna aliqua", hash: "c36d4ed4191e617309867ed66a443be4075014e2b061bcdaf9ce7b721d2b77a8" },
    HashVec { name: "d", key: "test key 001", input: b"sed do eiusmod tempor incididunt ut labore et dolore magna aliqua", hash: "e9ff4503201c0c2cca26d285c93ae883f9b1d30c9eb240b820756f2d5a7905fc" },
    HashVec { name: "e", key: "test key 001", input: &[], hash: "c56414121acda1713c2f2a819d8ae38aed7c80c35c2a769298d34f03833cd5f1" },
];
pub const INPUT_E_HEX: &str = "0b0b98bea7e805e0010a2126d287a2a0cc833d312cb786385a7c2f9de69d25537f584a9bc9977b00000000666fd8753bf61a8631f12984e3fd44f4014eca629276817b56f32e9b68bd82f416";
pub const CACHE_WORDS_000: [(usize, u64); 3] = [(0, 0x191e0e1d23c02186), (1568413, 0xf1b62fe6210bf8b1), (33554431, 0x1f47f056d05cd99b)];
pub const DATASET_ITEMS_000: [(u64, u64); 4] = [(0, 0x680588a85ae222db), (10000000, 0x7943a1f6186ffb72), (20000000, 0x9035244d718095e1), (30000000, 0x145a5091f7853099)];
pub const RECIPROCALS: [(u32, u64); 7] = [
    (3, 12297829382473034410), (13, 11351842506898185609), (33, 17887751829051686415), (65537, 18446462603027742720),
    (15000001, 10316166306300415204), (3845182035, 10302264209224146340), (0xffffffff, 9223372039002259456),
];

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{:02x}", x)).collect()
}
pub fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
}
pub fn input_of(v: &HashVec) -> Vec<u8> {
    if v.name == "e" { unhex(INPUT_E_HEX) } else { v.input.to_vec() }
}

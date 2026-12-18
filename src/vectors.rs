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

/// Official tevador/RandomX "Hash test 1f (ISUB_R edge case)" (31-byte binary key).
pub const KEY_1F_HEX: &str = "7797373ea4633194640bf8d8c3b66724d6aa7bd2dc20e009df2f8f1710abe8";
pub const INPUT_1F_HEX: &str = "1010e1eaf8cf067b37b5f0ee031ab23ed1755e090a3af4415830145853e2be3e1f6821fed84dae58d00e00da5214d6c1f2d0622e0abd51f9373d04e0b0f8e6d6514d90689721c4aac5a9bb0d";
pub const HASH_1F: &str = "78af2a1864c42abce36d2e8983e13df99b2af0ce1362999af09fab004d4435a8";

/// Official tevador/RandomX "AesGenerator1R" test vector (first 32 bytes of 64-byte zero-padded state).
pub const AES1R_IN_HEX: &str = "6c19536eb2de31b6c0065f7f116e86f960d8af0c57210a6584c3237b9d064dc7";
pub const AES1R_OUT_HEX: &str = "fa89397dd6ca422513aeadba3f124b5540324c4ad4b6db434394307a17c833ab";

/// Official tevador/RandomX "SuperscalarHash generator" 10 reference program BLAKE2b-256 hashes for ("test key 000", 0).
pub const SS_PROG_HASHES_000: [&str; 10] = [
    "d3a4a6623738756f77e6104469102f082eff2a3e60be7ad696285ef7dfc72a61",
    "f5e7e0bbc7e93c609003d6359208688070afb4a77165a552ff7be63b38dfbc86",
    "85ed8b11734de5b3e9836641413a8f36e99e89694f419c8cd25c3f3f16c40c5a",
    "5dd956292cf5d5704ad99e362d70098b2777b2a1730520be52f772ca48cd3bc0",
    "6f14018ca7d519e9b48d91af094c0f2d7e12e93af0228782671a8640092af9e5",
    "134be097c92e2c45a92f23208cacd89e4ce51f1009a0b900dbe83b38de11d791",
    "268f9392c20c6e31371a5131f82bd7713d3910075f2f0468baafaa1abd2f3187",
    "c668a05fd909714ed4a91e8d96d67b17e44329e88bc71e0672b529a3fc16be47",
    "99739351315840963011e4c5d8e90ad0bfed3facdcb713fe8f7138fbf01c4c94",
    "14ab53d61880471f66e80183968d97effd5492b406876060e595fcf9682f9295",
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

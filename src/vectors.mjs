// Official RandomX v1.2.1 test vectors (tevador/RandomX src/tests/tests.cpp), key and input as in that file.
export const HASH_VECTORS = [
  { name: 'test a', key: 'test key 000', input: 'This is a test', hash: '639183aae1bf4c9a35884cb46b09cad9175f04efd7684e7262a0ac1c2f0b4e3f' },
  { name: 'test b', key: 'test key 000', input: 'Lorem ipsum dolor sit amet', hash: '300a0adb47603dedb42228ccb2b211104f4da45af709cd7547cd049e9489c969' },
  { name: 'test c', key: 'test key 000', input: 'sed do eiusmod tempor incididunt ut labore et dolore magna aliqua', hash: 'c36d4ed4191e617309867ed66a443be4075014e2b061bcdaf9ce7b721d2b77a8' },
  { name: 'test d', key: 'test key 001', input: 'sed do eiusmod tempor incididunt ut labore et dolore magna aliqua', hash: 'e9ff4503201c0c2cca26d285c93ae883f9b1d30c9eb240b820756f2d5a7905fc' },
  { name: 'test e', key: 'test key 001', inputHex: '0b0b98bea7e805e0010a2126d287a2a0cc833d312cb786385a7c2f9de69d25537f584a9bc9977b00000000666fd8753bf61a8631f12984e3fd44f4014eca629276817b56f32e9b68bd82f416', hash: 'c56414121acda1713c2f2a819d8ae38aed7c80c35c2a769298d34f03833cd5f1' },
];
// Argon2d cache words (u64) for key "test key 000".
export const CACHE_WORDS_000 = [
  [0, 0x191e0e1d23c02186n], [1568413, 0xf1b62fe6210bf8b1n], [33554431, 0x1f47f056d05cd99bn],
];
// First u64 of dataset items for key "test key 000".
export const DATASET_ITEMS_000 = [
  [0, 0x680588a85ae222dbn], [10000000, 0x7943a1f6186ffb72n], [20000000, 0x9035244d718095e1n], [30000000, 0x145a5091f7853099n],
];
// randomx_reciprocal(divisor) vectors.
export const RECIPROCALS = [
  [3, 12297829382473034410n], [13, 11351842506898185609n], [33, 17887751829051686415n], [65537, 18446462603027742720n],
  [15000001, 10316166306300415204n], [3845182035, 10302264209224146340n], [0xffffffff, 9223372039002259456n],
];

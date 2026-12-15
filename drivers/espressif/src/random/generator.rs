use chacha20::{ChaChaCore, KeyIvInit, R20, cipher::StreamCipherCore, variants::Ietf};
use zeroize::Zeroizing;

/// Mix one input and erase the previous key before releasing any bytes.
/// A fresh key for each block permits a fixed counter and nonce (issue 339).
pub(super) fn step(key: &mut [u8; 32], input: &[u8; 32], output: &mut [u8]) {
    for (byte, extra) in key.iter_mut().zip(input) {
        *byte ^= extra;
    }
    let mut block = Zeroizing::new([0; 64]);
    ChaChaCore::<R20, Ietf>::new((&*key).into(), &Default::default())
        .write_keystream_block((&mut *block).into());
    key.copy_from_slice(&block[..32]);
    output.copy_from_slice(&block[32..32 + output.len()]);
}

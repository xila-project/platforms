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

/// Fill `buffer` in blocks of at most 32 bytes. Each block mixes a fresh input
/// and replaces the key. `with_key` holds the lock only while it runs its
/// argument, so `sample` never runs under the lock.
pub(super) fn fill(
    buffer: &mut [u8],
    mut sample: impl FnMut(&mut [u8; 32]),
    with_key: impl Fn(&mut dyn FnMut(&mut [u8; 32])),
) {
    for chunk in buffer.chunks_mut(32) {
        let mut input = Zeroizing::new([0; 32]);
        sample(&mut input);
        with_key(&mut |key| step(key, &input, chunk));
    }
}

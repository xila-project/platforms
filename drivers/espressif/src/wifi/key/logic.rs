//! PBKDF2-HMAC-SHA1 with a given compression function.
//!
//! A word has the byte order of the memory, as in the registers of the
//! accelerator.

pub type State = [u32; 5];
pub type Block = [u32; 16];

pub const BLOCK_SIZE: usize = 64;
/// The longest name that fits in one block with the index of the key part, the
/// end mark and the message length.
pub const MAXIMUM_NAME_SIZE: usize = BLOCK_SIZE - 4 - 1 - 8;

const INITIAL_STATE: State = [
    0x6745_2301_u32.to_be(),
    0xefcd_ab89_u32.to_be(),
    0x98ba_dcfe_u32.to_be(),
    0x1032_5476_u32.to_be(),
    0xc3d2_e1f0_u32.to_be(),
];

fn words(bytes: &[u8; BLOCK_SIZE]) -> Block {
    core::array::from_fn(|index| {
        u32::from_ne_bytes(core::array::from_fn(|byte| bytes[4 * index + byte]))
    })
}

/// The password has at most [`BLOCK_SIZE`] bytes, and the name at most
/// [`MAXIMUM_NAME_SIZE`] bytes.
pub fn derive(
    password: &[u8],
    name: &[u8],
    iterations: u32,
    key: &mut [u8],
    compress: impl Fn(&State, &Block) -> State,
) {
    // Each HMAC starts with one of these two states, so calculate them once.
    let [inner, outer] = [0x36, 0x5c].map(|value| {
        let mut block = [value; BLOCK_SIZE];
        block[..password.len()]
            .iter_mut()
            .zip(password)
            .for_each(|(byte, password)| *byte ^= password);
        compress(&INITIAL_STATE, &words(&block))
    });

    // The last block of a message that is one block and a digest. The first
    // five words are the digest.
    let mut block = [0; 16];
    block[5] = 0x8000_0000_u32.to_be();
    block[15] = (8 * (BLOCK_SIZE as u32 + 20)).to_be();

    for (part, index) in key.chunks_mut(20).zip(1_u32..) {
        let mut message = [0; BLOCK_SIZE];
        let (name_part, end) = message.split_at_mut(name.len());
        name_part.copy_from_slice(name);
        end[..4].copy_from_slice(&index.to_be_bytes());
        end[4] = 0x80;
        let bits = 8 * (BLOCK_SIZE + name.len() + 4) as u32;
        message[BLOCK_SIZE - 4..].copy_from_slice(&bits.to_be_bytes());

        let mut state = compress(&inner, &words(&message));
        let mut sum = [0; 5];
        for iteration in 0..iterations {
            if iteration > 0 {
                state = compress(&inner, &block);
            }
            block[..5].copy_from_slice(&state);
            let digest = compress(&outer, &block);
            block[..5].copy_from_slice(&digest);
            sum.iter_mut()
                .zip(digest)
                .for_each(|(sum, word)| *sum ^= word);
        }
        for (bytes, word) in part.chunks_mut(4).zip(sum) {
            bytes.copy_from_slice(&word.to_ne_bytes()[..bytes.len()]);
        }
    }
}

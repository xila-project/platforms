//! Host test of the WPA2 key calculation, with the software compression
//! function in place of the accelerator.
#[path = "../src/wifi/key/logic.rs"]
mod logic;

use logic::{BLOCK_SIZE, Block, MAXIMUM_NAME_SIZE, State, derive};

fn compress(state: &State, block: &Block) -> State {
    let mut state = state.map(u32::from_be);
    let mut bytes = [0; BLOCK_SIZE];
    for (bytes, word) in bytes.chunks_mut(4).zip(block) {
        bytes.copy_from_slice(&word.to_ne_bytes());
    }
    sha1::block_api::compress(&mut state, &[bytes]);
    state.map(u32::to_be)
}

fn key<const LENGTH: usize>(password: &[u8], name: &[u8], iterations: u32) -> [u8; LENGTH] {
    let mut key = [0; LENGTH];
    derive(password, name, iterations, &mut key, compress);
    key
}

/// The `pbkdf2` crate is the reference. The radio library asks for 32 bytes with
/// 4096 rounds. Its function is general, so other values must agree too.
#[test]
fn key_is_equal_to_the_reference() {
    let text: [u8; BLOCK_SIZE] = core::array::from_fn(|index| index as u8);
    for password in [0, 1, 63, BLOCK_SIZE] {
        for name in [0, 1, 32, MAXIMUM_NAME_SIZE] {
            for iterations in [1, 2, 5, 4096] {
                let (password, name) = (&text[..password], &text[..name]);
                let mut expected = [0; 47];
                pbkdf2::pbkdf2_hmac::<sha1::Sha1>(password, name, iterations, &mut expected);
                assert!(key::<47>(password, name, iterations) == expected);
                assert!(key::<32>(password, name, iterations) == expected[..32]);
                assert!(key::<7>(password, name, iterations) == expected[..7]);
            }
        }
    }
}

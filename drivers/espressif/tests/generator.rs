#[path = "../src/random/generator.rs"]
mod generator;

#[test]
fn the_first_half_replaces_the_key_and_the_second_half_supplies_output() {
    // First ChaCha20 block for the all-zero key and nonce.
    let mut key = [0; 32];
    let mut bytes = [0; 32];
    generator::step(&mut key, &[0; 32], &mut bytes);
    assert_eq!(
        key,
        [
            0x76, 0xb8, 0xe0, 0xad, 0xa0, 0xf1, 0x3d, 0x90, 0x40, 0x5d, 0x6a, 0xe5, 0x53, 0x86,
            0xbd, 0x28, 0xbd, 0xd2, 0x19, 0xb8, 0xa0, 0x8d, 0xed, 0x1a, 0xa8, 0x36, 0xef, 0xcc,
            0x8b, 0x77, 0x0d, 0xc7,
        ]
    );
    assert_eq!(
        bytes,
        [
            0xda, 0x41, 0x59, 0x7c, 0x51, 0x57, 0x48, 0x8d, 0x77, 0x24, 0xe0, 0x3f, 0xb8, 0xd8,
            0x4a, 0x37, 0x6a, 0x43, 0xb8, 0xf4, 0x15, 0x18, 0xa1, 0x1c, 0xc3, 0x87, 0xb6, 0x69,
            0xb2, 0xee, 0x65, 0x86,
        ]
    );
    let previous = key;
    generator::step(&mut key, &[0; 32], &mut bytes[..1]);
    assert_ne!(key, previous);
    assert_ne!(bytes[0], 0xda);
}

#[test]
fn each_seed_chunk_and_each_register_read_affects_the_result() {
    let run = |changed| {
        let mut key = [0; 32];
        let mut output = [0; 32];
        for index in 0..3 {
            generator::step(&mut key, &[u8::from(index == changed); 32], &mut []);
        }
        generator::step(&mut key, &[u8::from(changed == 3); 32], &mut output);
        (key, output)
    };
    let (key, output) = run(4);
    for changed in 0..4 {
        let (other_key, other_output) = run(changed);
        assert_ne!(key, other_key);
        assert_ne!(output, other_output);
    }
}

#[test]
fn a_long_request_uses_one_fresh_key_for_each_block() {
    use std::cell::{Cell, RefCell};
    let key = RefCell::new([0; 32]);
    let samples = Cell::new(0);
    let locks = Cell::new(0);
    let mut buffer = [0; 100];
    generator::fill(
        &mut buffer,
        |input| {
            // A sample must not run while the key is borrowed.
            assert!(key.try_borrow_mut().is_ok());
            samples.set(samples.get() + 1);
            *input = [samples.get() as u8; 32];
        },
        |action| {
            locks.set(locks.get() + 1);
            action(&mut key.borrow_mut());
        },
    );
    assert_eq!((samples.get(), locks.get()), (4, 4));
    assert_ne!(buffer[..32], buffer[32..64]);
    assert_ne!(buffer[64..96], buffer[..32]);
    assert!(buffer[96..].iter().any(|byte| *byte != 0));
}

#![cfg(any(feature = "neural-network", feature = "neural-network-language-model"))]
//! A language model with its key and value caches held as states, through the loader node.
//!
//! The fixture and the expected tokens are described in `fixtures/language-model.md`.
extern crate critical_section;
testing_support::instantiate_global_allocator!();

use device::neural_network::{
    COMPUTE, GET_INPUT_COUNT, GET_OUTPUT_COUNT, LOAD, LoadRequest, SET_INPUT_INDEX,
    SET_OUTPUT_INDEX,
};
use file_system::{AccessFlags, Flags, MemoryDevice, Position};
use virtual_file_system::{File, VirtualFileSystem};

const MODEL: &[u8] = include_bytes!("fixtures/language-model.tflite");
/// Inputs: `tokens`, `input_pos`, four caches, `mask`. Outputs: `logits`, four caches.
const TOKENS: u32 = 0;
const POSITION: u32 = 1;
const MASK: u32 = 6;
const LOGITS: u32 = 0;
const CACHE_LENGTH: usize = 32;
const VOCABULARY: usize = 128;
/// nanoglia's `testdata/language-model/greedy.json`: 16 greedy steps after token 1.
const EXPECTED: [i32; 16] = [
    52, 78, 46, 46, 46, 49, 109, 94, 102, 102, 102, 16, 11, 53, 14, 16,
];

async fn open_model(vfs: &'static VirtualFileSystem, task: task::TaskIdentifier) -> File<'static> {
    let mut file = File::open(vfs, task, "/cpu", Flags::from(AccessFlags::READ_WRITE))
        .await
        .unwrap();
    assert_eq!(file.write(MODEL).await.unwrap(), MODEL.len());
    file
}

async fn write_input(file: &mut File<'_>, index: u32, bytes: &[u8]) {
    file.control(SET_INPUT_INDEX, &index).await.unwrap();
    file.set_position(&Position::Start(0)).await.unwrap();
    assert_eq!(file.write(bytes).await.unwrap(), bytes.len());
}

/// Write the token, its position and the mask of one step, then compute.
async fn step(file: &mut File<'_>, token: i32, position: usize) -> io_error::Result<()> {
    write_input(file, TOKENS, &token.to_le_bytes()).await;
    write_input(file, POSITION, &(position as i32).to_le_bytes()).await;
    let mut mask = [0; CACHE_LENGTH * 4];
    for (index, value) in mask.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let visible = if index <= position {
            0.0
        } else {
            f32::NEG_INFINITY
        };
        *value = f32::to_le_bytes(visible);
    }
    write_input(file, MASK, &mask).await;
    file.control(COMPUTE, &()).await
}

async fn greedy_token(file: &mut File<'_>) -> i32 {
    file.control(SET_OUTPUT_INDEX, &LOGITS).await.unwrap();
    file.set_position(&Position::Start(0)).await.unwrap();
    let mut bytes = [0; VOCABULARY * 4];
    assert_eq!(file.read(&mut bytes).await.unwrap(), bytes.len());
    let logits = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b));
    let mut best = (0, f32::NEG_INFINITY);
    for (token, logit) in logits.enumerate() {
        if logit > best.1 {
            best = (token, logit);
        }
    }
    best.0 as i32
}

async fn generate(file: &mut File<'_>) -> Vec<i32> {
    let mut token = 1;
    let mut tokens = Vec::new();
    for position in 0..EXPECTED.len() {
        step(file, token, position).await.unwrap();
        token = greedy_token(file).await;
        tokens.push(token);
    }
    tokens
}

#[task::test]
async fn language_model_keeps_its_caches_as_states() {
    let tasks = Box::leak(Box::new(task::Manager::new()));
    let users = Box::leak(Box::new(users::Manager::new()));
    let time = Box::leak(Box::new(
        time::Manager::new(&testing_support::TimeDevice).unwrap(),
    ));
    let task = tasks.get_current_task_identifier().await;
    let disk = MemoryDevice::<512>::new_static(64 * 1024);
    little_fs::FileSystem::format(disk, little_fs::Options::new(256)).unwrap();
    let fs = little_fs::FileSystem::new(disk, little_fs::Options::new(256)).unwrap();
    let vfs = Box::leak(Box::new(
        virtual_file_system::initialize(tasks, users, time, fs, 1).unwrap(),
    ));
    drivers_shared::devices::neural_network::mount_loader(
        vfs,
        task,
        "/cpu",
        drivers_shared::devices::neural_network::Target::Cpu,
        256 * 1024,
    )
    .await
    .unwrap();

    // Without states, every cache is an ordinary input that must be written before each step.
    let mut file = open_model(vfs, task).await;
    file.control(LOAD, &LoadRequest::tensorflow_lite())
        .await
        .unwrap();
    assert!(step(&mut file, 1, 0).await.is_err());
    drop(file);

    let mut file = open_model(vfs, task).await;
    let request = LoadRequest::tensorflow_lite().with_flags(LoadRequest::STATES_BY_NAME);
    file.control(LOAD, &request).await.unwrap();
    assert_eq!(file.control(GET_INPUT_COUNT, &()).await.unwrap(), 7);
    assert_eq!(file.control(GET_OUTPUT_COUNT, &()).await.unwrap(), 5);
    assert_eq!(generate(&mut file).await, EXPECTED);
    // A new text starts at position 0 without clearing the caches: the mask hides the rows of
    // the previous text until the new one overwrites them.
    assert_eq!(generate(&mut file).await, EXPECTED);
    drop(file);

    vfs.unmount("/cpu", false).await.unwrap();
}

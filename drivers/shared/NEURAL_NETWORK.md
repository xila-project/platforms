# Nanoglia platform backend

Enable `xila-drivers-shared/neural-network` for the portable Rust kernels. Add
`neural-network-cmsis-nn` or `neural-network-esp-nn` for those accelerated backends.
The `neural-network` feature includes all operators by default (`neural-network-all-ops`);
firmware targeting microcontrollers can use `neural-network-core` and select specific
`nanoglia/op-*` operator features to minimize flash footprint.
Runtime assemblies select a `Target` and register a model at their chosen VFS path:

```rust,ignore
use drivers_shared::devices::neural_network::{self as nn, Global, NanogliaModelBuffer, Target};
use embedded_io_async::Read;

// Aligned &'static model bytes in ROM; weights are borrowed, never copied.
nn::mount_rom(vfs, task, "/devices/nn/model", MODEL, Target::Auto).await?;

// Or allocate an aligned model buffer and read a VFS file directly into it.
let mut model = NanogliaModelBuffer::new_zeroed(model_size, Global)?;
model_file.read_exact(model.as_mut_slice()).await?;
nn::mount_owned_model(vfs, task, "/devices/nn/model", model, Target::Cpu).await?;

// Or mount the runtime loader of the processor, which accepts models up to a
// maximum size, at `/devices/nn/cpu`, and the backend information node.
nn::mount_processor_devices(vfs, task, maximum_model_size).await;
```

`from_rom`, `from_owned_model`, and `from_loader` construct unmounted devices when the assembly needs
separate registration. Caller-owned `model_size` must be checked against resource limits;
model contents are verified by Nanoglia. The shared immutable graph retains the heap model
until the last owner drops. Xila's Arc implementation also supports targets without pointer
atomics. The backend reports only graphs fitting Core's six-dimension VFS metadata layout.

## States and language models

`neural-network-states` lets the loader accept `LoadRequest::STATES_BY_NAME`
(Core decision 0373). The loader then pairs each input with the output of the
same name, for the names that exactly one input and exactly one output have, and
loads the graph with nanoglia's `LoadOptions::with_states`. The key and value
caches of a language model become one state buffer each in the execution
context. They persist between `COMPUTE` commands of the same descriptor, and the
application does not write them. A model without such a pair fails the load with
`InvalidArgument`. Without the feature, the flag fails with `Unsupported`.

To read the names, the loader prepares the graph once, drops it and prepares it
again with the pairs. The first graph block is freed before the second one is
allocated, so the peak memory does not grow. The load takes about twice as long.

`neural-network-language-model` adds the states and the 20 operators of the
language models that nanoglia's `tools/llm-export` recipe writes (llama2.c
checkpoints, int8 weights, float32 activations). The `neural-network` feature
includes both. For stories260K with a cache of 128 positions, measured with
`nanoglia check --states auto` (64-bit build of nanoglia `main` at `3b1405e`,
the code that nanoglia 0.4.0 released):

| Item | Bytes |
| --- | --- |
| Model | 506,768 |
| Graph block | 77,408 |
| Execution context, of which 163,840 for the 10 states | 263,392 |
| During `LOAD`: staged model and nanoglia's copy (#417) | 1,013,536 |

## Backend information node

`mount_processor_devices` registers a read-only text node at `/devices/nn/backend`, which
reports which kernel backends this build includes, fastest first and separated by commas, with no
trailing newline: `esp-nn`, `cmsis-nn` and `kernels` (the portable Rust kernels), for example
`cmsis-nn,kernels`. Writes fail with `Unsupported`. The list does not depend on a loaded model.
For each operator Nanoglia picks the first listed backend that supports it, so the list is what a
model may use rather than what it did use: an integer-only accelerated backend does not run a
float32 model, which falls back to the portable kernels. Applications must treat the node as
optional, since runtimes are free not to mount it.

## Runtime model loading protocol

When a loader device is mounted (for example at `/devices/nn/cpu`), applications dynamically load models:

1. **Open**: opening `/devices/nn/cpu` returns a file descriptor in the *Staging* state.
2. **Write model bytes**: write the raw TensorFlow Lite FlatBuffer sequentially from position 0. Writes must be contiguous; gaps return `InvalidArgument`. Writes exceeding the configured `maximum_model_size` fail with `FileTooLarge`.
3. **Load**: send the `LOAD` control command with a `LoadRequest` (`encoding = 0` for TensorFlow Lite). Nanoglia verifies and instantiates the graph; on success the descriptor transitions to the *Ready* state. Attempting inference commands before `LOAD` or sending a second `LOAD` on a ready handle returns `InvalidState`.
4. **Inference**: the descriptor now behaves as a standard neural network device. Seek to 0, write inputs, issue `COMPUTE`, seek to 0, and read output tensors.
5. **Close**: closing the descriptor deallocates both the model storage and the execution arena.

### Transient memory peak during loading

Nanoglia's aligned [`Block<Global>`](nanoglia::core::Block) currently provides allocation of a new zeroed block (`new_zeroed`) and mutable slice access (`as_mut_slice`), without an in-place adopt mechanism from foreign allocations. When `NanogliaLoader::load` instantiates the backend from Core's `ModelBuffer`, it allocates a new `Block<Global>`, copies the model bytes into it, and immediately drops the Core buffer. Platforms should account for this transient ~2x peak model buffer memory usage during dynamic loading.

Core owns `neural_network::Backend`, `neural_network::Loader`, the VFS commands and per-open protocol state.
This module owns Nanoglia model loading, dynamic loaders, graph sharing, accelerator configuration, arena
creation, tensor views and error conversion. All backend and execution types are concrete:
there is no extra backend box, vtable, model copy or staging tensor allocation.

For both ROM and heap classifier fixtures, opening allocates exactly three blocks: the execution arena,
input-completeness counters and ordinary VFS context. Subsequent write/compute/read calls
allocate nothing. See `neural_network_allocations` for the counted regression test.
Hardware accelerator performance/correctness must still be checked on the selected target;
host tests execute CMSIS-NN's portable implementation.

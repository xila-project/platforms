//! Nanoglia model ownership and accelerator selection for platform assemblies.
use device::neural_network::MAX_TENSOR_RANK;
use device::neural_network::{QuantizationEntry, TensorInfo};
use drivers_neural_network::{LoaderDevice, NeuralNetworkDevice};
use file_system::{BaseOperations, CharacterDevice, Context, MountOperations, Size};
use io_error::{Kind, Result};
use nanoglia::{Encoding, Graph, GraphExecutionContext, GraphHandle, OwnedGraph};
use neural_network::{Backend, LoadOptions, Loader, ModelBuffer as CoreModelBuffer, ModelEncoding};
use portable_atomic_util::Arc;

pub use nanoglia::{Global, Target};
/// Aligned caller-owned Nanoglia storage; a VFS file can be read directly into its mutable slice.
pub type NanogliaModelBuffer = nanoglia::core::Block<Global>;
/// Compatibility alias for [`NanogliaModelBuffer`].
pub type ModelBuffer = NanogliaModelBuffer;
const _: () = assert!(nanoglia::core::MAX_RANK <= MAX_TENSOR_RANK);

/// Shared model owner, portable across targets without pointer atomics via [`Arc`].
#[doc(hidden)]
pub struct SharedGraph<G>(Arc<G>);
// SAFETY: the shared owner always lends the same immutable graph and model storage.
unsafe impl<G: GraphHandle> GraphHandle for SharedGraph<G> {
    type Allocator = G::Allocator;
    fn graph(&self) -> &Graph<'_, Self::Allocator> {
        self.0.graph()
    }
}

/// Prepared Nanoglia model; immutable weights and parameters are shared across opens.
pub struct NanogliaBackend<G = Graph<'static, Global>> {
    graph: Arc<G>,
}

impl<G: GraphHandle<Allocator = Global> + Send + Sync + 'static> Backend for NanogliaBackend<G> {
    type Execution = GraphExecutionContext<SharedGraph<G>, Global>;
    type Input<'a> = nanoglia::TensorMut<'a>;
    type Output<'a> = nanoglia::TensorRef<'a>;
    fn create_execution(&self) -> Result<Self::Execution> {
        GraphExecutionContext::new_in(SharedGraph(self.graph.clone()), Global).map_err(map_error)
    }
    fn owns_execution(&self, execution: &Self::Execution) -> bool {
        Arc::ptr_eq(&execution.graph_handle().0, &self.graph)
    }
    fn input_count(&self) -> usize {
        self.graph.graph().input_count()
    }
    fn output_count(&self) -> usize {
        self.graph.graph().output_count()
    }
    fn input_info(&self, index: usize) -> Result<TensorInfo> {
        Ok(tensor_info(
            self.graph.graph().input(index).map_err(map_error)?,
        ))
    }
    fn output_info(&self, index: usize) -> Result<TensorInfo> {
        Ok(tensor_info(
            self.graph.graph().output(index).map_err(map_error)?,
        ))
    }
    fn input_quantization(&self, tensor: usize, entry: usize) -> Result<QuantizationEntry> {
        quantization(
            self.graph.graph().input(tensor).map_err(map_error)?.quant,
            entry,
        )
    }
    fn output_quantization(&self, tensor: usize, entry: usize) -> Result<QuantizationEntry> {
        quantization(
            self.graph.graph().output(tensor).map_err(map_error)?.quant,
            entry,
        )
    }
    fn input<'a>(
        &self,
        execution: &'a mut Self::Execution,
        index: usize,
    ) -> Result<Self::Input<'a>> {
        execution.input_mut(index).map_err(map_error)
    }
    fn output<'a>(&self, execution: &'a Self::Execution, index: usize) -> Result<Self::Output<'a>> {
        execution.output(index).map_err(map_error)
    }
    fn compute(&self, execution: &mut Self::Execution) -> Result<()> {
        execution.compute().map_err(map_error)
    }
    #[cfg(feature = "neural-network-states")]
    fn is_state_input(&self, index: usize) -> bool {
        self.graph
            .graph()
            .states()
            .any(|state| state.input == index)
    }
}

/// Construct a VFS device borrowing aligned ROM bytes without copying weights.
pub fn from_rom(
    model: &'static [u8],
    target: Target,
) -> Result<NeuralNetworkDevice<NanogliaBackend>> {
    if !(model.as_ptr() as usize).is_multiple_of(nanoglia::core::ALIGN) {
        return Err(Kind::InvalidArgument);
    }
    let graph = Graph::load(&[model], Encoding::TensorFlowLite, target).map_err(map_error)?;
    Ok(NeuralNetworkDevice::new(NanogliaBackend {
        graph: Arc::new(graph),
    }))
}

/// Construct a VFS device taking an aligned file/model allocation without copying it.
pub fn from_owned_model(
    model: ModelBuffer,
    target: Target,
) -> Result<NeuralNetworkDevice<NanogliaBackend<OwnedGraph<Global>>>> {
    let graph =
        OwnedGraph::load_in(model, Encoding::TensorFlowLite, target, Global).map_err(map_error)?;
    Ok(NeuralNetworkDevice::new(NanogliaBackend {
        graph: Arc::new(graph),
    }))
}

/// Register a ROM-backed NN node from a platform's runtime assembly.
pub async fn mount_rom(
    vfs: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    path: impl AsRef<file_system::Path>,
    model: &'static [u8],
    target: Target,
) -> io_error::Result<()> {
    vfs.mount_character_device(task, path, from_rom(model, target)?)
        .await
}

/// Register an owned-model NN node from a platform's runtime assembly.
pub async fn mount_owned_model(
    vfs: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    path: impl AsRef<file_system::Path>,
    model: ModelBuffer,
    target: Target,
) -> io_error::Result<()> {
    vfs.mount_character_device(task, path, from_owned_model(model, target)?)
        .await
}

/// Runtime model loader producing Nanoglia backends.
#[derive(Clone, Copy, Debug)]
pub struct NanogliaLoader {
    pub target: Target,
    pub maximum_model_size: usize,
}

impl NanogliaLoader {
    /// Create a new loader for the given execution target and maximum accepted model size.
    pub const fn new(target: Target, maximum_model_size: usize) -> Self {
        Self {
            target,
            maximum_model_size,
        }
    }
}

impl Loader for NanogliaLoader {
    type Backend = NanogliaBackend<OwnedGraph<Global>>;

    /// Parse, verify, and instantiate an inference backend from an owned aligned model buffer.
    ///
    /// # Memory usage
    /// Nanoglia's [`nanoglia::core::Block`] only offers allocation of a new zeroed block (`new_zeroed`)
    /// and mutable slice access. Consequently, `load` must allocate a new block and copy the bytes
    /// from the incoming [`CoreModelBuffer`] before dropping it, causing a transient ~2x peak memory
    /// consumption during model loading.
    ///
    /// # States
    /// With [`LoadOptions::states_by_name`] and the `neural-network-states` feature, the loader
    /// prepares the graph once to read the names of its inputs and outputs, drops it, and
    /// prepares it again with the pairs as states (see [`state_pairs`]). The first graph is freed
    /// before the second one is allocated, so the peak memory does not grow; the load takes about
    /// twice the time. Without the feature, the option fails with [`Kind::Unsupported`].
    fn load(
        &self,
        encoding: ModelEncoding,
        options: LoadOptions,
        model: CoreModelBuffer,
    ) -> Result<Self::Backend> {
        if encoding != ModelEncoding::TensorFlowLite {
            return Err(Kind::Unsupported);
        }
        if options.states_by_name && !cfg!(feature = "neural-network-states") {
            return Err(Kind::Unsupported);
        }
        let mut block = NanogliaModelBuffer::new_zeroed(model.len(), Global).map_err(map_error)?;
        block.as_mut_slice().copy_from_slice(&model);
        drop(model);
        #[cfg(feature = "neural-network-states")]
        if options.states_by_name {
            return load_with_states(block, self.target);
        }
        let graph = OwnedGraph::load_in(block, Encoding::TensorFlowLite, self.target, Global)
            .map_err(map_error)?;
        Ok(NanogliaBackend {
            graph: Arc::new(graph),
        })
    }

    fn maximum_model_size(&self) -> usize {
        self.maximum_model_size
    }
}

/// Prepare `model` with each input and the output of the same name as a state.
#[cfg(feature = "neural-network-states")]
fn load_with_states(
    model: NanogliaModelBuffer,
    target: Target,
) -> Result<NanogliaBackend<OwnedGraph<Global>>> {
    let pairs = {
        let probe = Graph::load_in(
            &[model.as_slice()],
            Encoding::TensorFlowLite,
            target,
            Global,
        )
        .map_err(map_error)?;
        state_pairs(&probe)
    };
    // A model without such a pair cannot hold states: report the mistake instead of loading a
    // graph that forgets its caches.
    if pairs.is_empty() {
        return Err(Kind::InvalidArgument);
    }
    let options = nanoglia::LoadOptions::new().with_states(&pairs);
    let graph =
        OwnedGraph::load_with_options(model, Encoding::TensorFlowLite, target, options, Global)
            .map_err(map_error)?;
    Ok(NanogliaBackend {
        graph: Arc::new(graph),
    })
}

/// Pair each input with the output of the same name, for the names that exactly one input and
/// exactly one output have, as `nanoglia check --states auto` does. Unnamed tensors and shared
/// names are skipped: they do not tell which tensors to pair.
#[cfg(feature = "neural-network-states")]
fn state_pairs<A: nanoglia::Allocator>(
    graph: &Graph<'_, A>,
) -> alloc::vec::Vec<nanoglia::StatePair> {
    let input_name = |index| graph.input(index).map_or("", |desc| desc.name);
    let output_name = |index| graph.output(index).map_or("", |desc| desc.name);
    let mut pairs = alloc::vec::Vec::new();
    for input in 0..graph.input_count() {
        let name = input_name(input);
        if name.is_empty()
            || (0..graph.input_count())
                .filter(|&other| input_name(other) == name)
                .count()
                != 1
        {
            continue;
        }
        let mut outputs = (0..graph.output_count()).filter(|&output| output_name(output) == name);
        if let (Some(output), None) = (outputs.next(), outputs.next()) {
            pairs.push(nanoglia::StatePair { input, output });
        }
    }
    pairs
}

/// Construct a VFS device providing dynamic model loading.
pub fn from_loader(target: Target, maximum_model_size: usize) -> LoaderDevice<NanogliaLoader> {
    LoaderDevice::new(NanogliaLoader::new(target, maximum_model_size))
}

/// Register a dynamic model loader NN node from a platform's runtime assembly.
pub async fn mount_loader(
    vfs: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    path: impl AsRef<file_system::Path>,
    target: Target,
    maximum_model_size: usize,
) -> io_error::Result<()> {
    vfs.mount_character_device(task, path, from_loader(target, maximum_model_size))
        .await
}

/// Mounts the model loader of the processor at `/devices/nn/cpu` and the backend
/// names at `/devices/nn/backend`.
pub async fn mount_processor_devices(
    vfs: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    maximum_model_size: usize,
) {
    virtual_file_system::hierarchy::ignore_already_exists_error(
        vfs.create_directory(task, &"/devices/nn").await,
    )
    .expect("Failed to create the neural network device directory");
    mount_loader(
        vfs,
        task,
        "/devices/nn/cpu",
        Target::Cpu,
        maximum_model_size,
    )
    .await
    .expect("Failed to mount the neural network loader");
    mount_backend_information(vfs, task, "/devices/nn/backend")
        .await
        .expect("Failed to mount the neural network backend information");
}

/// Names of the kernel backends compiled into this build, fastest first, separated by commas
/// (for example `cmsis-nn,kernels`).
///
/// For every operator Nanoglia uses the first backend that supports it, so the list is what a
/// model may use, not a promise that every operator runs on the first entry: a float32 model on a
/// build with an integer-only accelerated backend still runs on the portable Rust kernels.
pub fn backend_names() -> alloc::string::String {
    let mut names = alloc::string::String::new();
    for backend in nanoglia::Registry::default().backends() {
        if !names.is_empty() {
            names.push(',');
        }
        names.push_str(backend.name());
    }
    names
}

/// Read-only character device whose content is the [`backend_names`] text, without a trailing
/// newline. It does not depend on a loaded model, so it can be read at any time and independently
/// of the loader or model devices.
pub struct BackendInformationDevice;

impl BaseOperations for BackendInformationDevice {
    fn read(
        &self,
        _context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        buffer: &mut [u8],
        absolute_position: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| {
            let names = backend_names();
            let remaining = names
                .as_bytes()
                .get(usize::try_from(absolute_position).unwrap_or(usize::MAX)..)
                .unwrap_or(&[]);
            let length = remaining.len().min(buffer.len());
            buffer[..length].copy_from_slice(&remaining[..length]);
            Ok(length)
        })
    }

    fn write(
        &self,
        _context: &mut Context,
        _cx: &mut core::task::Context<'_>,
        _buffer: &[u8],
        _absolute_position: Size,
    ) -> core::task::Poll<Result<usize>> {
        file_system::ready(|| Err(Kind::Unsupported))
    }

    fn clone_context(&self, _context: &Context) -> Result<Context> {
        Ok(Context::new::<()>(None))
    }
}

impl MountOperations for BackendInformationDevice {
    fn unmount(&self) -> Result<()> {
        Ok(())
    }
}

impl CharacterDevice for BackendInformationDevice {}

/// Register the read-only backend information node (conventionally `/devices/nn/backend`).
pub async fn mount_backend_information(
    vfs: &virtual_file_system::VirtualFileSystem,
    task: task::TaskIdentifier,
    path: impl AsRef<file_system::Path>,
) -> io_error::Result<()> {
    vfs.mount_character_device(task, path, BackendInformationDevice)
        .await
}

fn quantization(quant: nanoglia::Quantization<'_>, index: usize) -> Result<QuantizationEntry> {
    Ok(QuantizationEntry {
        scale: quant.scale.get(index).ok_or(Kind::InvalidArgument)?,
        reserved: 0,
        zero_point: quant.zero_point.get(index).ok_or(Kind::InvalidArgument)?,
    })
}

fn tensor_info(desc: nanoglia::TensorDesc<'_>) -> TensorInfo {
    let mut dimensions = [0; MAX_TENSOR_RANK];
    let dims = desc.dims.as_slice();
    dimensions[..dims.len()].copy_from_slice(dims);
    TensorInfo {
        data_type: desc.dtype as u32,
        rank: dims.len() as u32,
        dimensions,
        byte_len: desc.byte_len().unwrap_or(0).min(u32::MAX as usize) as u32,
        quantization_axis: if desc.quant.is_quantized() {
            desc.quant.axis
        } else {
            -1
        },
        quantization_count: desc.quant.scale.len().min(u32::MAX as usize) as u32,
    }
}

fn map_error(error: nanoglia::Error) -> io_error::Kind {
    match error.code {
        nanoglia::ErrorCode::InvalidArgument => io_error::Kind::InvalidArgument,
        nanoglia::ErrorCode::InvalidEncoding => io_error::Kind::InvalidData,
        nanoglia::ErrorCode::TooLarge => io_error::Kind::OutOfMemory,
        nanoglia::ErrorCode::NotFound => io_error::Kind::NotFound,
        nanoglia::ErrorCode::UnsupportedOperation => io_error::Kind::Unsupported,
        nanoglia::ErrorCode::Security => io_error::Kind::PermissionDenied,
        nanoglia::ErrorCode::Timeout => io_error::Kind::TimedOut,
        nanoglia::ErrorCode::RuntimeError | nanoglia::ErrorCode::Unknown => {
            io_error::Kind::InputOutput
        }
    }
}

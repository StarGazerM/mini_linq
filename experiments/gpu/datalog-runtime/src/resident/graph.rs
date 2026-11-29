//! One CUDA graph per resident SCC: kernels captured into an outer graph and
//! nested conditional WHILE/IF bodies. Conditions are set on the device from
//! device words, so the host submits the SCC once and never observes it.
//! Capture uses thread-local mode: a synchronization, host read or pool
//! allocation inside a body fails the build instead of entering the graph.
use crate::{Pool, Result};
use cuda_core::{sys as cu, CudaModule, IntoResult};
use cuda_core::simt::CudaStream;
use std::{ffi::c_void, ptr, sync::Arc};

/// `value = (*error == 0) && (*w0 != 0 || *w1 != 0)`, null words ignored.
/// `cudaGraphSetConditional` is a driver-resolved device builtin, so this one
/// setter is PTX (nvcc 13.0 `-arch=compute_89 -ptx` of the CUDA C below).
/// ```c
/// extern "C" __global__ void cq_cond_set(cudaGraphConditionalHandle h, const unsigned long long *w0,
///     const unsigned long long *w1, const unsigned int *error) {
///     unsigned v = (error == 0 || *error == 0) && ((w0 && *w0 != 0) || (w1 && *w1 != 0));
///     cudaGraphSetConditional(h, v);
/// }
/// ```
const SETTER_PTX: &str = r#"
.version 9.0
.target sm_89
.address_size 64
.extern .func cudaGraphSetConditional
(
	.param .b64 cudaGraphSetConditional_param_0,
	.param .b32 cudaGraphSetConditional_param_1
)
;
.visible .entry cq_cond_set(
	.param .u64 cq_cond_set_param_0,
	.param .u64 cq_cond_set_param_1,
	.param .u64 cq_cond_set_param_2,
	.param .u64 cq_cond_set_param_3
)
{
	.reg .pred 	%p<7>;
	.reg .b32 	%r<8>;
	.reg .b64 	%rd<10>;
	ld.param.u64 	%rd1, [cq_cond_set_param_0];
	ld.param.u64 	%rd2, [cq_cond_set_param_1];
	ld.param.u64 	%rd3, [cq_cond_set_param_2];
	ld.param.u64 	%rd4, [cq_cond_set_param_3];
	setp.eq.s64 	%p1, %rd4, 0;
	@%p1 bra 	$L__BB0_2;
	cvta.to.global.u64 	%rd5, %rd4;
	ld.global.u32 	%r4, [%rd5];
	setp.ne.s32 	%p2, %r4, 0;
	mov.u32 	%r7, 0;
	@%p2 bra 	$L__BB0_6;
$L__BB0_2:
	setp.eq.s64 	%p3, %rd2, 0;
	@%p3 bra 	$L__BB0_4;
	cvta.to.global.u64 	%rd6, %rd2;
	ld.global.u64 	%rd7, [%rd6];
	setp.ne.s64 	%p4, %rd7, 0;
	mov.u32 	%r7, 1;
	@%p4 bra 	$L__BB0_6;
$L__BB0_4:
	setp.eq.s64 	%p5, %rd3, 0;
	mov.u32 	%r7, 0;
	@%p5 bra 	$L__BB0_6;
	cvta.to.global.u64 	%rd8, %rd3;
	ld.global.u64 	%rd9, [%rd8];
	setp.ne.s64 	%p6, %rd9, 0;
	selp.u32 	%r7, 1, 0, %p6;
$L__BB0_6:
	{
	.param .b64 param0;
	st.param.b64 	[param0+0], %rd1;
	.param .b32 param1;
	st.param.b32 	[param1+0], %r7;
	call.uni
	cudaGraphSetConditional,
	(
	param0,
	param1
	);
	}
	ret;
}
"#;

/// A conditional handle of the graph that contains its node. Its value is
/// reset to zero on every launch (`CU_GRAPH_COND_ASSIGN_DEFAULT`); only a
/// device setter changes it.
pub struct Condition(cu::CUgraphConditionalHandle);

struct Builder {
    streams: Vec<Arc<CudaStream>>,
    ctx: cu::CUcontext,
    setter: cu::CUfunction,
}

/// The capture position of one graph or conditional body.
pub struct Scope<'a> {
    builder: &'a Builder,
    depth: usize,
}

impl Scope<'_> {
    /// Launch work for this scope on this stream; it is captured, not run.
    pub fn stream(&self) -> &Arc<CudaStream> {
        &self.builder.streams[self.depth]
    }

    fn capture(&self) -> Result<(cu::CUgraph, *const cu::CUgraphNode, *const cu::CUgraphEdgeData, usize)> {
        let (mut status, mut id, mut graph) = (0, 0, ptr::null_mut());
        let (mut deps, mut edges, mut n) = (ptr::null(), ptr::null(), 0usize);
        // SAFETY: the stream is capturing into this scope's graph.
        unsafe {
            cu::cuStreamGetCaptureInfo_v3(self.stream().cu_stream(), &mut status, &mut id, &mut graph,
                &mut deps, &mut edges, &mut n).result()?;
        }
        if status != cu::CUstreamCaptureStatus_enum_CU_STREAM_CAPTURE_STATUS_ACTIVE {
            return Err("resident graph scope is not capturing".into());
        }
        Ok((graph, deps, edges, n))
    }

    /// A new handle for exactly one conditional node in this scope.
    pub fn condition(&self) -> Result<Condition> {
        let (graph, ..) = self.capture()?;
        let mut handle = 0;
        // SAFETY: the graph is live and belongs to the builder's context.
        unsafe {
            cu::cuGraphConditionalHandleCreate(&mut handle, graph, self.builder.ctx, 0, cu::CU_GRAPH_COND_ASSIGN_DEFAULT)
                .result()?;
        }
        Ok(Condition(handle))
    }

    /// Set `condition` on the device after this scope's preceding work.
    pub fn set(&self, condition: &Condition, w0: *const u64, w1: *const u64, error: *const super::ErrorRecord) -> Result<()> {
        let mut args: [*mut c_void; 4] = [
            (&raw const condition.0).cast_mut().cast(),
            (&raw const w0).cast_mut().cast(),
            (&raw const w1).cast_mut().cast(),
            (&raw const error).cast_mut().cast(),
        ];
        // SAFETY: the setter's four parameters match `args`; the driver
        // copies them at capture.
        unsafe {
            cu::cuLaunchKernel(self.builder.setter, 1, 1, 1, 1, 1, 1, 0, self.stream().cu_stream(),
                args.as_mut_ptr(), ptr::null_mut()).result()?;
        }
        Ok(())
    }

    /// Repeat `body` while `condition` is nonzero, tested before each pass.
    pub fn while_loop(&self, condition: &Condition, body: impl FnOnce(&Scope<'_>) -> Result<()>) -> Result<()> {
        self.conditional(condition, cu::CUgraphConditionalNodeType_enum_CU_GRAPH_COND_TYPE_WHILE, body)
    }

    /// Run `body` once if `condition` is nonzero.
    pub fn when(&self, condition: &Condition, body: impl FnOnce(&Scope<'_>) -> Result<()>) -> Result<()> {
        self.conditional(condition, cu::CUgraphConditionalNodeType_enum_CU_GRAPH_COND_TYPE_IF, body)
    }

    fn conditional(
        &self, condition: &Condition, kind: cu::CUgraphConditionalNodeType,
        body: impl FnOnce(&Scope<'_>) -> Result<()>,
    ) -> Result<()> {
        let inner = self.depth + 1;
        let stream = self.builder.streams.get(inner).ok_or("resident graph nesting exceeds its streams")?;
        let (graph, deps, edges, n) = self.capture()?;
        // SAFETY: zero is the documented initial state of node parameters.
        let mut params: cu::CUgraphNodeParams = unsafe { std::mem::zeroed() };
        params.type_ = cu::CUgraphNodeType_enum_CU_GRAPH_NODE_TYPE_CONDITIONAL;
        params.__bindgen_anon_1.conditional = cu::CUDA_CONDITIONAL_NODE_PARAMS {
            handle: condition.0, type_: kind, size: 1, phGraph_out: ptr::null_mut(), ctx: self.builder.ctx,
        };
        let mut node = ptr::null_mut();
        // SAFETY: dependencies come from this capture; the driver fills the body.
        let child = unsafe {
            cu::cuGraphAddNode_v2(&mut node, graph, deps, edges, n, &mut params).result()?;
            cu::cuStreamUpdateCaptureDependencies_v2(self.stream().cu_stream(), &mut node, ptr::null(), 1,
                cu::CUstreamUpdateCaptureDependencies_flags_enum_CU_STREAM_SET_CAPTURE_DEPENDENCIES).result()?;
            *params.__bindgen_anon_1.conditional.phGraph_out
        };
        capture_into(stream, child, || body(&Scope { builder: self.builder, depth: inner }))
    }
}

fn capture_into(stream: &CudaStream, graph: cu::CUgraph, body: impl FnOnce() -> Result<()>) -> Result<()> {
    // SAFETY: `graph` is live and owned by the caller; the stream is idle.
    unsafe {
        cu::cuStreamBeginCaptureToGraph(stream.cu_stream(), graph, ptr::null(), ptr::null(), 0,
            cu::CUstreamCaptureMode_enum_CU_STREAM_CAPTURE_MODE_THREAD_LOCAL).result()?;
    }
    let result = body();
    let mut out = ptr::null_mut();
    // SAFETY: ends the capture begun above, also after a failed body.
    let ended = unsafe { cu::cuStreamEndCapture(stream.cu_stream(), &mut out).result() };
    result?;
    ended?;
    Ok(())
}

/// An instantiated SCC graph. Its kernel arguments are stable device
/// addresses; reset their records before a launch, never between nodes.
pub struct SccGraph {
    graph: cu::CUgraph,
    exec: cu::CUgraphExec,
    _setter: Arc<CudaModule>,
}

impl SccGraph {
    /// Capture `body` into a new graph with up to `nesting` conditional
    /// levels, then instantiate it. Nothing runs until [`Self::launch`].
    pub fn build(pool: &Arc<Pool>, nesting: usize, body: impl FnOnce(&Scope<'_>) -> Result<()>) -> Result<Self> {
        let context = pool.context();
        context.bind_to_thread()?;
        let module = context.load_module_from_ptx_src(SETTER_PTX)?;
        let setter = module.load_function("cq_cond_set")?;
        let streams = (0..=nesting).map(|_| context.new_stream()).collect::<std::result::Result<Vec<_>, _>>()?;
        // SAFETY: the function handle lives as long as `module`, held below.
        let builder = Builder { streams, ctx: context.cu_ctx(), setter: unsafe { setter.cu_function() } };
        let mut graph = ptr::null_mut();
        // SAFETY: plain graph creation; destroyed on every exit path but one (below).
        unsafe { cu::cuGraphCreate(&mut graph, 0).result()?; }
        let captured = capture_into(&builder.streams[0], graph, || body(&Scope { builder: &builder, depth: 0 }));
        if let Err(e) = captured {
            // A failed or invalidated capture (also of a nested conditional
            // body) leaves the graph in a state the driver does not define:
            // destroying it crashed in libcuda (R11Counted4, segv-gdb). Leak
            // this one setup-time graph and report the capture error.
            return Err(format!("resident graph capture failed (graph not destroyed): {e}").into());
        }
        let mut exec = ptr::null_mut();
        // SAFETY: a complete graph from a finished capture.
        match unsafe { cu::cuGraphInstantiateWithFlags(&mut exec, graph, 0).result() } {
            Ok(()) => Ok(Self { graph, exec, _setter: module }),
            Err(e) => {
                // SAFETY: a complete graph that no exec references.
                unsafe { cu::cuGraphDestroy(graph); }
                Err(e.into())
            }
        }
    }

    /// The SCC's single host submission.
    pub fn launch(&self, stream: &CudaStream) -> Result<()> {
        // SAFETY: the exec and every captured device address are live.
        unsafe { cu::cuGraphLaunch(self.exec, stream.cu_stream()).result()?; }
        Ok(())
    }
}

impl Drop for SccGraph {
    fn drop(&mut self) {
        // SAFETY: owned handles; launches are stream ordered before reuse of
        // their records, and destruction waits for none of them.
        unsafe {
            cu::cuGraphExecDestroy(self.exec);
            cu::cuGraphDestroy(self.graph);
        }
    }
}

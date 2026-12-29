module std.batch_gpu
import std.batch
import std.native_os

native {
    trust "dlm.gpu.v1";
    extern "C" fn dlm_gpu_open(frames: U32, words: U32) -> OpaqueHandle from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_close(stream: OpaqueHandle) -> Unit from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_width(stream: OpaqueHandle) -> U32 from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_supports(stream: OpaqueHandle, mode: U32) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_kernel(stream: OpaqueHandle, code: Ptr<U8>, bytes: USize, mode: U32, inputs: U32, params: U32, subgroup: Bool) -> U32 from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_resize(stream: OpaqueHandle, slot: U32, words: U32) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_route(stream: OpaqueHandle, measured: Bool, n: U32) -> U32 from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_pending(stream: OpaqueHandle) -> U32 from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_begin(stream: OpaqueHandle) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_cancel(stream: OpaqueHandle) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_upload(stream: OpaqueHandle, slot: U32, src: Ptr<U32>, count: USize) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_copy(stream: OpaqueHandle, src: U32, first: U32, dst: U32, at: U32, count: U32) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_dispatch(stream: OpaqueHandle, kernel_: U32, count: U32, src: Ptr<U32>, inputs: USize, dst: U32, args: Ptr<U32>, params: USize) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_download(stream: OpaqueHandle, slot: U32, start: U32, count: U32) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_submit(stream: OpaqueHandle) -> U64 from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_wait(stream: OpaqueHandle, ticket: U64, ns: U64) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_read(stream: OpaqueHandle, ticket: U64, start: U32, dst: Ptr<U32>, count: USize) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);
    extern "C" fn dlm_gpu_discard(stream: OpaqueHandle, ticket: U64) -> Bool from "dlm.gpu.v1" guarantees(NoUnwind);

    record BatchGpu repr(C) { inner: Resource<OpaqueHandle,gpu_close>; }
    record BatchDrawKernels repr(C) { reduce: U32; scan: U32; compact: U32; }
    record BatchDrawSlots repr(C) { choices: U32; counts: U32; prefix: U32; instances: U32; command: U32; }

    unsafe fn gpu_close(stream: &mut OpaqueHandle) -> Unit guarantees(NoUnwind) {
        dlm_gpu_close(*stream);
    }

    fn gpu_open(frames: U32, staging_words: U32) -> BatchGpu {
        unsafe { return BatchGpu(resource(dlm_gpu_open(frames,staging_words))); }
    }

    fn gpu_ready(g: &BatchGpu) -> Bool {
        return *resource_get(&g.inner) != handle(null<U8>());
    }

    fn gpu_subgroup_width(g: &BatchGpu) -> U32 {
        unsafe { return dlm_gpu_width(*resource_get(&g.inner)); }
    }

    fn gpu_subgroup_supported(g: &BatchGpu, mode: U32) -> Bool {
        unsafe { return dlm_gpu_supports(*resource_get(&g.inner),mode); }
    }

    // Only validated DLM SPIR-V with matching ABI. Modes 0..4 are map, mask, reduce, scan, compact.
    unsafe fn gpu_kernel(g: &mut BatchGpu, code: Slice<U8>, mode: U32, inputs: U32, params: U32, subgroup: Bool) -> U32 {
        return dlm_gpu_kernel(*resource_get(&g.inner),data(code),len(code),mode,inputs,params,subgroup);
    }

    // Growth discards the old contents. Zero detaches a slot even while a queued frame still uses it.
    fn gpu_storage(g: &mut BatchGpu, slot: U32, words: U32) -> Bool {
        unsafe { return dlm_gpu_resize(*resource_get(&g.inner),slot,words); }
    }

    fn gpu_begin(g: &mut BatchGpu) -> Bool {
        unsafe { return dlm_gpu_begin(*resource_get(&g.inner)); }
    }

    fn gpu_cancel(g: &mut BatchGpu) -> Bool {
        unsafe { return dlm_gpu_cancel(*resource_get(&g.inner)); }
    }

    fn gpu_upload(g: &mut BatchGpu, slot: U32, src: Slice<U32>) -> Bool {
        unsafe { return dlm_gpu_upload(*resource_get(&g.inner),slot,data(src),len(src)); }
    }

    fn gpu_copy(g: &mut BatchGpu, src: U32, first: U32, dst: U32, at: U32, count: U32) -> Bool {
        unsafe { return dlm_gpu_copy(*resource_get(&g.inner),src,first,dst,at,count); }
    }

    fn gpu_dispatch(g: &mut BatchGpu, program: U32, n: U32, inputs: Slice<U32>, dst: U32, args: Slice<U32>) -> Bool {
        unsafe { return dlm_gpu_dispatch(*resource_get(&g.inner),program,n,data(inputs),len(inputs),dst,data(args),len(args)); }
    }

    fn gpu_download(g: &mut BatchGpu, slot: U32, start: U32, count: U32) -> Bool {
        unsafe { return dlm_gpu_download(*resource_get(&g.inner),slot,start,count); }
    }

    fn gpu_submit(g: &mut BatchGpu) -> U64 {
        unsafe { return dlm_gpu_submit(*resource_get(&g.inner)); }
    }

    fn gpu_wait(g: &mut BatchGpu, ticket: U64, timeout_ns: U64) -> Bool {
        unsafe { return dlm_gpu_wait(*resource_get(&g.inner),ticket,timeout_ns); }
    }

    fn gpu_read(g: &mut BatchGpu, ticket: U64, start: U32, dst: MutSlice<U32>) -> Bool {
        unsafe { return dlm_gpu_read(*resource_get(&g.inner),ticket,start,data(dst),len(dst)); }
    }

    fn gpu_discard(g: &mut BatchGpu, ticket: U64) -> Bool {
        unsafe { return dlm_gpu_discard(*resource_get(&g.inner),ticket); }
    }

    fn gpu_draw_slots_valid(slots: BatchDrawSlots) -> Bool {
        let ids: Array<U32,5> = array<Array<U32,5>>(slots.choices,slots.counts,slots.prefix,slots.instances,slots.command);
        for i in 0..5 {
            if ids[i] >= 32 { return false; }
            for j in 0..i { if ids[i] == ids[j] { return false; } }
        }
        return true;
    }

    fn gpu_draw_storage(g: &mut BatchGpu, slots: BatchDrawSlots, n: U32) -> Bool {
        if n > 4096 || !gpu_draw_slots_valid(slots) { return false; }
        if n == 0 { return gpu_storage(g,slots.command,5); }
        let blocks: U32 = (n + 63) / 64;
        return gpu_storage(g,slots.choices,n) && gpu_storage(g,slots.counts,blocks)
            && gpu_storage(g,slots.prefix,blocks + 1) && gpu_storage(g,slots.instances,n)
            && gpu_storage(g,slots.command,5);
    }

    // One U32 LOD per non-cluster instance from selectLod. The only CPU input per draw is its template.
    // On failure cancel the recording, including any preceding passes.
    fn gpu_emit_draw(g: &mut BatchGpu, k: BatchDrawKernels, slots: BatchDrawSlots, n: U32, lod: U32,
                     base: U32, draw: BatchDrawIndexed) -> Bool {
        if n > 4096 || !gpu_draw_slots_valid(slots) || (n != 0 && (n - 1) > (U32(4294967295) - base) / 16) { return false; }
        let command: Array<U32,5> = array<Array<U32,5>>(draw.indexCount,0,draw.firstIndex,draw.vertexOffsetBits,draw.firstInstance);
        if !gpu_upload(g,slots.command,slice(&command,0,5)) { return false; }
        if n == 0 { return gpu_upload(g,slots.instances,slice(&command,0,0)); }
        let blocks: U32 = (n + 63) / 64;
        let args: Array<U32,4> = array<Array<U32,4>>(lod,U32(4294967295) - lod,base,16);
        let inputs: Array<U32,3> = array<Array<U32,3>>(slots.choices,slots.prefix,slots.counts);
        return gpu_dispatch(g,k.reduce,n,slice(&inputs,0,1),slots.counts,slice(&args,0,2))
            && gpu_dispatch(g,k.scan,blocks,slice(&inputs,2,1),slots.prefix,slice(&args,0,0))
            && gpu_dispatch(g,k.compact,n,slice(&inputs,0,2),slots.instances,slice(&args,0,4))
            && gpu_copy(g,slots.prefix,blocks,slots.command,1,1);
    }

    record BatchDrawJob repr(C) {
        n: U32; lod: U32; base: U32; draw: BatchDrawIndexed;
        resident: Bool; readback: Bool;
    }

    record BatchDrawCost repr(C) { cpu_ns: U64; gpu_ns: U64; samples: U32; }
    record BatchDrawProfile repr(C) { costs: Array<BatchDrawCost,104>; }

    fn gpu_queue_depth(g: &mut BatchGpu) -> U32 {
        unsafe { return dlm_gpu_pending(*resource_get(&g.inner)); }
    }

    fn gpu_draw_bucket(job: BatchDrawJob, queued: U32) -> USize {
        let mut size: U32 = 1;
        let mut bin: USize = 0;
        while size < job.n && size < 4096 {
            size = size * 2;
            bin = bin + 1;
        }
        if job.resident { bin = bin + 13; }
        if job.readback { bin = bin + 26; }
        if queued != 0 { bin = bin + 52; }
        return bin;
    }

    // A paired sample covers identical input and output placement. Ignore invalid clocks.
    fn gpu_observe_draw(profile: &mut BatchDrawProfile, job: BatchDrawJob, queued: U32, cpu: U64, gpu: U64) -> Bool {
        if job.n == 0 || job.n > 4096 || cpu == 0 || gpu == 0 { return false; }
        let bin: USize = gpu_draw_bucket(job,queued);
        let cost: BatchDrawCost = profile.costs[bin];
        if cost.samples == 0 {
            profile.costs[bin] = BatchDrawCost(cpu,gpu,1);
        } else {
            profile.costs[bin].cpu_ns = cost.cpu_ns - cost.cpu_ns / 4 + cpu / 4;
            profile.costs[bin].gpu_ns = cost.gpu_ns - cost.gpu_ns / 4 + gpu / 4;
            if cost.samples < 4294967295 { profile.costs[bin].samples = cost.samples + 1; }
        }
        return true;
    }

    // 0 unavailable, 1 CPU, 2 GPU. Automatic mode requires a measured margin.
    fn gpu_draw_route(g: &mut BatchGpu, profile: &BatchDrawProfile, job: BatchDrawJob) -> U32 {
        let depth: U32 = gpu_queue_depth(g);
        let cost: BatchDrawCost = profile.costs[gpu_draw_bucket(job,depth)];
        let faster: Bool = job.n != 0 && cost.samples >= 4 && cost.gpu_ns < cost.cpu_ns - cost.cpu_ns / 10;
        unsafe { return dlm_gpu_route(*resource_get(&g.inner),faster,job.n); }
    }

    fn gpu_download_draw(g: &mut BatchGpu, slots: BatchDrawSlots, n: U32) -> Bool {
        return gpu_download(g,slots.command,0,5) && gpu_download(g,slots.instances,0,n);
    }

    fn gpu_submit_draw(g: &mut BatchGpu, k: BatchDrawKernels, slots: BatchDrawSlots,
                       job: BatchDrawJob, choices: &Buffer<U32>) -> U64 {
        if (!job.resident && USize(job.n) > len(choices)) || !gpu_begin(g) { return 0; }
        if (!job.resident && !gpu_upload(g,slots.choices,slice(choices,0,USize(job.n))))
            || !gpu_emit_draw(g,k,slots,job.n,job.lod,job.base,job.draw)
            || (job.readback && !gpu_download_draw(g,slots,job.n)) {
            gpu_cancel(g);
            return 0;
        }
        return gpu_submit(g);
    }

    fn gpu_collect_draw(g: &mut BatchGpu, ticket: U64, n: U32, data_: &mut Buffer<U32>, timeout_ns: U64) -> Bool {
        if n > 4096 || len(data_) < 5 + USize(n) || !gpu_wait(g,ticket,timeout_ns) { return false; }
        return gpu_read(g,ticket,0,mut_slice(data_,0,5+USize(n))) && gpu_discard(g,ticket);
    }

    // Upload the CPU result when the next consumer is on the device.
    fn gpu_stage_draw(g: &mut BatchGpu, slots: BatchDrawSlots, draw: BatchDrawIndexed, ids: Slice<U32>) -> U64 {
        if len(ids) != USize(draw.instanceCount) || !gpu_draw_slots_valid(slots) || !gpu_begin(g) { return 0; }
        let command: Array<U32,5> = array<Array<U32,5>>(draw.indexCount,draw.instanceCount,draw.firstIndex,
            draw.vertexOffsetBits,draw.firstInstance);
        if !gpu_upload(g,slots.command,slice(&command,0,5)) || !gpu_upload(g,slots.instances,ids) {
            gpu_cancel(g);
            return 0;
        }
        return gpu_submit(g);
    }

    // Off the frame path. For resident inputs, choices must mirror the current device slot.
    // Validate every word before updating the profile. The caller owns all scratch storage.
    fn gpu_calibrate_draw(g: &mut BatchGpu, profile: &mut BatchDrawProfile, k: BatchDrawKernels,
                          slots: BatchDrawSlots, job: BatchDrawJob, choices: &Buffer<U32>,
                          frame: &mut BatchFrame, data_: &mut Buffer<U32>, timeout_ns: U64) -> Bool {
        let n: USize = USize(job.n);
        if n == 0 || n > 4096 || len(choices) < n || len(&frame.ids) < n || len(data_) < n + 5 { return false; }
        let depth: U32 = gpu_queue_depth(g);
        let start: U64 = os_monotonic_ns();
        let ticket: U64 = gpu_submit_draw(g,k,slots,job,choices);
        if ticket == 0 { return false; }
        if !gpu_wait(g,ticket,timeout_ns) {
            gpu_discard(g,ticket);
            return false;
        }
        if job.readback && !gpu_read(g,ticket,0,mut_slice(data_,0,n+5)) {
            gpu_discard(g,ticket);
            return false;
        }
        gpu_discard(g,ticket);
        let finish: U64 = os_monotonic_ns();
        if !job.readback {
            if !gpu_begin(g) { return false; }
            if !gpu_download_draw(g,slots,job.n) {
                gpu_cancel(g);
                return false;
            }
            let check: U64 = gpu_submit(g);
            if !gpu_collect_draw(g,check,job.n,data_,timeout_ns) {
                gpu_discard(g,check);
                return false;
            }
        }
        batch_frame_reset(frame);
        let mut draw: BatchDrawIndexed = job.draw;
        let before: U64 = os_monotonic_ns();
        let span: BatchSpan = batch_emit_draw(choices,n,job.lod,job.base,&mut draw,frame);
        if !job.readback {
            let upload: U64 = gpu_stage_draw(g,slots,draw,batch_ids(frame,span));
            if !gpu_wait(g,upload,timeout_ns) {
                gpu_discard(g,upload);
                return false;
            }
            gpu_discard(g,upload);
        }
        let after: U64 = os_monotonic_ns();
        if finish <= start || after <= before || data_[0] != draw.indexCount || data_[1] != draw.instanceCount
            || data_[2] != draw.firstIndex || data_[3] != draw.vertexOffsetBits || data_[4] != draw.firstInstance { return false; }
        for i in 0..span.count { if data_[5+i] != frame.ids[span.start+i] { return false; } }
        return gpu_observe_draw(profile,job,depth,after-before,finish-start);
    }

    record BatchDrawResult repr(C) { route: U32; ticket: U64; visible: BatchSpan; }

    // A nonzero ticket owns a queued frame. CPU results without a device consumer
    // are immediately available in frame and command, with no staging or wait.
    fn gpu_run_draw(g: &mut BatchGpu, profile: &BatchDrawProfile, k: BatchDrawKernels, slots: BatchDrawSlots,
                    job: BatchDrawJob, choices: &Buffer<U32>, frame: &mut BatchFrame, command: &mut BatchDrawIndexed) -> BatchDrawResult {
        let route: U32 = gpu_draw_route(g,profile,job);
        if route == 2 {
            let ticket: U64 = gpu_submit_draw(g,k,slots,job,choices);
            if ticket == 0 { return zero<BatchDrawResult>(); }
            return BatchDrawResult(2,ticket,zero<BatchSpan>());
        }
        let n: USize = USize(job.n);
        if route == 0 || n > len(choices) || frame.used > len(&frame.ids) || n > len(&frame.ids) - frame.used
            || (n != 0 && n-1 > (USize(4294967295) - USize(job.base)) / 16) { return zero<BatchDrawResult>(); }
        let mut draw: BatchDrawIndexed = job.draw;
        let span: BatchSpan = batch_emit_draw(choices,n,job.lod,job.base,&mut draw,frame);
        let mut signal: U64 = 0;
        if !job.readback {
            signal = gpu_stage_draw(g,slots,draw,batch_ids(frame,span));
            if signal == 0 {
                frame.used = span.start;
                return zero<BatchDrawResult>();
            }
        }
        *command = draw;
        return BatchDrawResult(1,signal,span);
    }
}

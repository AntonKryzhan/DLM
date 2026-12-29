module tests.gpu_stream
import std.batch
import std.batch_gpu
import std.native_os

native {
    fn load_kernel(g: &mut BatchGpu, i: USize, mode: U32, params: U32, subgroup: Bool) -> U32 {
        let path: Buffer<U8> = os_arg(i);
        let file: OsRead = os_file_read(slice(&path,0,len(&path)),1048576);
        assert(file.status == 0);
        unsafe { return gpu_kernel(g,slice(&file.bytes,0,len(&file.bytes)),mode,1,params,subgroup); }
    }

    fn validate(g: &mut BatchGpu, ticket: U64, choices: &Buffer<U32>, n: U32, lod: U32,
                frame: &mut BatchFrame, data_: &mut Buffer<U32>) -> Unit {
        assert(ticket != 0 && gpu_wait(g,ticket,10000000000));
        assert(!gpu_read(g,ticket,1,mut_slice(data_,0,USize(n)+5)));
        assert(gpu_read(g,ticket,0,mut_slice(data_,0,USize(n)+5)));
        batch_frame_reset(frame);
        let mut draw: BatchDrawIndexed = BatchDrawIndexed(333,99,25,4294967288,71);
        let span: BatchSpan = batch_emit_draw(choices,USize(n),lod,213,&mut draw,frame);
        assert(data_[0] == draw.indexCount && data_[1] == draw.instanceCount && data_[2] == draw.firstIndex);
        assert(data_[3] == draw.vertexOffsetBits && data_[4] == draw.firstInstance);
        for j in 0..span.count { assert(data_[j+5] == frame.ids[span.start+j]); }
        for j in span.count..USize(n) { assert(data_[j+5] == 0); }
        assert(gpu_discard(g,ticket) && !gpu_wait(g,ticket,0) && !gpu_discard(g,ticket));
    }

    fn submit_draw(g: &mut BatchGpu, k: BatchDrawKernels, slots: BatchDrawSlots, n: U32, lod: U32) -> U64 {
        let cmd: BatchDrawIndexed = BatchDrawIndexed(333,99,25,4294967288,71);
        assert(!gpu_emit_draw(g,k,slots,4097,lod,0,cmd));
        assert(!gpu_emit_draw(g,k,slots,2,lod,4294967295,cmd));
        assert(gpu_emit_draw(g,k,slots,n,lod,213,cmd));
        assert(gpu_download(g,slots.command,0,5) && gpu_download(g,slots.instances,0,n));
        assert(!gpu_download(g,slots.instances,0,n+1));
        return gpu_submit(g);
    }

    fn main() -> Unit {
        let mut g: BatchGpu = gpu_open(2,4101);
        let mut profile: BatchDrawProfile = zero<BatchDrawProfile>();
        let mut cmd: BatchDrawIndexed = BatchDrawIndexed(44,0,31,9,81);
        let slots: BatchDrawSlots = BatchDrawSlots(0,1,2,3,4);
        let mut job: BatchDrawJob = BatchDrawJob(257,1,30,cmd,false,true);
        let mut choices: Buffer<U32> = buffer<U32>(4096);
        let mut frame: BatchFrame = batch_frame(4096);
        let mut data_: Buffer<U32> = buffer<U32>(4101);
        assert(!gpu_observe_draw(&mut profile,job,0,0,1));
        if os_arg_count() == 0 {
            assert(!gpu_ready(&g) && !gpu_begin(&mut g) && gpu_submit(&mut g) == 0);
            choices[19] = 1;
            let res: BatchDrawResult = gpu_run_draw(&mut g,&profile,zero<BatchDrawKernels>(),slots,job,&choices,&mut frame,&mut cmd);
            assert(res.route == 1 && res.ticket == 0 && res.visible.count == 1 && cmd.instanceCount == 1 && frame.ids[0] == 334);
            return;
        }
        assert(gpu_ready(&g) && os_arg_count() == 6);
        assert(gpu_draw_storage(&mut g,slots,0));
        assert(!gpu_draw_storage(&mut g,BatchDrawSlots(0,2,2,3,4),4096));
        assert(gpu_draw_storage(&mut g,slots,4096));
        assert(!gpu_storage(&mut g,32,2) && !gpu_storage(&mut g,5,4294967295));
        let sizes: Array<U32,16> = array<Array<U32,16>>(0,1,17,31,32,33,63,64,65,127,129,257,2048,2049,4095,4096);
        for path in 0..2 {
            let subgroup: Bool = path == 1;
            if subgroup && !gpu_subgroup_supported(&g,4) { break; }
            if subgroup { assert(gpu_subgroup_width(&g) > 0); }
            let k: BatchDrawKernels = BatchDrawKernels(load_kernel(&mut g,path*3,2,2,subgroup),
                load_kernel(&mut g,path*3+1,3,0,subgroup),load_kernel(&mut g,path*3+2,4,4,subgroup));
            assert(k.reduce != 0 && k.scan != 0 && k.compact != 0);
            for j in 0..16 {
                let n: U32 = sizes[j];
                for i in 0..USize(n) { choices[i] = U32((i*17 + i/5 + j)%4); }
                assert(gpu_begin(&mut g) && !gpu_begin(&mut g));
                assert(!gpu_storage(&mut g,0,0) && !gpu_copy(&mut g,0,0,0,0,1));
                assert(gpu_upload(&mut g,0,slice(&choices,0,USize(n))));
                let a: U64 = submit_draw(&mut g,k,slots,n,0);
                assert(gpu_begin(&mut g));
                assert(gpu_upload(&mut g,0,slice(&choices,0,0)));
                assert(gpu_cancel(&mut g) && !gpu_cancel(&mut g) && gpu_submit(&mut g) == 0);
                assert(gpu_begin(&mut g));
                let b: U64 = submit_draw(&mut g,k,slots,n,2);
                assert(b > a && !gpu_begin(&mut g));
                assert(gpu_storage(&mut g,0,0) && gpu_storage(&mut g,0,4096));
                validate(&mut g,b,&choices,n,2,&mut frame,&mut data_);
                validate(&mut g,a,&choices,n,0,&mut frame,&mut data_);
                assert(gpu_begin(&mut g) && !gpu_download(&mut g,0,0,1));
                assert(gpu_cancel(&mut g));
            }
            for variant in 0..4 {
                job.resident = variant % 2 == 1;
                job.readback = variant >= 2;
                let bin: USize = gpu_draw_bucket(job,0);
                assert(gpu_draw_bucket(job,1) != bin);
                let initial: U32 = profile.costs[bin].samples;
                for repeat in 0..5 {
                    assert(gpu_calibrate_draw(&mut g,&mut profile,k,slots,job,&choices,&mut frame,&mut data_,10000000000));
                }
                assert(profile.costs[bin].samples == initial+5 && profile.costs[bin].gpu_ns > 0);
                let res: BatchDrawResult = gpu_run_draw(&mut g,&profile,k,slots,job,&choices,&mut frame,&mut cmd);
                assert(res.route == 2 && res.ticket != 0);
                if job.readback {
                    assert(gpu_collect_draw(&mut g,res.ticket,job.n,&mut data_,10000000000));
                    assert(data_[1] == U32(frame.used));
                } else {
                    assert(gpu_wait(&mut g,res.ticket,10000000000) && gpu_discard(&mut g,res.ticket));
                }
            }
            assert(gpu_begin(&mut g) && gpu_upload(&mut g,0,slice(&choices,0,4096)));
            let dropped: U64 = gpu_submit(&mut g);
            assert(gpu_discard(&mut g,dropped) && !gpu_wait(&mut g,dropped,0));
            assert(gpu_storage(&mut g,0,0) && gpu_storage(&mut g,0,4096));
        }
    }
}

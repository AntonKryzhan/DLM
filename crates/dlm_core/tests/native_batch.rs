use dlm_core::{lower_program, native, parse_module, CheckPolicy, Program};
use std::{fs, process::Command};

fn batch(body: &str) -> native::Mir {
    let source = format!(
        "{}\nnative {{\n{body}\n}}",
        include_str!("../../../lib/std/batch.dlm")
    );
    let module = parse_module(&source).unwrap();
    lower_program(&Program::single(module), CheckPolicy::default())
        .unwrap()
        .native
}

#[test]
fn sparse_bounds_queries_preserve_order_across_compaction_and_frames() {
    let m = batch(
        r#"
fn bounds(i: USize) -> BatchAabb {
    let x: F32 = F32(i);
    return BatchAabb(x,-1.0,0.0,x+1.0,1.0,1.0);
}
fn check(set: &BatchBounds, workers: USize) -> Unit {
    let pool: Executor = executor(workers,8);
    let mut frame: BatchFrame = batch_frame(0);
    batch_frame_reserve(&mut frame,260);
    let q: BatchAabb = BatchAabb(12.0,1.0,0.0,101.0,2.0,1.0);
    let a: BatchSpan = batch_overlap(set,q,&mut frame);
    let b: BatchSpan = batch_overlap_parallel(&pool,set,q,&mut frame,3);
    assert(a.count==b.count && b.start==a.count);
    let mut at: USize = 0;
    for i in 11..102 {
        if i%3 != 0 && i!=13 {
            assert(frame.ids[at]==U32(USize(200)-i) && frame.ids[b.start+at]==frame.ids[at]);
            at = at+1;
        }
    }
    assert(a.count==at && batch_span_valid(&frame,a));
    batch_frame_reset(&mut frame);
    let view: BatchFrustum = BatchFrustum(array<Array<BatchPlane,6>>(
        BatchPlane(1.0,0.0,0.0,-12.0),BatchPlane(-1.0,0.0,0.0,101.0),
        BatchPlane(0.0,1.0,0.0,-1.0),BatchPlane(0.0,-1.0,0.0,2.0),
        BatchPlane(0.0,0.0,1.0,-0.0),BatchPlane(0.0,0.0,-1.0,1.0)));
    let c: BatchSpan = batch_visible(set,&view,&mut frame);
    let d: BatchSpan = batch_visible_parallel(&pool,set,&view,&mut frame,1);
    assert(c.count==at && d.count==at);
    for i in 0..at { assert(frame.ids[i]==frame.ids[d.start+i]); }
    batch_frame_reset(&mut frame);
    let all: BatchSpan = batch_overlap_parallel(&pool,set,BatchAabb(-1.0,-1.0,0.0,300.0,1.0,1.0),&mut frame,1);
    assert(all.start==0 && all.count==set.live && !batch_span_valid(&frame,a));
    {
        let ids: Slice<U32> = batch_ids(&frame,all);
        assert(len(ids)==all.count && ids[all.count-1]==200);
    }
    let empty: BatchSpan = batch_overlap(set,bounds(305),&mut frame);
    assert(empty.count==0 && batch_span_valid(&frame,empty));
    let none: BatchSpan = batch_overlap_parallel(&pool,set,bounds(305),&mut frame,2);
    assert(none.start==all.count && none.count==0 && frame.used==all.count);
    assert(frame.offsets[0]==U32(all.count) && frame.offsets[batch_blocks(set.used)]==U32(all.count));
    for grain in 1..6 {
        batch_frame_reset(&mut frame);
        let first: BatchSpan = batch_overlap(set,q,&mut frame);
        let next: BatchSpan = batch_overlap_parallel(&pool,set,q,&mut frame,grain);
        assert(next.start==first.count && next.count==first.count);
        assert(frame.offsets[0]==U32(first.count) && frame.offsets[batch_blocks(set.used)]==U32(frame.used));
        for i in 0..first.count { assert(frame.ids[i]==frame.ids[next.start+i]); }
    }
}
fn main() -> Unit {
    let mut flags: Buffer<U32> = buffer<U32>(65);
    let mut selected: Buffer<U32> = buffer<U32>(65);
    let pool: Executor = executor(2,4);
    for i in 0..65 { flags[i]=U32(i); }
    parallel_map_into(&pool,0,65,7,batch_match_flags,&mut selected,&flags,U32(3),U32(8));
    for i in 0..65 {
        if i%4==3 && i%16<8 { assert(selected[i]==1); } else { assert(selected[i]==0); }
    }
    let mut set: BatchBounds = batch_bounds(201,1);
    let mut frame: BatchFrame = batch_frame(0);
    let empty: BatchSpan = batch_overlap(&set,bounds(0),&mut frame);
    assert(empty.count==0 && batch_span_valid(&frame,empty));
    assert(batch_overlap_parallel(&pool,&set,bounds(0),&mut frame,1).count==0);
    assert(!batch_bounds_put(&mut set,201,bounds(0)));
    assert(!batch_bounds_put(&mut set,1,BatchAabb(nan<F32>(),0.0,0.0,1.0,1.0,1.0)));
    assert(!batch_bounds_put(&mut set,1,BatchAabb(1.0,0.0,0.0,-1.0,1.0,1.0)));
    for i in 0..129 { assert(batch_bounds_put(&mut set,U32(USize(200)-i),bounds(i))); }
    batch_frame_reserve(&mut frame,129);
    let full: BatchSpan = batch_overlap_parallel(&pool,&set,BatchAabb(0.0,-1.0,0.0,200.0,1.0,1.0),&mut frame,1);
    assert(full.count==129);
    for i in 0..129 { assert(frame.ids[i]==U32(USize(200)-i)); }
    let mut legacy: BatchFrame = BatchFrame(buffer<U32>(17),buffer<U32>(17),buffer<U32>(129),0,1);
    let fallback: BatchSpan = batch_overlap_parallel(&pool,&set,BatchAabb(0.0,-1.0,0.0,200.0,1.0,1.0),&mut legacy,1);
    assert(fallback.count==129 && legacy.ids[128]==72);
    for i in 0..129 {
        if i%3==0 {
            assert(batch_bounds_remove(&mut set,U32(USize(200)-i)));
            assert(!batch_bounds_remove(&mut set,U32(USize(200)-i)));
        }
    }
    assert(batch_bounds_put(&mut set,187,bounds(255)));
    assert(batch_bounds_put(&mut set,200,bounds(0)));
    assert(set.used==130 && set.live==87);
    check(&set,1);
    batch_bounds_pack(&mut set);
    assert(set.used==87 && set.live==87);
    check(&set,4);
    for i in 0..129 {
        if i%3!=0 { assert(batch_bounds_remove(&mut set,U32(USize(200)-i))); }
    }
    assert(batch_bounds_remove(&mut set,200));
    batch_bounds_pack(&mut set);
    assert(set.used==0 && set.live==0);
    let mut counts: Buffer<U32> = buffer<U32>(131);
    for n in 0..131 {
        let mut sum: U32 = 7;
        for i in 0..n { counts[i]=U32(i%11); }
        counts[n]=77;
        let total: U32 = batch_exclusive_sum_u32(&mut counts,n,sum);
        for i in 0..n { assert(counts[i]==sum); sum=sum+U32(i%11); }
        assert(total==sum && counts[n]==77);
    }
    print("batch OK");
}
"#,
    );
    assert_eq!(m.layouts["BatchBounds8"].size, 256);
    assert_eq!(m.layouts["BatchPlane"].size, 16);
    assert_eq!(m.layouts["BatchFrustum"].size, 96);
    assert_eq!(m.layouts["BatchBounds8"].align, 64);
    assert_eq!(
        m.layouts["BatchBounds8"].offsets,
        [0, 32, 64, 96, 128, 160, 192, 224]
    );
    run_batch(&m, "bounds");
}

#[test]
fn batch_ring_draw_lod_skin_and_sweep_match_scalar() {
    let m = batch(
        r#"
fn check_ring() -> Unit {
    let mut ring: BatchFrameRing = batch_ring(2,0);
    let a: BatchTicket = batch_acquire(&mut ring);
    let b: BatchTicket = batch_acquire(&mut ring);
    assert(a.index != b.index && batch_acquire(&mut ring).epoch==0);
    let mut set: BatchBounds = batch_bounds(12,1);
    let box_: BatchAabb = BatchAabb(-1.0,0.0,0.0,1.0,1.0,1.0);
    assert(batch_bounds_put(&mut set,11,box_));
    let mut old: BatchSpan = zero<BatchSpan>();
    {
        let frame: &mut BatchFrame = batch_write_frame(&mut ring,a);
        batch_frame_reserve(frame,8);
        old=batch_overlap(&set,box_,frame);
        batch_frame_reserve(frame,129);
    }
    assert(batch_submit(&mut ring,a,42));
    assert(!batch_recording(&ring,a) && !batch_submit(&mut ring,a,44));
    assert(!batch_submit(&mut ring,b,41) && !batch_cancel(&mut ring,a));
    assert(batch_cancel(&mut ring,b) && !batch_cancel(&mut ring,b));
    let c: BatchTicket = batch_acquire(&mut ring);
    assert(c.index==b.index && !batch_ticket_valid(&ring,b));
    assert(batch_submit(&mut ring,c,53));
    assert(batch_retire(&mut ring,41)==0 && batch_acquire(&mut ring).epoch==0);
    {
        let frame: &BatchFrame = batch_read_frame(&ring,a);
        let view: Slice<U32> = batch_ids(frame,old);
        assert(len(view)==1 && view[0]==11);
    }
    assert(batch_retire(&mut ring,42)==1 && batch_retire(&mut ring,17)==0);
    let d: BatchTicket = batch_acquire(&mut ring);
    assert(d.index==a.index && !batch_ticket_valid(&ring,a));
    assert(!batch_submit(&mut ring,d,53));
    {
        let frame: &mut BatchFrame = batch_write_frame(&mut ring,d);
        assert(frame.used==0 && len(&frame.ids)==129);
        let now: BatchSpan = batch_overlap(&set,box_,frame);
        assert(batch_span_valid(frame,now) && !batch_span_valid(frame,old));
    }
    assert(batch_submit(&mut ring,d,54));
    assert(batch_retire(&mut ring,54)==2 && !batch_ticket_valid(&ring,d));
    let mut single: BatchFrameRing = batch_ring(1,8);
    let first: BatchTicket = batch_acquire(&mut single);
    {
        let writable: &mut BatchFrame = batch_write_frame(&mut single,first);
        batch_frame_reset(writable);
        old=batch_overlap(&set,box_,writable);
    }
    assert(batch_cancel(&mut single,first));
    let second: BatchTicket = batch_acquire(&mut single);
    let fresh: &mut BatchFrame = batch_write_frame(&mut single,second);
    batch_overlap(&set,box_,fresh);
    assert(!batch_span_valid(fresh,old));
    ring.epoch=18446744073709551615;
    assert(batch_acquire(&mut ring).epoch==0);
}
fn check_lods() -> Unit {
    let mut d: Buffer<F32> = buffer<F32>(67);
    let mut cuts: Buffer<F32> = buffer<F32>(9);
    let mut levels: Buffer<U32> = buffer<U32>(68);
    let mut ids: Buffer<U32> = buffer<U32>(67);
    let mut groups: BatchGroups = batch_groups(0,10);
    batch_groups_reserve(&mut groups,67);
    for j in 0..9 { cuts[j] = F32(j)*3.0; }
    for i in 0..67 {
        d[i] = F32(i%30);
        ids[i] = U32((i*37)%67);
    }
    d[0]=-0.0;
    d[66]=infinity<F32>();
    levels[67]=99;
    batch_lod_levels(&d,67,&cuts,&mut levels);
    assert(levels[67]==99 && levels[0]==1 && levels[66]==9);
    for i in 0..67 {
        let mut level: U32=0;
        for j in 0..9 { if d[i]>=cuts[j] { level=level+1; } }
        assert(level==levels[i]);
    }
    for n in 0..2 {
        if n==1 { ids[5]=ids[1]; }
        let items: Slice<U32> = slice(&ids,0,67-n);
        batch_group_ids(items,&levels,&mut groups);
        batch_groups_reserve(&mut groups,132);
        batch_groups_reserve(&mut groups,0);
        assert(len(&groups.ids)==132);
        let mut seen: USize = 0;
        for j in 0..10 {
            let list: Slice<U32> = batch_group_view(&groups,j);
            let mut rank: USize = 0;
            for i in 0..len(items) {
                if levels[USize(items[i])]==U32(j) {
                    assert(list[rank]==items[i]);
                    assert(groups.source[seen]==U32(i) && groups.inverse[i]==U32(seen));
                    rank=rank+1;
                    seen=seen+1;
                }
            }
            assert(rank==len(list));
        }
        assert(seen==len(items));
    }
    batch_group_ids(slice(&ids,0,0),&levels,&mut groups);
    assert(groups.used==0 && groups.offsets[10]==0);
}
fn check_skin() -> Unit {
    let mut joints: Buffer<BatchMat4> = buffer<BatchMat4>(4);
    let mut primary: Buffer<BatchSkin4> = buffer<BatchSkin4>(9);
    let mut extra: Buffer<BatchSkin4> = buffer<BatchSkin4>(2);
    let mut out: Buffer<BatchMat4> = buffer<BatchMat4>(10);
    for j in 0..4 {
        for i in 0..16 { joints[j].values[i]=F32(i+j); }
    }
    joints[0].values[0]=16777216.0;
    joints[1].values[0]=1.0;
    joints[2].values[0]=-16777216.0;
    joints[3].values[0]=1.0;
    joints[3].values[9]=nan<F32>();
    for i in 0..9 {
        primary[i]=BatchSkin4(array<Array<U32,4>>(0,1,2,3),array<Array<F32,4>>(1.0,1.0,1.0,1.0));
    }
    primary[1]=BatchSkin4(array<Array<U32,4>>(4294967295,2,1,0),array<Array<F32,4>>(-0.0,0.5,0.25,0.25));
    extra[1]=BatchSkin4(array<Array<U32,4>>(0,1,2,4294967295),array<Array<F32,4>>(0.25,0.125,0.5,-1.0));
    out[9].values[15]=123.0;
    batch_skin_matrices(&joints,&primary,&extra,&mut out);
    assert(out[0].values[0]==1.0 && is_nan(out[0].values[9]));
    assert(out[9].values[15]==123.0 && out[1].values[9]==19.25);
    let pool: Executor = executor(3,8);
    let mut parallel: Buffer<BatchMat4> = buffer<BatchMat4>(9);
    parallel_map_into(&pool,0,9,2,batch_skin_matrix,&mut parallel,&joints,&primary,&extra);
    for k in 0..16 {
        for i in 0..9 { assert(bits(out[i].values[k])==bits(parallel[i].values[k])); }
        let mut sum: F32 = 0.0;
        for i in 1..4 { sum=sum+joints[USize(primary[1].joints[i])].values[k]*primary[1].weights[i]; }
        for i in 0..3 { sum=sum+joints[USize(extra[1].joints[i])].values[k]*extra[1].weights[i]; }
        assert(bits(sum)==bits(out[1].values[k]));
    }
}
fn sample(i: USize) -> BatchAabb {
    let mut x: F32 = F32((i*13)%11)-5.0;
    let y: F32 = F32((i*67)%5)-2.0;
    let z: F32 = F32(i%3);
    if i%11==2 { x=-0.0; }
    return BatchAabb(x,y,z,x+1.0,y+2.0,z+1.0);
}
fn check_sweep() -> Unit {
    let mut set: BatchBounds = batch_bounds(47,47);
    let mut sweep: BatchSweep = batch_sweep(0);
    batch_sweep_reserve(&mut sweep,47);
    batch_sweep_reserve(&mut sweep,3);
    let mut keys: Buffer<U64> = buffer<U64>(47*47);
    let mut prefix: Buffer<U64> = buffer<U64>(7);
    let mut probe: Buffer<U64> = buffer<U64>(0);
    let mut seen: Buffer<Bool> = buffer<Bool>(47*47);
    assert(batch_broadphase(&set,&mut sweep,&mut keys)==0);
    for i in 0..47 { assert(batch_bounds_put(&mut set,U32(USize(46)-i),sample(i))); }
    for i in 0..47 {
        if i%5==0 { assert(batch_bounds_remove(&mut set,U32(USize(46)-i))); }
    }
    let n: USize = batch_broadphase(&set,&mut sweep,&mut keys);
    assert(n>7 && batch_broadphase(&set,&mut sweep,&mut probe)==n);
    for i in 0..n {
        let a: USize = USize(keys[i]>>32);
        let b: USize = USize(keys[i]&U64(4294967295));
        assert(a<b && b<47 && !seen[a*47+b]);
        seen[a*47+b]=true;
    }
    for i in 0..47 {
        for j in 0..i {
            let a: BatchAabb=sample(i);
            let b: BatchAabb=sample(j);
            let hit: Bool=i%5!=0 && j%5!=0 && a.x0<=b.x1 && b.x0<=a.x1 &&
                a.y0<=b.y1 && b.y0<=a.y1 && a.z0<=b.z1 && b.z0<=a.z1;
            assert(seen[(46-i)*47+(46-j)]==hit);
        }
    }
    batch_bounds_pack(&mut set);
    assert(batch_broadphase(&set,&mut sweep,&mut prefix)==n);
    for i in 0..7 { assert(prefix[i]==keys[i]); }
    for i in 0..47 { batch_bounds_remove(&mut set,U32(i)); }
    batch_bounds_pack(&mut set);
    let a: BatchAabb=BatchAabb(-0.0,0.0,0.0,0.0,0.0,0.0);
    let b: BatchAabb=BatchAabb(0.0,-0.0,0.0,0.0,0.0,0.0);
    assert(batch_bounds_put(&mut set,7,a) && batch_bounds_put(&mut set,3,b));
    assert(batch_broadphase(&set,&mut sweep,&mut keys)==1);
    assert(keys[0]==((U64(3)<<32)|U64(7)));
}
fn check_draw() -> Unit {
    let mut choices: Buffer<U32> = buffer<U32>(73);
    let mut command: BatchDrawIndexed = BatchDrawIndexed(501,270,63,4294967293,23);
    let mut frame: BatchFrame = batch_frame(73);
    for i in 0..73 {
        if i >= 8 { choices[i]=U32((i*13)%7); }
    }
    for n in 0..74 {
        batch_frame_reset(&mut frame);
        for j in 0..8 {
            let span: BatchSpan = batch_emit_draw(&choices,n,U32(j),4294966143,&mut command,&mut frame);
            assert(command.indexCount==501 && command.firstIndex==63 && command.vertexOffsetBits==4294967293 && command.firstInstance==23);
            let visible: Slice<U32> = batch_ids(&frame,span);
            let mut count: USize = 0;
            for i in 0..n {
                if choices[i]==U32(j) {
                    assert(visible[count]==U32(USize(4294966143)+16*i));
                    count=count+1;
                }
            }
            assert(span.count==count && U32(count)==command.instanceCount);
        }
        assert(frame.used==n);
    }
    assert(batch_index_offset(3,4294967295,16)==47 && batch_read_u32(7,&choices)==0);
}
fn main() -> Unit {
    check_draw();
    check_ring();
    check_lods();
    check_skin();
    check_sweep();
    print("batch OK");
}
"#,
    );
    assert_eq!(m.layouts["BatchDrawIndexed"].size, 20);
    assert_eq!(m.layouts["BatchDrawIndexed"].align, 4);
    assert_eq!(m.layouts["BatchDrawIndexed"].offsets, [0, 4, 8, 12, 16]);
    assert_eq!(m.layouts["BatchMat4"].size, 64);
    assert_eq!(m.layouts["BatchSkin4"].size, 32);
    assert_eq!(m.layouts["BatchSkin4"].offsets, [0, 16]);
    run_batch(&m, "pipelines");
}

fn run_batch(m: &native::Mir, suite: &str) {
    for serial in [false, true] {
        let mut vm = native::vm::Vm::new(m);
        if serial {
            vm = vm.with_deterministic_scheduler();
        }
        vm.run().unwrap();
        assert_eq!(vm.output, ["batch OK"]);
    }
    let dir = std::env::temp_dir().join(format!("dlm-batch-{suite}-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for cpu in ["scalar", "avx2", "auto"] {
        let options = native::build::Options {
            cpu: cpu.into(),
            ..Default::default()
        };
        let exe = native::build::build(
            m,
            &dir.join(format!("{cpu}{}", std::env::consts::EXE_SUFFIX)),
            &options,
            false,
        )
        .unwrap();
        let r = Command::new(exe).output().unwrap();
        assert!(
            r.status.success(),
            "{cpu}: {}",
            String::from_utf8_lossy(&r.stderr)
        );
        assert_eq!(String::from_utf8(r.stdout).unwrap().trim(), "batch OK");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batch_views_cannot_survive_a_frame_reset() {
    for body in [
        r#"
    fn escape() -> U32 {
        let mut frame: BatchFrame = batch_frame(1);
        let ids: Slice<U32> = batch_ids(&frame,BatchSpan(0,0,1));
        batch_frame_reset(&mut frame);
        return ids[0];
    }
"#,
        r#"
    fn escape() -> U32 {
        let mut ring: BatchFrameRing = batch_ring(1,1);
        let ticket: BatchTicket = batch_acquire(&mut ring);
        let frame: &BatchFrame = batch_read_frame(&ring,ticket);
        batch_cancel(&mut ring,ticket);
        return frame.ids[0];
    }
"#,
    ] {
        let source = format!(
            "{}\nnative {{\n{body}\n}}",
            include_str!("../../../lib/std/batch.dlm")
        );
        let program = Program::single(parse_module(&source).unwrap());
        let errors = native::check_program(&program).unwrap_err();
        assert!(
            errors.iter().any(|e| e.message.contains("borrow")),
            "{errors:?}"
        );
    }
}

#[test]
fn scan_overflow_is_checked_in_vectors_and_across_blocks() {
    let m = batch(
        r#"
export fn overflow(within: Bool) -> U32 {
    let mut counts: Buffer<U32> = buffer<U32>(16);
    counts[0]=4294967295;
    if within { counts[7]=1; } else { counts[8]=1; }
    return batch_exclusive_sum_u32(&mut counts,16,0);
}
export fn reserve_overflow() -> Unit {
    let mut data: Buffer<U32> = buffer<U32>(0);
    buffer_reserve(&mut data,18446744073709551615);
}
export fn invalid_draw() -> Unit {
    let mut command: BatchDrawIndexed = zero<BatchDrawIndexed>();
    let mut frame: BatchFrame = batch_frame(2);
    let choices: Buffer<U32> = buffer<U32>(2);
    batch_emit_draw(&choices,2,0,4294967280,&mut command,&mut frame);
}
export fn invalid_lod(at: USize) -> Unit {
    let mut levels: Buffer<U32> = buffer<U32>(9);
    let mut cuts: Buffer<F32> = buffer<F32>(2);
    let mut distances: Buffer<F32> = buffer<F32>(9);
    if at<9 {
        distances[at]=nan<F32>();
        cuts[1]=8.0;
    }
    batch_lod_levels(&distances,9,&cuts,&mut levels);
}
export fn write_submitted() -> Unit {
    let mut ring: BatchFrameRing = batch_ring(1,1);
    let ticket: BatchTicket = batch_acquire(&mut ring);
    assert(batch_submit(&mut ring,ticket,20));
    batch_frame_reset(batch_write_frame(&mut ring,ticket));
}
export fn read_retired() -> Unit {
    let mut ring: BatchFrameRing = batch_ring(1,1);
    let ticket: BatchTicket = batch_acquire(&mut ring);
    assert(batch_submit(&mut ring,ticket,20));
    batch_retire(&mut ring,20);
    let frame: &BatchFrame = batch_read_frame(&ring,ticket);
}
export fn ring_overflow() -> Unit {
    let ring: BatchFrameRing = batch_ring(4294967295,4294967295);
}
export fn frame_passes(rounds: USize) -> USize {
    let mut items: BatchBounds = batch_bounds(129,129);
    let mut arena: BatchFrame = batch_frame(129);
    let all: BatchAabb = BatchAabb(-1.0,0.0,0.0,1.0,1.0,1.0);
    for i in 0..129 { assert(batch_bounds_put(&mut items,U32(i),all)); }
    let pool: Executor = executor(4,8);
    let mut ring: BatchFrameRing = batch_ring(2,258);
    let mut sweep: BatchSweep = batch_sweep(129);
    let mut pairs: Buffer<U64> = buffer<U64>(7);
    let mut groups: BatchGroups = batch_groups(129,1);
    let mut levels: Buffer<U32> = buffer<U32>(129);
    let cuts: Buffer<F32> = buffer<F32>(0);
    let distances: Buffer<F32> = buffer<F32>(129);
    let mut command: BatchDrawIndexed = zero<BatchDrawIndexed>();
    let mut joint: Buffer<BatchMat4> = buffer<BatchMat4>(1);
    joint[0].values[0]=3.0;
    let mut skins: Buffer<BatchSkin4> = buffer<BatchSkin4>(129);
    skins[128].weights[0]=0.5;
    let extra: Buffer<BatchSkin4> = buffer<BatchSkin4>(0);
    let mut output: Buffer<BatchMat4> = buffer<BatchMat4>(129);
    for j in 0..rounds {
        batch_frame_reset(&mut arena);
        let result: BatchSpan = batch_overlap(&items,all,&mut arena);
        assert(result.count==129 && arena.ids[128]==128);
        let ticket: BatchTicket = batch_acquire(&mut ring);
        batch_lod_levels(&distances,129,&cuts,&mut levels);
        batch_group_ids(batch_ids(&arena,result),&levels,&mut groups);
        assert(groups.ids[128]==128);
        let span: BatchSpan = batch_emit_draw(&levels,129,0,100,&mut command,batch_write_frame(&mut ring,ticket));
        let visible: BatchSpan = batch_overlap_parallel(&pool,&items,all,batch_write_frame(&mut ring,ticket),1);
        assert(batch_submit(&mut ring,ticket,U64(j+1)));
        {
            let frame: &BatchFrame = batch_read_frame(&ring,ticket);
            assert(span.count==129 && frame.ids[128]==2148);
            assert(visible.start==129 && visible.count==129 && frame.ids[257]==128);
        }
        assert(batch_retire(&mut ring,U64(j+1))==1);
        assert(batch_broadphase(&items,&mut sweep,&mut pairs)==8256);
        batch_skin_matrices(&joint,&skins,&extra,&mut output);
        assert(output[128].values[0]==1.5);
    }
    return arena.used;
}
"#,
    );
    let mut vm = native::vm::Vm::new(&m);
    for flag in [false, true] {
        assert!(vm
            .call("overflow", vec![native::vm::Value::Bool(flag)])
            .unwrap_err()
            .contains("overflow"));
    }
    assert!(vm
        .call("reserve_overflow", vec![])
        .unwrap_err()
        .contains("budget"));
    for name in [
        "invalid_draw",
        "ring_overflow",
        "write_submitted",
        "read_retired",
    ] {
        let msg = vm.call(name, vec![]).unwrap_err();
        assert!(msg.contains("assert"), "{msg}");
    }
    for i in [0, 8, 9] {
        let msg = vm
            .call("invalid_lod", vec![native::vm::Value::U(i)])
            .unwrap_err();
        assert!(msg.contains("assert"), "{msg}");
    }
    let dir = std::env::temp_dir().join(format!("dlm-frame-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(format!("frame{}", std::env::consts::EXE_SUFFIX));
    let source = dir.join("frame.c");
    let mut c = native::emit::emit(&m, false);
    c.push_str(
        r#"
int main(void){
    for(int i=0;i<2;i++){
        overflow(i);
        if(!dlm_native_last_error() || !strstr(dlm_native_last_error(),"overflow"))return 1;
        dlm_native_clear_error();
    }
    reserve_overflow();
    if(!dlm_native_last_error() || !strstr(dlm_native_last_error(),"overflow"))return 2;
    dlm_native_clear_error();
    uint64_t initial=dlm_native_allocations();
    if(frame_passes(1)!=129)return 3;
    uint64_t cold=dlm_native_allocations()-initial;
    if(!cold || frame_passes(256)!=129 || dlm_native_allocations()-initial!=2*cold)return 4;
    return dlm_native_live_allocations()?5:0;
}
"#,
    );
    fs::write(&source, c).unwrap();
    let r = Command::new(dlm_core::default_c_compiler())
        .args(["-std=gnu11", "-O2"])
        .arg(&source)
        .args(["-pthread", "-lm", "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let result = Command::new(exe).status().unwrap();
    assert!(result.success(), "{result:?}");
    fs::remove_dir_all(dir).unwrap();
}

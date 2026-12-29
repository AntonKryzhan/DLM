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
    assert(!batch_bounds_put(&mut set,201,bounds(0)));
    assert(!batch_bounds_put(&mut set,1,BatchAabb(nan<F32>(),0.0,0.0,1.0,1.0,1.0)));
    assert(!batch_bounds_put(&mut set,1,BatchAabb(1.0,0.0,0.0,-1.0,1.0,1.0)));
    for i in 0..129 { assert(batch_bounds_put(&mut set,U32(USize(200)-i),bounds(i))); }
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
    for serial in [false, true] {
        let mut vm = native::vm::Vm::new(&m);
        if serial {
            vm = vm.with_deterministic_scheduler();
        }
        vm.run().unwrap();
        assert_eq!(vm.output, ["batch OK"]);
    }
    let dir = std::env::temp_dir().join(format!("dlm-batch-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for cpu in ["scalar", "avx2", "auto"] {
        let options = native::build::Options {
            cpu: cpu.into(),
            ..Default::default()
        };
        let exe = native::build::build(
            &m,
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
    let source = format!(
        "{}\n{}",
        include_str!("../../../lib/std/batch.dlm"),
        r#"
native {
    fn escape() -> U32 {
        let mut frame: BatchFrame = batch_frame(1);
        let ids: Slice<U32> = batch_ids(&frame,BatchSpan(0,0,1));
        batch_frame_reset(&mut frame);
        return ids[0];
    }
}
"#
    );
    let program = Program::single(parse_module(&source).unwrap());
    let errors = native::check_program(&program).unwrap_err();
    assert!(
        errors.iter().any(|e| e.message.contains("borrow")),
        "{errors:?}"
    );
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
export fn frame_passes(rounds: USize) -> USize {
    let mut items: BatchBounds = batch_bounds(129,129);
    let mut arena: BatchFrame = batch_frame(129);
    let all: BatchAabb = BatchAabb(-1.0,0.0,0.0,1.0,1.0,1.0);
    for i in 0..129 { assert(batch_bounds_put(&mut items,U32(i),all)); }
    for j in 0..rounds {
        batch_frame_reset(&mut arena);
        let result: BatchSpan = batch_overlap(&items,all,&mut arena);
        assert(result.count==129 && arena.ids[128]==128);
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

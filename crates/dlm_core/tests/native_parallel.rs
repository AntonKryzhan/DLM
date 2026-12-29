use dlm_core::{lower_program, native, parse_module, CheckPolicy, Program};
use std::{
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU32, Ordering},
};

fn fixture(source: &str) -> Program {
    Program::single(parse_module(&format!("module test.parallel\nnative {{ {source} }}")).unwrap())
}

fn directory() -> PathBuf {
    static SERIAL: AtomicU32 = AtomicU32::new(0);
    let path = std::env::temp_dir().join(format!(
        "dlm-parallel-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn parallel_ranges_preserve_result_order_and_share_only_synchronized_state() {
    let m = lower_program(&fixture(r#"
record ResultItem repr(C) { index: USize; data: Box<U64>; }
fn transform(i: USize, input: &Buffer<U64>, bias: U64) -> ResultItem guarantees(ThreadSafe) {
    return ResultItem(i, box<U64>(input[i] + bias));
}
fn count(i: USize, total: &AtomicU64) -> Unit guarantees(ThreadSafe) {
    let mut add: Bool = false;
    while !add {
        let old: U64 = atomic_load(total, Acquire);
        add = atomic_compare_exchange(total, old, old + cast<U64>(i), AcqRel, Acquire);
    }
}
fn value(i: USize) -> USize guarantees(ThreadSafe) { return i; }
fn main() -> Unit {
    let pool: Executor = executor(4, 2);
    let mut input: Buffer<U64> = buffer<U64>(701);
    for i in 0..len(&input) { input[i] = cast<U64>(i) * 2; }
    let items: Buffer<ResultItem> = parallel_map(&pool, 3, 701, 23, transform, &input, U64(9));
    assert(len(&items) == USize(698));
    for i in 0..len(&items) {
        assert(items[i].index == i + USize(3));
        assert(*items[i].data == cast<U64>(i) * 2 + U64(15));
    }
    let total: AtomicU64 = atomic<U64>(0);
    parallel_for(&pool, 0, 701, 9, count, &total);
    assert(atomic_load(&total, SeqCst) == U64(245350));
    let empty: Buffer<USize> = parallel_map(&pool, 8, 4, 1, value);
    assert(len(&empty) == USize(0));
    let edge: Buffer<USize> = parallel_map(&pool, USize(18446744073709551614), USize(18446744073709551615), USize(18446744073709551615), value);
    assert(edge[0] == USize(18446744073709551614));
    print("parallel ranges OK");
}
"#), CheckPolicy::default()).unwrap().native;
    for deterministic in [false, true] {
        let mut vm = native::vm::Vm::new(&m);
        if deterministic {
            vm = vm.with_deterministic_scheduler();
        }
        vm.run().unwrap();
        assert_eq!(vm.output, ["parallel ranges OK"]);
    }
    let d = directory();
    let executable =
        native::build::build(&m, &d.join("parallel"), &Default::default(), false).unwrap();
    let output = Command::new(executable).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "parallel ranges OK"
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn parallel_map_into_preserves_storage_range_and_tail() {
    let m = lower_program(&fixture(r#"
record Pair repr(C) { index:USize; value:U64; }
fn pair(i:USize, data:&Buffer<U64>, bias:U64)->Pair guarantees(ThreadSafe) {
    return Pair(i, data[i] + bias);
}
fn identity(i:USize)->USize guarantees(ThreadSafe) { return i; }
fn into_identity(i:USize)->USize guarantees(ThreadSafe) { return i+512; }
fn update(pool:&Executor, out:&mut Buffer<Pair>, data:&Buffer<U64>, grain:USize)->Unit {
    parallel_map_into(pool, 3, 1032, grain, pair, out, data, U64(7));
}
fn exercise(workers:USize, grain:USize)->Unit {
    let pool:Executor=executor(workers, 3);
    let mut data:Buffer<U64>=buffer<U64>(1032);
    let mut out:Buffer<Pair>=buffer<Pair>(1030);
    for i in 0..len(&data) { data[i]=U64(i)*3; }
    out[1029]=Pair(9,73);
    update(&pool, &mut out, &data, grain);
    for i in 0..1029 {
        assert(out[i].index==i+3 && out[i].value==data[i+3]+7);
    }
    parallel_map_into(&pool, 6, 9, 1, pair, &mut out, &data, U64(2));
    parallel_map_into(&pool, 9, 3, 1, pair, &mut out, &data, U64(0));
    assert(len(&out)==1030 && out[0].value==20 && out[2].value==26);
    assert(out[3].value==25 && out[1029].index==9 && out[1029].value==73);
    let mut ids:Buffer<USize>=buffer<USize>(1);
    parallel_map_into(&pool, 18446744073709551614, 18446744073709551615, 18446744073709551615, identity, &mut ids);
    assert(ids[0]==18446744073709551614);
}
fn main()->Unit {
    exercise(1, 2048);
    exercise(4, 129);
    exercise(4, 1);
    let parent:Executor=executor(1,1);
    let result:Buffer<USize>=parallel_map(&parent,7,9,2,into_identity);
    assert(result[0]==519 && result[1]==520);
    print("parallel reuse OK");
}
"#), CheckPolicy::default()).unwrap().native;
    for deterministic in [false, true] {
        let mut vm = native::vm::Vm::new(&m);
        if deterministic {
            vm = vm.with_deterministic_scheduler();
        }
        vm.run().unwrap();
        assert_eq!(vm.output, ["parallel reuse OK"]);
    }
    let d = directory();
    let executable = native::build::build(&m, &d.join("into"), &Default::default(), false).unwrap();
    let output = Command::new(executable).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "parallel reuse OK"
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn parallel_map_into_requires_exclusive_matching_copyable_storage() {
    for args in [
        "read, &mut out, &out",
        "read, &out, &input",
        "read, &mut wrong, &input",
        "read, &mut out",
        "owned, &mut nested",
        "read",
    ] {
        let p = fixture(&format!(
            r#"
fn read(i:USize, data:&Buffer<U64>)->U64 guarantees(ThreadSafe) {{ return data[i]; }}
fn owned(i:USize)->Buffer<U64> guarantees(ThreadSafe) {{ return buffer<U64>(i); }}
fn main()->Unit {{
    let pool:Executor=executor(1,1);
    let input:Buffer<U64>=buffer<U64>(2);
    let mut out:Buffer<U64>=buffer<U64>(2);
    let mut wrong:Buffer<U32>=buffer<U32>(2);
    let mut nested:Buffer<Buffer<U64>>=buffer<Buffer<U64>>(2);
    parallel_map_into(&pool,0,2,1,{args});
}}
"#
        ));
        assert!(native::check_program(&p).is_err(), "accepted {args}");
    }
    let alias = fixture(
        r#"
fn read(i:USize, data:&Buffer<U64>)->U64 guarantees(ThreadSafe) { return data[i]; }
fn alias(pool:&Executor, out:&mut Buffer<U64>)->Unit {
    parallel_map_into(pool,0,2,1,read,out,out);
}
"#,
    );
    let errors = native::check_program(&alias).unwrap_err();
    assert!(
        errors
            .iter()
            .any(|d| d.message.contains("overlapping argument borrows")),
        "{errors:?}"
    );
}

#[test]
fn parallel_callbacks_cannot_move_or_write_unsynchronized_captures() {
    for (param, capture, setup) in [
        ("&mut U64", "&mut value", "let mut value:U64=1;"),
        ("&Executor", "&p", ""),
        (
            "Buffer<U64>",
            "move value",
            "let value:Buffer<U64>=buffer<U64>(2);",
        ),
        (
            "&ThreadBound<U64>",
            "&value",
            "let value:ThreadBound<U64>=thread_bind(U64(1));",
        ),
        ("&Ptr<U64>", "&value", "let value:Ptr<U64>=null<U64>();"),
    ] {
        let p = fixture(&format!("fn callback(i:USize,x:{param})->Unit guarantees(ThreadSafe){{}}\nfn main()->Unit{{let p:Executor=executor(1,2);{setup}parallel_for(&p,0,2,1,callback,{capture});}}"));
        let errors = native::check_program(&p).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|d| d.message.contains("shared Sync references")),
            "{errors:?}"
        );
    }
}

#[test]
fn parallel_failure_joins_lanes_and_drops_partial_owned_results() {
    let m = lower_program(
        &fixture(
            r#"
fn owned(i: USize) -> Buffer<U64> guarantees(ThreadSafe) {
    let value: Buffer<U64> = buffer<U64>(8);
    assert(i != USize(17));
    return move value;
}
export fn failed() -> U64 {
    let pool: Executor = executor(4, 3);
    let values: Buffer<Buffer<U64>> = parallel_map(&pool, 0, 600, 4, owned);
    return cast<U64>(len(&values));
}
export fn invalid_grain() -> U64 {
    let pool: Executor = executor(2, 1);
    let values: Buffer<Buffer<U64>> = parallel_map(&pool, 9, 9, 0, owned);
    return cast<U64>(len(&values));
}
fn checked_id(i:USize)->USize guarantees(ThreadSafe) { assert(i!=17); return i; }
export fn reuse_failure(end:USize, grain:USize)->U64 {
    let pool:Executor=executor(4, 3);
    let mut out:Buffer<USize>=buffer<USize>(701);
    parallel_map_into(&pool, 1, end, grain, checked_id, &mut out);
    return 1;
}
"#,
        ),
        CheckPolicy::default(),
    )
    .unwrap()
    .native;
    let mut vm = native::vm::Vm::new(&m);
    assert!(vm
        .call("failed", vec![])
        .unwrap_err()
        .contains("parallel callback failed"));
    assert!(vm
        .call("invalid_grain", vec![])
        .unwrap_err()
        .contains("grain"));
    for deterministic in [false, true] {
        let mut vm = native::vm::Vm::new(&m);
        if deterministic {
            vm = vm.with_deterministic_scheduler();
        }
        for (end, grain, why) in [
            (702, 3, "parallel callback failed"),
            (703, 1, "destination too short"),
            (1, 0, "grain"),
        ] {
            use native::vm::Value::U;
            assert!(vm
                .call("reuse_failure", vec![U(end), U(grain)])
                .unwrap_err()
                .contains(why));
        }
    }
    let d = directory();
    let source = d.join("parallel.c");
    let executable = d.join(if cfg!(windows) {
        "parallel.exe"
    } else {
        "parallel"
    });
    let mut c = native::emit::emit(&m, false);
    c.push_str(r#"
int main(void) {
    for (int i=0; i<30; ++i) {
        if (failed()!=0 || !dlm_native_last_error() || dlm_native_live_allocations()) return 1;
        dlm_native_clear_error();
        if (invalid_grain()!=0 || !dlm_native_last_error() || dlm_native_live_allocations()) return 2;
        dlm_native_clear_error();
        if (reuse_failure(702,3) || !dlm_native_last_error() || !strstr(dlm_native_last_error(),"parallel callback failed") || dlm_native_live_allocations()) return 4;
        dlm_native_clear_error();
        if (reuse_failure(703,1) || !dlm_native_last_error() || !strstr(dlm_native_last_error(),"destination too short") || dlm_native_live_allocations()) return 5;
        dlm_native_clear_error();
        if (reuse_failure(1,0) || !dlm_native_last_error() || !strstr(dlm_native_last_error(),"grain") || dlm_native_live_allocations()) return 6;
        dlm_native_clear_error();
    }
    return dlm_native_runtime_shutdown() ? 0 : 3;
}
"#);
    std::fs::write(&source, c).unwrap();
    let output = Command::new(dlm_core::default_c_compiler())
        .args(["-std=gnu11", "-O2"])
        .arg(&source)
        .args(["-pthread", "-lm", "-o"])
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(Command::new(executable).status().unwrap().success());
    std::fs::remove_dir_all(d).unwrap();
}

fn run_parallel_host(c: String) {
    let d = directory();
    let source = d.join("host.c");
    let executable = d.join(if cfg!(windows) { "host.exe" } else { "host" });
    std::fs::write(&source, c).unwrap();
    let output = Command::new(dlm_core::default_c_compiler())
        .args(["-std=gnu11", "-O2"])
        .arg(&source)
        .args(["-pthread", "-lm", "-o"])
        .arg(&executable)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let status = Command::new(executable).status().unwrap();
    assert!(status.success(), "{status}");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn parallel_dag_validates_before_dispatch_and_joins_each_frontier() {
    let m = lower_program(&fixture(r#"
fn visit(i:USize, total:&AtomicU64, mode:USize)->Unit guarantees(ThreadSafe) {
    assert(mode == 0 || mode == 5 && i != 2);
    let mut done:Bool=false;
    while !done {
        let old:U64=atomic_load(total, Acquire);
        if i == 5 { assert(old == 0); }
        if i == 4 { assert(old == 6 || old == 10); }
        if i == 3 { assert(old == 6 || old == 11); }
        if i == 2 { assert(old == 15); }
        if i == 1 { assert(old == 18); }
        if i == 0 { assert(old == 20); }
        done=atomic_compare_exchange(total,old,old+cast<U64>(i)+U64(1),AcqRel,Acquire);
    }
}
fn dag_visit(i:USize)->Unit guarantees(ThreadSafe) {}
export fn graph(mode:USize, grain:USize)->U64 {
    let pool:Executor=executor(4,3);
    let total:AtomicU64=atomic<U64>(0);
    let empty:Buffer<USize>=buffer<USize>(0);
    let root:Buffer<USize>=buffer<USize>(1);
    parallel_for_dag(&pool,&root,&empty,grain,visit,&total,mode);
    parallel_for(&pool,0,1,1,dag_visit);
    let mut rows:Buffer<USize>=buffer<USize>(7);
    let mut edges:Buffer<USize>=buffer<USize>(6);
    rows[2]=1; rows[3]=2; rows[4]=3; rows[5]=4; rows[6]=6;
    edges[0]=0; edges[1]=1; edges[2]=2; edges[3]=2; edges[4]=4; edges[5]=3;
    if mode == 1 { edges[0]=1; }
    if mode == 2 { edges[0]=6; }
    if mode == 3 { rows[3]=5; }
    if mode == 4 { rows[6]=5; }
    if mode == 6 { parallel_for_dag(&pool,&empty,&empty,grain,visit,&total,mode); }
    parallel_for_dag(&pool,&rows,&edges,grain,visit,&total,mode);
    return atomic_load(&total,SeqCst);
}
"#), CheckPolicy::default()).unwrap().native;
    use native::vm::Value::U;
    for deterministic in [false, true] {
        let mut vm = native::vm::Vm::new(&m);
        if deterministic {
            vm = vm.with_deterministic_scheduler();
        }
        for grain in [1, 2, u64::MAX] {
            assert!(matches!(vm.call("graph", vec![U(0), U(grain)]).unwrap(), U(21)));
        }
        for (mode, grain, reason) in [
            (0, 0, "grain"),
            (1, 1, "cycle"),
            (2, 1, "successor"),
            (3, 1, "offsets"),
            (4, 1, "offsets"),
            (5, 1, "callback failed"),
            (6, 1, "offsets"),
        ] {
            let err = vm.call("graph", vec![U(mode), U(grain)]).unwrap_err();
            assert!(err.contains(reason), "{err}");
        }
    }
    let mut c = native::emit::emit(&m, false);
    c.push_str(r#"
int main(void) {
    const char *why[] = {"grain", "cycle", "successor", "offsets", "offsets", "callback failed", "offsets"};
    for (int i = 0; i < 7; ++i) {
        if (graph(i, i != 0) || !dlm_native_last_error() || !strstr(dlm_native_last_error(), why[i])) return i+1;
        dlm_native_clear_error();
        if (graph(0,1)!=21 || graph(0,SIZE_MAX)!=21 || dlm_native_last_error() || dlm_native_live_allocations()) return 8;
    }
    return dlm_native_runtime_shutdown() ? 0 : 9;
}
"#);
    run_parallel_host(c);
}

#[test]
fn scatter_requires_disjoint_checked_prefixes_and_writes_only_active_lanes() {
    let m = lower_program(&fixture(r#"
fn fill(i:USize, mode:USize)->Simd<U32,8> guarantees(ThreadSafe) {
    assert(mode == 0 || mode == 5 && i != 1);
    let lanes:Simd<U32,8>=simd_iota();
    return simd_wrapping_add(lanes,simd_splat(U32(i)*10));
}
export fn scatter(mode:USize, grain:USize)->U32 {
    let pool:Executor=executor(4,3);
    let mut rows:Buffer<U32>=buffer<U32>(5);
    let mut ids:Buffer<U32>=buffer<U32>(20);
    for i in 0..len(&ids) { ids[i]=99; }
    rows[0]=2; rows[1]=5; rows[2]=5; rows[3]=13; rows[4]=14;
    if mode == 1 { rows[2]=4; }
    if mode == 2 { rows[3]=14; }
    if mode == 3 { rows[4]=21; }
    if mode == 4 { parallel_scatter_into(&pool,&rows,5,grain,fill,&mut ids,mode); }
    parallel_scatter_into(&pool,&rows,0,grain,fill,&mut ids,mode);
    parallel_scatter_into(&pool,&rows,4,grain,fill,&mut ids,mode);
    assert(ids[0]==99 && ids[1]==99 && ids[2]==0 && ids[3]==1 && ids[4]==2);
    for j in 5..13 { assert(ids[j]==U32(j)+15); }
    assert(ids[13]==30 && ids[14]==99 && ids[19]==99);
    return ids[13];
}
"#), CheckPolicy::default()).unwrap().native;
    use native::vm::Value::U;
    for deterministic in [false, true] {
        let mut vm = native::vm::Vm::new(&m);
        if deterministic {
            vm = vm.with_deterministic_scheduler();
        }
        for grain in [1, 2, 100] {
            assert!(matches!(vm.call("scatter", vec![U(0), U(grain)]).unwrap(), U(30)));
        }
        for (mode, reason) in [
            (1, "invalid parallel_scatter_into offsets"),
            (2, "invalid parallel_scatter_into offsets"),
            (3, "destination too short"),
            (4, "offsets too short"),
            (5, "callback failed"),
        ] {
            let err = vm.call("scatter", vec![U(mode), U(1)]).unwrap_err();
            assert!(err.contains(reason), "{err}");
        }
    }
    let mut c = native::emit::emit(&m, false);
    c.push_str(r#"
static _Atomic unsigned hits[128];
static void slow_first(void *raw, size_t i) {
    size_t id = i - (SIZE_MAX - 128);
    atomic_fetch_add(&hits[id], 1);
    if (!id) {
        /* With no stealing the owner of the first 64 items would block here. */
        uint64_t start = dnc_now();
        while (!atomic_load(&hits[1])) {
            if (dnc_now() - start > 3000) dn_fail("no stealing");
            dnc_pause(1);
        }
    }
}
int main(void) {
    const char *why[] = {"grain", "invalid parallel_scatter_into offsets", "invalid parallel_scatter_into offsets",
                         "destination too short", "offsets too short", "callback failed"};
    for (int i = 0; i < 6; ++i) {
        if (scatter(i, i != 0) || !dlm_native_last_error() || !strstr(dlm_native_last_error(), why[i])) return i+1;
        dlm_native_clear_error();
    }
    if (scatter(0,1)!=30 || scatter(0,SIZE_MAX)!=30 || dlm_native_last_error() || dlm_native_live_allocations()) return 7;
    dn_executor *executor = dn_executor_open(2, 2);
    uint64_t before = dlm_native_allocations();
    if (dn_parallel(executor->pool, SIZE_MAX - 128, SIZE_MAX, 1, slow_first, NULL) != 2) return 8;
    if (dlm_native_allocations() != before || executor->pool->tasks != NULL) return 9;
    for (int i = 0; i < 128; ++i) if (atomic_load(&hits[i]) != 1) return 10;
    dn_executor_finalize(executor);
    dn_deallocate(executor);
    return dlm_native_runtime_shutdown() ? 0 : 11;
}
"#);
    run_parallel_host(c);
}

#[test]
fn scatter_does_not_expose_mutable_ranges_or_alias_the_prefix_buffer() {
    let named = r#"
fn pack(i:USize)->Simd<U32,8> guarantees(ThreadSafe) { return simd_iota(); }
fn forward(pool:&Executor, rows:&Buffer<U32>, output:&mut Buffer<U32>)->Unit {
    parallel_scatter_into(pool,rows,2,1,pack,output);
}
fn invoke(pool:&Executor, rows:&mut Buffer<U32>, output:&mut Buffer<U32>)->Unit {
    parallel_scatter_into(pool,rows,2,1,pack,output);
}
"#;
    native::check_program(&fixture(named)).unwrap();
    for alias in [
        "parallel_scatter_into(pool,output,2,1,pack,output)",
        "forward(pool,output,output)",
    ] {
        let p = fixture(&format!("{named}fn alias(pool:&Executor,output:&mut Buffer<U32>)->Unit{{{alias};}}"));
        let errors = native::check_program(&p).unwrap_err();
        assert!(errors.iter().any(|d| d.message.contains("overlapping argument borrows")), "{errors:?}");
    }
    for args in [
        "&rows,2,1,simd_value,&mut rows",
        "&rows,2,1,simd_value,&mut wide",
        "&rows,2,1,simd_value,&ids",
        "&rows,2,1,scalar_value,&mut ids",
        "&rows,2,1,with_input,&mut ids,&ids",
    ] {
        let p = fixture(&format!(r#"
fn simd_value(i:USize)->Simd<U32,8> guarantees(ThreadSafe) {{ return simd_iota(); }}
fn with_input(i:USize,x:&Buffer<U32>)->Simd<U32,8> guarantees(ThreadSafe) {{ return simd_load(x,i); }}
fn scalar_value(i:USize)->U32 guarantees(ThreadSafe) {{ return U32(i); }}
fn main()->Unit {{
    let pool:Executor=executor(2,2);
    let mut rows:Buffer<U32>=buffer<U32>(3);
    let mut ids:Buffer<U32>=buffer<U32>(8);
    let mut wide:Buffer<U64>=buffer<U64>(8);
    parallel_scatter_into(&pool,{args});
}}
"#));
        assert!(native::check_program(&p).is_err(), "accepted {args}");
    }
}

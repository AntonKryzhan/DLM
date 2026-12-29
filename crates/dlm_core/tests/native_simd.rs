use dlm_core::native::{self, build, vm::Vm, Mir, SimdOp};
use dlm_core::{lower_program, parse_module, CheckPolicy, Program};
use std::collections::BTreeSet;
use std::process::Command;

fn checked(source: &str) -> Mir {
    let program = Program::single(parse_module(source).unwrap());
    lower_program(&program, CheckPolicy::default())
        .unwrap()
        .native
}

fn compare(m: &Mir, profiles: &[&str]) {
    let mut vm = Vm::new(m);
    vm.run().unwrap();
    let dir = std::env::temp_dir().join(format!(
        "dlm-simd-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    for &cpu in profiles {
        let options = build::Options {
            cpu: cpu.into(),
            ..Default::default()
        };
        let name = format!("{cpu}{}", std::env::consts::EXE_SUFFIX);
        let exe = build::build(m, &dir.join(name), &options, false).unwrap();
        let r = Command::new(exe).output().unwrap();
        assert!(
            r.status.success(),
            "{cpu}: {}",
            String::from_utf8_lossy(&r.stderr)
        );
        assert_eq!(
            String::from_utf8(r.stdout)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            vm.output
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn catalogue_and_type_boundaries() {
    let mut names = BTreeSet::new();
    for &op in SimdOp::ALL {
        assert!(names.insert(op.name()));
        assert_eq!(SimdOp::parse(op.name()), Some(op));
    }
    for body in [
        "fn f(v:Simd<U8,7>)->Unit{}",
        "fn f()->USize{return simd_lanes();}",
        "fn f(v:Mask<0>)->Unit{}",
        "fn f(v:Simd<USize,8>)->Unit{}",
        "fn f(v:Simd<F32,128>)->Unit{}",
        "fn f(v:Simd<I16,8>)->Unit{let q:Mask<4>=v==v;}",
        "fn f(v:Simd<F32,4>)->Unit{simd_popcount(v);}",
        "fn f(v:Simd<I16,8>)->Unit{simd_fma(v,v,v);}",
        "fn f(v:Simd<F16,8>)->Unit{let q:Simd<BF16,8>=v;}",
        "fn f(v:Simd<U32,4>,k:U8)->Unit{x86_pshufd(v,k);}",
        "fn f(a:&Array<U8,8>,v:Simd<U8,8>)->Unit{simd_masked_store(a,0,mask_all<Mask<8>>(),v);}",
        "fn f(a:&Array<U8,8>)->Unit{simd_load<Simd<U8,3>>(a,0);}",
        "fn f(v:Simd<U32,4>)->Unit guarantees(NoUnwind){simd_mul(v,v);}",
        "fn f()->Unit{simd_cpu_has(\"avx512_everything\");}",
    ] {
        let src = format!("module test.reject\nnative {{ {body} }}");
        assert!(
            native::check_program(&Program::single(parse_module(&src).unwrap())).is_err(),
            "{body}"
        );
    }
}

#[test]
fn masked_memory_integer_edges_and_abi() {
    let m = checked(
        r#"module test.simd
native {
    record Frame repr(C) { x:Simd<U8,256>; m:Mask<256>; }
    export fn brighten(x:Simd<U8,64>,y:Simd<U8,64>)->Simd<U8,64> {
        return simd_saturating_add(x,y);
    }
    fn main()->Unit{
        let m:Mask<256>=mask_from_range(62,202);
        assert(mask_count(m)==140 && mask_first_true(m)==62 && mask_last_true(m)==201);
        assert(mask_count(!m)==116 && mask_last_true(m & !m)==256);
        let x:Simd<U8,256>=simd_iota();
        let frame:Frame=Frame(x,m);
        let y:Simd<U8,256>=simd_expand(frame.m,simd_compress(m,frame.x));
        assert(mask_all_true(y==simd_select(m,x,simd_zero<Simd<U8,256>>())));
        let high:Simd<U8,64>=simd_splat(250);
        let sum:Simd<U8,64>=brighten(high,high);
        assert(simd_extract_lane(sum,63)==255);
        assert(simd_extract_lane(simd_wrapping_add(high,high),63)==244);
        let mut a:Array<U32,5>=array(10,20,30,40,50);
        let live:Mask<16>=mask_from_count(5);
        let i:Simd<U32,16>=simd_iota();
        let j:Simd<U32,16>=simd_insert_lane(i,4,0);
        let data:Simd<U32,16>=simd_masked_gather(&a,i,live);
        assert(simd_reduce_add(data)==150);
        let invalid:Simd<U32,16>=simd_splat(4294967295);
        let indices:Simd<U32,16>=simd_select(live,i,invalid);
        assert(mask_all_true(simd_masked_gather<Simd<U32,16>>(&a,indices,live)==data));
        let reversed:Simd<U32,16>=simd_permute(data,simd_reverse(i));
        assert(simd_extract_lane(reversed,11)==50);
        let u:Simd<U32,8>=simd_iota();
        let k:Simd<U32,8>=simd_wrapping_add(u,simd_splat(4));
        let shuffled:Simd<U32,8>=simd_shuffle(u,u,k);
        assert(simd_extract_lane(shuffled,3)==7 && simd_extract_lane(shuffled,4)==0);
        let words:Simd<I16,32>=simd_iota();
        assert(mask_to_bits(words>=simd_splat(13))==4294959104);
        simd_masked_scatter(&mut a,j,live,data);
        assert(a[0]==50 && a[4]==50);
        let empty:Mask<16>=mask_none();
        let v:Simd<U32,16>=simd_masked_load_merge(&a,18446744073709551615,empty,i);
        simd_masked_store(&mut a,18446744073709551615,empty,v);
        assert(mask_all_true(i==v));
        let den:Simd<U32,16>=simd_select(live,simd_splat<Simd<U32,16>>(2),simd_zero<Simd<U32,16>>());
        let safe:Simd<U32,16>=simd_masked_div(live,i,data,den);
        assert(simd_extract_lane(safe,4)==25 && simd_extract_lane(safe,5)==5);
        print(simd_reduce_xor(safe));
    }
}"#,
    );
    assert_eq!(m.layouts["Frame"].size, 288);
    assert!(m.render().contains("Memory simd_masked_scatter"));
    compare(&m, &["scalar", "sse2", "avx2", "avx512", "auto"]);
}

#[test]
fn floating_formats_and_order() {
    let m = checked(
        r#"module test.simd_fp
native {
    fn main()->Unit{
        let tiny:Simd<F16,4>=simd_bitcast(simd_splat<Simd<U16,4>>(1));
        assert(mask_all_true(simd_is_subnormal(tiny)) && mask_none_true(simd_is_normal(tiny)));
        let x:Simd<F16,16>=simd_splat(1.5);
        let y:Simd<F16,16>=simd_iota();
        let z:Simd<F32,16>=simd_convert(x*y+x);
        let b:Simd<BF16,16>=simd_convert(z);
        assert(simd_extract_lane(b,15)==24.0);
        let raw:Simd<U16,16>=simd_to_f16_bits(z);
        assert(mask_all_true(simd_from_f16_bits(raw)==z));
        let input:Array<F32,8>=array(-0.0,0.0,nan<F32>(),infinity<F32>(),-infinity<F32>(),from_bits<F32>(U32(1)),2.5,-3.5);
        let a:Simd<F32,8>=simd_load(&input,0);
        assert(mask_to_bits(simd_is_negative_zero(a))==1);
        assert(mask_to_bits(simd_is_inf(a))==24 && mask_to_bits(simd_is_nan(a))==4);
        assert(mask_to_bits(simd_is_subnormal(a))==32);
        let subset:Simd<F32,8>=simd_compress(mask_from_bits<Mask<8>>(45),a);
        let mut out:Array<F32,5>=zero();
        simd_masked_store(&mut out,1,mask_from_count<Mask<8>>(4),subset);
        assert(bits(out[1])==bits(input[0]) && bits(out[2])==bits(input[2]));
        assert(bits(out[3])==bits(input[3]) && bits(out[4])==bits(input[5]));
        assert(bits(simd_extract_lane(subset,4))==U32(0));
        assert(simd_extract_lane(simd_round_even(a),6)==2.0);
        let f:Array<F32,4>=array(16777216.0,1.0,-16777216.0,1.0);
        let v:Simd<F32,4>=simd_load(&f,0);
        assert(simd_reduce_add(v)==1.0);
        assert(simd_extract_lane(simd_eq(v,v),0)==1.0);
        let table:Array<F64,2>=array(1.0,3.0);
        let pos:Simd<F64,32>=simd_splat(0.5);
        print(simd_reduce_add(simd_lut_linear(&table,pos)));
    }
}"#,
    );
    compare(&m, &["auto", "scalar"]);
}

#[test]
fn standard_library_remainders() {
    let body = r#"
native {
    fn main()->Unit{
        for n in 0..68 {
            let mut a:Buffer<U8>=buffer<U8>(n);
            let mut b:Buffer<I8>=buffer<I8>(n);
            let mut x:Buffer<I16>=buffer<I16>(n);
            let mut y:Buffer<I16>=buffer<I16>(n);
            for j in 0..n { a[j]=255;b[j]=-128;x[j]=-32768;y[j]=-32768; }
            assert(simd_find_byte(&a,0)==n && simd_count_byte(&a,255)==n);
            assert(simd_dot_i16_i64(&x,&y)==I64(n)*1073741824);
            assert(simd_dot_u8_i8_i64(&a,&b)==I64(n)*(-32640));
        }
        print("SIMD");
    }
}
"#;
    let m = checked(&format!(
        "{}\n{body}",
        include_str!("../../../lib/std/simd.dlm")
    ));
    compare(&m, &["auto"]);
}

#[test]
fn stable_visibility_compaction() {
    let body = r#"
native {
    fn check_mask16(pattern:USize)->Unit{
        let ids:Simd<U32,16>=simd_wrapping_add(simd_iota<Simd<U32,16>>(),simd_splat(1));
        let keep:Mask<16>=mask_from_bits(U64(pattern));
        let packed:Simd<U32,16>=simd_compress(keep,ids);
        let mut slots:Array<U32,18>=zero();
        simd_masked_store(&mut slots,1,keep,ids);
        let mut rest:USize=pattern;
        let mut at:USize=0;
        for i in 0..16 {
            if rest%2==1 {
                assert(slots[i+1]==U32(i+1));
                assert(simd_extract_lane(packed,at)==U32(i+1));
                at=at+1;
            } else { assert(slots[i+1]==0); }
            rest=rest/2;
        }
        assert(slots[0]==0 && slots[17]==0);
        for i in at..16 { assert(simd_extract_lane(packed,i)==0); }
    }
    fn check_batch(n:USize,limit:U32)->Unit{
        let mut ids:Buffer<U32>=buffer<U32>(n);
        let mut out:Buffer<U32>=buffer<U32>(n+1);
        for i in 0..n {
            ids[i]=U32((i*2053)%4096);
            if i%17==16 { ids[i]=2147483648; }
        }
        for i in 0..(n+1) { out[i]=4294967295; }
        let count:USize=simd_filter_ge_u32(&ids,limit,&mut out);
        let mut at:USize=0;
        for i in 0..n {
            if ids[i]>=limit {
                assert(at<count && out[at]==ids[i]);
                at=at+1;
            }
        }
        assert(at==count);
        for i in count..(n+1) { assert(out[i]==4294967295); }
    }
    fn main()->Unit{
        let ids:Simd<U32,8>=simd_iota();
        let one:Simd<U32,8>=simd_splat(1);
        let zeroes:Simd<U32,8>=simd_zero();
        for pattern in 0..256 {
            check_mask16(pattern+256*((pattern*37)%256));
            let keep:Mask<8>=mask_from_bits(U64(pattern));
            let packed:Simd<U32,8>=simd_compress(keep,ids);
            let prefix:Simd<U32,8>=simd_prefix_sum(simd_select(keep,one,zeroes));
            let mut rest:USize=pattern;
            let mut at:USize=0;
            for i in 0..8 {
                if rest%2==1 {
                    assert(simd_extract_lane(packed,at)==U32(i));
                    at=at+1;
                }
                assert(simd_extract_lane(prefix,i)==U32(at));
                rest=rest/2;
            }
            assert(mask_count(keep)==at);
            for i in at..8 { assert(simd_extract_lane(packed,i)==0); }
        }
        check_mask16(255);
        check_mask16(65280);
        check_mask16(65535);
        for n in 0..66 {
            check_batch(n,0);
            check_batch(n,2053);
            check_batch(n,2147483648);
            check_batch(n,4294967295);
        }
        for n in 2047..2050 { check_batch(n,2048); }
    }
}
"#;
    let m = checked(&format!(
        "{}\n{body}",
        include_str!("../../../lib/std/simd.dlm")
    ));
    let c = native::emit::emit(&m, true);
    assert_eq!(c.matches("dn_compress8_index[256]").count(), 1);
    assert!(c.contains("_mm256_permutevar8x32_epi32"));
    assert!(c.contains("_mm256_maskstore_epi32"));
    assert!(c.contains("_mm512_maskz_compress_epi32"));
    compare(&m, &["scalar", "sse2", "avx2", "avx512", "auto"]);
}

#[test]
fn vector_loop_and_intrinsic_across_await() {
    let m = checked(
        r#"module test.suspend
native {
    async fn indices()->Simd<U32,4>{await yield_now();return simd_iota();}
    async fn shuffled()->Simd<U32,4>{
        let a:Simd<U32,4>=simd_splat(8);
        let b:Simd<U32,4>=simd_wrapping_add(a,await indices());
        if simd_cpu_has("sse2"){return x86_pshufd(b,27);}
        return simd_reverse(b);
    }
    fn main()->Unit{
        let r:Simd<U32,4>=block_on(shuffled());
        assert(simd_extract_lane(r,0)==11 && simd_extract_lane(r,3)==8);
        let mut a:Array<F32,39>=zero();
        let b:Array<F32,39>=zero();
        for j in 3..38{a[j]=b[j]+2.5;}
        assert(a[2]==0.0 && a[3]==2.5 && a[37]==2.5 && a[38]==0.0);
        print(simd_reduce_add(r));
    }
}"#,
    );
    compare(&m, &["auto", "scalar"]);
}

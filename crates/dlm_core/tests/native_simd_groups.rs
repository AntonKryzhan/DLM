use dlm_core::{lower_program, native, parse_module, CheckPolicy, Program};
use std::{fs, process::Command};

const KERNELS: &str = r#"module test.simd_groups
native {
    export unsafe fn xyz32(px:Ptr<F32>, py:Ptr<F32>, pz:Ptr<F32>,
        pa:Ptr<F32>, pb:Ptr<F32>, pc:Ptr<F32>, first:USize, end:USize, ny:USize, dt:F32) -> Unit {
        let mut x:ForeignBuffer<F32> = foreign(px,end);
        let mut y:ForeignBuffer<F32> = foreign(py,ny);
        let mut z:ForeignBuffer<F32> = foreign(pz,end);
        let a:ForeignBuffer<F32> = foreign(pa,end);
        let b:ForeignBuffer<F32> = foreign(pb,end);
        let c:ForeignBuffer<F32> = foreign(pc,end);
        for i in first..end {
            x[i] = x[i] + a[i]*dt;
            y[i] = y[i] + b[i]*dt;
            z[i] = z[i] + c[i]*dt;
        }
    }

    export unsafe fn overwrite32(px:Ptr<F32>, py:Ptr<F32>, end:USize) -> Unit {
        let mut x:ForeignBuffer<F32> = foreign(px,end);
        let y:ForeignBuffer<F32> = foreign(py,end);
        for i in 0..end {
            x[i] = x[i] + 1.0;
            x[i] = y[i] + 2.0;
        }
    }

    export unsafe fn uniform32(px:Ptr<F32>, pw:Ptr<F32>, end:USize, nw:USize, tap:USize) -> Unit {
        let mut x:ForeignBuffer<F32> = foreign(px,end);
        let w:ForeignBuffer<F32> = foreign(pw,nw);
        for i in 2..end {
            x[i] = x[i]+1.0;
            let scale:F32 = w[tap]*2.0;
            x[i] = x[i]*scale + w[tap]*2.0;
        }
    }

    export unsafe fn pack32(px:Ptr<F32>, py:Ptr<F32>, nx:USize, ny:USize, k:F32) -> Unit {
        let mut x:ForeignBuffer<F32> = foreign(px,nx);
        let y:ForeignBuffer<F32> = foreign(py,ny);
        x[1] = y[1]*k+2.0;
        x[2] = y[2]*k+2.0;
        x[3] = y[3]*k+2.0;
        x[4] = y[4]*k+2.0;
    }

    fn in_place(x:&mut Array<F64,41>) -> Unit {
        x[0] = x[0]*0.5;
        x[1] = x[1]*0.5;
        for i in 2..41 { x[i] = x[i]+x[0]; }
        for i in 0..41 { x[i] = x[i]+x[0]; }
    }

    fn xyz64(x:&mut Buffer<F64>, y:&mut Buffer<F64>, z:&mut Buffer<F64>,
        a:&Buffer<F64>, b:&Buffer<F64>, c:&Buffer<F64>, end:USize) -> Unit {
        for i in 3..end {
            x[i] = x[i] + a[i]*0.5;
            y[i] = y[i] - b[i]*0.25;
            z[i] = z[i] + c[i]/2.0;
        }
    }

    fn dependent(x:&mut Buffer<F64>, y:&mut Buffer<F64>, end:USize) -> Unit {
        for i in 3..end {
            x[i] = x[i] + 1.0;
            y[i] = x[i] - y[i];
            x[i] = y[i] * 2.0;
        }
    }

    fn fill32(x:&mut Buffer<F32>, end:USize) -> Unit {
        for i in 1..end { x[i] = -0.0; }
    }

    union Overlay repr(C) { values:Array<F32,32>; first:F32; }
    export unsafe fn overlay() -> Unit {
        let mut u:Overlay = union_zero<Overlay>();
        for i in 0..32 { u.values[i] = u.first+1.0; }
        assert(u.values[0]==1.0 && u.values[31]==2.0);
    }

    fn halves(x:&mut Buffer<F32>) -> Unit {
        let mut parts:Split<F32> = split_at_mut(x,21);
        for i in 0..21 {
            parts.left[i] = parts.left[i]+1.0;
            parts.right[i] = parts.left[i]*2.0;
        }
    }

    record Wind repr(C) { gain:F32; }
    fn locals32(x:&mut Buffer<F32>, y:&mut Buffer<F32>, end:USize, wind:Wind) -> Unit {
        for i in 1..end {
            let half:F32 = x[i]*wind.gain;
            let next:F32 = half+0.25;
            x[i] = next;
            y[i] = half+next;
        }
    }

    export fn check_buffers() -> Unit {
        let mut arr:Array<F64,41> = zero();
        arr[0] = 4.0;
        arr[1] = -0.0;
        in_place(&mut arr);
        assert(arr[0]==4.0 && arr[1]==4.0);
        for i in 2..41 { assert(arr[i]==6.0); }

        let mut u:Buffer<F32> = buffer<F32>(43);
        let mut v:Buffer<F32> = buffer<F32>(43);
        halves(&mut u);
        assert(u[20]==1.0 && u[41]==2.0 && u[42]==0.0);
        for i in 0..43 { u[i] = cast<F32>(i); }
        locals32(&mut u,&mut v,42,Wind(0.5));
        for i in 1..42 {
            assert(u[i] == cast<F32>(i)*0.5+0.25 && v[i] == cast<F32>(i)+0.25);
        }
        fill32(&mut u,42);
        for i in 1..42 { assert(bits(u[i]) == U32(0x80000000)); }
        assert(bits(u[0]) == U32(0) && u[42] == 42.0);

        let mut x:Buffer<F64> = buffer<F64>(43);
        let mut y:Buffer<F64> = buffer<F64>(43);
        let mut z:Buffer<F64> = buffer<F64>(43);
        let mut a:Buffer<F64> = buffer<F64>(43);
        let mut b:Buffer<F64> = buffer<F64>(43);
        let mut c:Buffer<F64> = buffer<F64>(43);
        for i in 0..43 {
            a[i] = cast<F64>(i);
            b[i] = cast<F64>(i)+1.0;
            c[i] = cast<F64>(i)+2.0;
        }
        for n in 0..44 {
            for i in 0..43 { x[i] = 1.0; y[i] = 2.0; z[i] = 3.0; }
            xyz64(&mut x,&mut y,&mut z,&a,&b,&c,n);
            dependent(&mut x,&mut y,n);
            for i in 0..43 {
                if i >= 3 && i < n {
                    let expected:F64 = a[i]*0.5 + b[i]*0.25;
                    assert(x[i] == expected*2.0 && y[i] == expected && z[i] == 3.0+c[i]/2.0);
                } else {
                    assert(x[i] == 1.0 && y[i] == 2.0 && z[i] == 3.0);
                }
            }
        }
    }
    fn main() -> Unit { check_buffers(); }
}"#;

// Use the C ABI to supply overlapping ForeignBuffers. Compare every byte,
// including untouched suffixes and writes before a checked access failure.
const HOST: &str = r#"
#include <assert.h>
static void check(size_t x, size_t y, size_t b, size_t end, size_t ny) {
    float data[288], ref[288];
    for (int i=0; i<288; i++) data[i]=ref[i]=(float)(i-97);
    for (size_t i=2; i<end; i++) {
        ref[x+i] += ref[144+i]*0.5f;
        if (i>=ny) break;
        ref[y+i] += ref[b+i]*0.5f;
        ref[96+i] += ref[240+i]*0.5f;
    }
    xyz32(data+x,data+y,data+96,data+144,data+b,data+240,2,end,ny,0.5f);
    const char *err=dlm_native_last_error();
    if (end>ny && end>2) assert(err && strstr(err,"index out of bounds"));
    else assert(!err);
    assert(!memcmp(data,ref,sizeof data));
}
static void check_uniform(size_t base,size_t tap,size_t end,size_t nw){
    float data[96], ref[96];
    for(size_t i=0;i<96;i++)data[i]=ref[i]=(float)(i+1)*0.25f;
    for(size_t i=2;i<end;i++){
        ref[i]+=1.0f;
        if(tap>=nw)break;
        float scale=ref[base+tap]*2.0f;
        ref[i]=ref[i]*scale+scale;
    }
    uniform32(data,nw?data+base:NULL,end,nw,tap);
    const char *err=dlm_native_last_error();
    if(end>2 && tap>=nw)assert(err && strstr(err,"index out of bounds"));
    else assert(!err);
    assert(!memcmp(data,ref,sizeof data));
}
static void check_pack(size_t x,size_t y,size_t nx,size_t ny){
    float data[16], ref[16];
    for(size_t i=0;i<16;i++)data[i]=ref[i]=(float)(i+1);
    for(size_t i=1;i<=4 && i<nx && i<ny;i++)ref[x+i]=ref[y+i]*0.25f+2.0f;
    pack32(data+x,data+y,nx,ny,0.25f);
    const char *err=dlm_native_last_error();
    if(nx<5 || ny<5)assert(err && strstr(err,"index out of bounds"));
    else assert(!err);
    assert(!memcmp(data,ref,sizeof data));
}
int main(void) {
    dlm_native_thread_init();
    overlay();
    assert(!dlm_native_last_error());
    check_buffers();
    assert(!dlm_native_last_error());
    for (size_t end=0; end<=41; end++) check(0,48,192,end,end);
    check(0,1,192,41,41);  // y[i] aliases x[i+1]
    check(1,48,0,41,41);   // x[i] aliases b[i+1]
    check(0,48,0,41,41);   // b[i] must see the new x[i]
    check(0,0,192,41,41);  // both writes target the same lane
    check(0,48,192,41,17); // x[17] is stored before y[17] fails
    for(size_t end=0;end<=41;end++)check_uniform(48,1,end,9);
    check_uniform(0,1,41,41);  // read just before destination
    check_uniform(7,3,41,9);  // interior alias via a different base
    check_uniform(0,2,41,41);  // updated on the first iteration
    check_uniform(0,SIZE_MAX,2,0); // empty, null pointer and invalid index
    check_uniform(0,SIZE_MAX,41,0); // one store before the error
    for(size_t nx=0;nx<=6;nx++)for(size_t ny=0;ny<=6;ny++)check_pack(8,0,nx,ny);
    check_pack(1,0,5,5); // true dependence between statements
    check_pack(0,0,5,5);
    float shared[41]={0};
    overwrite32(shared,shared,41);
    assert(!dlm_native_last_error());
    for (size_t i=0; i<41; i++) assert(shared[i]==3.0f);
    return 0;
}
"#;

#[test]
fn grouped_float_loops_preserve_scalar_order_and_bounds() {
    let program = Program::single(parse_module(KERNELS).unwrap());
    let m = lower_program(&program, CheckPolicy::allow_unsafe())
        .unwrap()
        .native;
    native::vm::Vm::new(&m).run().unwrap();
    let mut c = native::emit::emit(&m, false);
    assert!(!c.contains("dn_v32_overlay("));
    for kernel in ["xyz32", "xyz64", "fill32", "locals32", "halves"] {
        assert!(
            c.contains(&format!("dn_v32_{kernel}(")),
            "missing AVX2 kernel {kernel}"
        );
        assert!(
            c.contains(&format!("dn_v64_{kernel}(")),
            "missing AVX512 kernel {kernel}"
        );
    }
    let dir = std::env::temp_dir().join(format!("dlm-simd-groups-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut report = String::new();
    native::build::build_with_report(
        &m,
        &dir.join("inspect"),
        &native::build::Options::default(),
        true,
        Some(&mut report),
    )
    .unwrap();
    assert!(report.contains("uniform32 cpu=auto guarded F32 stores=1 inputs=1 max-bytes=64 licm=2 point-loads=1 bounds=2"), "{report}");
    assert!(report.contains("pack32 cpu=auto slp F32"), "{report}");
    assert!(report.contains("in_place cpu=auto slp F64"), "{report}");
    assert!(report.contains("in_place cpu=auto guarded F64 stores=1 inputs=1 max-bytes=64 licm=1 point-loads=1 bounds=0"), "{report}");
    let source = dir.join("groups.c");
    c.push_str(HOST);
    fs::write(&source, c).unwrap();
    for profile in [0, 1] {
        let exe = dir.join(format!("groups-{profile}{}", std::env::consts::EXE_SUFFIX));
        let result = Command::new(dlm_core::default_c_compiler())
            .args(["-std=gnu11", "-O2", "-fno-fast-math", "-ffp-contract=off"])
            .arg(format!("-DDN_CPU_PROFILE={profile}"))
            .arg(&source)
            .args(["-lm", "-o"])
            .arg(&exe)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let result = Command::new(&exe).output().unwrap();
        assert!(
            result.status.success(),
            "profile {profile}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

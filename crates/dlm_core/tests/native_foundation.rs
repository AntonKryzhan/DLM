use dlm_core::native::{self, Mir};
use dlm_core::{lower_program, parse_module, CheckPolicy, Program};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
static SERIAL: AtomicUsize = AtomicUsize::new(0);
fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "dlm-native-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn mir(body: &str) -> Mir {
    let m = parse_module(&format!("module test.native\nnative {{\n{body}\n}}\n")).unwrap();
    lower_program(&Program::single(m), CheckPolicy::allow_unsafe())
        .unwrap()
        .native
}
fn reject(body: &str, why: &str) {
    let module = parse_module(&format!("module test.native\nnative {{\n{body}\n}}\n")).unwrap();
    let errors = native::check_program(&Program::single(module)).unwrap_err();
    assert!(
        errors.iter().any(|e| e.message.contains(why)),
        "expected {why}: {errors:?}"
    );
}
fn run_c(m: &Mir) -> String {
    run_c_profile(m, "auto")
}
fn run_c_profile(m: &Mir, cpu: &str) -> String {
    let d = dir();
    let exe = native::build::build(
        m,
        &d.join("demo"),
        &native::build::Options { cpu: cpu.into(), ..Default::default() },
        false,
    ).unwrap();
    let r = Command::new(&exe).output().unwrap();
    assert!(
        r.status.success(),
        "CPU {cpu}; status {:?}\nstdout:\n{}\nstderr:\n{}",
        r.status.code(), String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr)
    );
    let s = String::from_utf8(r.stdout).unwrap().replace("\r\n", "\n");
    std::fs::remove_dir_all(d).unwrap();
    s
}
#[test]
fn full_application_matches_reference() {
    let p = Program::single(
        parse_module(include_str!("../../../examples/native/foundation.dlm")).unwrap(),
    );
    let m = lower_program(&p, CheckPolicy::research()).unwrap().native;
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), format!("{}\n", vm.output.join("\n")));
}
#[test]
fn machine_integer_boundaries_and_ieee_values() {
    let m = mir(r#"
fn main() -> Unit {
 let a: U8 = 255; let b: I8 = -128;
 assert(wrapping_add(a, U8(1)) == U8(0));
 assert(saturating_add(a, U8(1)) == U8(255));
 assert(saturating_sub(b, I8(1)) == I8(-128));
 assert(wrapping_sub(b, I8(1)) == I8(127));
 let c: U16 = 65535; let d: I16 = -32768;
 assert(wrapping_mul(c, U16(2)) == U16(65534));
 assert((d >> I16(3)) == I16(-4096));
 let e: U32 = 4294967295; let f: I32 = -2147483648;
 assert(wrapping_add(e, U32(1)) == U32(0));
 assert(saturating_sub(f, I32(1)) == f);
 let g: U64 = 18446744073709551615; let h: I64 = -9223372036854775808;
 assert(wrapping_mul(g,g) == U64(1));
 assert(saturating_mul(g,g) == g);
 assert((h >> I64(63)) == I64(-1));
 let us: USize = 18446744073709551615; let si: ISize = -9223372036854775808;
 assert(wrapping_add(us,USize(1)) == USize(0));
 assert(wrapping_sub(si,ISize(1)) == ISize(9223372036854775807));
 let x: F32 = 16777216.0;
 assert(x + F32(1) == x);
 assert(sign_bit(F32(-0.0)));
 assert(is_nan(nan<F64>()));
 assert(!is_finite(infinity<F32>()));
 assert(bits(from_bits<F64>(U64(9221120237041090561))) == U64(9221120237041090561));
 print("machine OK");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "machine OK\n");
}

#[test]
fn binary32_rounding_is_direct_and_hex_digits_are_not_exponents() {
    let m = mir(r#"
fn main()->Unit{
 let a:U64=9223372586610589697;
 assert(bits(cast<F32>(a))==U32(0x5f000001));
 let b:I64=4611686293305294849;
 assert(bits(cast<F32>(b))==U32(0x5e800001));
 let c:F32=1.00000005960464477539062500000000000000000000000000000000000000001;
 assert(bits(c)==U32(0x3f800001));
 let d:F32=0x8000008000000001;
 assert(bits(d)==U32(0x5f000001));
 let h:USize=0xDEADBEEF;assert(h==USize(3735928559));
 assert(0xFE+1==USize(255));
 let min:I64=-9_223_372_036_854_775_808;
 let hexmin:I64=-0x8000000000000000;assert(min==hexmin);
 let separated:U64=18_446_744_073_709_551_615;
 assert(separated==U64(0xFFFF_FFFF_FFFF_FFFF));
 let decimal:F64=1_2.2_5;assert(decimal==F64(12.25));
 let hexfloat:F32=0x1_0;assert(hexfloat==F32(16.0));
 assert(is_nan(nan<F32>()));assert(sign_bit(F64(-0.0)));
 print("rounding OK");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    let d = dir();
    let exe = d.join("rounding");
    let options = native::build::Options {
        flags: vec!["-ffast-math".into()],
        ..Default::default()
    };
    native::build::build(&m, &exe, &options, false).unwrap();
    let r = Command::new(&exe).output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert_eq!(
        String::from_utf8_lossy(&r.stdout).replace("\r\n", "\n"),
        "rounding OK\n"
    );
    std::fs::remove_dir_all(d).unwrap();
}
#[test]
fn scalar_functions_have_no_dynamic_values_or_heap_calls() {
    let m=mir("export fn affine(x:F64,y:F64,z:F64)->F64 guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe){return x*y+z;}");
    let c = native::emit::emit(&m, false);
    let start = c
        .find("static double dn_f_affine(double v_x,double v_y,double v_z) {")
        .unwrap();
    let end = c[start..].find("\n}\n").unwrap() + start;
    assert!(!c[start..end].contains("allocate"));
    assert!(!c.contains("DV *"));
    let d = dir();
    let source = d.join("a.c");
    std::fs::write(&source, c).unwrap();
    let assembly = d.join("a.s");
    let r = Command::new(dlm_core::default_c_compiler())
        .args(["-std=gnu11", "-O2", "-S", "-ffp-contract=off"])
        .arg(&source)
        .arg("-o")
        .arg(&assembly)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let s = std::fs::read_to_string(assembly).unwrap();
    assert!(s.contains("mulsd") && s.contains("addsd"));
    std::fs::remove_dir_all(d).unwrap();
}
#[test]
fn ownership_aliases_and_effect_lies_are_rejected() {
    reject("fn main()->Unit{let a:Buffer<F64>=buffer<F64>(2);let b:Buffer<F64>=move a;print(len(&a));}","use after move");
    reject(
        "fn main()->Unit{let a:Buffer<F64>=buffer<F64>(2);let b:Buffer<F64>=a;}",
        "explicit move",
    );
    reject("fn main()->Unit{let mut a:Buffer<F64>=buffer<F64>(2);let s:MutSlice<F64>=mut_slice(&mut a,0,2);a[0]=1.0;print(len(&s));}","borrow conflict");
    reject("fn g()->F64{let b:Buffer<F64>=buffer<F64>(4);return 1.0;} fn f()->F64 guarantees(NoAlloc){return g();}","violates NoAlloc");
    reject(
        "fn f()->Unit guarantees(BoundedWork){while true{break;}}",
        "violates BoundedWork",
    );
    reject(
        "fn main()->Unit{let a:AtomicU32=atomic<U32>(0);print(atomic_load(&a,Release));}",
        "load cannot",
    );
    reject("fn main()->Unit{let a:AtomicU32=atomic<U32>(0);atomic_compare_exchange(&a,0,1,Release,Acquire);}","failure ordering");
    reject(
        "fn main()->Unit{let mut a:Buffer<U8>=buffer<U8>(2);let s:Slice<U8>=slice(&a,0,2);s[0]=2;}",
        "immutable",
    );
    reject(
        "unsafe fn bad()->Slice<U8>{let mut a:Buffer<U8>=buffer<U8>(2);return slice(&a,0,2);}",
        "returning a borrow",
    );
    reject(
        "extern \"C\" fn f(x:U32)->U32 from \"untrusted\";",
        "trust list",
    );
}
#[test]
fn split_slices_and_partial_record_moves() {
    let m = mir(r#"
record State repr(C){a:Buffer<U32>;b:Buffer<U32>;}
fn main()->Unit{
 let mut a:Buffer<U32>=buffer<U32>(8);
 {let mut parts:Split<U32>=split_at_mut(&mut a,3);parts.left[0]=U32(9);parts.right[0]=U32(7);}
 assert(a[0]==U32(9));assert(a[3]==U32(7));
 let mut state:State=State(move a,buffer<U32>(1));
 let b:Buffer<U32>=move state.a;
 state.b[0]=U32(5);
 assert(b[3]==U32(7));assert(state.b[0]==U32(5));
 print("ownership OK");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "ownership OK\n");
}
#[test]
fn forged_native_ir_is_rejected() {
    let mut m = mir("export fn f(x:F64)->F64{return x+1.0;}");
    m.layouts.insert(
        "forged".into(),
        native::Layout {
            size: 1,
            align: 1,
            offsets: vec![],
            version: 1,
        },
    );
    assert!(native::build::build(&m, &dir().join("bad"), &Default::default(), true).is_err());
}
#[cfg(target_os = "linux")]
#[test]
fn shared_library_abi_instances_callbacks_and_threads() {
    let m = mir(r#"
 trust "fixture";
 record Packet repr(C,version=3){tag:U32;value:F64;}
 record State repr(C){counter:AtomicU64;data:Buffer<F64>;}
 record Registration repr(C){state:Box<State>;token:U64;}
 extern "C" fn fixture_sum(p:Packet,data:Ptr<F64>,n:USize)->F64 from "fixture" guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe);
 extern "C" fn fixture_parallel(cb:FnPtr<OpaqueHandle,U64,U64>,ctx:OpaqueHandle)->U64 from "fixture" guarantees(NoAlloc,NoIO,NoUnwind,ThreadSafe);
 extern "C" fn fixture_register(cb:FnPtr<OpaqueHandle,U64,U64>,ctx:OpaqueHandle)->U64 from "fixture" guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork);
 extern "C" fn fixture_cancel(token:U64)->Unit from "fixture" guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork);
 extern "C" fn fixture_fire(token:U64,count:U64)->U64 from "fixture" guarantees(NoAlloc,NoIO,NoUnwind);
 extern "C" fn fixture_nested(cb:FnPtr<U64,U64>,depth:U64)->U64 from "fixture" guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind);
 export fn create(seed:U64)->OpaqueHandle{let state:Box<State>=box<State>(State(atomic<U64>(seed),buffer<F64>(8)));return handle(into_raw(move state));}
 export unsafe fn destroy(h:OpaqueHandle)->Unit{let owner:Box<State>=from_raw(handle_ptr<State>(h));}
 unsafe fn callback(userdata:OpaqueHandle,amount:U64)->U64{
   let ctx:Ptr<State>=handle_ptr<State>(userdata);
   let mut old:U64=atomic_load(&(*ctx).counter,Relaxed);
   while true{if atomic_compare_exchange(&(*ctx).counter,old,old+amount,AcqRel,Acquire){return old+amount;}old=atomic_load(&(*ctx).counter,Relaxed);}
 }
 export unsafe fn parallel(h:OpaqueHandle)->U64{return fixture_parallel(fn_ptr(callback),h);}
 unsafe fn nested(depth:U64)->U64{if depth==U64(0){return U64(7);}return fixture_nested(fn_ptr(nested),depth-U64(1))+U64(1);}
 export unsafe fn reentrant(depth:U64)->U64{return nested(depth);}
 export unsafe fn subscribe(seed:U64)->OpaqueHandle{
   let state:Box<State>=box<State>(State(atomic<U64>(seed),buffer<F64>(8)));
   let mut registration:Box<Registration>=box<Registration>(Registration(move state,U64(0)));
   let token:U64=fixture_register(fn_ptr(callback),handle(as_raw(borrowed_ptr(&mut *registration.state))));
   assert(token!=U64(0));
   registration.token=token;
   return handle(into_raw(move registration));
 }
 export unsafe fn fire(h:OpaqueHandle,count:U64)->U64{return fixture_fire((*handle_ptr<Registration>(h)).token,count);}
 export unsafe fn unsubscribe(h:OpaqueHandle)->U64{
   let registration:Box<Registration>=from_raw(handle_ptr<Registration>(h));
   let token:U64=registration.token;
   fixture_cancel(token);
   return fixture_fire(token,U64(1));
 }
 export unsafe fn value(h:OpaqueHandle)->U64{return atomic_load(&(*handle_ptr<State>(h)).counter,Acquire);}
 export unsafe fn external(p:Packet,data:Ptr<F64>,n:USize)->F64{return fixture_sum(p,data,n);}
 export fn fail_after_alloc()->U64{let b:Buffer<F64>=buffer<F64>(32);assert(false);return U64(7);}
 "#);
    let d = dir();
    let fixture = d.join("fixture.c");
    std::fs::write(&fixture,r#"
#include <stdint.h>
#include <stddef.h>
#include <pthread.h>
typedef struct{uint32_t tag;double value;} Packet;
double fixture_sum(Packet p,double *x,size_t n){double s=p.value;for(size_t i=0;i<n;i++)s+=x[i];return s+p.tag;}
typedef uint64_t(*Callback)(void*,uint64_t);
typedef struct{Callback cb;void *ctx;} Job;
static Job registrations[8];
uint64_t fixture_register(Callback cb,void *ctx){for(size_t i=0;i<8;i++)if(!registrations[i].cb){registrations[i]=(Job){cb,ctx};return i+1;}return 0;}
void fixture_cancel(uint64_t token){if(token&&token<=8)registrations[token-1]=(Job){0};}
uint64_t fixture_fire(uint64_t token,uint64_t count){if(!token||token>8||!registrations[token-1].cb)return 0;Job j=registrations[token-1];uint64_t value=0;for(uint64_t i=0;i<count;i++)value=j.cb(j.ctx,1);return value;}
uint64_t fixture_nested(uint64_t(*cb)(uint64_t),uint64_t depth){return cb(depth);}
static void *worker(void *p){Job *j=p;for(int i=0;i<1000;i++)j->cb(j->ctx,1);return 0;}
uint64_t fixture_parallel(Callback cb,void *ctx){pthread_t t[4];Job j={cb,ctx};for(int i=0;i<4;i++)pthread_create(t+i,0,worker,&j);for(int i=0;i<4;i++)pthread_join(t[i],0);return 4000;}
"#).unwrap();
    let obj = d.join("fixture.o");
    assert!(Command::new(dlm_core::default_c_compiler())
        .args(["-c", "-fPIC"])
        .arg(&fixture)
        .arg("-o")
        .arg(&obj)
        .status()
        .unwrap()
        .success());
    let so = d.join("app.so");
    let opts = native::build::Options {
        artifact: native::build::Artifact::Sharedlib,
        objects: vec![obj],
        flags: vec!["-pthread".into()],
        ..Default::default()
    };
    native::build::build(&m, &so, &opts, false).unwrap();
    let host = d.join("host.c");
    std::fs::write(&host,r#"
#include <assert.h>
#include <dlfcn.h>
#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
typedef struct{uint32_t tag;double value;} Packet;
#define SYM(T,n) T n=(T)dlsym(lib,#n);assert(n)
int main(int argc,char **argv){assert(argc==2);void *lib=dlopen(argv[1],RTLD_NOW);if(!lib){puts(dlerror());return 1;}
 typedef void *(*Create)(uint64_t);typedef void(*Destroy)(void*);typedef uint64_t(*Value)(void*);typedef uint64_t(*Parallel)(void*);typedef uint64_t(*Fire)(void*,uint64_t);typedef uint64_t(*Reentrant)(uint64_t);typedef double(*External)(Packet,double*,size_t);typedef size_t(*Size)(void);typedef const char*(*Error)(void);typedef uint64_t(*Count)(void);
 SYM(Create,create);SYM(Destroy,destroy);SYM(Value,value);SYM(Parallel,parallel);SYM(External,external);
 SYM(Create,subscribe);SYM(Fire,fire);SYM(Value,unsubscribe);
 SYM(Reentrant,reentrant);assert(reentrant(32)==39);
 SYM(Size,dlm_native_sizeof_Packet);SYM(Size,dlm_native_alignof_Packet);SYM(Size,dlm_native_offset_Packet_value);SYM(Error,dlm_native_last_error);SYM(Count,dlm_native_allocations);SYM(Count,dlm_native_frees);SYM(Count,fail_after_alloc);
 assert(dlm_native_sizeof_Packet()==sizeof(Packet));assert(dlm_native_alignof_Packet()==_Alignof(Packet));assert(dlm_native_offset_Packet_value()==offsetof(Packet,value));
 void *a=create(10),*b=create(90);assert(a&&b&&a!=b);assert(value(a)==10&&value(b)==90);assert(parallel(a)==4000);assert(value(a)==4010&&value(b)==90);
 double x[]={1.0,2.0,3.0};Packet p={4,2.5};assert(external(p,x,3)==12.5);
 destroy(a);assert(value(b)==90);destroy(b);
 a=subscribe(7);b=subscribe(31);assert(a&&b&&a!=b);assert(fire(a,100)==107);assert(fire(b,3)==34);assert(unsubscribe(a)==0);assert(fire(b,2)==36);assert(unsubscribe(b)==0);
 uint64_t made=dlm_native_allocations(),freed=dlm_native_frees();assert(made==freed);
 assert(fail_after_alloc()==0);assert(strstr(dlm_native_last_error(),"assertion"));assert(dlm_native_allocations()-made==dlm_native_frees()-freed);
 assert(dlclose(lib)==0);puts("host OK");return 0;}
"#).unwrap();
    let exe = d.join("host");
    assert!(Command::new(dlm_core::default_c_compiler())
        .arg(&host)
        .args(["-ldl", "-o"])
        .arg(&exe)
        .status()
        .unwrap()
        .success());
    let result = Command::new(exe).arg(so).output().unwrap();
    assert!(
        result.status.success(),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(result.stdout, b"host OK\n");
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn aliasing_existing_mutable_references_is_rejected() {
    reject("fn f(a:&mut F64,b:&mut F64)->Unit{*a=1.0;*b=2.0;}fn main()->Unit{let mut x:F64=0.0;let r:&mut F64=&mut x;f(r,r);}","borrow");
    reject("fn main()->Unit{let mut b:Array<F64,16>=zero<Array<F64,16>>();let p:&mut F64=&mut b[10];let q:&mut F64=&mut b[0xA];}","borrow");
    reject("fn main()->Unit{let mut b:Array<F64,16>=zero<Array<F64,16>>();let p:&mut F64=&mut b[10];let q:&mut F64=&mut b[1_0];}","borrow");
}

#[test]
fn decimal_indices_literals_and_slice_proofs_agree_with_native_c() {
    let m = mir(r#"
fn main()->Unit{
    let a:U64=010;let b:I32=00_012;let c:U8=009;
    let d:I8=-0_128;let e:U64=0xFF_FF;let f:U64=0_000;
    let lo:I64=-0_9223372036854775808;
    let hi:U64=018446744073709551615;
    assert(a==U64(10));assert(b==I32(12));assert(c==U8(9));
    assert(d==-128);assert(e==U64(65535));assert(f==U64(0));
    assert(lo==-9223372036854775808);assert(hi==18446744073709551615);
    let mut x:Array<U64,16>=zero<Array<U64,16>>();
    {
        let mut p:MutSlice<U64>=mut_slice(&mut x,0x0,0xA);
        let mut q:MutSlice<U64>=mut_slice(&mut x,1_0,0_6);
        p[009]=a;q[000]=e;
    }
    let empty:Buffer<FnPtr<U64,U64>>=buffer<FnPtr<U64,U64>>(0x0);
    assert(len(&empty)==USize(0));
    print(x[09]);print(x[010]);
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(vm.output, ["10", "65535"]);
    assert_eq!(run_c(&m), "10\n65535\n");
    reject("fn main()->Unit{let mut b:Buffer<U8>=buffer<U8>(16);let p:MutSlice<U8>=mut_slice(&mut b,0x0,0xB);let q:MutSlice<U8>=mut_slice(&mut b,1_0,2);}", "borrow");
}

#[test]
fn length_observes_utf8_bytes_and_evaluates_nested_places_once() {
    let m = mir(r#"
fn index()->USize{print("index");return 1;}
fn word()->Utf8{print("word");return "Я🚀";}
fn main()->Unit{
    let msg:Utf8="Я🚀";
    let empty:Utf8="";
    let rows:Array<Array<U64,4>,2>=zero<Array<Array<U64,4>,2>>();
    let buffer1:Buffer<U8>=buffer<U8>(5);
    let view:Slice<U8>=slice(&buffer1,1,2);
    assert(len(empty)==USize(0));assert(len(msg)==USize(6));
    assert(len(&msg)==USize(6));assert(len(word())==USize(6));
    assert(len(view)==USize(2));assert(len(&view)==USize(2));
    print(len(rows[index()]));print(len(&rows));print(len(buffer1));
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(vm.output, ["word", "index", "4", "2", "5"]);
    assert_eq!(run_c(&m), "word\nindex\n4\n2\n5\n");
}

#[test]
fn dereferenced_aggregate_values_are_snapshots_and_places_remain_mutable() {
    let m = mir(r#"
record P repr(C){x:U64;}
record Row repr(C){items:Array<P,2>;tag:U32;}
fn copy(r:&Row)->Row{return *r;}
fn change(r:&mut Row)->Unit{(*r).items[1].x=77;}
fn main()->Unit{
    let mut a:Row=Row(array(P(3),P(4)),5);
    let mut b:Row=copy(&a);
    b.items[0].x=9;b.tag=10;
    let mut c:Array<P,2>=*(&a.items);
    c[0].x=12;
    change(&mut a);
    assert(a.items[0].x==U64(3));assert(a.tag==U32(5));
    assert(b.items[1].x==U64(4));assert(c[1].x==U64(4));
    print(a.items[1].x);print(b.items[0].x);print(c[0].x);
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(vm.output, ["77", "9", "12"]);
    assert_eq!(run_c(&m), "77\n9\n12\n");
}

#[test]
fn values_copy_and_mutable_slices_remain_disjoint() {
    let m = mir(r#"
record P repr(C){x:F64;}
fn main()->Unit{
 let a:P=P(1.0);let mut b:P=a;b.x=2.0;assert(a.x==1.0);
 let mut x:Array<U32,4>=zero<Array<U32,4>>();x[0]=U32(3);
 let mut y:Array<U32,4>=x;y[0]=U32(9);assert(x[0]==U32(3));
 let mut z:Buffer<U32>=buffer<U32>(8);
 {let mut left:MutSlice<U32>=mut_slice(&mut z,0,4);let mut right:MutSlice<U32>=mut_slice(&mut z,4,4);left[0]=U32(5);right[0]=U32(7);}
 assert(z[0]==U32(5));assert(z[4]==U32(7));
 let b32:U32=2143289345;assert(bits(from_bits<F32>(b32))==b32);
 print("copies OK");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "copies OK\n");
}

#[test]
fn borrowed_results_are_tied_to_the_declared_source() {
    let m = mir(r#"
fn prefix(bytes:&Buffer<U8>)->Slice<U8> borrows(bytes){return slice(bytes,0,1);}
fn main()->Unit{let mut bytes:Buffer<U8>=buffer<U8>(2);bytes[0]=U8(7);{let view:Slice<U8>=prefix(&bytes);assert(view[0]==U8(7));}bytes[0]=U8(9);print("lifetimes OK");}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "lifetimes OK\n");
    reject("fn bad(a:&Buffer<U8>)->Slice<U8> borrows(a){let b:Buffer<U8>=buffer<U8>(1);return slice(&b,0,1);}","escapes");
}

#[test]
fn serialization_library_matches_reference() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../");
    let p = dlm_core::program::load_program_with_paths(
        &root.join("examples/native/serialization.dlm"),
        &[root.join("lib")],
    )
    .unwrap();
    let m = lower_program(&p, CheckPolicy::research()).unwrap().native;
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "serialization OK\n");
}

#[test]
fn native_window_bridge_obeys_the_platform_display_contract() {
    let m = mir(
        "export fn open_editor()->Unit{let w:Window=window_open(\"test\",64,64);window_focus(&w);}",
    );
    let d = dir();
    let file = d.join("gui.c");
    std::fs::write(&file,format!("{}\nint main(void){{open_editor();\n#ifdef _WIN32\nif(dlm_native_last_error())return 1;\n#else\nif(!dlm_native_last_error())return 1;\n#endif\nif(dlm_native_allocations()!=dlm_native_frees())return 2;return !dlm_native_runtime_shutdown();}}\n",native::emit::emit(&m,false))).unwrap();
    let executable = d.join(if cfg!(windows) {
        "gui-test.exe"
    } else {
        "gui-test"
    });
    let result = Command::new(dlm_core::default_c_compiler())
        .args(["-std=gnu11"])
        .arg(&file)
        .args(if cfg!(windows) {
            vec!["-lm", "-lshell32", "-lws2_32", "-lgdi32", "-luser32"]
        } else {
            vec!["-lm", "-ldl", "-pthread"]
        })
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let result = Command::new(&executable)
        .env_remove("DISPLAY")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn traversals_can_prove_bounds_without_trusting_annotations() {
    let m = mir(r#"
fn sum(values:&Buffer<F64>)->F64 guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe){let mut total:F64=0.0;for i in 0..len(values){total=total+values[i];}return total;}
fn main()->Unit{let mut b:Buffer<F64>=buffer<F64>(2);b[0]=3.0;b[1]=4.0;assert(sum(&b)==7.0);print("bounds OK");}
"#);
    let c = native::emit::emit(&m, true);
    let start = c.find("static double dn_f_sum(").unwrap();
    let start = c[start + 1..].find("static double dn_f_sum(").unwrap() + start + 1;
    let end = c[start..]
        .find("static uint8_t dn_f_main")
        .unwrap_or(c.len() - start)
        + start;
    assert!(!c[start..end].contains("dn_index("));
    assert_eq!(run_c(&m), "bounds OK\n");
    reject(
        "fn f(b:&mut Buffer<F64>)->Unit{for i in 0..len(b){resize(b,0);print(b[i]);}}",
        "invalidate",
    );
}

#[test]
fn realtime_fir_phase_supports_even_odd_and_checked_offsets() {
    let m = mir(r#"
fn main()->Unit{
    let a:Array<F64,4>=array<Array<F64,4>>(1.0,2.0,3.0,4.0);
    let b:Array<F64,8>=array<Array<F64,8>>(1.0,2.0,3.0,4.0,5.0,6.0,7.0,8.0);
    assert(dsp_fir_phase_f64(&a,0,&b,0,8)==90.0);
    assert(dsp_fir_phase_f64(&a,0,&b,1,7)==80.0);
    assert(dsp_fir_phase_f64(&a,1,&b,3,1)==8.0);
    assert(dsp_fir_phase_f64(&a,4,&b,8,0)==0.0);
    print("real-time FIR OK");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m),"real-time FIR OK\n");
    let bad = mir("fn main()->Unit{let a:Array<F64,1>=zero<Array<F64,1>>();let y:F64=dsp_fir_phase_f64(&a,0,&a,0,2);}");
    let mut vm = native::vm::Vm::new(&bad);
    assert!(vm.run().is_err());
    let bad = mir("fn main()->Unit{let a:USize=18446744073709551615;let b:USize=a+1;}");
    let mut vm = native::vm::Vm::new(&bad);
    assert!(vm.run().is_err());
}

#[test]
fn standard_dsp_filters_preserve_streaming_state_and_precision() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../");
    let d = dir();
    let source = d.join("filters.dlm");
    std::fs::write(&source, r#"
module test.filters
import std.dsp
native {
    fn main()->Unit{
        let mut input:Buffer<F64>=buffer<F64>(6);
        for i in 0..6 {input[i]=F64(i+1);}
        let mut w:Buffer<F64>=buffer<F64>(4);
        w[0]=1.0;w[2]=0.5;w[3]=0.5;
        let mut out:Buffer<F64>=buffer<F64>(8);
        out[0]=99.0;out[7]=99.0;
        let pos:USize=polyphase_f64(&input,&w,&mut out,1,2,2,0,1,2,false);
        assert(pos==2);
        assert(polyphase_f64(&input,&w,&mut out,3,2,2,pos,1,4,false)==6);
        assert(out[0]==99.0 && out[7]==99.0);
        assert(out[1]==1.0 && out[2]==1.5 && out[6]==3.5);
        let mut audio:Buffer<F64>=buffer<F64>(6);audio[0]=1.0;audio[1]=2.0;
        let mut state:Buffer<F64>=buffer<F64>(4);
        let mut c:Buffer<F64>=buffer<F64>(5);
        biquad_write_f64(&mut c,0,DspBiquadF64(1.0,0.0,0.0,-0.5,0.0));
        biquad_cascade_f64(&mut audio,&mut state,&c,3,2,1,false);
        assert(audio[2]==0.5 && audio[3]==1.0 && audio[4]==0.25 && audio[5]==0.5);
        assert(state[0]==0.125 && state[1]==0.25);
        biquad_reset_f64(&mut state);
        biquad_write_f64(&mut c,0,DspBiquadF64(1.0,0.0,0.0,0.0,0.0));
        audio[0]=from_bits<F64>(U64(1));
        biquad_cascade_f64(&mut audio,&mut state,&c,1,1,1,false);
        assert(bits(audio[0])==U64(1));
        biquad_cascade_f64(&mut audio,&mut state,&c,1,1,1,true);
        assert(bits(audio[0])==U64(0));
        let h:Buffer<F64>=halfband_even_taps_f64(4);
        let mut ones:Buffer<F64>=buffer<F64>(12);
        for i in 0..12 {ones[i]=2.0;}
        assert(abs(halfband_decimate_f64(&ones,&h,0,2.0)-2.0)<0.000000000001);
        let pair:DspHalfbandF64=halfband_interpolate_f64(&ones,&h,0,2.0);
        assert(abs(pair.even-2.0)<0.000000000001 && pair.odd==2.0);
        let bank:Buffer<F64>=polyphase_design_f64(2,9,0.2);
        assert(polyphase_f64(&ones,&bank,&mut out,0,2,9,0,1,2,false)==2);
        assert(abs(out[0]-2.0)<0.000000000001 && abs(out[1]-2.0)<0.000000000001);
        let mut x:Array<F32,6>=zero<Array<F32,6>>();x[0]=1.0;x[1]=2.0;
        let mut z:Array<F32,4>=zero<Array<F32,4>>();
        let a:Array<F32,5>=array<Array<F32,5>>(1.0,0.0,0.0,-0.5,0.0);
        dsp_biquad_bank_f32(&mut x,&mut z,&a,3,2,1,false);
        assert(x[4]==0.25 && x[5]==0.5);
        print("standard DSP OK");
    }
}
"#).unwrap();
    let p = dlm_core::program::load_program_with_paths(&source,&[root.join("lib")]).unwrap();
    let m = lower_program(&p,CheckPolicy::research()).unwrap().native;
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m),"standard DSP OK\n");
    std::fs::remove_dir_all(d).unwrap();
    reject("fn f(a:&mut Buffer<F64>,c:&Buffer<F64>)->Unit{dsp_biquad_bank_f64(a,a,c,1,1,1,false);}", "overlapping argument borrows");
}

#[test]
fn advanced_dsp_simd_matches_reference_and_rejects_bad_types() {
    let m = mir(r#"
fn main()->Unit{
    let mut a:Array<F32,16>=zero<Array<F32,16>>();let mut b:Array<F32,33>=zero<Array<F32,33>>();
    for i in 0..16 {a[i]=2.0;}
    for i in 0..33 {b[i]=3.0;}
    print("f32 sum");
    assert(dsp_sum_f32(&a,0,16)==32.0);
    print("f32 dot");
    assert(dsp_dot_f32(&a,0,&b,0,16)==96.0);
    print("f32 FIR");
    assert(dsp_fir_symmetric_f32(&a,0,&b,0,15)==186.0);
    let mut d:Array<F64,17>=zero<Array<F64,17>>();
    for i in 0..17 {d[i]=F64(i);}
    print("f64 sum");
    assert(dsp_sum_f64(&d,0,17)==136.0);
    print("f64 dot");
    assert(dsp_dot_f64(&d,0,&d,0,17)==1496.0);
    print("f64 FIR");
    assert(dsp_fir_symmetric_f64(&d,0,&d,0,8)==512.0);
    let x:Simd<F32,16>=simd_splat<Simd<F32,16>>(2.0);
    let y:Simd<F32,16>=simd_splat<Simd<F32,16>>(3.0);
    let z:Simd<F32,16>=simd_fma(x,y,simd_sub(y,x));
    let mut o:Array<F32,16>=zero<Array<F32,16>>();simd_store(&mut o,0,z);
    print("f32 FMA");
    assert(o[0]==7.0);assert(o[15]==7.0);
    let p:Simd<F64,8>=simd_splat<Simd<F64,8>>(3.25);
    let v:Simd<F64,8>=simd_lut_linear(&d,p);
    let mut q:Array<F64,8>=zero<Array<F64,8>>();simd_store(&mut q,0,v);
    print("f64 fractional LUT");
    assert(q[0]==3.25);assert(q[7]==3.25);
    let last:Simd<F64,8>=simd_splat<Simd<F64,8>>(16.0);
    print("f64 final LUT");
    simd_store(&mut q,0,simd_lut_linear(&d,last));assert(q[7]==16.0);
    print("scalar FMA");
    assert(dsp_fma(F64(2.0),F64(3.0),F64(1.0))==7.0);
    print("advanced SIMD OK");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    let expected = format!("{}\n", vm.output.join("\n"));
    for cpu in ["scalar", "sse2", "avx2", "avx512", "auto"] {
        assert_eq!(run_c_profile(&m, cpu), expected, "{cpu}");
    }
    reject("fn f(a:&Array<F32,4>)->F64{return dsp_sum_f64(a,0,4);}", "matching dense");
    reject("fn f()->USize{return dsp_fma(USize(1),USize(2),USize(3));}", "F32 or F64");
    let bad = mir(r#"
fn main()->Unit{
    let a:Array<F64,2>=zero<Array<F64,2>>();
    let p:Simd<F64,2>=simd_splat<Simd<F64,2>>(2.0);
    let v:Simd<F64,2>=simd_lut_linear(&a,p);
}
"#);
    let mut vm = native::vm::Vm::new(&bad);
    assert!(vm.run().is_err());
}

#[test]
fn fused_rounding_and_exact_lut_lanes_match_all_cpu_profiles() {
    let m = mir(r#"
fn main()->Unit{
    let a:Simd<F32,16>=simd_splat(from_bits<F32>(U32(1065353217)));
    let b:Simd<F32,16>=simd_splat(from_bits<F32>(U32(1065353214)));
    let c:Simd<F32,16>=simd_splat(-1.0);
    let fused:Simd<F32,16>=simd_fma(a,b,c);
    print("fused f32");
    for i in 0..16{assert(bits(simd_extract_lane(fused,i))==U32(2826960896));}
    let x:Simd<F64,8>=simd_splat(from_bits<F64>(U64(4607182418800017409)));
    let y:Simd<F64,8>=simd_splat(from_bits<F64>(U64(4607182418800017406)));
    let z:Simd<F64,8>=simd_splat(-1.0);
    let fused64:Simd<F64,8>=simd_fma(x,y,z);
    print("fused f64");
    for i in 0..8{assert(bits(simd_extract_lane(fused64,i))==U64(13362180094408261632));}
    let table:Array<F64,4>=array(-0.0,infinity<F64>(),4.0,8.0);
    let positions:Array<F64,8>=array(0.0,1.0,2.0,3.0,2.5,0.0,1.0,3.0);
    let output:Simd<F64,8>=simd_lut_linear(&table,simd_load<Simd<F64,8>>(&positions,0));
    print("mixed f64 LUT");
    assert(sign_bit(simd_extract_lane(output,0)));
    assert(simd_extract_lane(output,1)==infinity<F64>());
    assert(simd_extract_lane(output,2)==4.0 && simd_extract_lane(output,3)==8.0);
    assert(simd_extract_lane(output,4)==6.0 && sign_bit(simd_extract_lane(output,5)));
    assert(simd_extract_lane(output,6)==infinity<F64>() && simd_extract_lane(output,7)==8.0);
    let table32:Array<F32,4>=array(-0.0,infinity<F32>(),4.0,8.0);
    let positions32:Array<F32,8>=array(0.0,1.0,2.0,3.0,2.5,0.0,1.0,3.0);
    let output32:Simd<F32,8>=simd_lut_linear(&table32,simd_load<Simd<F32,8>>(&positions32,0));
    print("mixed f32 LUT");
    assert(sign_bit(simd_extract_lane(output32,0)));
    assert(simd_extract_lane(output32,1)==infinity<F32>());
    assert(simd_extract_lane(output32,2)==4.0 && simd_extract_lane(output32,3)==8.0);
    assert(simd_extract_lane(output32,4)==6.0 && sign_bit(simd_extract_lane(output32,5)));
    assert(simd_extract_lane(output32,6)==infinity<F32>() && simd_extract_lane(output32,7)==8.0);
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    let expected = format!("{}\n", vm.output.join("\n"));
    for cpu in ["scalar", "sse2", "avx2", "avx512", "auto"] {
        assert_eq!(run_c_profile(&m, cpu), expected, "{cpu}");
    }
}

#[test]
fn native_usize_intervals_preserve_checked_arithmetic_and_indexing() {
    let m = mir(r#"
fn folded(v:&Array<F64,8>)->F64 guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe){
    let end:USize=4;let mut total:F64=0.0;
    for i in 0..end {let j:USize=i*2;total=total+v[j]+v[7-j];}
    return total;
}
fn shifted(v:&Buffer<F64>)->F64{
    let mut total:F64=0.0;
    for i in 0..len(v)-1 {total=total+v[i+1];}
    return total;
}
fn unknown(v:&Array<F64,8>,i:USize)->F64{return v[i+1];}
fn main()->Unit{
    let mut a:Array<F64,8>=zero<Array<F64,8>>();a[0]=1.0;a[7]=2.0;
    assert(folded(&a)==3.0);assert(unknown(&a,6)==2.0);
    let mut b:Buffer<F64>=buffer<F64>(3);b[1]=2.0;b[2]=3.0;
    assert(shifted(&b)==5.0);
    print("intervals OK");
}
"#);
    let c = native::emit::emit(&m, true);
    let body = |name: &str| {
        let marker = format!("static double dn_f_{name}(");
        let first = c.find(&marker).unwrap();
        let start = c[first + 1..].find(&marker).unwrap() + first + 1;
        let end = c[start..].find("\n}\n").unwrap() + start;
        &c[start..end]
    };
    let folded = body("folded");
    assert!(!folded.contains("dn_index("));
    assert!(!folded.contains("dn_USize_mul("));
    assert!(!folded.contains("dn_USize_sub("));
    let shifted = body("shifted");
    assert!(!shifted.contains("dn_index("));
    assert!(!shifted.contains("dn_USize_add("));
    assert!(shifted.contains("dn_USize_sub("));
    let unknown = body("unknown");
    assert!(unknown.contains("dn_index("));
    assert!(unknown.contains("dn_USize_add("));
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "intervals OK\n");
    reject("fn f(a:&Array<F64,8>,i:USize)->F64 guarantees(NoUnwind){return a[i+1];}", "NoUnwind");
    reject("fn f()->USize guarantees(NoUnwind){return 18446744073709551615+1;}", "NoUnwind");
}

#[cfg(target_os = "linux")]
#[test]
fn errors_preserve_retained_objects_and_release_locals_under_sanitizers() {
    let m = mir(r#"
record State repr(C){data:Buffer<F64>;}
export fn create()->OpaqueHandle{let b:Box<State>=box<State>(State(buffer<F64>(2)));return handle(into_raw(move b));}
export unsafe fn destroy(h:OpaqueHandle)->Unit{let b:Box<State>=from_raw(handle_ptr<State>(h));}
export unsafe fn resize_fail(h:OpaqueHandle)->Unit{let p:Ptr<State>=handle_ptr<State>(h);resize(&mut (*p).data,128);(*p).data[0]=7.0;assert(false);}
export unsafe fn assign_fail(h:OpaqueHandle)->Unit{let p:Ptr<State>=handle_ptr<State>(h);let b:Buffer<F64>=buffer<F64>(64);(*p).data=move b;(*p).data[0]=9.0;assert(false);}
export unsafe fn state_read(h:OpaqueHandle)->F64{let p:Ptr<State>=handle_ptr<State>(h);return (*p).data[0];}
fn consume(b:Box<State>,n:U64)->Unit{}
fn failure()->U64{assert(false);return U64(0);}
export unsafe fn consume_fail(h:OpaqueHandle)->Unit{let b:Box<State>=from_raw(handle_ptr<State>(h));consume(move b,failure());}
"#);
    let d = dir();
    let source = d.join("errors.c");
    let host = r#"
int main(void){void *h=create();resize_fail(h);if(!dlm_native_last_error())return 1;if(state_read(h)!=7.0)return 2;assign_fail(h);if(!dlm_native_last_error())return 3;if(state_read(h)!=9.0)return 4;destroy(h);if(dlm_native_allocations()!=dlm_native_frees())return 5;h=create();consume_fail(h);if(!dlm_native_last_error())return 6;if(dlm_native_allocations()!=dlm_native_frees())return 7;return 0;}
"#;
    std::fs::write(
        &source,
        format!("{}\n{host}", native::emit::emit(&m, false)),
    )
    .unwrap();
    let exe = d.join("errors");
    let result = Command::new(dlm_core::default_c_compiler())
        .args([
            "-std=gnu11",
            "-O2",
            "-g",
            "-fsanitize=address,undefined",
            "-fno-omit-frame-pointer",
        ])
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
    let result = Command::new(exe)
        .env("ASAN_OPTIONS", "detect_leaks=0:halt_on_error=1")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "status {:?}: {}",
        result.status.code(),
        String::from_utf8_lossy(&result.stderr)
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn arrays_nonzero_initialization_and_aligned_buffers() {
    let m = mir(r#"
record R repr(C){data:Buffer<U32>;}
fn main()->Unit{
 let mut a:Array<Buffer<U32>,2>=array<Array<Buffer<U32>,2>>(buffer<U32>(1),buffer<U32>(2));
 a[0][0]=U32(7);assert(a[0][0]==U32(7));
 let mut records:Buffer<R>=buffer<R>(0);push(&mut records,R(buffer<U32>(4)));records[0].data[0]=U32(9);assert(records[0].data[0]==U32(9));
 let mut aligned:Buffer<F64>=buffer_aligned<F64>(4,64);let vector:Simd<F64,4>=simd_splat<Simd<F64,4>>(2.0);simd_store_aligned(&mut aligned,0,vector);resize(&mut aligned,16);let copy:Simd<F64,4>=simd_load_aligned<Simd<F64,4>>(&aligned,0);simd_store(&mut aligned,4,copy);assert(aligned[4]==2.0);print("dense OK");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "dense OK\n");
    reject(
        "record R repr(C){p:NonNull<U8>;}fn main()->Unit{let r:R=zero<R>();}",
        "no valid zero",
    );
}

#[test]
fn buffer_reserve_preserves_length_alignment_and_owned_elements() {
    let m = mir(r#"
record Entry repr(C){tx:Sender<U64>;}
async fn prepare()->USize{
 let mut b:Buffer<U32>=buffer_aligned<U32>(8,64);
 simd_store_aligned(&mut b,0,simd_iota<Simd<U32,8>>());
 buffer_reserve(&mut b,257);
 await yield_now();
 let ids:Simd<U32,8>=simd_load_aligned(&b,0);
 assert(len(&b)==8 && simd_reduce_add(ids)==28);
 buffer_reserve(&mut b,1);
 for i in 8..257 { push(&mut b,U32(i)); }
 resize(&mut b,8);
 resize(&mut b,257);
 assert(b[7]==7 && b[8]==0 && b[256]==0);
 return len(&b);
}
fn main()->Unit{
 assert(block_on(prepare())==257);
 let mut entries:Buffer<Entry>=buffer<Entry>(0);
 buffer_reserve(&mut entries,8);
 let tx:Sender<U64>=channel<U64>(1);
 let rx:Receiver<U64>=channel_receiver(&tx);
 push(&mut entries,Entry(move tx));
 buffer_reserve(&mut entries,128);
 assert(len(&entries)==1 && receiver_connected(&rx));
 resize(&mut entries,0);
 assert(!receiver_connected(&rx));
 print("reserved");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(vm.output, ["reserved"]);
    assert_eq!(run_c(&m), "reserved\n");
    reject("fn f(b:&Buffer<U8>)->Unit{buffer_reserve(b,4);}", "requires &mut Buffer");
    reject("fn f(b:&mut Buffer<U8>)->Unit guarantees(NoAlloc){buffer_reserve(b,4);}", "NoAlloc");
    reject("fn f(b:&mut Buffer<U8>)->Unit{let s:Slice<U8>=slice(b,0,1);buffer_reserve(b,8);print(s[0]);}", "borrow");
}

#[test]
fn buffer_alignment_uses_element_layout_and_preserves_values_on_growth() {
    let m = mir(r#"
record Wide repr(C,align=64){value:U64;}
fn main()->Unit{
 let mut flags:Buffer<Bool>=buffer_aligned<Bool>(0,1);
 push(&mut flags,true);resize(&mut flags,3);
 assert(flags[0] && !flags[1] && !flags[2]);
 let rows:Buffer<Array<U16,3>>=buffer_aligned<Array<U16,3>>(1,2);
 assert(rows[0][2]==U16(0));
 let mut wide:Buffer<Wide>=buffer_aligned<Wide>(1,align_of<Wide>());
 wide[0].value=U64(42);resize(&mut wide,5);
 assert(wide[0].value==U64(42) && wide[4].value==U64(0));
 wide[4].value=U64(9);resize(&mut wide,1);resize(&mut wide,5);
 assert(wide[4].value==U64(0));
 print("aligned OK");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(vm.output, ["aligned OK"]);
    assert_eq!(run_c(&m), "aligned OK\n");
}

#[test]
fn buffer_resize_releases_removed_owners_and_keeps_initialized_prefix() {
    let m = mir(r#"
record Entry repr(C){tx:Sender<U64>;}
fn main()->Unit{
 let mut entries:Buffer<Entry>=buffer<Entry>(0);
 let a:Sender<U64>=channel<U64>(1);let first:Receiver<U64>=channel_receiver(&a);
 let b:Sender<U64>=channel<U64>(1);let last:Receiver<U64>=channel_receiver(&b);
 push(&mut entries,Entry(move a));push(&mut entries,Entry(move b));
 resize(&mut entries,2);
 assert(receiver_connected(&first) && receiver_connected(&last));
 resize(&mut entries,1);
 assert(receiver_connected(&first) && !receiver_connected(&last));
 resize(&mut entries,0);
 assert(!receiver_connected(&first));
 print("owners OK");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(vm.output, ["owners OK"]);
    assert_eq!(run_c(&m), "owners OK\n");
}

#[test]
fn buffer_invalid_alignment_and_uninitialized_growth_fail_in_both_backends() {
    for (operation, message) in [
        ("let b:Buffer<Wide>=buffer_aligned<Wide>(0,8);", "invalid buffer alignment"),
        ("let mut b:Buffer<Entry>=buffer<Entry>(0);resize(&mut b,1);", "element type requires explicit initialization"),
    ] {
        let source = format!(r#"module test.buffers
native {{
 record Wide repr(C,align=64){{value:U64;}}
 record Entry repr(C){{tx:Sender<U64>;}}
 fn main()->Unit{{
  {operation}
 }}
}}"#);
        let program = Program::single(parse_module(&source).unwrap());
        check_native_failure(&program, message, 6, &[]);
    }
}

#[test]
fn float_formatting_matches_reference() {
    let m=mir("fn main()->Unit{print(0.1);print(-0.0);print(F32(0.1));print(1.0e-20);print(1.0e20);print(nan<F64>());print(infinity<F32>());}");
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), format!("{}\n", vm.output.join("\n")));
}

#[cfg(target_os = "linux")]
#[test]
fn abi_headers_plugin_staticlib_and_host_fp_state() {
    let m = mir(r#"
record Packet repr(C,version=2){tag:U32;value:F64;}
export fn multiply(x:F32,y:F32)->F32 guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe){return x*y;}
export fn packet(x:Packet)->F64{return x.value;}
export fn nothing()->Unit{}
"#);
    let d = dir();
    let plugin = d.join("sample.plugin");
    let options = native::build::Options {
        artifact: native::build::Artifact::Plugin,
        plugin_profile: Some("c-abi-v1".into()),
        ..Default::default()
    };
    native::build::build(&m, &plugin, &options, false).unwrap();
    assert!(plugin.join("module.so").is_file());
    assert!(plugin.join("manifest.json").is_file());
    let header = plugin.join("module.so.h");
    let cpp = d.join("header.cpp");
    std::fs::write(
        &cpp,
        format!(
            "#include \"{}\"\nstatic_assert(sizeof(dn_r_Packet)==16);\nint main(){{return 0;}}\n",
            header.display()
        ),
    )
    .unwrap();
    let r = Command::new("g++")
        .args(["-std=c++17", "-c"])
        .arg(cpp)
        .arg("-o")
        .arg(d.join("header.o"))
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let archive = d.join("sample.a");
    native::build::build(
        &m,
        &archive,
        &native::build::Options {
            artifact: native::build::Artifact::Staticlib,
            ..Default::default()
        },
        false,
    )
    .unwrap();
    let host = d.join("fp.c");
    std::fs::write(&host,format!(r#"
#include "{}"
#include <immintrin.h>
#include <string.h>
#include <assert.h>
int main(void){{dlm_native_thread_init();uint32_t b=1;float x;memcpy(&x,&b,4);unsigned saved=_mm_getcsr();unsigned host=saved|0xc040;_mm_setcsr(host);float y=multiply(x,1.0f);uint32_t result;memcpy(&result,&y,4);assert(result==1);assert(_mm_getcsr()==host);_mm_setcsr(saved);dn_r_Packet p={{3,2.5}};assert(packet(p)==2.5);nothing();return 0;}}
"#,header.display())).unwrap();
    let exe = d.join("host");
    let r = Command::new(dlm_core::default_c_compiler())
        .arg(host)
        .arg(&archive)
        .args(["-lm", "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let r = Command::new(exe).output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn nested_dense_index_expressions_are_evaluated_once() {
    let m = mir(r#"
fn next(index:&mut USize)->USize{let old:USize=*index;*index=old+1;return old;}
fn main()->Unit{let mut values:Buffer<Buffer<F64>>=buffer<Buffer<F64>>(2);values[0]=buffer<F64>(1);values[1]=buffer<F64>(1);values[0][0]=7.0;values[1][0]=9.0;let mut index:USize=0;let value:F64=values[next(&mut index)][0];assert(value==7.0);assert(index==1);print("order OK");}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "order OK\n");
}

#[test]
fn ffi_can_import_symbols_already_declared_by_c_headers() {
    let m = mir(r#"
trust "c";
extern "C" fn strlen(text:Ptr<U8>)->USize from "c" guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe);
unsafe fn main()->Unit{let text:Slice<U8>=utf8_bytes("hello");assert(strlen(data(&text))==5);print("stdlib FFI OK");}
"#);
    assert_eq!(run_c(&m), "stdlib FFI OK\n");
}

#[cfg(target_os = "linux")]
#[test]
fn thread_bound_state_rejects_a_foreign_thread() {
    let m = mir(r#"
export fn bound_create()->OpaqueHandle{let b:Box<ThreadBound<F64>>=box<ThreadBound<F64>>(thread_bind<F64>(5.0));return handle(into_raw(move b));}
export unsafe fn bound_get(h:OpaqueHandle)->F64 guarantees(ThreadAffine){let p:Ptr<ThreadBound<F64>>=handle_ptr<ThreadBound<F64>>(h);return *thread_get(&*p);}
export unsafe fn bound_destroy(h:OpaqueHandle)->Unit{let b:Box<ThreadBound<F64>>=from_raw(handle_ptr<ThreadBound<F64>>(h));}
"#);
    let d = dir();
    let source = d.join("affinity.c");
    std::fs::write(&source,format!(r#"{}
#include <pthread.h>
#include <assert.h>
static void *worker(void *h){{assert(bound_get(h)==0.0);assert(dlm_native_last_error());return 0;}}
int main(void){{void *h=bound_create();pthread_t t;assert(pthread_create(&t,0,worker,h)==0);assert(pthread_join(t,0)==0);assert(bound_get(h)==5.0);assert(!dlm_native_last_error());bound_destroy(h);assert(dlm_native_allocations()==dlm_native_frees());return 0;}}
"#,native::emit::emit(&m,false))).unwrap();
    let exe = d.join("affinity");
    let r = Command::new(dlm_core::default_c_compiler())
        .args(["-std=gnu11", "-O2"])
        .arg(source)
        .args(["-pthread", "-lm", "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let r = Command::new(exe).output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn checked_integer_errors_match_the_reference() {
    let m = mir("fn main()->Unit{let x:U8=255;print(x+U8(1));}");
    let mut vm = native::vm::Vm::new(&m);
    assert!(vm.run().unwrap_err().contains("integer overflow"));
    let d = dir();
    let exe = d.join("error");
    native::build::build(&m, &exe, &Default::default(), false).unwrap();
    for _ in 0..8 {
        let r = Command::new(&exe).output().unwrap();
        assert_eq!(r.status.code(), Some(1), "{}", String::from_utf8_lossy(&r.stderr));
        assert!(String::from_utf8_lossy(&r.stderr).contains("integer overflow"));
    }
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn nested_integer_failure_releases_owners_and_resets_export_boundary() {
    let m = mir(r#"
fn step(n:U8)->U8 {
    let mut xs:Buffer<U8>=buffer<U8>(16);
    xs[3]=n;
    return xs[3]+U8(1);
}
export fn checked_step(n:U8)->U8 {
    let outer:Buffer<U64>=buffer<U64>(32);
    return step(n);
}
"#);
    let d = dir();
    let source = d.join("checked.c");
    let mut c = native::emit::emit(&m, false);
    c.push_str(r#"
int main(void) {
    for (unsigned i=0;i<256;i++) {
        if (checked_step(255)!=0) return 11;
        const char *error=dlm_native_last_error();
        if (!error || !strstr(error,"integer overflow")) return 12;
        if (dlm_native_live_allocations()!=0) return 13;
        if (checked_step(41)!=42 || dlm_native_last_error()) return 14;
        if (dlm_native_live_allocations()!=0) return 15;
    }
    return dlm_native_runtime_shutdown()?0:16;
}
"#);
    std::fs::write(&source, c).unwrap();
    let exe = d.join(if cfg!(windows) { "checked.exe" } else { "checked" });
    let build = Command::new(dlm_core::default_c_compiler())
        .args(["-std=gnu11", "-O3", "-fomit-frame-pointer"])
        .arg(&source)
        .args(["-lm", "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    assert!(build.status.success(), "{}", String::from_utf8_lossy(&build.stderr));
    let run = Command::new(exe).output().unwrap();
    assert!(run.status.success(), "{}: {}", run.status, String::from_utf8_lossy(&run.stderr));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn assignment_rhs_runs_before_resolving_its_destination() {
    let m = mir(r#"
fn change(b:&mut Buffer<F64>)->F64{resize(b,8);return 4.0;}
fn main()->Unit{let mut b:Buffer<F64>=buffer<F64>(1);b[0]=change(&mut b);assert(b[0]==4.0);assert(len(&b)==8);let x:U64=7;let y:U64=move x;assert(x==y);print("assignment OK");}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "assignment OK\n");
    reject(
        "record R repr(C){a:Buffer<U8>;p:NonNull<U8>;}fn bad(r:&mut R)->R{return move *r;}",
        "valid replacement",
    );
}

#[test]
fn derived_exclusive_borrows_keep_their_parent_lifetime() {
    let m = mir(r#"
fn same(p:&mut F64)->&mut F64 borrows(p){return move p;}
fn halves(p:&mut Buffer<F64>)->Unit{let mut left:MutSlice<F64>=mut_slice(p,0,2);let mut right:MutSlice<F64>=mut_slice(p,2,2);left[0]=3.0;right[0]=4.0;}
fn main()->Unit{let mut x:F64=0.0;{let r:&mut F64=same(&mut x);*r=5.0;}assert(x==5.0);let mut b:Buffer<F64>=buffer<F64>(4);halves(&mut b);assert(b[0]==3.0);assert(b[2]==4.0);{let mut parts:Split<F64>=split_at_mut(&mut b,2);let l:&mut MutSlice<F64>=&mut parts.left;let r:&mut MutSlice<F64>=&mut parts.right;l[0]=7.0;r[0]=8.0;}assert(b[0]==7.0);assert(b[2]==8.0);print("derived OK");}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "derived OK\n");
    reject("fn main()->Unit{let mut x:F64=0.0;let r:&mut F64=&mut x;let s:&mut F64=&mut *r;*r=2.0;*s=3.0;}","borrow");
}

#[test]
fn index_evaluation_cannot_invalidate_its_base_storage() {
    reject("fn change(b:&mut Buffer<Buffer<F64>>)->USize{resize(b,100);return 0;}fn main()->Unit{let mut b:Buffer<Buffer<F64>>=buffer<Buffer<F64>>(1);b[0]=buffer<F64>(1);print(b[0][change(&mut b)]);}","borrow");
}

#[test]
fn resources_finalize_on_scope_move_and_error() {
    let m = mir(r#"
record Payload repr(C){counter:AtomicU64;bytes:Buffer<U8>;}
fn finalize(p:&mut Payload)->Unit guarantees(NoUnwind){atomic_store(&p.counter, U64(7),SeqCst);}
fn main()->Unit{
 let counter:AtomicU64=atomic<U64>(0);
 let r:Resource<Payload,finalize>=resource(Payload(move counter,buffer<U8>(3)));
 let moved:Resource<Payload,finalize>=move r;
 {let p:&Payload=resource_get(&moved);assert(len(&p.bytes)==USize(3));}
 resource_close(move moved);
 print("resource OK");
}
"#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "resource OK\n");
    reject("fn fail(p:&mut U64)->Unit{assert(false);} fn main()->Unit{let r:Resource<U64,fail>=resource(U64(1));}","NoUnwind");
    reject("fn finish(p:&mut U64)->Unit guarantees(NoUnwind){} fn main()->Unit{let r:Resource<U64,finish>=resource(U64(1));let s:Resource<U64,finish>=move r;resource_close(move r);}","use after move");
}

#[test]
fn ordinary_bridge_values_and_narrowing_match_reference() {
    let p = Program::single(
        parse_module(include_str!("../../../examples/native/ordinary_bridge.dlm")).unwrap(),
    );
    let m = lower_program(&p, CheckPolicy::allow_unsafe())
        .unwrap()
        .native;
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "ordinary bridge OK\n");
    assert!(vm
        .call("narrowing_error", vec![])
        .unwrap_err()
        .contains("narrowing"));
    assert!(vm
        .call("invalid_utf8", vec![])
        .unwrap_err()
        .contains("UTF-8"));
    let c = native::emit::emit(&m, false);
    assert!(c.contains("dn_f_affine") && c.contains("dn_bridge_text"));
}

#[test]
fn checked_elementwise_traversal_can_vectorize_without_fast_math() {
    let m = mir(r#"
export unsafe fn kernel(data_:Ptr<F64>,count:USize,gain:F64)->Unit guarantees(NoAlloc,NoBlocking,NoIO,BoundedWork,ThreadSafe){
 let mut values:ForeignBuffer<F64>=foreign(data_,count);
 for i in 0..len(&values){values[i]=values[i]*gain;}
}
"#);
    let d = dir();
    let source = d.join("kernel.c");
    let assembly = d.join("kernel.s");
    std::fs::write(&source, native::emit::emit(&m, false)).unwrap();
    let r = Command::new(dlm_core::default_c_compiler())
        .args([
            "-std=gnu11",
            "-O3",
            "-ftree-vectorize",
            "-fno-fast-math",
            "-ffp-contract=off",
            "-S",
        ])
        .arg(&source)
        .arg("-o")
        .arg(&assembly)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let asm = std::fs::read_to_string(assembly).unwrap();
    assert!(
        asm.contains("mulpd"),
        "expected packed binary64 multiplication in the checked traversal"
    );
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn owned_values_cannot_hide_nested_borrowed_lifetimes() {
    reject("record View repr(C){items:Slice<U8>;} record Nested repr(C){view:View;} fn main()->Unit{let b:Box<Nested>=box<Nested>(zero<Nested>());}","borrowed lifetime");
    let m=mir("record P repr(C,version=7){x:U32;y:F64;} fn main()->Unit{assert(size_of<P>()==USize(16));assert(align_of<P>()==USize(8));assert(abi_version<P>()==USize(7));print(\"layout OK\");}");
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "layout OK\n");
}

#[test]
fn resource_control_allocation_and_temporary_oom_do_not_leak_acquisitions() {
    let m = mir(r#"
 trust "oom.fixture";
 extern "C" fn acquire_resource()->OpaqueHandle from "oom.fixture" guarantees(NoIO,NoUnwind,ThreadSafe);
 extern "C" fn release_resource(h:OpaqueHandle)->Unit from "oom.fixture" guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe);
 unsafe fn finish(h:&mut OpaqueHandle)->Unit guarantees(NoUnwind){release_resource(*h);}
 export unsafe fn acquire_owned()->OpaqueHandle{let r:Resource<OpaqueHandle,finish>=resource(acquire_resource());let owner:Box<Resource<OpaqueHandle,finish>>=box<Resource<OpaqueHandle,finish>>(move r);return handle(into_raw(move owner));}
 export unsafe fn release_owned(h:OpaqueHandle)->Unit{let owner:Box<Resource<OpaqueHandle,finish>>=from_raw(handle_ptr<Resource<OpaqueHandle,finish>>(h));}
 "#);
    let d = dir();
    let source = d.join("resource_oom.c");
    let exe = d.join(if cfg!(windows) {
        "resource_oom.exe"
    } else {
        "resource_oom"
    });
    std::fs::write(&source,format!(r#"#include <stdlib.h>
void *dn_test_calloc(size_t,size_t);
#define calloc dn_test_calloc
{}
#undef calloc
#include <assert.h>
static unsigned acquire_count,release_count,fail_at;
void *dn_test_calloc(size_t n,size_t s){{if(fail_at&&!--fail_at)return NULL;return calloc(n,s);}}
void *acquire_resource(void){{void *p=malloc(1);assert(p);acquire_count++;return p;}}
void release_resource(void *p){{assert(p);release_count++;free(p);}}
int main(void){{dlm_native_thread_init();fail_at=1;assert(!acquire_owned());assert(dlm_native_last_error());assert(acquire_count==0&&release_count==0);fail_at=2;assert(!acquire_owned());assert(dlm_native_last_error());assert(acquire_count==1&&release_count==1);fail_at=0;void *p=acquire_owned();assert(p&&!dlm_native_last_error());release_owned(p);assert(acquire_count==release_count);assert(!dlm_native_live_allocations());assert(dlm_native_allocations()==dlm_native_frees());return 0;}}
"#,native::emit::emit(&m,false))).unwrap();
    let r = Command::new(dlm_core::default_c_compiler())
        .args(["-std=gnu11", "-O2"])
        .args(if cfg!(target_os = "linux") {
            vec!["-fsanitize=address,undefined", "-fno-omit-frame-pointer"]
        } else {
            vec![]
        })
        .arg(&source)
        .args(["-lm", "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let r = Command::new(exe)
        .env("ASAN_OPTIONS", "detect_leaks=0:abort_on_error=1")
        .env("UBSAN_OPTIONS", "halt_on_error=1")
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn shared_references_and_slices_qualify_pointer_values_correctly_in_c() {
    let m = mir(r#"
 record Item repr(C){value:U32;}
 fn value(item:&Box<Item>)->U32{return (*item).value;}
 unsafe fn main()->Unit{
  let owner:Box<Item>=box<Item>(Item(U32(42)));assert(value(&owner)==U32(42));
  let data_:Buffer<Ptr<U8>>=buffer<Ptr<U8>>(1);let view:Slice<Ptr<U8>>=slice(&data_,0,1);assert(address(view[0])==USize(0));
 }
 "#);
    let d = dir();
    let exe = d.join(if cfg!(windows) {
        "qualifiers.exe"
    } else {
        "qualifiers"
    });
    let options = native::build::Options {
        flags: vec!["-Werror=incompatible-pointer-types".into()],
        ..Default::default()
    };
    native::build::build(&m, &exe, &options, false).unwrap();
    assert!(Command::new(exe).status().unwrap().success());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn trusted_dynamic_callbacks_carry_checked_execution_contracts() {
    let m = mir(r#"
 trust "host.contracts";
 extern "C" fn numeric_hook(x:F64)->F64 from "host.contracts" guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe);
 fn twice(x:F64)->F64 guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe){return x*2.0;}
 unsafe fn apply(hook:FnPtr<F64,F64>,x:F64)->F64 guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe){return call_trusted(numeric_hook,hook,x);}
 fn main()->Unit{unsafe{assert(apply(fn_ptr(twice),3.0)==6.0);}print("trusted callback OK");}
 "#);
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(run_c(&m), "trusted callback OK\n");
    reject(
        r#"trust "host";extern "C" fn contract(x:U32)->U32 from "host" guarantees(NoAlloc,NoBlocking,NoIO,NoUnwind,BoundedWork,ThreadSafe);fn allocate(x:U32)->U32{let b:Buffer<U8>=buffer<U8>(1);return x;}unsafe fn bad(x:U32)->U32 guarantees(NoAlloc){return call_trusted(contract,fn_ptr(allocate),x);}"#,
        "violates NoAlloc",
    );
    reject(
        r#"trust "host";extern "C" fn contract(x:U32)->U32 from "host";fn bad(hook:FnPtr<U32,U32>)->U32{return call_trusted(contract,hook,U32(1));}"#,
        "requires unsafe",
    );
}

#[test]
fn sync_cfg_preserves_counted_loop_bounds_transfers_and_lexical_cleanup() {
    let m = mir(r#"
fn bound(calls: &mut USize) -> USize {
    *calls = *calls + USize(1);
    return 6;
}
fn choose(a: Buffer<U64>, keep: Bool) -> Buffer<U64> {
    if keep { return move a; }
    return buffer<U64>(0);
}
fn accumulate(slot_0: U64) -> U64 {
    let mut calls: USize = 0;
    let mut sum: U64 = slot_0;
    for i in 0..bound(&mut calls) {
        let mut row: Buffer<U64> = buffer<U64>(2);
        row[0] = U64(i);
        if i == USize(1) { continue; }
        if i == USize(5) { break; }
        let mut j: USize = 0;
        while true {
            j = j + USize(1);
            if j == USize(1) { continue; }
            sum = sum + row[0];
            break;
        }
    }
    assert(calls == USize(1));
    if false { print("dead-then-arm"); }
    while false { print("dead-loop-body"); }
    if true { let copy: U64 = sum; return copy; }
    else { print("dead-else-arm"); return 0; }
}
fn main() -> Unit {
    let slot_0: U64 = 33;
    let a: Buffer<U64> = choose(buffer<U64>(3), true);
    let b: Buffer<U64> = choose(buffer<U64>(3), false);
    assert(len(&a) == USize(3) && len(&b) == USize(0));
    print(accumulate(slot_0));
}
"#);
    let text = m.render();
    assert!(text.contains("sync CFG file#0 params [0]"), "{text}");
    assert!(text.contains(" branch ") && text.contains(" drop [") && text.contains(" jump "));
    assert!(!text.contains(" L0 "));
    let c = native::emit::emit(&m, true);
    for dead in ["dead-then-arm", "dead-else-arm", "dead-loop-body"] {
        assert!(!c.contains(dead));
    }
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(vm.output, ["42"]);
    assert_eq!(run_c(&m), "42\n");
}

#[test]
fn sync_cfg_empty_infinite_loop_still_charges_work() {
    let m = mir("fn main() -> Unit { while true {} }");
    let mut vm = native::vm::Vm::new(&m).with_step_limit(25);
    assert!(vm.run().unwrap_err().contains("work budget exceeded"));
}

fn check_native_failure(program: &Program, expected: &str, line: usize, output: &[&str]) {
    let failure = dlm_core::Runtime::new().run_program_partial(program).unwrap_err();
    assert_eq!(failure.output, output);
    let d = &failure.diagnostic;
    assert_eq!(d.kind, dlm_core::DiagnosticKind::RuntimeError);
    assert_eq!(d.line, Some(line), "{d:?}");
    assert!(d.message.contains(expected), "{d:?}");
    let m = native::check_program(program).unwrap();
    let folder = dir();
    let exe = native::build::build(&m, &folder.join("failure"), &Default::default(), false).unwrap();
    let result = Command::new(exe).output().unwrap();
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(result.status.code(), Some(1), "{stderr}");
    assert_eq!(String::from_utf8_lossy(&result.stdout).lines().collect::<Vec<_>>(), output);
    assert!(stderr.contains(expected), "{stderr}");
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn nested_async_indices_validate_prefixes_before_later_side_effects() {
    let source = r#"module test.index
native {
    fn left(i:USize)->USize { print("left"); return i; }
    async fn right()->USize { await yield_now(); print("right"); return 0; }
    async fn main()->Unit {
        let mut rows:Array<Array<U64,2>,2>=zero<Array<Array<U64,2>,2>>();
        rows[left(1)][await right()]=7;
        print(rows[left(1)][await right()]);
    }
}"#;
    let p = Program::single(parse_module(source).unwrap());
    let m = native::check_program(&p).unwrap();
    let mut vm = native::vm::Vm::new(&m);
    vm.run().unwrap();
    assert_eq!(vm.output, ["left", "right", "left", "right", "7"]);
    assert_eq!(run_c(&m), "left\nright\nleft\nright\n7\n");
    let bad = source.replacen("left(1)", "left(2)", 1);
    let p = Program::single(parse_module(&bad).unwrap());
    check_native_failure(&p, "index out of bounds", 7, &["left"]);
}

#[test]
fn sync_cfg_failure_keeps_the_callee_site_through_calls_and_await() {
    for (entry, prefix) in [
        ("fn main() -> Unit { print(U8(7)); print(outer()); }", ""),
        ("async fn main() -> Unit { print(U8(7)); print(await child()); }", "task failed "),
    ] {
        let source = format!(r#"module test.sync_error
native {{
    fn broken(x: U8) -> U8 {{
        let y: U8 = x + U8(1);
        return y;
    }}
    fn outer() -> U8 {{
        let local: Buffer<U8> = buffer<U8>(4);
        return broken(U8(255));
    }}
    async fn child() -> U8 {{ await yield_now(); return outer(); }}
    {entry}
}}"#);
        let p = Program::single(parse_module(&source).unwrap());
        check_native_failure(&p, &format!("{prefix}[sync broken file#0 L4] integer overflow"), 4, &["7"]);
    }
}

#[test]
fn sync_bridge_checks_result_shape_before_numeric_narrowing() {
    let source = r#"module test.shape
theory Numbers {
    fn vector(x: NatVec) -> NatVec = x
}
native {
    ordinary "Numbers.vector" fn convert(x: &Array<U16,2>) -> Array<U8,1>;
    fn main() -> Unit {
        let input: Array<U16,2> = array<Array<U16,2>>(U16(256),U16(10));
        let result: Array<U8,1> = convert(&input);
        print(result[0]);
    }
}"#;
    for (length, cause) in [(1, "array length"), (2, "numeric narrowing")] {
        let source = source.replace("Array<U8,1>", &format!("Array<U8,{length}>"));
        let p = Program::single(parse_module(&source).unwrap());
        check_native_failure(&p, &format!("[sync main file#0 L9] ordinary bridge {cause}"), 9, &[]);
    }
}

#[test]
fn sync_bridge_cached_targets_keep_distinct_theories_and_fresh_results() {
    let p = Program::single(parse_module(r#"module test.cached
theory A {
    let offset = 1
    fn apply(x: Nat) -> Nat = x + offset
    fn bytes(x: Text) -> Text = x
    fn signed(x: Int) -> Int = x
    fn floating(x: Float) -> Float = x
}
theory B {
    let offset = 2
    fn apply(x: Nat) -> Nat = x + offset
}
native {
    ordinary "A.apply" fn first(x: U64) -> U64;
    ordinary "test.cached::B.apply" fn second(x: U64) -> U64;
    ordinary "A.bytes" fn copy(x: &Buffer<U8>) -> Buffer<U8>;
    ordinary "A.signed" fn signed(x: I64) -> I64;
    ordinary "A.floating" fn floating(x: F32) -> F32;
    fn main() -> Unit {
        let empty: Buffer<U8> = zero<Buffer<U8>>();
        let result: Buffer<U8> = copy(&empty);
        assert(len(&result) == USize(0));
        assert(signed(-9223372036854775808) == -9223372036854775808);
        assert(bits(floating(-0.0)) == U32(0x80000000));
        let mut sum: U64 = 0;
        for i in 0..32 {
            sum = sum + first(U64(i)) + second(U64(i));
        }
        print(sum);
    }
}"#).unwrap());
    let m = native::check_program(&p).unwrap();
    let report = dlm_core::Runtime::new().run_program(&p).unwrap();
    assert_eq!(report.output, ["1088"]);
    assert_eq!(run_c(&m), "1088\n");
}
